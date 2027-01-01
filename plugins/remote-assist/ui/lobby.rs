use super::*;

fn section(icon: &'static str, name: &'static str) -> Div {
    let t = kit::tokens();
    row()
        .child(
            div()
                .rounded(kit::radius())
                .p(kit::space(1.))
                .bg(rgb(t.selected))
                .child(kit::glyph(icon, t.on_selected, 21.)),
        )
        .child(
            div()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(kit::font(3.))
                .child(name),
        )
}

// Equal bases give both cards half the row, then one row each below the breakpoint.
fn column() -> Div {
    card()
        .flex_auto()
        .flex_basis(px(344.))
        .max_w_full()
        .gap(kit::space(2.))
}

fn credentials(cx: &Ctx, pair: bool, value: &str) -> Div {
    let caption = if pair {
        "一次性配对码"
    } else {
        "本机设备号"
    };
    col().gap_1().child(label(caption)).child(
        toolbar()
            .justify_between()
            .gap(kit::space(0.75))
            .child(
                div()
                    .text_size(kit::font(if pair { 10. } else { 13. }))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(value.to_owned()),
            )
            .child(button(
                cx,
                if pair { "copy-code" } else { "copy-device" },
                "复制",
                Kind::Button,
                move |s, _, cx| s.assist_copy(pair, cx),
            )),
    )
}

impl Desktop {
    fn assist_lobby(&self, cx: &Ctx) -> Div {
        let v = &self.desk.assist;
        let p = &self.desk.assist_panel;
        let invite = column()
            .child(section("display", "邀请伙伴协助"))
            .child(credentials(cx, false, &v.device))
            .child(credentials(cx, true, &v.pairing))
            .child(
                col()
                    .flex_auto()
                    .justify_end()
                    .gap(kit::space(1.))
                    .child(hint(
                        "只把配对信息发给可信伙伴。收到请求后，核对设备号并选择共享屏幕。",
                    ))
                    .child(toolbar().child(cmd(cx, "rotate", "更换配对码", A::Rotate))),
            );
        let connect = column()
            .child(section("remote-assist", "连接伙伴"))
            .child(
                col()
                    .gap_1()
                    .child(label("伙伴设备号"))
                    .child(kit::input(&p.peer).h(kit::height(-2))),
            )
            .child(
                col()
                    .gap_1()
                    .child(label("伙伴配对码"))
                    .child(kit::input(&p.code).h(kit::height(-2))),
            )
            .child(
                toolbar()
                    .child(button(
                        cx,
                        "view",
                        "仅查看",
                        Kind::Tab(!p.control),
                        |s, _, cx| {
                            s.desk.assist_panel.control = false;
                            cx.notify()
                        },
                    ))
                    .child(button(
                        cx,
                        "control",
                        "申请控制",
                        Kind::Tab(p.control),
                        |s, _, cx| {
                            s.desk.assist_panel.control = true;
                            cx.notify()
                        },
                    )),
            )
            .child(
                col().flex_auto().justify_end().child(
                    control(
                        "request",
                        if p.control {
                            "发送控制请求"
                        } else {
                            "发送查看请求"
                        },
                        Kind::Primary,
                    )
                    .h(kit::height(-2))
                    .on_click(cx.listener(|s, _, _, cx| {
                        let p = &s.desk.assist_panel;
                        let op = A::Request {
                            peer: p.peer.read(cx).value().trim().into(),
                            code: p.code.read(cx).value().trim().into(),
                            control: p.control,
                            key: String::new(),
                            grant: String::new(),
                        };
                        s.assist_do(op, cx);
                    })),
                ),
            );
        toolbar()
            .items_stretch()
            .gap(kit::space(2.))
            .child(invite)
            .child(connect)
    }

    fn assist_offline(&self, cx: &Ctx) -> Div {
        let v = &self.desk.assist;
        let mut entry = card()
            .flex_none()
            .gap(kit::space(2.))
            .child(section(
                "wifi",
                if v.connecting {
                    "正在连接服务"
                } else {
                    "上线开始协助"
                },
            ))
            .child(label(
                "双方连接同一服务后，即可通过设备号和一次性配对码发起协助。",
            ));
        if v.connecting {
            return entry
                .child(kit::status(v.status.clone(), true, false))
                .child(hint(v.address.clone()));
        }
        if !v.status.is_empty() && v.status != v.message && !v.status.starts_with("离线") {
            entry = entry.child(label(v.status.clone()));
        }
        entry.child(
            toolbar()
                .child(
                    control("online", "上线", Kind::Primary)
                        .h(kit::height(-2))
                        .px(kit::space(4.))
                        .on_click(cx.listener(|s, _, _, cx| {
                            let address =
                                s.desk.assist_panel.address.read(cx).value().trim().into();
                            s.assist_do(
                                A::Online {
                                    address,
                                    clear: false,
                                },
                                cx,
                            )
                        })),
                )
                .child(hint(v.address.clone()).line_clamp(1)),
        )
    }

