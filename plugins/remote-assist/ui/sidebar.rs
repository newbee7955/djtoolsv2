use super::*;

const TIERS: [&str; 5] = ["540p", "720p", "1080p", "2K", "4K"];
pub(super) fn tier(level: u8) -> &'static str {
    TIERS.get(level as usize).copied().unwrap_or("1080p")
}

fn options(v: &State) -> A {
    A::Options {
        files: v.files,
        folder: v.folder.clone(),
        text: v.text,
        images: v.images,
        paths: v.paths,
    }
}
impl Desktop {
    pub(super) fn assist_quality(&self, cx: &Ctx) -> impl IntoElement {
        let v = &self.desk.assist;
        let (fps, quality, fast, relay) = (v.fps, v.quality, v.fast, v.relay);
        let mut rates = toolbar().child(label("帧率"));
        let legacy = if v.session.is_empty() {
            v.codec == VideoMode::Jpeg
        } else {
            v.media.starts_with("JPEG")
        };
        for n in [5, 10, 15, 24, 30, 45, 60] {
            if legacy && n > 30 {
                continue;
            }
            rates = rates.child(button(
                cx,
                format!("fps-{n}"),
                format!("{n}"),
                Kind::Tab(fps == n),
                move |s, _, cx| {
                    s.assist_do(
                        A::Quality {
                            fps: Some(n),
                            quality,
                            fast,
                            relay,
                        },
                        cx,
                    )
                },
            ));
        }
        let mut levels = toolbar().gap(kit::space(0.6));
        for (n, name) in TIERS.into_iter().enumerate() {
            let n = n as u8;
            levels = levels.child(button(
                cx,
                format!("quality-{n}"),
                name,
                Kind::Tab(quality == n),
                move |s, _, cx| {
                    s.assist_do(
                        A::Quality {
                            fps: None,
                            quality: n,
                            fast,
                            relay,
                        },
                        cx,
                    )
                },
            ));
        }
        use dj_studio::assist::VideoMode;
        let mut codecs = toolbar().child(label("视频编码"));
        for (mode, name) in [
            (VideoMode::H264, "H.264 优先"),
            (VideoMode::H265, "H.265 优先"),
            (VideoMode::Jpeg, "JPEG 兼容"),
        ] {
            codecs = codecs.child(button(
                cx,
                format!("video-{mode:?}"),
                name,
                Kind::Tab(v.codec == mode),
                move |s, _, cx| s.assist_do(A::Codec(mode), cx),
            ));
        }
        card()
            .flex_none()
            .gap_2()
            .child(label("桌面分辨率上限"))
            .child(levels)
            .child(hint(
                "2K 为 2560 × 1440，4K 为 3840 × 2160。按比例传输，最高为共享屏幕原始分辨率。",
            ))
            .child(rates)
            .when(v.session.is_empty(), |d| {
                d.child(codecs)
                    .child(hint("高帧率需双方支持硬件编解码。兼容模式最高 30 帧。"))
            })
            .when(!v.media.is_empty(), |d| d.child(hint(v.media.clone())))
            .child(
                toolbar()
                    .child(button(
                        cx,
                        "assist-fast",
                        "低延迟",
                        Kind::Tab(fast),
                        move |s, _, cx| {
                            s.assist_do(
                                A::Quality {
                                    fps: None,
                                    quality,
                                    fast: !fast,
                                    relay,
                                },
                                cx,
                            )
                        },
                    ))
                    .child(button(
                        cx,
                        "assist-relay",
                        "强制中继",
                        Kind::Tab(relay),
                        move |s, _, cx| {
                            s.assist_do(
                                A::Quality {
                                    fps: None,
                                    quality,
                                    fast,
                                    relay: !relay,
                                },
                                cx,
                            )
                        },
                    )),
            )
            .when(!v.route.is_empty() || !v.stats.is_empty(), |el| {
                el.child(hint(format!("{}  {}", v.route, v.stats)))
            })
    }
    fn assist_choose(&mut self, directory: bool, w: &mut Window, cx: &mut Ctx) {
        if self.desk.assist_panel.picking || (!directory && !control_allowed(&self.desk.assist)) {
            return;
        }
        let session = self.desk.assist.session.clone();
        self.assist_release(cx);
        self.desk.assist_panel.picking = true;
        let handle = windows::hwnd(w) as isize;
        // Keep the shared-window heartbeat running while the system picker is open.
        let task = cx.background_executor().spawn(async move {
            use windows_sys::Win32::System::Com::{
                CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED,
            };
            let initialized =
                unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) } >= 0;
            let choice = if directory {
                crate::dialog::folder(handle)
            } else {
                crate::dialog::file(handle, false, "", "")
            };
            if initialized {
                unsafe { CoUninitialize() }
            }
            choice
        });
        cx.spawn(async move |this, cx| {
            let path = task.await;
            let _ = this.update(cx, |s, cx| {
                s.desk.assist_panel.picking = false;
                let v = &s.desk.assist;
                if v.session != session {
                    return;
                }
                if let Some(path) = path {
                    if directory {
                        let mut op = options(v);
                        if let A::Options { folder, .. } = &mut op {
                            *folder = path
                        }
                        s.assist_do(op, cx)
                    } else if control_allowed(v) {
                        s.assist_do(A::Send(vec![path]), cx)
                    }
                }
            });
        })
        .detach()
    }
    pub(super) fn assist_options(&self, cx: &Ctx) -> impl IntoElement {
        let v = &self.desk.assist;
        let mut flags = toolbar();
        for (n, title, on) in [
            (0, "允许接收文件", v.files),
            (1, "剪贴板文本", v.text),
            (2, "剪贴板图片", v.images),
            (3, "剪贴板文件", v.paths),
        ] {
            flags = flags.child(button(
                cx,
                format!("policy-{n}"),
                format!("{} · {}", title, if on { "开" } else { "关" }),
                Kind::Tab(on),
                move |s, _, cx| {
                    let mut op = options(&s.desk.assist);
                    if let A::Options {
                        files,
                        text,
                        images,
                        paths,
                        ..
                    } = &mut op
                    {
                        match n {
                            0 => *files = !on,
                            1 => *text = !on,
                            2 => *images = !on,
                            _ => *paths = !on,
                        }
                    }
                    s.assist_do(op, cx)
                },
            ));
        }
        let mut controls = toolbar()
            .child(button(
                cx,
                "receive-dir",
                "选择接收目录",
                Kind::Button,
                |s, w, cx| s.assist_choose(true, w, cx),
            ))
            .child(cmd(cx, "reveal-dir", "打开目录", A::OpenFolder));
        if control_allowed(v) && (v.text || v.images || v.paths) {
            controls = controls.child(button(
                cx,
                "send-current",
                "发送当前剪贴板",
                Kind::Button,
                |s, _, cx| {
                    let v = &s.desk.assist;
                    if control_allowed(v) && (v.text || v.images || v.paths) {
                        s.assist_do(A::SendClipboard, cx)
                    }
                },
            ))
        }
        card()
            .flex_none()
            .gap_2()
            .child(label("接收与剪贴板"))
            .child(flags)
            .child(hint(
                "仅在控制会话中手动发送已开启的类型。请先核对剪贴板内容。",
            ))
            .child(controls)
            .child(hint(v.folder.clone()))
            .child(hint(v.sync.clone()))
    }
    pub(super) fn assist_side(&self, cx: &Ctx) -> impl IntoElement {
        let v = &self.desk.assist;
        let p = &self.desk.assist_panel;
        let mut tabs = toolbar();
        for (i, name) in [(0, "消息"), (1, "文件"), (2, "权限"), (3, "画面")] {
            if (i == 1 || i == 2) && !control_allowed(v) {
                continue;
            }
            tabs = tabs.child(button(
                cx,
                format!("pane-{i}"),
                name,
                Kind::Tab(p.pane == i),
                move |s, _, cx| {
                    s.assist_release(cx);
                    s.desk.assist_panel.pane = i;
                    cx.notify()
                },
            ))
        }
        let mut content = col().flex_none().gap_2().child(tabs);
        if !v.message.is_empty() {
            content = content.child(kit::status(v.message.clone(), false, false))
        }
        match p.pane {
            0 => {
                if control_allowed(v) {
                    content = content.child(kit::input(&p.chat)).child(button(
                        cx,
                        "send-chat",
                        "发送消息",
                        Kind::Primary,
                        |s, w, cx| {
                            if !control_allowed(&s.desk.assist) {
                                return;
                            }
                            let f = &s.desk.assist_panel.chat;
                            let value = f.read(cx).value().trim().to_string();
                            if !value.is_empty() {
                                f.update(cx, |i, cx| i.set_value(String::new(), w, cx));
                                s.assist_do(A::Chat(value), cx)
                            }
                        },
                    ));
                } else {
                    content =
                        content.child(hint("仅查看模式不能发送消息和文件，也不能操作对方电脑。"))
                }
                if v.chat.is_empty() {
                    content = content.child(kit::empty("暂无会话消息", false))
                }
                for msg in v.chat.iter().rev().take(100) {
                    content = content.child(card().flex_none().child(label(msg.clone())))
                }
            }
            1 if control_allowed(v) => {
                let mut tools = toolbar();
                if control_allowed(v) {
                    tools = tools.child(button(
                        cx,
                        "pick-file",
                        "选择文件发送",
                        Kind::Primary,
                        |s, w, cx| s.assist_choose(false, w, cx),
                    ));
                    content = content.child(
                        card()
                            .flex_none()
                            .id("assist-drop")
                            .child(hint("也可将多个文件拖到这里，确认后发送。"))
                            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                                if !control_allowed(&s.desk.assist) {
                                    return;
                                }
                                let files = paths
                                    .paths()
                                    .iter()
                                    .map(|p| p.display().to_string())
                                    .collect::<Vec<_>>();
                                let target = s.desk.assist.session.clone();
                                s.confirm(
                                    format!(
                                        "将 {} 个文件发送给 {}？",
                                        files.len(),
                                        s.desk.assist.peer
                                    ),
                                    cx,
                                    move |s, _, cx| {
                                        if s.desk.assist.session == target
                                            && control_allowed(&s.desk.assist)
                                        {
                                            s.assist_do(A::Send(files), cx)
                                        }
                                    },
                                )
                            })),
                    );
                }
                content = content.child(tools.child(cmd(
                    cx,
                    "clear-transfer",
                    "清理已结束任务",
                    A::ClearTransfers,
                )));
                if v.transfers.is_empty() {
                    content = content.child(kit::empty("暂无传输任务", false))
                }
                for (i, t) in v.transfers.iter().enumerate() {
                    let mut row = card()
                        .gap_1()
                        .flex_none()
                        .child(label(format!(
                            "{} · {}",
                            if t.incoming { "接收" } else { "发送" },
                            t.name
                        )))
                        .child(hint(format!("{} / {} 字节 · {}", t.done, t.size, t.status)));
                    if t.ask {
                        let mut actions = toolbar().child(cmd(
                            cx,
                            format!("decline-{i}"),
                            "拒绝",
                            A::Decide(t.id.clone(), false),
                        ));
                        if control_allowed(v) && v.files {
                            actions = actions.child(cmd(
                                cx,
                                format!("receive-{i}"),
                                "接收",
                                A::Decide(t.id.clone(), true),
                            ))
                        }
                        row = row.child(actions)
                    } else if !t.terminal {
                        row = row.child(cmd(
                            cx,
                            format!("cancel-{i}"),
                            "取消传输",
                            A::Cancel(t.id.clone()),
                        ))
                    }
                    content = content.child(row);
                }
            }
            2 if control_allowed(v) => content = content.child(self.assist_options(cx)),
            _ => content = content.child(self.assist_quality(cx)),
        }
        content
    }
}
