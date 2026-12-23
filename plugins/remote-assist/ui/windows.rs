use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        MONITOR_DEFAULTTONULL,
    },
    UI::WindowsAndMessaging::*,
};
pub(super) fn hwnd(w: &Window) -> HWND {
    match HasWindowHandle::window_handle(w).ok().map(|h| h.as_raw()) {
        Some(RawWindowHandle::Win32(h)) => h.hwnd.get() as HWND,
        _ => std::ptr::null_mut(),
    }
}
pub(super) fn foreground(w: &Window) -> bool {
    let h = hwnd(w);
    unsafe {
        !h.is_null() && IsWindowVisible(h) != 0 && GetAncestor(h, GA_ROOT) == GetForegroundWindow()
    }
}
fn visible(w: &Window) -> bool {
    // Heartbeats are evidence of a live, visible, topmost sharing indicator.
    let h = hwnd(w);
    unsafe {
        let mut r = RECT::default();
        !h.is_null()
            && IsWindowVisible(h) != 0
            && IsIconic(h) == 0
            && GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0
            && GetWindowRect(h, &mut r) != 0
            && r.right > r.left
            && r.bottom > r.top
            && !MonitorFromWindow(h, MONITOR_DEFAULTTONULL).is_null()
    }
}
pub(super) fn shown(w: &Window) -> bool {
    unsafe { IsWindowVisible(hwnd(w)) != 0 }
}
pub(super) fn hide(w: &Window) {
    unsafe {
        ShowWindowAsync(hwnd(w), SW_HIDE);
    }
}
pub(super) fn pin(w: &Window) {
    if !shown(w) {
        unsafe {
            ShowWindowAsync(hwnd(w), SW_SHOWNOACTIVATE);
        }
    }
    let handle = hwnd(w) as isize;
    // Post the z-order change outside the rendering callback.
    std::thread::spawn(move || unsafe {
        let h = handle as HWND;
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        if !h.is_null() && pid == std::process::id() {
            SetWindowPos(
                h,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_ASYNCWINDOWPOS,
            );
        }
    });
}
struct Indicator {
    owner: WeakEntity<Desktop>,
    session: String,
    ready: bool,
    details: bool,
}

fn indicator_size(details: bool) -> Size<Pixels> {
    let font = kit::tokens().font_size as f32;
    if details {
        size(px((font * 36.).max(500.)), px((font * 5.5).max(78.)))
    } else {
        // Win32 includes the invisible resize margins in the outer bounds.
        size(px((font * 21.).max(286.)), px((font + 36.).max(50.)))
    }
}

