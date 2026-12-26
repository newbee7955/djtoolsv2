//! The controller owns the session. Never cache a previous session's frames,
//! device grants, mouse events or pending transfers in an auxiliary window.
use super::{layout::*, *};
use dj_studio::assist::{Input as Event, Op as A, View as State};
use gpui::component::scroll::ScrollableElement as _;
use kit::{control, toolbar, Kind};
use std::{cell::Cell, collections::VecDeque, rc::Rc, time::Instant};
mod access;
mod account;
mod consent;
mod fullscreen;
mod lobby;
mod projection;
mod session;
mod sidebar;
#[path = "../surface.rs"]
mod surface;
mod windows;

pub(crate) struct Panel {
    address: Entity<InputState>,
    peer: Entity<InputState>,
    code: Entity<InputState>,
    chat: Entity<InputState>,
    initialized: bool,
    control: bool,
    display: String,
    session: String,
    stream_id: u64,
    account: Option<AnyWindowHandle>,
    opening: bool,
    preferences: bool,
    prompt_open: bool,
    indicator_open: bool,
    incoming: Option<consent::Incoming>,
    bar: String,
    closing: bool,
    polling: bool,
    pub(super) refreshing: bool,
    actions: VecDeque<A>,
    events: Vec<Event>,
    focus: FocusHandle,
    armed: bool,
    modifiers: [bool; 3],
    buttons: [bool; 3],
    bounds: Rc<Cell<Bounds<Pixels>>>,
    image: Option<Arc<RenderImage>>,
    decoding: bool,
    decode_error: bool,
    latest: Option<(String, u32, u32)>,
    full: bool,
    full_generation: u64,
    projection: Option<AnyWindowHandle>,
    show_controls: bool,
    interacted: Instant,
    pane: u8,
    options: bool,
    picking: bool,
    pending_file: String,
}
fn field(w: &mut Window, cx: &mut Ctx, prompt: &'static str, mask: bool) -> Entity<InputState> {
    cx.new(|cx| InputState::new(w, cx).placeholder(prompt).masked(mask))
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let focus = cx.focus_handle();
        cx.on_blur(&focus, w, |s, _, cx| s.assist_release(cx))
            .detach();
        cx.observe_window_activation(w, |s, w, cx| {
            if !w.is_window_active() {
                s.assist_release(cx)
            }
        })
        .detach();
        Self {
            address: field(w, cx, "信令服务器地址", false),
            peer: field(w, cx, "9 位设备号", false),
            code: field(w, cx, "6 位配对码", true),
            chat: field(w, cx, "输入消息", false),
            initialized: false,
            control: false,
            display: String::new(),
            session: String::new(),
            stream_id: 0,
            account: None,
            opening: false,
            preferences: false,
            prompt_open: false,
            indicator_open: false,
            incoming: None,
            bar: String::new(),
            closing: false,
            polling: false,
            refreshing: false,
            actions: VecDeque::new(),
            events: vec![],
            focus,
            armed: false,
            modifiers: [false; 3],
            buttons: [false; 3],
            bounds: Default::default(),
            image: None,
            decoding: false,
            decode_error: false,
            latest: None,
            full: false,
            full_generation: 0,
            projection: None,
            show_controls: true,
            interacted: Instant::now(),
            pane: 0,
            options: false,
            picking: false,
            pending_file: String::new(),
        }
    }
}
fn connected(v: &State) -> bool {
    !v.session.is_empty() && v.phase == "connected"
}
fn control_allowed(v: &State) -> bool {
    connected(v) && v.control && !v.mobile
}
fn role(v: &State) -> access::Role {
    access::Role::new(&v.session, &v.phase, v.sharing, v.control)
}
fn viewer(v: &State) -> bool {
    role(v).viewer()
}
fn sharing(v: &State) -> bool {
    role(v).indicator()
}
fn available(v: &State, op: &A) -> bool {
    match op {
        A::SendClipboard => control_allowed(v) && (v.text || v.images || v.paths),
        A::Options { .. }
        | A::Send(_)
        | A::Decide(..)
        | A::Cancel(_)
        | A::ClearTransfers
        | A::Chat(_) => control_allowed(v),
        A::Visible(id) => id == &v.session && sharing(v) && !v.display.is_empty(),
        A::Respond {
            session,
            accept,
            display,
        } => {
            consent::valid(v, session)
                && (!accept || (v.paired || !v.control) && consent::screen(v, display))
        }
        A::AllowView { session, display } => {
            consent::valid(v, session)
                && v.mobile
                && v.control
                && v.paired
                && consent::screen(v, display)
        }
        A::Request { .. } => v.online && v.session.is_empty(),
        _ => true,
    }
}
fn poll(v: &State) -> bool {
    v.online || v.connecting || v.account_busy || !v.session.is_empty()
}
fn button(
    cx: &Ctx,
    id: impl Into<SharedString>,
    caption: impl Into<SharedString>,
    kind: Kind,
    action: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> impl IntoElement {
    control(id, caption, kind).on_click(cx.listener(move |s, _, w, cx| action(s, w, cx)))
}
fn cmd(
    cx: &Ctx,
    id: impl Into<SharedString>,
    name: impl Into<SharedString>,
    op: A,
) -> impl IntoElement {
    button(cx, id, name, Kind::Button, move |s, _, cx| {
        s.assist_do(op.clone(), cx)
    })
}
fn disconnect(cx: &Ctx) -> impl IntoElement {
    control("assist-stop", "立即断开", Kind::Button)
        .text_color(rgb(kit::tokens().danger))
        .border_color(rgb(kit::tokens().danger))
        .on_click(cx.listener(|s, _, _, cx| s.assist_do(A::Disconnect, cx)))
}
impl Desktop {
    fn assist_do(&mut self, op: A, cx: &mut Ctx) {
        if !available(&self.desk.assist, &op) {
            return;
        }
        let p = &mut self.desk.assist_panel;
        if matches!(op, A::Disconnect | A::Offline) {
            p.closing = !p.session.is_empty();
            p.incoming = None;
            p.actions.clear();
            p.events.clear();
            p.armed = false;
        }
        if self.busy {
            // Visibility cannot be queued. The indicator will check again.
            if p.actions.len() < 32 && !matches!(op, A::Visible(_)) {
                p.actions.push_back(op);
            }
            return;
        }
        self.assist_dispatch(op, cx)
    }
    pub(super) fn assist_flush(&mut self, cx: &mut Ctx) -> bool {
        if self.busy {
            return true;
        }
        let p = &mut self.desk.assist_panel;
        while let Some(op) = p.actions.pop_front() {
            if !available(&self.desk.assist, &op) {
                continue;
            }
            self.assist_dispatch(op, cx);
            return true;
        }
        if !p.events.is_empty()
            && !p.closing
            && p.session == self.desk.assist.session
            && p.stream_id == self.desk.assist.stream_id
            && role(&self.desk.assist) == access::Role::Controlling
        {
            let op = A::Events {
                session: p.session.clone(),
                stream_id: p.stream_id,
                events: std::mem::take(&mut p.events),
            };
            self.assist_dispatch(op, cx);
            return true;
        }
        false
    }
    pub(crate) fn received_assist(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &mut self.desk.assist;
        let p = &mut self.desk.assist_panel;
        if !p.initialized
            || (v.online || v.connecting) && p.address.read(cx).value().trim() != v.address.as_str()
        {
            p.address
                .update(cx, |i, cx| i.set_value(v.address.clone(), w, cx));
            p.initialized = true;
        }
        if p.session != v.session || p.stream_id != v.stream_id {
            // The controller releases held input on fallback. Never replay
            // an old local event or decode on the replacement stream.
            p.stream_id = v.stream_id;
            p.events.clear();
            p.modifiers = [false; 3];
            p.buttons = [false; 3];
            p.armed = false;
            if let Some(old) = p.image.take() {
                cx.drop_image(old, Some(w))
            }
            p.latest = None;
            p.decode_error = false;
        }
        if p.session != v.session {
            p.options = false;
            p.incoming = None;
            p.session = v.session.clone();
            p.closing = false;
            p.actions.clear();
            p.pane = 0;
            p.pending_file.clear();
            p.display.clear();
            p.chat.update(cx, |i, cx| i.set_value(String::new(), w, cx));
            p.code.update(cx, |i, cx| i.set_value(String::new(), w, cx));
            p.full = false;
            p.projection = None;
            p.full_generation = p.full_generation.wrapping_add(1);
            p.show_controls = true;
        }
        if !v.displays.iter().any(|(id, _)| id == &p.display) {
            p.display = v.displays.first().map(|a| a.0.clone()).unwrap_or_default()
        }
        if !v.control || !viewer(v) {
            p.armed = false;
            p.events.clear();
            p.modifiers = [false; 3];
            p.buttons = [false; 3];
        }
        if let Some(ask) = v
            .transfers
            .iter()
            .find(|t| t.ask && t.incoming && !t.terminal)
        {
            if p.pending_file != ask.id && control_allowed(v) {
                p.pending_file = ask.id.clone();
                if p.armed {
                    p.events.clear();
                    p.events.push(Event::Release);
                    p.armed = false;
                    p.buttons = [false; 3];
                    p.modifiers = [false; 3];
                }
                p.options = true;
                p.pane = 1;
                p.show_controls = true;
            }
        } else {
            p.pending_file.clear()
        }
        if let Some(data) = v.frame.take().filter(|_| viewer(v)) {
            p.latest = Some((data, v.width, v.height));
        }
        let bar = if sharing(v) && !p.closing && p.bar != v.session {
            p.bar = v.session.clone();
            Some(v.session.clone())
        } else {
            if !sharing(v) {
                p.bar.clear()
            }
            None
        };
        if poll(v) && !p.polling {
            p.polling = true;
            cx.spawn_in(w, async move |this, cx| {
                let mut delay = 25;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(delay))
                        .await;
                    let Ok(next) = this.update_in(cx, |s, w, cx| {
                        if !poll(&s.desk.assist) && s.desk.assist_panel.actions.is_empty() {
                            s.desk.assist_panel.polling = false;
                            return 0;
                        }
                        let p = &s.desk.assist_panel;
                        if p.armed && !p.full && (!p.focus.is_focused(w) || !windows::foreground(w))
                        {
                            s.assist_release(cx)
                        }
                        let p = &mut s.desk.assist_panel;
                        if p.full
                            && p.show_controls
                            && !p.options
                            && p.interacted.elapsed() > Duration::from_secs(3)
                        {
                            p.show_controls = false;
                            cx.notify()
                        }
                        let v = &s.desk.assist;
                        let ms = if viewer(v) && v.fast {
                            // Receive independently of the camera period. An outstanding
                            // refresh is never queued a second time.
                            if v.fps > 30 {
                                8
                            } else {
                                16
                            }
                        } else if sharing(v) && !v.mobile && connected(v) {
                            // The controller pumps the desktop stream independently.
                            100
                        } else if viewer(v) || sharing(v) {
                            1000 / v.fps.clamp(5, 60) as u64
                        } else {
                            300
                        };
                        if !s.assist_flush(cx) {
                            s.assist_dispatch(A::Refresh, cx)
                        }
                        ms
                    }) else {
                        break;
                    };
                    if next == 0 {
                        break;
                    }
                    delay = next;
                }
            })
            .detach();
        }
        if let Some(session) = bar {
            self.assist_bar(session, cx)
        }
        self.assist_incoming(cx);
        self.assist_decode(w, cx);
        self.assist_flush(cx);
        cx.notify()
    }
    fn assist_copy(&mut self, pair: bool, cx: &mut Ctx) {
        let v = &self.desk.assist;
        let value = if pair { &v.pairing } else { &v.device };
        if v.online && !value.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            self.notice = "已复制，请只交给可信伙伴".into();
            cx.notify()
        }
    }
}
