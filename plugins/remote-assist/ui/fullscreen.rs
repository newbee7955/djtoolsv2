//! The plugin's main HWND belongs to the host even after popping out. Keep
//! it attached and project the same session into one monitor-sized popup.
use super::*;
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    UI::WindowsAndMessaging::*,
};

fn monitor(w: &Window) -> Option<RECT> {
    let mut info = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        let m = MonitorFromWindow(windows::hwnd(w), MONITOR_DEFAULTTONEAREST);
        GetMonitorInfoW(m, &mut info)
    };
    (ok != 0).then_some(info.rcMonitor)
}

fn cover(w: &Window, rect: RECT) {
    let handle = windows::hwnd(w) as isize;
    // Sizing a GPUI window synchronously inside its creation callback would
    // re-enter rendering. Only the newly created, local popup can be changed.
    std::thread::spawn(move || unsafe {
        let h = handle as _;
        let mut pid = 0;
        if GetWindowThreadProcessId(h, &mut pid) == 0 || pid != std::process::id() {
            return;
        }
        SetWindowLongW(
            h,
            GWL_STYLE,
            (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN) as i32,
        );
        SetWindowPos(
            h,
            HWND_TOP,
            rect.left,
            rect.top,
            rect.right - rect.left,
            rect.bottom - rect.top,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
        SetForegroundWindow(h);
    });
}

struct Fullscreen {
    owner: WeakEntity<Desktop>,
    generation: u64,
}

impl Desktop {
    fn close_full(&mut self, generation: u64, cx: &mut Ctx) {
        if self.desk.assist_panel.full_generation == generation && self.desk.assist_panel.full {
            self.assist_release(cx);
            let p = &mut self.desk.assist_panel;
            p.full = false;
            p.show_controls = true;
            p.options = false;
            p.bounds.set(Default::default());
            cx.notify();
        }
    }
    pub(super) fn assist_full(&mut self, w: &mut Window, cx: &mut Ctx) {
        if self.desk.assist_panel.full {
            self.close_full(self.desk.assist_panel.full_generation, cx);
            return;
        }
        if !viewer(&self.desk.assist) || self.desk.assist_panel.closing {
            return;
        }
        let Some(rect) = monitor(w) else {
            self.alert("未找到当前显示器，已保留窗口模式", cx);
            return;
        };
        self.assist_release(cx);
        let p = &mut self.desk.assist_panel;
        p.full = true;
        p.options = false;
        p.show_controls = true;
        p.interacted = Instant::now();
        p.bounds.set(Default::default());
        let owner = cx.weak_entity();
        let original = w.window_handle();
        let focus = p.focus.clone();
        // Keep one native surface during this session. Closing and recreating
        // the D3D window on each F11 can interrupt in-flight frame callbacks.
        if let Some(handle) = p.projection {
            if handle
                .update(cx, |_, w, cx| {
                    cover(w, rect);
                    focus.focus(w, cx);
                    w.refresh();
                })
                .is_ok()
            {
                cx.notify();
                return;
            }
            p.projection = None;
        }
        p.full_generation = p.full_generation.wrapping_add(1);
        let generation = p.full_generation;
        let bounds = Bounds::centered(None, size(px(960.), px(540.)), cx);
        let task = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                kind: WindowKind::PopUp,
                titlebar: None,
                is_resizable: false,
                is_movable: false,
                is_minimizable: false,
                focus: true,
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("豆角 · 远程桌面");
                cx.new(|cx: &mut Context<Fullscreen>| {
                    let view = Fullscreen { owner, generation };
                    let Some(parent) = view.owner.upgrade().filter(|d| view.current(d.read(cx)))
                    else {
                        w.remove_window();
                        return view;
                    };
                    parent.update(cx, |d, _| {
                        d.desk.assist_panel.projection = Some(w.window_handle())
                    });
                    cover(w, rect);
                    focus.focus(w, cx);
                    cx.observe_release_in(&parent, w, |_, _, w, _| w.remove_window())
                        .detach();
                    let restore = focus.clone();
                    cx.observe_in(&parent, w, move |f, d, w, cx| {
                        let d = d.read(cx);
                        if f.generation != d.desk.assist_panel.full_generation
                            || !viewer(&d.desk.assist)
                        {
                            w.remove_window();
                        } else if f.current(d) {
                            cx.notify();
                        } else if windows::shown(w) {
                            windows::hide(w);
                            cx.notify();
                            let _ = original.update(cx, |_, w, cx| restore.focus(w, cx));
                        }
                    })
                    .detach();
                    let owner = view.owner.clone();
                    w.on_window_should_close(cx, move |w, cx| {
                        let _ = owner.update(cx, |d, cx| d.close_full(generation, cx));
                        windows::hide(w);
                        false
                    });
                    cx.observe_window_activation(w, |f, w, cx| {
                        if !w.is_window_active() {
                            f.release_keys(cx);
                        }
                    })
                    .detach();
                    cx.on_blur(&focus, w, |f, _, cx| f.release_keys(cx))
                        .detach();
                    cx.on_release(move |f, cx| {
                        let _ = f.owner.update(cx, |d, cx| {
                            if d.desk.assist_panel.full_generation == f.generation {
                                d.desk.assist_panel.projection = None;
                                d.close_full(f.generation, cx);
                            }
                        });
                    })
                    .detach();
                    view
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |s, cx| {
                    if s.desk.assist_panel.full_generation == generation && s.desk.assist_panel.full
                    {
                        s.close_full(generation, cx);
                        s.alert("无法打开全屏，已恢复窗口模式", cx);
                    }
                });
            }
        })
        .detach();
        cx.notify();
    }
}

impl Fullscreen {
    fn current(&self, d: &Desktop) -> bool {
        let p = &d.desk.assist_panel;
        p.full && p.full_generation == self.generation && !p.closing && viewer(&d.desk.assist)
    }
    fn release_keys(&self, cx: &mut App) {
        let _ = self.owner.update(cx, |d, cx| {
            if self.current(d) {
                d.assist_release(cx);
            }
        });
    }
}
impl Render for Fullscreen {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = self
            .owner
            .update(cx, |d, cx| {
                self.current(d)
                    .then(|| d.assist_session(cx).into_any_element())
            })
            .ok()
            .flatten();
        kit::root().flex().flex_col().children(surface)
    }
}
