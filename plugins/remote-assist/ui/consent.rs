use super::*;

pub(super) fn valid(v: &State, session: &str) -> bool {
    v.phase == "consent" && !session.is_empty() && v.session == session && v.remaining > 0
}
pub(super) fn screen(v: &State, id: &str) -> bool {
    !id.is_empty() && v.displays.iter().any(|(value, _)| value == id)
}

// The identity of this allocation ties the window and every click to one
// presentation, even if a remote client later repeats the same session ID.
struct Request {
    session: String,
    peer: String,
    control: bool,
    paired: bool,
    mobile: bool,
    expires: Instant,
}
impl Request {
    fn matches(&self, v: &State) -> bool {
        valid(v, &self.session)
            && self.peer == v.peer
            && self.control == v.control
            && self.paired == v.paired
            && self.mobile == v.mobile
    }
}
pub(super) struct Incoming {
    request: Rc<Request>,
    reviewed: bool,
    sent: bool,
}
struct Prompt {
    owner: WeakEntity<Desktop>,
    active: Option<Rc<Request>>,
}
#[derive(Clone)]
enum Choice {
    Screen(String),
    Review,
    Deny,
    Accept,
    View,
}

impl Desktop {
    fn current_request(&self, request: &Rc<Request>) -> bool {
        self.desk.assist_panel.incoming.as_ref().is_some_and(|i| {
            Rc::ptr_eq(&i.request, request)
                && !i.sent
                && !self.desk.assist_panel.closing
                && request.matches(&self.desk.assist)
                && Instant::now() < request.expires
        })
    }

    fn decide(&mut self, request: &Rc<Request>, display: &str, choice: Choice, cx: &mut Ctx) {
        if !self.current_request(request) {
            return;
        }
        let v = &self.desk.assist;
        let p = &mut self.desk.assist_panel;
        let Some(incoming) = p.incoming.as_mut() else {
            return;
        };
        let session = request.session.clone();
        let op = match choice {
            Choice::Deny => A::Respond {
                session,
                accept: false,
                display: String::new(),
            },
            Choice::Screen(id) => {
                if screen(v, &id) {
                    p.display = id;
                    incoming.reviewed = false;
                    cx.notify();
                }
                return;
            }
            Choice::Review => {
                if p.display == display && screen(v, display) {
                    incoming.reviewed = !incoming.reviewed;
                    cx.notify();
                }
                return;
            }
            Choice::Accept | Choice::View => {
                if p.display != display
                    || !screen(v, display)
                    || (!v.paired && (!incoming.reviewed || v.control))
                {
                    return;
                }
                if matches!(choice, Choice::View) {
                    A::AllowView {
                        session,
                        display: display.to_owned(),
                    }
                } else {
                    A::Respond {
                        session,
                        accept: true,
                        display: display.to_owned(),
                    }
                }
            }
        };
        if !available(v, &op) {
            return;
        }
        incoming.sent = true;
        // Prioritize the decision over nonessential queued work during refresh.
        if self.busy {
            p.actions.push_front(op);
        } else {
            self.assist_do(op, cx)
        }
        cx.notify()
    }