    fn assist_settings(&self, cx: &Ctx) -> Div {
        let v = &self.desk.assist;
        let p = &self.desk.assist_panel;
        let mut server = card().flex_none().child(section("server", "信令服务"));
        if v.online || v.connecting {
            server = server
                .child(label(v.address.clone()))
                .child(hint("下线后可更换服务地址。"))
        } else {
            server = server
                .child(kit::input(&p.address))
                .child(hint("修改地址后，点击「上线」连接新服务。"));
            if v.token_saved {
                server = server.child(toolbar().child(button(
                    cx,
                    "clear-token",
                    "清除令牌并重新连接",
                    Kind::Button,
                    |s, _, cx| {
                        let address = s
                            .desk
                            .assist_panel
                            .address
                            .read(cx)
                            .value()
                            .trim()
                            .to_string();
                        s.confirm(
                            "清除本机的连接令牌并重新连接？",
                            cx,
                            move |s, _, cx| {
                                s.assist_do(
                                    A::Online {
                                        address,
                                        clear: true,
                                    },
                                    cx,
                                )
                            },
                        )
                    },
                )));
            }
        }
        col()
            .flex_none()
            .gap(kit::space(1.5))
            .child(server)
            .child(self.assist_quality(cx))
            .when(!v.folder.is_empty(), |el| {
                el.child(
                    toolbar()
                        .child(cmd(cx, "saved-dir", "打开接收目录", A::OpenFolder))
                        .child(hint(v.folder.clone())),
                )
            })
    }

    pub(crate) fn assist_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.assist_panel;
        let v = &self.desk.assist;
        if viewer(v) {
            if p.full {
                return col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(label("远程桌面正在全屏显示"))
                    .child(button(
                        cx,
                        "return-view",
                        "退出全屏",
                        Kind::Button,
                        |s, w, cx| s.assist_full(w, cx),
                    ))
                    .child(disconnect(cx))
                    .into_any_element();
            }
            return self.assist_session(cx).into_any_element();
        }
        let mut heading = toolbar()
            .child(title("远程协助"))
            .child(badge(if v.online {
                "在线"
            } else if v.connecting {
                "连接中"
            } else {
                "离线"
            }))
            .child(div().flex_1())
            .child(button(
                cx,
                "account",
                "账号与设备",
                Kind::Button,
                |s, _, cx| s.assist_account(cx),
            ));
        if v.online || v.connecting {
            heading = heading.child(cmd(
                cx,
                "offline",
                if v.connecting {
                    "取消连接"
                } else {
                    "下线"
                },
                A::Offline,
            ));
        }
        let idle = v.session.is_empty();
        let mut body = col()
            .w_full()
            .max_w(px(if idle && !v.online { 620. } else { 960. }))
            .flex_none()
            .gap(kit::space(2.))
            .child(heading);
        if !v.message.is_empty() && v.phase != "consent" && (!connected(v) || v.mobile) {
            body = body.child(kit::status(v.message.clone(), false, false));
        }
        if v.phase == "consent" {
            body = body.child(self.assist_consent(cx.weak_entity()));
        } else if !idle {
            let msg = if connected(v) && v.sharing {
                "正在共享给"
            } else {
                "正在连接"
            };
            let details = format!("{}  {}  {}  {}", v.display, v.route, v.media, v.stats);
            body = body.child(
                card()
                    .flex_none()
                    .child(
                        toolbar()
                            .child(title(format!("{msg} {}", v.peer)))
                            .child(badge(if v.control {
                                "允许控制"
                            } else {
                                "仅查看"
                            }))
                            .when(v.mobile, |el| el.child(badge("兼容连接")))
                            .child(disconnect(cx)),
                    )
                    .when(!details.trim().is_empty(), |el| el.child(hint(details))),
            );
            if connected(v) && !v.mobile {
                body = body.child(self.assist_side(cx))
            }
        } else {
            body = body
                .child(if v.online {
                    self.assist_lobby(cx)
                } else {
                    self.assist_offline(cx)
                })
                .child(
                    toolbar()
                        .child(button(
                            cx,
                            "assist-settings",
                            if p.preferences {
                                "收起设置"
                            } else {
                                "连接与画质设置"
                            },
                            Kind::Tab(p.preferences),
                            |s, _, cx| {
                                s.desk.assist_panel.preferences = !s.desk.assist_panel.preferences;
                                cx.notify()
                            },
                        ))
                        .when(v.online, |el| el.child(hint(v.status.clone()))),
                );
            if p.preferences {
                body = body.child(self.assist_settings(cx))
            }
        }
        col()
            .flex_1()
            .min_h_0()
            .id("assist-scroll")
            .items_center()
            .p(kit::space(2.))
            .overflow_y_scrollbar()
            .child(body)
            .into_any_element()
    }
}
