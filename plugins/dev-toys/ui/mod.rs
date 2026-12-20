use super::*;
mod actions;
fn matches(c: &Command, q: &str) -> bool {
    q.is_empty()
        || [&c.id, &c.group, &c.title]
            .iter()
            .any(|v| v.to_lowercase().contains(q))
}
impl Desktop {
    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let q = self.search.read(cx).value().trim().to_lowercase();
        let active = self.status.active;
        let mut rail = col()
            .w(px(226.))
            .flex_none()
            .h_full()
            .bg(rgb(kit::tokens().sidebar))
            .border_r_1()
            .border_color(rgb(kit::tokens().border))
            .p_4()
            .gap_4()
            .child(
                row()
                    .gap_3()
                    .py_2()
                    .child(
                        row()
                            .justify_center()
                            .size(px(36.))
                            .rounded(kit::radius())
                            .bg(rgb(kit::tokens().accent))
                            .text_color(gpui::rgb(kit::tokens().on_accent))
                            .font_weight(FontWeight::BOLD)
                            .child("豆"),
                    )
                    .child(title("豆角"))
                    .child(label("2.0")),
            )
            .child(kit::search(&self.search))
            .child(
                row()
                    .id("market")
                    .px_3()
                    .h(px(39.))
                    .flex_none()
                    .cursor_pointer().tab_index(0).focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
                    .rounded(kit::radius())
                    .hover(|s| s.bg(rgb(kit::tokens().selected)))
                    .when(!active, |d| d.bg(rgb(kit::tokens().selected)).text_color(gpui::rgb(kit::tokens().accent)))
                    .child("运行权限")
                    .on_click(cx.listener(|s, _, _, cx| {
                        if s.status.active {
                            s.send(Request::Close, cx)
                        }
                    })),
            );
        if !active {
            rail = rail.child(btn(
                cx,
                "studio-back",
                "←  豆角插件中心",
                false,
                |s, w, cx| s.return_to_desk(w, cx),
            ));
        }
        let mut list = col().id("tool-list").flex_1().overflow_y_scrollbar().gap_1();
        if active {
            let mut group = "";
            for (i, c) in self
                .commands()
                .iter()
                .enumerate()
                .filter(|(_, c)| matches(c, &q))
            {
                if group != c.group {
                    group = &c.group;
                    list = list.child(label(c.group.clone()).pt_2().pb_1().pl_2());
                }
                list = list.child(
                    row()
                        .id(("cmd", i))
                        .h(px(34.))
                        .flex_none()
                        .cursor_pointer().tab_index(0).focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
                        .px_3()
                        .rounded(kit::radius())
                        .text_size(kit::font(0.))
                        .when(i == self.current, |d| {
                            d.bg(rgb(kit::tokens().selected))
                                .text_color(gpui::rgb(kit::tokens().on_selected))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .hover(|d| d.bg(rgb(kit::tokens().hover)))
                        .child(c.title.clone())
                        .on_click(cx.listener(move |s, _, w, cx| s.select(i, w, cx))),
                );
            }
            if group.is_empty() {
                list = list.child(label("没有匹配的工具"))
            }
        } else if self.status.installed.is_some() {
            list = list.child(label("已安装").pl_2().pb_1());
            if self.status.enabled && !self.status.quarantined && !self.commands().is_empty() {
                list = list.child(btn(
                    cx,
                    "quick-open",
                    "开发者工具",
                    false,
                    |s, _, cx| s.send(Request::Open, cx),
                ));
                for (i, c) in self
                    .commands()
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| !q.is_empty() && matches(c, &q))
                {
                    list = list.child(btn(
                        cx,
                        c.id.clone(),
                        c.title.clone(),
                        false,
                        move |s, _, cx| {
                            s.current = i;
                            s.send(Request::Open, cx)
                        },
                    ));
                }
            } else {
                list = list.child(label("开发者工具已暂停"))
            }
        }
        rail = rail.child(list);
        rail.child(
            col()
                .gap_2()
                .border_t_1()
                .border_color(rgb(kit::tokens().border))
                .pt_3()
                .child(
                    row()
                        .child(div().size(px(8.)).rounded_full().bg(rgb(kit::tokens().accent)))
                        .child(label("离线模式")),
                )
                .child(label(format!("配置  ·  {}", self.status.profile))),
        )
    }
    fn market(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.status;
        let q = self.search.read(cx).value().trim().to_lowercase();
        let mut page = col()
            .flex_1()
            .p_8()
            .gap_5()
            .child(row().justify_between().child(title("开发者工具  ·  沙箱与权限")).child(btn(
                cx,
                "refresh",
                "刷新",
                false,
                |s, _, cx| s.send(Request::Status, cx),
            )))
            .child(label(
                "运行模块使用本机沙箱，文件和剪贴板授权默认为关闭。整个插件的升级与卸载请到豆角插件中心。",
            ));
        if !q.is_empty()
            && ![
                "开发者工具",
                "dev-toys",
                "json",
                "yaml",
                "哈希",
                "二维码",
                "生成器",
                "时间",
                "正则",
                "编解码",
                "文本差异",
            ]
            .iter()
            .any(|s| s.contains(&q))
            && !self.commands().iter().any(|c| matches(c, &q))
        {
            return page.child(label("没有匹配的插件"));
        }
        let mut actions = row();
        if st.enabled && !st.quarantined && !self.commands().is_empty() {
            actions = actions.child(btn(cx, "open", "打开工具", true, |s, _, cx| {
                s.send(Request::Open, cx)
            }));
        }
        if let Some(ver) = &st.available {
            let ver = ver.clone();
            let digest = st.digest.clone();
            let added = st
                .added
                .iter()
                .map(|p| match p.op.as_str() {
                    "clipboard.write" => "• 点击复制时写入剪贴板",
                    "workspace.read" => "• 读取你选中的单个文件",
                    "workspace.write" => "• 保存二维码到新文件",
                    _ => "• 未知操作",
                })
                .collect::<Vec<_>>()
                .join("\n");
            let permissions = if added.is_empty() {
                "没有新增权限。".into()
            } else {
                format!("新增可选权限\n{added}\n\n安装后默认关闭，可单独授权。")
            };
            let message = format!(
                "安装开发者工具 v{ver}？\n\n{permissions}\n\n签名已验证   ·   SHA-256 前 12 位  {}",
                digest.chars().take(12).collect::<String>()
            );
            actions = actions.child(btn(
                cx,
                "install",
                format!(
                    "{}  v{}",
                    if st.installed.is_some() {
                        "升级"
                    } else {
                        "安装"
                    },
                    ver
                ),
                st.installed.is_none(),
                move |s, _, cx| {
                    let request = Request::Install {
                        version: ver.clone(),
                        digest: digest.clone(),
                        approve: !added.is_empty(),
                    };
                    s.ask_user(message.clone(), cx, move |s, yes, _, cx| {
                        if yes {
                            s.send(request, cx)
                        } else {
                            s.alert("已取消安装，原有版本和权限保持不变", cx)
                        }
                    })
                },
            ));
        }
        let mut plugin = card()
            .child(
                row()
                    .gap_4()
                    .child(
                        row()
                            .justify_center()
                            .size(px(58.))
                            .rounded(kit::radius())
                            .text_size(kit::font(7.))
                            .font_weight(FontWeight::BOLD)
                            .bg(rgb(kit::tokens().selected))
                            .text_color(gpui::rgb(kit::tokens().accent))
                            .child("</>"),
                    )
                    .child(
                        col()
                            .gap_1()
                            .flex_1()
                            .child(title("开发者工具"))
                            .child(label(match &st.installed {
                                Some(m) => format!(
                                    "已安装 v{}   ·   {} 项工具",
                                    m.version,
                                    m.commands.len()
                                ),
                                None if st.available.is_some() => {
                                    "本地签名已验证   ·   尚未安装".into()
                                }
                                _ => "未找到有效的离线包".into(),
                            })),
                    )
                    .child(actions),
            )
            .child(label(
                "JSON 和 YAML、编解码、哈希、时间、正则、生成器、文本差异、二维码",
            ));
        if st.installed.is_some() {
            let mut manage = row()
                .pt_2()
                .border_t_1()
                .border_color(rgb(kit::tokens().border))
                .child(btn(
                    cx,
                    "switch",
                    if st.enabled { "禁用" } else { "启用" },
                    false,
                    |s, _, cx| {
                        s.send(
                            Request::Enable {
                                on: !s.status.enabled,
                            },
                            cx,
                        )
                    },
                ));
            if let Some(ver) = &st.previous {
                manage = manage.child(btn(
                    cx,
                    "back",
                    format!("恢复 v{ver}"),
                    false,
                    |s, _, cx| {
                        s.confirm(
                            "切回上一个已验证版本并撤销当前授权？",
                            cx,
                            |s, _, cx| s.send(Request::Rollback, cx),
                        )
                    },
                ));
            }
            manage = manage.child(div().flex_1()).child(btn(
                cx,
                "uninstall",
                "卸载",
                false,
                |s, _, cx| {
                    s.confirm(
                        "卸载开发者工具及其本地版本？",
                        cx,
                        |s, _, cx| s.send(Request::Uninstall, cx),
                    )
                },
            ));
            plugin = plugin.child(manage);
        }
        page = page.child(plugin);
        if st.enabled && !self.commands().is_empty() {
            page = page.child(
                card()
                    .child(
                        row()
                            .justify_between()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("本次窗口的权限"),
                            )
                            .child(label("关闭窗口或切换版本后自动撤销")),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(
                                col()
                                    .gap_1()
                                    .child("写入剪贴板")
                                    .child(label("只有点击复制按钮时才写入当前结果")),
                            )
                            .child(btn(
                                cx,
                                "permit-copy",
                                if st.allow_copy {
                                    "已允许 · 关闭"
                                } else {
                                    "允许复制"
                                },
                                st.allow_copy,
                                |s, _, cx| {
                                    s.send(
                                        Request::Permissions {
                                            copy: !s.status.allow_copy,
                                            files: s.status.allow_files,
                                        },
                                        cx,
                                    )
                                },
                            )),
                    )
                    .child(
                        row()
                            .justify_between()
                            .child(
                                col()
                                    .gap_1()
                                    .child("处理所选文件")
                                    .child(label("读取单个文件计算哈希或编码，另存二维码到新文件")),
                            )
                            .child(btn(
                                cx,
                                "permit-file",
                                if st.allow_files {
                                    "已允许 · 关闭"
                                } else {
                                    "允许文件"
                                },
                                st.allow_files,
                                |s, _, cx| {
                                    s.send(
                                        Request::Permissions {
                                            copy: s.status.allow_copy,
                                            files: !s.status.allow_files,
                                        },
                                        cx,
                                    )
                                },
                            )),
                    ),
            );
        }
        if st.quarantined {
            page = page.child(label("插件连续异常，已暂停。禁用后重新启用可重试。"))
        }
        page
    }
    fn workbench(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let cmd = &self.commands()[self.current];
        let mut buttons = row()
            .child(btn(cx, "example", "载入示例", false, |s, w, cx| {
                if !s.busy {
                    s.example(w, cx)
                }
            }))
            .child(btn(cx, "clear", "清空", false, |s, w, cx| {
                if !s.busy {
                    s.clear(w, cx);
                    s.notice.clear()
                }
            }));
        if self.running {
            buttons = buttons.child(btn(cx, "cancel", "取消运行", true, |s, _, cx| {
                s.send(Request::Cancel, cx)
            }));
        } else {
            buttons = buttons.child(btn(
                cx,
                "run",
                "运行    Ctrl + Enter",
                true,
                |s, w, cx| s.run(false, w, cx),
            ))
        }
        let mut input_header = row().justify_between().h(px(34.)).child("输入");
        if is_stream_hash(self.action()) || self.action() == "base64-encode" {
            input_header = input_header.child(btn(
                cx,
                "file",
                "选择文件并运行",
                false,
                |s, w, cx| s.run(true, w, cx),
            ));
        }
        let mut input = col().flex_1().gap_2().child(input_header).child(
            col()
                .flex_1()
                .child(kit::textarea(&self.input).h(relative(1.))),
        );
        if !cmd.extra.is_empty() {
            input = input
                .child(label(cmd.extra.clone()))
                .child(
                    kit::textarea(&self.extra).h(px(if self.action().starts_with("diff-") {
                        124.
                    } else {
                        66.
                    })),
                );
        }
        let mut tools = row();
        if let Some(receipt) = self.receipt {
            if self.image.is_some() {
                tools = tools.child(btn(cx, "save", "另存 PNG", false, move |s, _, cx| {
                    if !s.status.allow_files {
                        s.alert("请先允许文件访问", cx);
                        return;
                    }
                    s.pick(Pick::Save("png".into()), cx, move |s, path, _, cx| {
                        s.send(Request::Save { receipt, path }, cx)
                    })
                }));
            } else {
                tools = tools.child(btn(cx, "copy", "复制结果", false, move |s, _, cx| {
                    s.send(Request::Copy { receipt }, cx)
                }));
            }
        }
        let mut output = col().flex_1().gap_2().child(
            row()
                .justify_between()
                .h(px(34.))
                .child("结果")
                .child(tools),
        );
        if let Some(image) = &self.image {
            output = output.child(
                col()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .child(img(image.clone()).size(px(264.))),
            );
        } else {
            output = output.child(
                col()
                    .flex_1()
                    .child(kit::textarea(&self.output).readonly(true).h(relative(1.))),
            );
        }
        col()
            .flex_1()
            .p_6()
            .gap_4()
            .child(
                row()
                    .justify_between()
                    .child(label(format!("开发者工具   /   {}", cmd.group)))
                    .child(btn(cx, "stop", "结束插件进程", false, |s, _, cx| {
                        s.send(Request::Stop, cx)
                    })),
            )
            .child(
                row()
                    .justify_between()
                    .child(title(cmd.title.clone()))
                    .child(buttons),
            )
            .child(label(cmd.hint.clone()))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .child(input)
                    .child(output),
            )
            .child(
                row()
                    .child(label("窗口授权"))
                    .child(btn(
                        cx,
                        "clip",
                        if self.status.allow_copy {
                            "复制已允许"
                        } else {
                            "允许复制"
                        },
                        self.status.allow_copy,
                        |s, _, cx| {
                            s.send(
                                Request::Permissions {
                                    copy: !s.status.allow_copy,
                                    files: s.status.allow_files,
                                },
                                cx,
                            )
                        },
                    ))
                    .child(btn(
                        cx,
                        "files",
                        if self.status.allow_files {
                            "文件已允许"
                        } else {
                            "允许文件"
                        },
                        self.status.allow_files,
                        |s, _, cx| {
                            s.send(
                                Request::Permissions {
                                    copy: s.status.allow_copy,
                                    files: !s.status.allow_files,
                                },
                                cx,
                            )
                        },
                    )),
            )
    }
}
impl Render for Desktop {
    fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let page = if self.status.active && self.current < self.commands().len() {
            self.workbench(cx).into_any_element()
        } else {
            col()
                .id("page")
                .overflow_y_scrollbar()
                .flex_1()
                .child(self.market(cx))
                .into_any_element()
        };
        let body = kit::root().flex()
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.modifiers.control && e.keystroke.key == "enter" {
                    s.run(false, w, cx)
                }
            }))
            .child(self.sidebar(cx))
            .child(
                col().flex_1().h_full().child(page).child(
                    kit::status(if self.notice.is_empty() { "本地处理  ·  内容不会写入日志".into() } else { self.notice.clone() },self.busy,self.warning)
                )
            );
        self.dialog_frame(body,w,cx)
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn matches_title_group_and_action() {
        let cmd = dj_contract::Command {
            id: "dev-toys.format-json".into(),
            title: "JSON 格式化".into(),
            group: "数据".into(),
            hint: String::new(),
            extra: String::new(),
            example: String::new(),
            example_extra: String::new(),
        };
        for q in ["", "json", "格式", "数据", "format"] {
            assert!(super::matches(&cmd, q))
        }
        assert!(!super::matches(&cmd, "browser"));
    }
}

use gpui::component::scroll::ScrollableElement as _;
