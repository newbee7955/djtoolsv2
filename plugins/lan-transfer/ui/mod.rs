use super::{layout::*, *};
use dj_studio::lan::Op as L;
use kit::{group, tool, toolbar, ActionStyle as Style};
pub(crate) struct Panel {
    selected: String,
    tab: usize,
    big: bool,
    input: Entity<TextareaState>,
    qr: Option<Arc<Image>>,
    sent: Option<String>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            if this
                .update_in(cx, |s, _, cx| {
                    if !s.busy && !s.desk.lan.address.is_empty() {
                        s.lan_dispatch(L::Refresh, cx)
                    }
                })
                .is_err()
            {
                break;
            }
        })
        .detach();
        Self {
            selected: String::new(),
            tab: 0,
            big: false,
            input: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder("输入多行文本，发送给所有已配对设备")
            }),
            qr: None,
            sent: None,
        }
    }
}
fn copy(cx: &Ctx, id: String, value: String) -> impl IntoElement {
    tool(
        cx,
        id,
        "copy",
        "复制",
        "复制到剪贴板",
        Style::Normal,
        move |s, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
            s.notice = "已复制".into();
            cx.notify()
        },
    )
}
impl Desktop {
    pub(crate) fn received_lan(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &self.desk.lan;
        let p = &mut self.desk.lan_panel;
        if !v.ip.is_empty() {
            p.selected = v.ip.clone()
        } else if !v.ips.contains(&p.selected) {
            p.selected = v.ips.first().cloned().unwrap_or_default()
        }
        if let Some(sent) = p.sent.take() {
            if p.input.read(cx).value().to_string() == sent
                && v.messages
                    .iter()
                    .any(|m| m.sender == "电脑" && m.text == sent)
            {
                p.input
                    .update(cx, |i, cx| i.set_value(String::new(), w, cx));
            }
        }
        p.qr =
            (!v.qr.is_empty()).then(|| Arc::new(Image::from_bytes(ImageFormat::Png, v.qr.clone())));
        cx.notify();
    }
    pub(crate) fn lan_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.lan;
        let p = &self.desk.lan_panel;
        let on = !v.address.is_empty();
        let direct = v.direct;
        let mut net = toolbar().child(label("网络接口"));
        for (i, ip) in v.ips.iter().cloned().enumerate() {
            net = net.child(tool(
                cx,
                format!("ip{i}"),
                "wifi",
                ip.clone(),
                "切换绑定地址",
                Style::toggle(ip == p.selected),
                move |s, _, cx| {
                    if on && s.desk.lan.ip != ip {
                        let ip = ip.clone();
                        s.confirm(
                            "切换地址会断开设备并撤销所有共享，继续？",
                            cx,
                            move |s, _, cx| s.lan_dispatch(L::Start(ip), cx),
                        )
                    } else {
                        s.desk.lan_panel.selected = ip.clone();
                        cx.notify()
                    }
                },
            ))
        }
        let controls = toolbar()
            .child(title("局域网快传"))
            .child(badge(if on {
                "服务已启动"
            } else {
                "服务已关闭"
            }))
            .child(div().flex_1())
            .child(
                group()
                    .child(tool(
                        cx,
                        "power",
                        if on { "stop" } else { "play" },
                        if on { "停止服务" } else { "启动服务" },
                        if on {
                            "断开所有设备并撤销共享"
                        } else if p.selected.is_empty() {
                            "请先选择网卡"
                        } else {
                            "使用选中地址启动"
                        },
                        if on {
                            Style::Danger
                        } else if p.selected.is_empty() {
                            Style::Disabled
                        } else {
                            Style::Primary
                        },
                        move |s, _, cx| {
                            let action = if on {
                                L::Stop
                            } else {
                                L::Start(s.desk.lan_panel.selected.clone())
                            };
                            s.lan_dispatch(action, cx)
                        },
                    ))
                    .child(tool(
                        cx,
                        "reload",
                        "refresh",
                        "刷新",
                        "更新设备与文件列表",
                        Style::Normal,
                        |s, _, cx| s.lan_dispatch(L::Refresh, cx),
                    )),
            );
        let mut connection=card().flex_none().child(controls).child(net)
            .child(hint("仅在可信网络使用。HTTP 明文传输，所有已配对设备可见共享文件和最近 50 条消息。127.0.0.1 仅限本机。"));
        if let Some(image) = p.qr.clone() {
            let size = if p.big { 332. } else { 152. };
            let info = col()
                .flex_1()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .child(label(v.address.clone()))
                        .child(copy(cx, "addr".into(), v.address.clone())),
                )
                .child(
                    row()
                        .flex_wrap()
                        .child(hint("一次性配对码"))
                        .child(title(v.pin.clone()))
                        .child(copy(cx, "pin".into(), v.pin.clone()))
                        .child(tool(
                            cx,
                            "rotate",
                            "refresh",
                            "断开全部并换码",
                            "撤销所有已配对设备",
                            Style::Danger,
                            |s, _, cx| s.lan_dispatch(L::Rotate, cx),
                        )),
                )
                .child(hint(
                    "配对码 5 分钟内有效，使用后自动更新。点击二维码切换大小。",
                ))
                .child(hint(format!(
                    "在线 {} 台  {}   上传中 {} 项",
                    v.devices.len(),
                    v.devices.join(" · "),
                    v.uploads
                )));
            connection = connection.child(
                row()
                    .flex_wrap()
                    .child(
                        kit::interactive(div().id("qr"))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.desk.lan_panel.big = !s.desk.lan_panel.big;
                                cx.notify()
                            }))
                            .child(img(image).size(px(size))),
                    )
                    .child(info),
            );
        }
        let mut body = col()
            .gap(kit::space(1.5))
            .flex_none()
            .child(connection)
            .child(
                toolbar()
                    .child(tool(
                        cx,
                        "direct",
                        "qr",
                        if direct {
                            "扫码直接配对 · 开"
                        } else {
                            "扫码直接配对 · 关"
                        },
                        "切换扫码配对方式",
                        Style::toggle(direct),
                        move |s, _, cx| s.lan_dispatch(L::Direct(!direct), cx),
                    ))
                    .child(tool(
                        cx,
                        "folder",
                        "folder",
                        "打开接收目录",
                        "在资源管理器中打开",
                        Style::Normal,
                        |s, _, cx| s.lan_dispatch(L::Folder, cx),
                    ))
                    .child(tool(
                        cx,
                        "change",
                        "edit",
                        "更换目录",
                        "选择接收目录",
                        Style::Normal,
                        |s, _, cx| {
                            s.pick(Pick::Directory, cx, |s, p, _, cx| {
                                s.lan_dispatch(L::Directory(Some(p)), cx)
                            })
                        },
                    ))
                    .child(tool(
                        cx,
                        "reset",
                        "undo",
                        "恢复默认",
                        "恢复默认接收目录",
                        Style::Normal,
                        |s, _, cx| s.lan_dispatch(L::Directory(None), cx),
                    )),
            )
            .child(hint(v.folder.clone()));
        let mut tabs = row().flex_wrap();
        for (i, (t, n)) in [
            ("已接收", v.received.len()),
            ("共享给手机", v.shared.len()),
            ("消息", v.messages.len()),
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(tool(
                cx,
                format!("tab{i}"),
                ["download", "send", "message"][i],
                format!("{t}  {n}"),
                "切换列表",
                Style::toggle(p.tab == i),
                move |s, _, cx| {
                    s.desk.lan_panel.tab = i;
                    cx.notify()
                },
            ))
        }
        body = body.child(tabs);
        if (p.tab == 1 && v.shared.is_empty()) || (p.tab == 2 && v.messages.is_empty()) {
            body = body.child(hint(if p.tab == 1 {
                "尚未共享文件"
            } else {
                "暂无消息"
            }));
        }
        if p.tab == 2 {
            body = body.child(kit::textarea(&p.input).h(px(84.))).child(
                row()
                    .child(tool(
                        cx,
                        "send",
                        "send",
                        "发送",
                        "发送给已配对设备",
                        Style::Primary,
                        |s, _, cx| {
                            let t = s.desk.lan_panel.input.read(cx).value().to_string();
                            s.desk.lan_panel.sent = Some(t.clone());
                            s.lan_dispatch(L::Send(t), cx)
                        },
                    ))
                    .child(tool(
                        cx,
                        "clear",
                        "trash",
                        "清空消息",
                        "永久清空消息",
                        Style::Danger,
                        |s, _, cx| {
                            s.confirm(
                                "清空所有设备的消息？文件将保留。",
                                cx,
                                |s, _, cx| s.lan_dispatch(L::Clear, cx),
                            )
                        },
                    )),
            );
            for (i, m) in v.messages.iter().rev().enumerate() {
                body = body.child(
                    col()
                        .gap_1()
                        .child(
                            row()
                                .child(badge(m.sender.clone()))
                                .child(hint(m.time.clone()))
                                .child(copy(cx, format!("msg{i}"), m.text.clone())),
                        )
                        .child(div().child(m.text.clone())),
                );
            }
        } else {
            let shared = p.tab == 1;
            if shared {
                body = body.child(
                    row()
                        .flex_wrap()
                        .child(tool(
                            cx,
                            "add",
                            "add",
                            "选择文件",
                            "添加共享文件",
                            Style::Primary,
                            |s, _, cx| {
                                s.pick(Pick::Open, cx, |s, p, _, cx| {
                                    s.lan_dispatch(L::Share(vec![p]), cx)
                                })
                            },
                        ))
                        .child(hint("可拖入多个文件。停止服务时撤销全部共享。")),
                )
            } else if v.received.is_empty() {
                body = body.child(
                    card()
                        .items_center()
                        .child(kit::glyph("tray", kit::tokens().muted, 30.))
                        .child(label("暂无接收文件"))
                        .child(hint(
                            "启动服务后，用同一网络下的手机扫码或输入访问地址，选择文件发给电脑。",
                        )),
                )
            }
            for i in if shared { &v.shared } else { &v.received } {
                let id = i.id.clone();
                let mut r = kit::table_row(SharedString::from(format!("transfer-{id}")), false)
                    .flex_wrap()
                    .child(label(i.name.clone()))
                    .child(hint(format!("{} 字节  {}  {}", i.bytes, i.time, i.sender)));
                if shared {
                    r = r.child(tool(
                        cx,
                        format!("un{id}"),
                        "close",
                        "撤销共享",
                        "移除共享",
                        Style::Danger,
                        move |s, _, cx| s.lan_dispatch(L::Unshare(id.clone()), cx),
                    ))
                } else {
                    let a = id.clone();
                    let b = id.clone();
                    let name = i.name.clone();
                    r = r
                        .child(tool(
                            cx,
                            format!("op{id}"),
                            "external",
                            "打开",
                            "打开接收文件",
                            Style::Normal,
                            move |s, _, cx| {
                                let a = a.clone();
                                s.confirm(
                                    "确认来源可信后打开接收文件？",
                                    cx,
                                    move |s, _, cx| s.lan_dispatch(L::Open(a), cx),
                                )
                            },
                        ))
                        .child(tool(
                            cx,
                            format!("loc{id}"),
                            "folder",
                            "定位",
                            "在资源管理器中显示",
                            Style::Normal,
                            move |s, _, cx| s.lan_dispatch(L::Locate(b.clone()), cx),
                        ))
                        .child(tool(
                            cx,
                            format!("del{id}"),
                            "trash",
                            "删除",
                            "永久删除磁盘文件",
                            Style::Danger,
                            move |s, _, cx| {
                                let id = id.clone();
                                s.confirm(
                                    format!("永久删除磁盘文件「{name}」及接收记录？"),
                                    cx,
                                    move |s, _, cx| s.lan_dispatch(L::Delete(id), cx),
                                )
                            },
                        ))
                }
                body = body.child(col().gap_1().child(r).child(hint(i.path.clone())));
            }
        }
        col()
            .flex_1()
            .min_h_0()
            .p_4()
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                if s.desk.lan_panel.tab == 1 {
                    s.lan_dispatch(
                        L::Share(
                            paths
                                .paths()
                                .iter()
                                .map(|p| p.display().to_string())
                                .collect(),
                        ),
                        cx,
                    )
                } else {
                    s.alert("请先切换到共享给手机，再拖入文件", cx)
                }
            }))
            .id("lan-scroll")
            .overflow_y_scrollbar()
            .child(body)
    }
}

use gpui::component::scroll::ScrollableElement as _;
