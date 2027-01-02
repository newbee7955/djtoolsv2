#![allow(unused_imports, dead_code, unused_variables)]
mod bridge;
use crate::bridge as dj_plugin_service;
extern crate gpui_kit as gpui;
#[path = "../../../runtime/dock.rs"]
mod dock;
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_contract::{is_stream_hash, write, Command, Reply, Request, Status};
use dj_studio::{Client, Server};
use gpui_kit::{
    component::{
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        Theme, ThemeMode,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::sync::{mpsc, Arc};
mod dialog;
use dialog::Pick;
#[path = "../../../runtime/ui/src/kit.rs"]
mod kit;
mod view;

/// Update `entity` inside the exact window owned by `cx`.
/// `WeakEntity::update_in` resolves the entity's most recent render window
/// instead. After an auxiliary window that read the entity is removed, that
/// lookup fails and ends long-lived receive loops.
pub(crate) fn update_in<T: 'static, R>(
    entity: &WeakEntity<T>,
    cx: &mut AsyncWindowContext,
    update: impl FnOnce(&mut T, &mut Window, &mut Context<T>) -> R,
) -> gpui_kit::Result<R> {
    cx.update(|w, cx| entity.update(cx, |s, cx| update(s, w, cx)))?
}

struct Desktop {
    handle: AnyWindowHandle,
    pending: Option<dialog::Confirmation>,
    status: Status,
    tx: mpsc::Sender<Client>,
    desk: view::studio::Book,
    search: Entity<InputState>,
    input: Entity<TextareaState>,
    extra: Entity<TextareaState>,
    output: Entity<TextareaState>,
    current: usize,
    receipt: Option<u64>,
    revision: u64,
    submitted: u64,
    image: Option<Arc<Image>>,
    resting: bool,
    busy: bool,
    running: bool,
    warning: bool,
    notice: String,
    error: String,
}
impl Desktop {
    fn set_rest(&mut self, hidden: bool, cx: &mut Context<Self>) {
        if self.resting == hidden {
            return;
        }
        self.resting = hidden;
        #[cfg(feature = "album")]
        self.album_idle(hidden, cx);
        #[cfg(feature = "samba")]
        self.smb_idle(hidden, cx);
        #[cfg(feature = "picture")]
        self.picture_idle(hidden, cx);
        #[cfg(feature = "clips")]
        self.clips_idle(hidden, cx);
        #[cfg(feature = "storage")]
        self.storage_idle(hidden, cx);
        // Visibility is event driven. A legacy host may not send the explicit
        // wake event, so only older versions get the guarded fallback.
        let has_wake_event = || {
            std::env::var("DOUJIAO_HOST_VERSION").is_ok_and(|v| {
                v == "2.0.0-preview.14" || (v.starts_with("2.") && !v.contains("-preview."))
            })
        };
        if hidden && !has_wake_event() {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(350))
                    .await;
                if this
                    .update(cx, |s, cx| {
                        if !dock::hidden() {
                            s.set_rest(false, cx)
                        }
                        !s.resting
                    })
                    .unwrap_or(true)
                {
                    break;
                }
            })
            .detach();
        }
        cx.notify()
    }
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (tx, out) = mpsc::channel();
        let (incoming, rx) = async_channel::bounded(64);
        std::thread::spawn(move || {
            let mut dst = std::io::stdout().lock();
            while let Ok(req) = out.recv() {
                if dj_studio::write(&mut dst, &req).is_err() {
                    break;
                }
            }
        });
        std::thread::spawn(move || {
            let mut src = std::io::stdin().lock();
            while let Ok(reply) = dj_studio::read::<Server>(&mut src) {
                if incoming.send_blocking(reply).is_err() {
                    break;
                }
            }
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(reply) = rx.recv().await {
                if crate::update_in(&this, cx, |s, w, cx| match reply {
                    Server::Rest => {
                        let hidden = dock::hidden();
                        if hidden && s.resting {
                            if !s.running && !s.busy {
                                dock::release_free_blocks()
                            }
                        } else {
                            s.set_rest(hidden, cx);
                        }
                    }
                    Server::Tools(r) => s.apply(*r, w, cx),
                    Server::Studio(result) => s.received(*result, w, cx),
                    Server::Progress(part) => s.receive_part(part, cx),
                    Server::Status { message, percent } => s.receive_status(message, percent, cx),
                    #[cfg(feature = "clips")]
                    Server::Capture(253) => s.refresh_clips(cx),
                    #[cfg(feature = "picture")]
                    Server::Capture(1) => s.picture_snip(cx),
                    #[cfg(feature = "stash")]
                    Server::Capture(1) => s.toggle_stash(cx),
                    Server::Capture(254) => s.incoming_link(w, cx),
                    Server::Capture(kind) => {
                        #[cfg(feature = "knowledge")]
                        s.incoming_capture(kind, w, cx);
                    }
                    Server::DownloaderEvent(ev) => {
                        let _ = &ev;
                        #[cfg(feature = "downloader")]
                        s.downloader_event(*ev, cx);
                    }
                    Server::SambaEvent(ev) => {
                        let _ = &ev;
                        #[cfg(feature = "samba")]
                        s.samba_event(*ev, cx);
                    }
                    Server::AlbumEvent(ev) => {
                        let _ = &ev;
                        #[cfg(feature = "album")]
                        s.album_event(*ev, cx);
                    }
                    Server::AssistEvent(view) => {
                        let _ = &view;
                        #[cfg(feature = "assist")]
                        s.received_assist_event(*view, w, cx);
                    }
                    Server::Failed(e) => s.failed(e, cx),
                    Server::RequestQuit => {
                        if s.should_close(true, cx) {
                            s.end_session(w)
                        } else if !s.finishing_close() {
                            dock::activate(w);
                        }
                    }
                })
                .is_err()
                {
                    return;
                }
            }
            let _ = crate::update_in(&this, cx, |_, w, _| w.remove_window());
        })
        .detach();
        Self::watch_theme(window, cx);
        cx.observe_window_activation(window, |s, _, cx| {
            if s.resting && !dock::hidden() {
                s.set_rest(false, cx)
            }
        })
        .detach();
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("搜索插件或工具"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let mut s = Self {
            handle: window.window_handle(),
            pending: None,
            desk: view::studio::Book::new(window, cx),
            tx,
            status: Status::default(),
            search,
            input: cx.new(|cx| TextareaState::new(window, cx)),
            extra: cx.new(|cx| TextareaState::new(window, cx)),
            output: cx.new(|cx| TextareaState::new(window, cx).placeholder("运行后在这里查看结果")),
            current: 0,
            receipt: None,
            revision: 0,
            submitted: 0,
            image: None,
            resting: false,
            busy: false,
            running: false,
            notice: String::new(),
            error: String::new(),
            warning: false,
        };
        #[cfg(feature = "tools")]
        for field in [&s.input, &s.extra] {
            cx.subscribe_in(field, window, |s, _, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::Change) {
                    s.revision = s.revision.wrapping_add(1);
                    s.reset_result(w, cx);
                    if !s.busy {
                        s.notice.clear();
                    }
                    cx.notify();
                }
            })
            .detach();
        }
        s.initialize(window, cx);
        if probe() {
            cx.spawn_in(window, async move |this, cx| {
                for _ in 0..200 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(110))
                        .await;
                    if crate::update_in(&this, cx, |s, _, _| {
                        if s.busy {
                            return false;
                        }
                        if !s.warning {
                            let _ = s.tx.send(Client::Quit);
                        }
                        true
                    })
                    .unwrap_or(true)
                    {
                        break;
                    }
                }
            })
            .detach()
        }
        s
    }
    #[cfg(feature = "tools")]
    fn send(&mut self, req: Request, cx: &mut Context<Self>) {
        if self.busy && !matches!(req, Request::Cancel) {
            return;
        }
        self.running = matches!(req, Request::Run { .. });
        if self.running {
            self.submitted = self.revision;
        }
        self.busy = true;
        self.warning = false;
        self.notice = if self.running {
            "正在本地处理…"
        } else {
            "正在处理…"
        }
        .into();
        if self.tx.send(Client::Tools(Box::new(req))).is_err() {
            self.notice = "核心服务已退出".into();
            self.warning = true;
            self.busy = false;
        }
        cx.notify();
    }
    fn alert(&mut self, s: impl Into<String>, cx: &mut Context<Self>) {
        self.set_error(s);
        cx.notify();
    }
    fn set_error(&mut self, s: impl Into<String>) {
        let msg = s.into();
        self.warning = true;
        self.notice = msg.clone();
        self.error = msg;
    }
    fn apply(&mut self, reply: Reply, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(reply, Reply::Focus) {
            dock::activate(w);
            #[cfg(feature = "clips")]
            self.refresh_clips(cx);
            #[cfg(feature = "knowledge")]
            self.refresh_shared_settings(cx);
            return;
        }
        #[cfg(feature = "tools")]
        self.tools_reply(reply, w, cx);
    }
}
fn probe() -> bool {
    std::env::var("DOUJIAO_WINDOW_PROBE").as_deref() == Ok("1")
}
// No Rust values cross the loader boundary. The runtime retains the module
// until process exit, including any UI callbacks and worker threads.
#[no_mangle]
pub extern "C" fn dj_open_view_v1() {
    let began = std::time::Instant::now();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            let options = dock::options(cx, probe());

            dj_native::timing::current("gpui_init", began);
            let task = gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title(&format!(
                    "豆角 2.0   /   {}   ·   {}",
                    dj_plugin_service::title(),
                    dj_studio::prefs::host_version().replace("2.0.0-preview.", "Preview ")
                ));
                let view = cx.new(|cx| Desktop::new(window, cx));
                dj_native::timing::current("gpui_view", began);
                dock::register(window);
                view
            });
            cx.spawn(async move |cx| {
                if task.await.is_err() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
}
