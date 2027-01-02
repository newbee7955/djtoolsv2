use super::*;

struct Account {
    owner: WeakEntity<Desktop>,
    fields: Vec<Entity<InputState>>,
    page: u8,
    display: String,
    control: bool,
    confirm: Option<(String, A)>,
}
impl Desktop {
    pub(super) fn assist_account(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.assist_panel;
        if p.opening {
            return;
        }
        if let Some(handle) = p.account {
            if handle.update(cx, |_, w, _| w.activate_window()).is_ok() {
                return;
            }
        }
        p.opening = true;
        let owner = cx.weak_entity();
        let bounds = Bounds::centered(None, size(px(690.), px(660.)), cx);
        let task = gpui_kit::open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("豆角 · 账号与设备");
                let h = w.window_handle();
                cx.new(|cx: &mut Context<Account>| {
                    if let Some(d) = owner.upgrade() {
                        cx.observe_release_in(&d, w, |_, _, w, _| w.remove_window())
                            .detach();
                        cx.observe(&d, |_, _, cx| cx.notify()).detach();
                    }
                    let _ = owner.update(cx, |s, cx| {
                        s.desk.assist_panel.account = Some(h);
                        s.desk.assist_panel.opening = false;
                        if !s.desk.assist.email.is_empty() {
                            s.assist_do(A::Account, cx);
                        }
                    });
                    cx.on_release(|s, cx| {
                        let _ = s
                            .owner
                            .update(cx, |d, _| d.desk.assist_panel.account = None);
                    })
                    .detach();
                    let fields = [
                        "邮箱",
                        "密码",
                        "邀请码（如需）",
                        "邮箱验证码",
                        "24 位人机验证凭证",
                        "伙伴的一次性配对码",
                    ]
                    .into_iter()
                    .enumerate()
                    .map(|(i, name)| {
                        cx.new(|cx| InputState::new(w, cx).placeholder(name).masked(i != 0))
                    })
                    .collect();
                    Account {
                        owner,
                        fields,
                        page: 0,
                        display: String::new(),
                        control: false,
                        confirm: None,
                    }
                })
            },
        );
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |s, cx| {
                    s.desk.assist_panel.opening = false;
                    s.alert("无法打开账号窗口", cx)
                });
            }
        })
        .detach();
    }
}
impl Account {
    fn send(&mut self, op: A, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |d, cx| d.assist_do(op, cx));
        self.confirm = None;
        cx.notify();
    }
    fn auth(&mut self, purpose: &str, w: &mut Window, cx: &mut Context<Self>) {
        let val = |i: usize| self.fields[i].read(cx).value().to_string();
        let challenge = purpose.ends_with("/code");
        let op = A::Login {
            purpose: purpose.into(),
            email: val(0).trim().into(),
            password: if challenge { String::new() } else { val(1) },
            invite: if self.page == 1 {
                val(2)
            } else {
                String::new()
            },
            code: if purpose.ends_with("/complete") {
                val(3)
            } else {
                String::new()
            },
            proof: val(4),
        };
        for i in [1, 3, 4] {
            if !challenge || i == 4 {
                self.fields[i].update(cx, |f, cx| f.set_value(String::new(), w, cx));
            }
        }
        self.send(op, cx)
    }
    fn action(
        cx: &Context<Self>,
        id: impl Into<SharedString>,
        caption: &'static str,
        op: A,
        ask: Option<String>,
    ) -> impl IntoElement {
        control(id, caption, Kind::Button).on_click(cx.listener(move |s, _, _, cx| {
            if let Some(prompt) = ask.clone() {
                s.confirm = Some((prompt, op.clone()));
                cx.notify()
            } else {
                s.send(op.clone(), cx)
            }
        }))
    }
}
impl Render for Account {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut body = col()
            .flex_none()
            .gap(kit::space(1.5))
            .p_4()
            .child(title("账号与设备"));
        let Some(parent) = self.owner.upgrade() else {
            return body.into_any_element();
        };
        let v = &parent.read(cx).desk.assist;
        body = body.child(hint(format!("当前服务   {}", v.address)));
        if !v.account_message.is_empty() {
            body = body.child(kit::status(
                v.account_message.clone(),
                v.account_busy,
                false,
            ))
        } else if v.account_busy && !v.email.is_empty() {
            body = body.child(kit::status("正在刷新账号与设备…", true, false))
        }
        if let Some((question, op)) = self.confirm.clone() {
            body = body.child(
                card()
                    .flex_none()
                    .gap_2()
                    .child(kit::status(question, false, true))
                    .child(
                        toolbar()
                            .child(control("account-no", "取消", Kind::Button).on_click(
                                cx.listener(|s, _, _, cx| {
                                    s.confirm = None;
                                    cx.notify()
                                }),
                            ))
                            .child(Self::action(cx, "account-ok", "确认", op, None)),
                    ),
            );
        } else if v.email.is_empty() {
            let mut pages = toolbar();
            for (i, name) in ["登录", "注册", "重设密码"].into_iter().enumerate() {
                pages = pages.child(
                    control(format!("auth-{i}"), name, Kind::Tab(self.page == i as u8)).on_click(
                        cx.listener(move |s, _, w, cx| {
                            s.page = i as u8;
                            for f in &s.fields[1..] {
                                f.update(cx, |i, cx| i.set_value(String::new(), w, cx));
                            }
                            cx.notify()
                        }),
                    ),
                )
            }
            let mut form = card()
                .flex_none()
                .gap_2()
                .child(pages)
                .child(label("邮箱"))
                .child(kit::input(&self.fields[0]));
            if self.page == 1 {
                form = form.child(kit::input(&self.fields[2]))
            }
            if !v.human_url.is_empty() {
                let url = v.human_url.clone();
                form = form.child(
                    control("challenge", "打开服务验证页面", Kind::Button).on_click(cx.listener(
                        move |_, _, _, cx| {
                            if url.starts_with("https://") || url.starts_with("http://") {
                                cx.open_url(&url)
                            }
                        },
                    )),
                );
            }
            form = form
                .child(hint("需要人机验证时，在验证页面完成后粘贴结果。"))
                .child(kit::input(&self.fields[4]));
            if self.page > 0 {
                form = form
                    .child(
                        control("mail-code", "获取邮箱验证码", Kind::Button).on_click(cx.listener(
                            |s, _, w, cx| {
                                s.auth(
                                    if s.page == 1 {
                                        "register/code"
                                    } else {
                                        "reset/code"
                                    },
                                    w,
                                    cx,
                                )
                            },
                        )),
                    )
                    .child(kit::input(&self.fields[3]));
            }
            form = form
                .child(label(if self.page == 2 {
                    "新密码"
                } else {
                    "密码"
                }))
                .child(kit::input(&self.fields[1]));
            if v.account_busy {
                form = form.child(kit::status("正在等待服务响应…", true, false))
            } else {
                form = form.child(
                    control(
                        "auth-submit",
                        ["登录", "完成注册", "重设密码"][self.page as usize],
                        Kind::Primary,
                    )
                    .on_click(cx.listener(|s, _, w, cx| {
                        s.auth(
                            ["login", "register/complete", "reset/complete"][s.page as usize],
                            w,
                            cx,
                        )
                    })),
                );
            }
            body = body.child(form);
        } else {
            body = body.child(
                toolbar()
                    .child(label(v.email.clone()))
                    .child(Self::action(cx, "refresh", "刷新设备", A::Account, None))
                    .child(Self::action(
                        cx,
                        "bind",
                        "绑定本机",
                        A::Bind,
                        Some("把本机绑定到当前账号？".into()),
                    ))
                    .child(Self::action(
                        cx,
                        "logout",
                        "退出账号",
                        A::Logout,
                        Some("退出当前账号并结束当前授权访问？".into()),
                    )),
            );
            let mut display = toolbar().child(label("共享范围"));
            if !v.displays.iter().any(|(id, _)| *id == self.display) {
                self.display = v.displays.first().map(|x| x.0.clone()).unwrap_or_default()
            }
            for (i, (id, name)) in v.displays.iter().cloned().enumerate() {
                display = display.child(
                    control(format!("display-{i}"), name, Kind::Tab(id == self.display)).on_click(
                        cx.listener(move |s, _, _, cx| {
                            s.display = id.clone();
                            cx.notify()
                        }),
                    ),
                );
            }
            body = body.child(
                card()
                    .flex_none()
                    .gap_2()
                    .child(
                        toolbar()
                            .child(label("设备权限"))
                            .child(
                                control("view-permission", "仅查看", Kind::Tab(!self.control))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.control = false;
                                        cx.notify()
                                    })),
                            )
                            .child(
                                control("control-permission", "允许控制", Kind::Tab(self.control))
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        s.control = true;
                                        cx.notify()
                                    })),
                            )
                            .child(Self::action(
                                cx,
                                "pause",
                                if v.paused {
                                    "恢复免确认访问"
                                } else {
                                    "暂停全部免确认访问"
                                },
                                A::Pause(!v.paused),
                                v.paused.then(|| "恢复已授权设备的免确认访问？".into()),
                            )),
                    )
                    .child(display)
                    .child(hint(
                        "免确认授权仅适用于所选设备、权限和屏幕。首次连接可输入对方的临时码。",
                    ))
                    .child(kit::input(&self.fields[5])),
            );
            if v.devices.is_empty() {
                body = body.child(kit::empty("没有已绑定设备，可先绑定本机。", false))
            }
            for (i, d) in v.devices.iter().cloned().enumerate() {
                let mut actions = toolbar();
                if !d.mine {
                    if d.online && v.online && v.session.is_empty() {
                        let (peer, key) = (d.code.clone(), d.key.clone());
                        actions = actions.child(
                            control(format!("connect-{i}"), "临时码连接", Kind::Button).on_click(
                                cx.listener(move |s, _, w, cx| {
                                    let code = s.fields[5].read(cx).value().trim().to_string();
                                    s.fields[5]
                                        .update(cx, |f, cx| f.set_value(String::new(), w, cx));
                                    s.send(
                                        A::Request {
                                            peer: peer.clone(),
                                            key: key.clone(),
                                            control: s.control,
                                            code,
                                            grant: String::new(),
                                        },
                                        cx,
                                    );
                                    w.remove_window()
                                }),
                            ),
                        );
                        if !d.grant.is_empty() && (!self.control || d.can_control) {
                            let op = A::Request {
                                peer: d.code.clone(),
                                code: String::new(),
                                control: self.control,
                                grant: d.grant.clone(),
                                key: d.key.clone(),
                            };
                            actions = actions.child(
                                control(format!("direct-{i}"), "使用已有授权连接", Kind::Button)
                                    .on_click(cx.listener(move |s, _, w, cx| {
                                        s.send(op.clone(), cx);
                                        w.remove_window()
                                    })),
                            );
                        }
                    }
                    if !self.display.is_empty() {
                        let name = v
                            .displays
                            .iter()
                            .find(|x| x.0 == self.display)
                            .map(|x| x.1.as_str())
                            .unwrap_or("");
                        actions = actions.child(Self::action(
                            cx,
                            format!("trust-{i}"),
                            if d.allowed.is_empty() {
                                "授予免确认访问"
                            } else {
                                "更新授权"
                            },
                            A::Trust {
                                key: d.key.clone(),
                                control: self.control,
                                display: self.display.clone(),
                            },
                            Some(format!(
                                "允许 {} 在有效期内免确认{}「{}」？",
                                d.name,
                                if self.control { "控制" } else { "查看" },
                                name
                            )),
                        ));
                    }
                    if !d.allowed.is_empty() {
                        actions = actions.child(Self::action(
                            cx,
                            format!("revoke-{i}"),
                            "撤销授权",
                            A::Revoke(d.allowed.clone()),
                            None,
                        ))
                    }
                }
                actions = actions.child(Self::action(
                    cx,
                    format!("unbind-{i}"),
                    "解绑",
                    A::Unbind(d.key.clone()),
                    Some(format!("解除设备「{}」的绑定？", d.name)),
                ));
                body = body.child(
                    card()
                        .flex_none()
                        .gap_2()
                        .child(
                            toolbar()
                                .child(label(d.name))
                                .child(badge(if d.mine {
                                    "本机"
                                } else if d.online {
                                    "在线"
                                } else {
                                    "离线"
                                }))
                                .child(hint(d.code))
                                .when(!d.grant.is_empty(), |row| {
                                    row.child(badge(if d.can_control {
                                        "对方已授权控制"
                                    } else {
                                        "对方已授权查看"
                                    }))
                                })
                                .when(!d.allowed.is_empty(), |row| {
                                    row.child(badge(if v.paused {
                                        "本机授权已暂停"
                                    } else {
                                        "本机已授权"
                                    }))
                                })
                                .child(hint(d.display)),
                        )
                        .child(actions),
                );
            }
        }
        kit::root()
            .flex()
            .flex_col()
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .id("account-scroll")
                    .overflow_y_scrollbar()
                    .child(body),
            )
            .into_any_element()
    }
}