// Expand around the current centre after a drag, but start each session at
// the top edge. Keep the stop button within the monitor's working area.
fn place_indicator(w: &Window, details: bool, reset: bool) {
    let handle = hwnd(w) as isize;
    let extent = indicator_size(details);
    let width = (f32::from(extent.width) * w.scale_factor()).round() as i32;
    let height = (f32::from(extent.height) * w.scale_factor()).round() as i32;
    std::thread::spawn(move || unsafe {
        let h = handle as HWND;
        let mut pid = 0;
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        let mut rect = RECT::default();
        if GetWindowThreadProcessId(h, &mut pid) == 0
            || pid != std::process::id()
            || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut info) == 0
            || GetWindowRect(h, &mut rect) == 0
        {
            return;
        }
        let area = info.rcWork;
        let centre = if reset {
            (area.left + area.right) / 2
        } else {
            (rect.left + rect.right) / 2
        };
        let x = (centre - width / 2).clamp(area.left, (area.right - width).max(area.left));
        let y = if reset {
            area.top + 4
        } else {
            rect.top
                .clamp(area.top, (area.bottom - height).max(area.top))
        };
        SetWindowPos(
            h,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    });
}
impl Desktop {
    pub(super) fn assist_bar(&mut self, session: String, cx: &mut Ctx) {
        if self.desk.assist_panel.indicator_open {
            return;
        }
        self.desk.assist_panel.indicator_open = true;
        let owner = cx.weak_entity();
        let mut b = Bounds::centered(None, indicator_size(false), cx);
        b.origin.y = px(4.);
        let task = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(b)),
                kind: WindowKind::PopUp,
                titlebar: None,
                is_minimizable: false,
                is_resizable: false,
                focus: false,
                show: true,
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("豆角 · 正在共享屏幕");
                cx.new(|cx: &mut Context<Indicator>| {
                    let target = cx.weak_entity();
                    w.on_window_should_close(cx, move |w, cx| {
                        let _ = target.update(cx, |s, cx| s.disconnect(cx));
                        hide(w);
                        false
                    });
                    let mut indicator = Indicator {
                        owner,
                        session: String::new(),
                        ready: false,
                        details: false,
                    };
                    if let Some(parent) = indicator.owner.upgrade() {
                        cx.observe_release_in(&parent, w, |_, _, w, _| w.remove_window())
                            .detach();
                        cx.observe_in(&parent, w, |s, d, w, cx| s.sync(&d, w, cx))
                            .detach();
                        cx.on_release(|s, cx| s.disconnect(cx)).detach();
                        indicator.sync(&parent, w, cx);
                    } else {
                        w.remove_window()
                    }
                    indicator
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |s, cx| {
                    s.desk.assist_panel.indicator_open = false;
                    if s.desk.assist_panel.bar == session {
                        s.assist_do(A::Disconnect, cx);
                        cx.notify();
                        s.alert("无法显示共享提示，已断开协助", cx)
                    }
                });
            }
        })
        .detach();
    }
}
impl Indicator {
    fn sync(&mut self, parent: &Entity<Desktop>, w: &mut Window, cx: &mut Context<Self>) {
        let d = parent.read(cx);
        let panel = &d.desk.assist_panel;
        if panel.bar.is_empty() || panel.closing || !sharing(&d.desk.assist) {
            if !self.session.is_empty() || shown(w) {
                self.session.clear();
                self.ready = false;
                hide(w);
                cx.notify();
            }
            return;
        }
        if self.session != panel.bar {
            self.ready = false;
            self.session = panel.bar.clone();
            self.details = false;
            pin(w);
            place_indicator(w, false, true);
            let session = self.session.clone();
            cx.spawn_in(w, async move |this, cx| {
                let mut interval = 220;
                loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(interval))
                        .await;
                    let mut sent = false;
                    if !this
                        .update_in(cx, |s, w, cx| {
                            if s.session != session {
                                return false;
                            }
                            if !s.ready || !visible(w) {
                                s.disconnect(cx);
                                hide(w);
                                return false;
                            }
                            s.owner
                                .update(cx, |d, cx| {
                                    if d.desk.assist_panel.bar != session
                                        || !sharing(&d.desk.assist)
                                        || d.desk.assist_panel.closing
                                    {
                                        return false;
                                    }
                                    if !d.busy {
                                        d.assist_do(A::Visible(session.clone()), cx);
                                        sent = true;
                                    }
                                    true
                                })
                                .unwrap_or(false)
                        })
                        .unwrap_or(false)
                    {
                        break;
                    }
                    interval = if sent { 900 } else { 90 };
                }
            })
            .detach();
        }
        cx.notify();
    }
    fn disconnect(&self, cx: &mut App) {
        if self.session.is_empty() {
            return;
        }
        let _ = self.owner.update(cx, |s, cx| {
            if s.desk.assist_panel.bar == self.session {
                s.desk.assist_panel.bar.clear();
                s.assist_do(A::Disconnect, cx);
                cx.notify();
            }
        });
    }
}
impl Render for Indicator {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = kit::tokens();
        let mut root = kit::root()
            .flex()
            .items_center()
            .gap(kit::space(0.7))
            .px(kit::space(0.75))
            .bg(rgb(t.panel))
            .border_1()
            .border_l_4()
            .border_color(rgb(dj_visual::mix(t.border, t.danger, 30)));
        if let Some(d) = self.owner.upgrade() {
            let v = &d.read(cx).desk.assist;
            if v.session == self.session && sharing(v) {
                let screen = v
                    .displays
                    .iter()
                    .find(|(id, _)| id == &v.display)
                    .map(|d| d.1.as_str())
                    .unwrap_or(&v.display);
                let info =
                    row()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .id("share-move")
                        .cursor_move()
                        .tooltip(|w, cx| {
                            gpui::component::tooltip::Tooltip::new("按住拖动共享栏").build(w, cx)
                        })
                        .on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())
                        .child(
                            div()
                                .flex_none()
                                .size(px(9.))
                                .rounded_full()
                                .bg(rgb(t.danger)),
                        )
                        .when(!self.details, |el| {
                            el.child(div().font_weight(FontWeight::SEMIBOLD).truncate().child(
                                if v.control {
                                    "共享中 · 可控制"
                                } else {
                                    "共享中 · 仅查看"
                                },
                            ))
                        })
                        .when(self.details, |el| {
                            el.child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(
                                        row()
                                            .child(
                                                div()
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .child("正在共享屏幕"),
                                            )
                                            .child(
                                                badge(if v.control {
                                                    "对方可控制"
                                                } else {
                                                    "仅查看"
                                                })
                                                .when(v.control, |el| {
                                                    el.bg(rgb(kit::warning_bg()))
                                                        .text_color(rgb(kit::readable(t.danger)))
                                                }),
                                            ),
                                    )
                                    .child(
                                        label(format!(
                                            "{}　{}",
                                            consent::peer_number(&v.peer),
                                            consent::screen_label(screen)
                                        ))
                                        .truncate(),
                                    ),
                            )
                        });
                let ink = if dj_visual::contrast(t.danger, t.panel)
                    >= dj_visual::contrast(t.danger, t.text)
                {
                    t.panel
                } else {
                    t.text
                };
                let current = self.session.clone();
                root = root
                    .child(info)
                    .child(
                        control(
                            "share-details",
                            if self.details { "收起" } else { "详情" },
                            Kind::Ghost,
                        )
                        .px(kit::space(0.7))
                        .on_click(cx.listener(|s, _, w, cx| {
                            s.details = !s.details;
                            place_indicator(w, s.details, false);
                            cx.notify();
                        })),
                    )
                    .child(
                        control(
                            "stop-sharing",
                            if self.details {
                                "结束共享"
                            } else {
                                "停止"
                            },
                            Kind::Primary,
                        )
                        .bg(rgb(t.danger))
                        .text_color(rgb(ink))
                        .font_weight(FontWeight::SEMIBOLD)
                        .hover(move |d| d.bg(rgb(dj_visual::mix(t.danger, ink, 7))))
                        .active(move |d| d.bg(rgb(dj_visual::mix(t.danger, ink, 12))))
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if s.session == current {
                                s.disconnect(cx);
                                hide(w);
                            }
                        })),
                    );
                self.ready = true;
            }
        }
        root
    }
}