    pub(super) fn assist_incoming(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.assist_panel;
        let v = &self.desk.assist;
        let is_decision = |op: &A| matches!(op, A::Respond { .. } | A::AllowView { .. });
        if !valid(v, &v.session) || p.closing {
            if p.incoming.take().is_some() {
                p.actions.retain(|op| !is_decision(op));
            }
            return;
        }
        if let Some(i) = &p.incoming {
            if i.request.matches(v) {
                // A rejected command (e.g. a disconnected monitor) leaves the
                // controller awaiting consent. Rebuild with the new displays.
                if !i.sent {
                    return;
                }
                if p.actions.iter().any(is_decision) {
                    if Instant::now() < i.request.expires
                        && p.actions
                            .iter()
                            .filter(|op| is_decision(op))
                            .all(|op| available(v, op))
                    {
                        return;
                    }
                    p.actions.retain(|op| !is_decision(op));
                    if Instant::now() >= i.request.expires {
                        return;
                    }
                }
            } else {
                p.actions.retain(|op| !is_decision(op));
            }
        }
        let request = Rc::new(Request {
            session: v.session.clone(),
            peer: v.peer.clone(),
            paired: v.paired,
            mobile: v.mobile,
            control: v.control,
            expires: Instant::now() + Duration::from_secs(v.remaining as u64),
        });
        p.incoming = Some(Incoming {
            request: request.clone(),
            reviewed: false,
            sent: false,
        });
        if p.prompt_open {
            return;
        }
        p.prompt_open = true;
        let owner = cx.weak_entity();
        let bounds = Bounds::centered(
            None,
            size(
                px(512.),
                px(336. + (kit::tokens().font_size - 14).max(0) as f32 * 12.),
            ),
            cx,
        );
        let task = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: false,
                is_minimizable: false,
                show: true,
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("豆角 · 远程协助请求");
                cx.new(|cx: &mut Context<Prompt>| {
                    let target = cx.weak_entity();
                    w.on_window_should_close(cx, move |_, cx| {
                        let _ = target.update(cx, |s, cx| s.reject(cx));
                        false
                    });
                    let mut prompt = Prompt {
                        owner,
                        active: None,
                    };
                    if let Some(parent) = prompt.owner.upgrade() {
                        cx.observe_release_in(&parent, w, |_, _, w, _| w.remove_window())
                            .detach();
                        cx.observe_in(&parent, w, |s, d, w, cx| s.sync(&d, w, cx))
                            .detach();
                        prompt.sync(&parent, w, cx);
                    } else {
                        w.remove_window();
                    }
                    prompt
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |s, cx| {
                    s.desk.assist_panel.prompt_open = false;
                    if s.current_request(&request) {
                        s.alert("未能打开来访提示，请在远程协助页处理请求", cx)
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn assist_consent(&self, owner: WeakEntity<Desktop>) -> Div {
        self.consent_panel(owner, false)
    }
    fn consent_panel(&self, owner: WeakEntity<Desktop>, dialog: bool) -> Div {
        let p = &self.desk.assist_panel;
        let v = &self.desk.assist;
        let Some(i) = p
            .incoming
            .as_ref()
            .filter(|i| self.current_request(&i.request))
        else {
            return card().child(label(if p.incoming.as_ref().is_some_and(|i| i.sent) {
                "正在提交决定…"
            } else {
                "请求已结束"
            }));
        };
        let option = |key: String, caption: String, kind, choice: Choice| {
            let owner = owner.clone();
            let token = i.request.clone();
            let display = p.display.clone();
            control(key, caption, kind).on_click(move |_, _, cx| {
                let _ = owner.update(cx, |s, cx| s.decide(&token, &display, choice.clone(), cx));
            })
        };
        let t = kit::tokens();
        let mut panel = if dialog {
            col().size_full().gap(kit::space(1.5))
        } else {
            card().flex_none()
        };
        let head = toolbar()
            .justify_between()
            .child(
                row()
                    .child(
                        div()
                            .p(kit::space(0.9))
                            .rounded(kit::radius())
                            .bg(rgb(t.selected))
                            .child(kit::glyph(
                                if v.control {
                                    "remote-assist"
                                } else {
                                    "display"
                                },
                                t.on_selected,
                                21.,
                            )),
                    )
                    .child(title(if v.control {
                        "请求控制此电脑"
                    } else {
                        "请求查看屏幕"
                    })),
            )
            .child(
                badge(format!("{} 秒后失效", v.remaining)).when(v.remaining <= 10, |d| {
                    d.bg(rgb(kit::warning_bg()))
                        .text_color(rgb(kit::readable(t.danger)))
                }),
            );
        panel = panel.child(head);
        let mut identity = col()
            .gap_1()
            .p(kit::space(1.25))
            .rounded(kit::radius())
            .bg(rgb(t.sidebar))
            .child(
                row()
                    .justify_between()
                    .child(
                        row().child(label("设备号")).child(
                            div()
                                .text_size(kit::font(7.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(peer_number(&v.peer)),
                        ),
                    )
                    .child(label(if v.mobile { "移动端" } else { "桌面端" }).flex_none()),
            );
        let name = display_name(&v.requester);
        if !name.is_empty() {
            identity = identity.child(label(format!("对方填写的名称　{name}")).truncate());
        }
        let mut body = col().gap(kit::space(1.25)).child(identity);
        let mut screens = kit::group()
            .child(kit::glyph("display", t.muted, 16.))
            .child(label("共享屏幕"));
        for (index, (id, name)) in v.displays.iter().enumerate() {
            let full = name.clone();
            let short = screen_label(name);
            if v.displays.len() == 1 && p.display == *id {
                screens = screens.child(
                    div()
                        .id("shared-monitor")
                        .min_w_0()
                        .truncate()
                        .child(short)
                        .tooltip(move |w, cx| {
                            gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                        }),
                );
            } else {
                screens = screens.child(
                    option(
                        format!("screen-{index}"),
                        short,
                        Kind::Tab(p.display == *id),
                        Choice::Screen(id.clone()),
                    )
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                    }),
                );
            }
        }
        if v.displays.is_empty() {
            screens = screens.child(label("未找到可共享的屏幕，请检查显示器。"));
        } else if !screen(v, &p.display) {
            screens = screens.child(label("请选择要共享的屏幕。"));
        }
        body = body.child(screens);
        let notice = match (v.paired, v.control) {
            (true, true) => "配对码已验证。允许控制后，对方能看到屏幕并操作键盘和鼠标。",
            (true, false) => "配对码已验证。对方只能查看画面，请先关闭敏感内容。",
            (false, true) => "未验证配对码，不能授予控制权限。请拒绝，让对方填写配对码后重试。",
            (false, false) => "未验证配对码。请先通过电话等方式核对身份，本次只允许查看屏幕。",
        };
        body = body.child(
            row()
                .items_start()
                .gap_2()
                .when(!v.paired || v.control, |d| {
                    d.bg(rgb(kit::warning_bg()))
                        .p(kit::space(1.))
                        .rounded(kit::radius())
                })
                .child(kit::glyph(
                    if !v.paired || v.control {
                        "alert"
                    } else {
                        "info"
                    },
                    kit::readable(if v.paired && !v.control {
                        t.muted
                    } else {
                        t.warning
                    }),
                    16.,
                ))
                .child(label(notice).flex_1().text_color(rgb(t.text))),
        );
        if screen(v, &p.display) && !v.paired && !v.control {
            body = body.child(
                row().child(option(
                    "review".into(),
                    if i.reviewed {
                        "已核对身份 · 撤销"
                    } else {
                        "我已核对对方身份"
                    }
                    .into(),
                    Kind::Tab(i.reviewed),
                    Choice::Review,
                )),
            );
        }
        panel = if dialog {
            panel.child(
                col()
                    .id("incoming-scroll")
                    .min_h_0()
                    .flex_1()
                    .overflow_y_scrollbar()
                    .child(body.flex_none()),
            )
        } else {
            panel.child(body)
        };
        let mut grants = kit::group().justify_end();
        if screen(v, &p.display) && (v.paired || i.reviewed && !v.control) {
            if v.mobile && v.control {
                grants = grants.child(option(
                    "view-only".into(),
                    "仅允许查看".into(),
                    Kind::Primary,
                    Choice::View,
                ));
            }
            grants = grants.child(option(
                "approve".into(),
                if v.control {
                    "允许本次控制"
                } else {
                    "允许本次查看"
                }
                .into(),
                if v.control {
                    Kind::Button
                } else {
                    Kind::Primary
                },
                Choice::Accept,
            ));
        }
        panel.child(
            toolbar()
                .justify_between()
                .pt(kit::space(1.25))
                .border_t_1()
                .border_color(rgb(t.border))
                .child(
                    option("deny".into(), "拒绝".into(), Kind::Button, Choice::Deny)
                        .text_color(rgb(kit::readable(t.danger))),
                )
                .child(grants),
        )
    }
}

pub(super) fn peer_number(peer: &str) -> String {
    let compact = peer.replace(' ', "");
    if compact.len() == 9 && compact.bytes().all(|c| c.is_ascii_digit()) {
        format!("{} {} {}", &compact[..3], &compact[3..6], &compact[6..])
    } else {
        display_name(peer)
    }
}

/// Only shorten the known Windows monitor format. The display ID, picker
/// actions and full-coordinate tooltip always refer to the original monitor.
pub(super) fn screen_label(raw: &str) -> String {
    let name = raw.trim_start_matches(r"\\.\");
    if let Some((n, res)) = name
        .strip_prefix("DISPLAY")
        .and_then(|s| s.split_once(" · "))
    {
        if !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()) {
            return format!(
                "显示器 {n}  ·  {}",
                res.split(" @ ").next().unwrap_or(res).replace('x', " × ")
            );
        }
    }
    raw.to_owned()
}

fn display_name(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_control() && !matches!(*c,'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
        })
        .take(32)
        .collect::<String>()
        .trim()
        .to_owned()
}

// Keep one auxiliary HWND for this view. Closing it in the middle of a
// controller reply can stall subsequent GPUI updates on a docked desktop.
// Drop all per-request state instead and stop observing when the owner exits.
impl Prompt {
    fn reject(&self, cx: &mut App) {
        if let Some(request) = &self.active {
            let _ = self
                .owner
                .update(cx, |d, cx| d.decide(request, "", Choice::Deny, cx));
        }
    }
    fn sync(&mut self, parent: &Entity<Desktop>, w: &mut Window, cx: &mut Context<Self>) {
        let d = parent.read(cx);
        let next = d
            .desk
            .assist_panel
            .incoming
            .as_ref()
            .filter(|i| d.current_request(&i.request))
            .map(|i| i.request.clone());
        let Some(next) = next else {
            if self.active.take().is_some() || windows::shown(w) {
                windows::hide(w);
                cx.notify();
            }
            return;
        };
        if !self
            .active
            .as_ref()
            .is_some_and(|active| Rc::ptr_eq(active, &next))
        {
            let expires = next.expires;
            let token = Rc::downgrade(&next);
            self.active = Some(next);
            windows::pin(w);
            cx.spawn_in(w, async move |this, cx| {
                cx.background_executor()
                    .timer(expires.saturating_duration_since(Instant::now()))
                    .await;
                let Some(token) = token.upgrade() else { return };
                let _ = crate::update_in(&this, cx, |s, w, cx| {
                    if s.active.as_ref().is_some_and(|r| Rc::ptr_eq(r, &token)) {
                        s.active = None;
                        windows::hide(w);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify();
    }
}
impl Render for Prompt {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = kit::root()
            .flex()
            .flex_col()
            .bg(rgb(kit::tokens().panel))
            .p(kit::space(2.))
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "escape" {
                    s.reject(cx);
                    w.prevent_default();
                    cx.stop_propagation();
                }
            }));
        if let Some(parent) = self.owner.upgrade() {
            let d = parent.read(cx);
            if self.active.as_ref().is_some_and(|r| d.current_request(r)) {
                root = root.child(d.consent_panel(self.owner.clone(), true));
            }
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{available, display_name, sharing, State, A};

    fn incoming() -> State {
        State {
            phase: "consent".into(),
            session: "current".into(),
            peer: "123456789".into(),
            remaining: 20,
            displays: vec![("main".into(), "屏幕 1".into())],
            control: true,
            paired: true,
            mobile: true,
            sharing: true,
            ..Default::default()
        }
    }

    #[test]
    fn only_current_request_and_present_screen_can_be_accepted() {
        let mut v = incoming();
        let accept = A::Respond {
            session: v.session.clone(),
            display: "main".into(),
            accept: true,
        };
        let view = A::AllowView {
            session: v.session.clone(),
            display: "main".into(),
        };
        for action in [accept, view] {
            assert!(available(&v, &action));
            v.remaining = 0;
            assert!(!available(&v, &action));
            v = incoming();
            v.session = "new".into();
            assert!(!available(&v, &action));
            v = incoming();
            v.displays.clear();
            assert!(!available(&v, &action));
            v = incoming();
            v.paired = false;
            assert!(!available(&v, &action));
            v = incoming();
        }
    }

    #[test]
    fn compatible_session_never_enables_desktop_data_tools() {
        let mut v = incoming();
        v.phase = "connected".into();
        v.text = true;
        for action in [
            A::SendClipboard,
            A::Chat("hello".into()),
            A::Send(vec!["example".into()]),
        ] {
            assert!(!available(&v, &action));
        }
        assert!(sharing(&v));
    }

    #[test]
    fn labels_only_group_numeric_ids_and_recognized_windows_displays() {
        assert_eq!(super::peer_number("123456789"), "123 456 789");
        assert_eq!(super::peer_number("设备A"), "设备A");
        assert_eq!(
            super::screen_label(r"\\.\DISPLAY12 · 1920x1080 @ -1920,0"),
            "显示器 12  ·  1920 × 1080"
        );
        assert_eq!(super::screen_label("Projector @ 0,0"), "Projector @ 0,0");
    }
    #[test]
    fn self_reported_name_has_one_bounded_line() {
        assert_eq!(display_name("  测试\r\n\u{202e}设备\u{2069}  "), "测试设备");
        assert_eq!(display_name(&"名".repeat(100)).chars().count(), 32);
    }
}
