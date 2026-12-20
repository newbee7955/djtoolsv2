//! Trusted UI. Only the explicit clipboard buttons read an image or copy secrets.
use super::*;
use dj_studio::tools::Op as Action;

pub(crate) struct Panel {
    path: Entity<InputState>,
    input: Entity<TextareaState>,
    output: Entity<TextareaState>,
    active: String,
    shown: usize,
    generation: u64,
    preview_conn: Option<String>,
}

impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            path: cx.new(|cx| InputState::new(w, cx)),
            input: cx.new(|cx| TextareaState::new(w, cx).placeholder("粘贴待处理的文本")),
            output: cx.new(|cx| TextareaState::new(w, cx).placeholder("处理结果会显示在这里")),
            active: String::new(),
            shown: 10,
            generation: 0,
            preview_conn: None,
        }
    }
}

fn submit(s: &mut Desktop, op: Action, cx: &mut Ctx) {
    s.request(Op::Tools(Box::new(op)), None, cx);
}

impl Desktop {
    pub(crate) fn received_tools(&mut self, w: &mut Window, cx: &mut Ctx) {
        let view = &mut self.desk.tools;
        if let Some(config) = view.connection.take() {
            cx.write_to_clipboard(ClipboardItem::new_string(config));
        }
        let panel = &mut self.desk.tools_panel;
        if let Some(cfg) = view.preview_connection.take() {
            panel.preview_conn = Some(cfg);
        } else if !view.running {
            panel.preview_conn = None;
        }
        if let Some(result) = view.output.take() {
            if result.is_empty() {
                view.notice = "已完成，结果为空。识别图片时可尝试更清晰的截图。".into();
            }
            panel
                .output
                .update(cx, |field, cx| field.set_value(result, w, cx));
        }
        if !view
            .tools
            .iter()
            .any(|t| t.allowed && t.available && t.name == panel.active)
        {
            panel.active = view
                .tools
                .iter()
                .find(|t| t.allowed && t.available)
                .map(|t| t.name.clone())
                .unwrap_or_default();
        }
        panel.shown = 10;
        panel.generation += 1;
        cx.notify()
    }

    fn trial_tool(&mut self, w: &mut Window, cx: &mut Ctx) {
        let panel = &self.desk.tools_panel;
        let name = panel.active.clone();
        if name.starts_with("markdown_") || name.starts_with("kb_") {
            let path = panel.path.read(cx).value().trim().to_string();
            let text = panel.input.read(cx).value().to_string();
            let op = Action::Document {
                name: name.clone(),
                path,
                text,
            };
            if matches!(name.as_str(), "kb_ingest_text" | "markdown_create") {
                self.confirm(
                    "按当前输入新建 Markdown 文件或提交知识库待审稿？",
                    cx,
                    move |s, _, cx| submit(s, op, cx),
                )
            } else {
                submit(self, op, cx)
            }
            return;
        }
        let input = if name == "clipboard_get_recent" {
            "{}".to_string()
        } else if name == "clipboard_search" {
            serde_json::json!({"query":panel.input.read(cx).value().to_string()}).to_string()
        } else if name == "image_ocr" {
            let item = cx.read_from_clipboard();
            let image = item.as_ref().and_then(|item| {
                item.entries().iter().find_map(|entry| match entry {
                    ClipboardEntry::Image(image)
                        if image.bytes.starts_with(b"\x89PNG\r\n\x1a\n") =>
                    {
                        Some(image)
                    }
                    _ => None,
                })
            });
            let Some(image) = image else {
                return self.alert("剪贴板中没有 PNG 图片，请先复制图片或截图", cx);
            };
            if image.bytes.len() > 3 * 1024 * 1024 {
                return self.alert("请将截图裁剪到 3 MiB 以内", cx);
            }
            STANDARD.encode(&image.bytes)
        } else {
            let text = panel.input.read(cx).value().to_string();
            if text.len() > 256 * 1024 {
                return self.alert("输入文本不能超过 256 KiB", cx);
            }
            text
        };
        panel
            .output
            .update(cx, |f, cx| f.set_value(String::new(), w, cx));
        submit(self, Action::Run { name, input }, cx)
    }

    fn local_listener(&self, cx: &mut Ctx) -> Div {
        let view = &self.desk.tools;
        let enabled = view.enabled;
        let status = if view.running {
            "运行中"
        } else if enabled {
            "启动失败"
        } else {
            "已关闭"
        };
        let mut area=card().flex_none().gap_3()
            .child(row().child(title("本地 MCP 服务")).child(badge(status)).child(div().flex_1())
                .child(btn(cx,"mcp-enable",if enabled{"关闭服务"}else{"启用服务"},!enabled,move |s,_,cx|{
                    if enabled{submit(s,Action::Enable(false),cx);}
                    else {
                        s.confirm("启用后，持有连接凭据的本机客户端将能调用已允许的工具。服务仅监听 127.0.0.1，关闭窗口后仍随托盘运行，后续启动会自动恢复。确认启用？",cx,
                            |s,_,cx|submit(s,Action::Enable(true),cx))
                    }
                })))
            .child(label("仅监听 127.0.0.1，使用 Streamable HTTP 和 Bearer 凭据。本机试用无需开启服务。"))
            .child(hint("客户端可能将结果发送给云端模型。请逐项核对权限，只分享允许外发的信息。"));
        if view.running {
            let shown = self.desk.tools_panel.preview_conn.is_some();
            area = area.child(row().flex_wrap()
                .child(label(view.url.clone()).text_color(rgb(kit::tokens().text)))
                .child(div().flex_1())
                .child(btn(cx, "mcp-show", if shown { "隐藏配置" } else { "查看配置" }, false, move |s, _, cx| {
                    if s.desk.tools_panel.preview_conn.is_some() {
                        s.desk.tools_panel.preview_conn = None;
                        cx.notify();
                    } else {
                        s.confirm(
                            "将在当前窗口明文展示含 Bearer 访问凭据的 MCP 连接 JSON，请确保周围无他人或录屏。继续查看？",
                            cx,
                            |s, _, cx| submit(s, Action::ShowConnection, cx),
                        );
                    }
                }))
                .child(btn(cx,"mcp-copy","复制连接配置",true,|s,_,cx|{
                    s.confirm("连接配置含访问凭据。复制后，其他应用及剪贴板历史可能读取该凭据。仅粘贴到可信客户端，继续复制？",cx,
                        |s,_,cx|submit(s,Action::CopyConnection,cx))
                }))
                .child(btn(cx,"mcp-rotate","轮换凭据",false,|s,_,cx|{
                    s.confirm("立即作废旧凭据？所有已连接的客户端都需要重新复制配置。",cx,
                        |s,_,cx|submit(s,Action::Rotate,cx))
                })));
            if let Some(ref cfg) = self.desk.tools_panel.preview_conn {
                area = area.child(
                    label(cfg.clone())
                        .p_3()
                        .rounded(kit::radius())
                        .bg(rgb(kit::tokens().selected))
                        .text_color(rgb(kit::tokens().text)),
                );
            }
        }
        area
    }

    fn tool_directory(&self, cx: &mut Ctx) -> Div {
        let folder = self.desk.tools.directory.as_deref();
        let nested = self.desk.tools.subdirectories;
        card().flex_none()
        .child(row().child(title("AI 工具的 Markdown 目录")).child(div().flex_1())
            .child(btn(cx,"tool-dir","选择目录",true,|s,_,cx|s.pick(Pick::Directory,cx,|s,path,_,cx|{
                s.confirm(format!("使用以下目录作为 AI 工具的独立文档目录？\\n\\n{path}\\n\\n请使用专用文件夹。选择后还需单独允许列出、读取或新建文件。"),cx,move|s,_,cx|submit(s,Action::Directory(Some(path)),cx))
            })))
            .when(folder.is_some(),|r|r.child(small(cx,"remove-tool-dir","解除关联",false,|s,_,cx|submit(s,Action::Directory(None),cx)))))
        .child(label(folder.unwrap_or("尚未选择目录").to_owned()))
        .when(folder.is_some(),|r|r.child(small(cx,"tool-nested",if nested{"已包含子目录 · 关闭"}else{"仅顶层 · 授权子目录"},nested,move|s,_,cx|{
            if nested{submit(s,Action::Subdirectories(false),cx)}else{
                s.confirm("允许 AI 工具访问当前所选目录内已有的子目录？会撤销原文件权限，请重新按需授权列出、读取或新建。",cx,|s,_,cx|submit(s,Action::Subdirectories(true),cx))
            }
        })))
        .child(hint(if nested{"可用已有子目录，如 项目/笔记.md，最多 16 层。不会覆盖或创建目录。"}else{"仅处理所选文件夹顶层的 .md 文件。新建不覆盖，换目录会撤销文件授权。"}))
    }
    fn tool_permissions(&self, cx: &mut Ctx) -> Div {
        let mut list = card()
            .flex_none()
            .gap_3()
            .child(title("允许调用的工具"))
            .child(hint(
                "权限同时作用于本机试用和 MCP。文件和知识库授权只在本次窗口有效，关闭窗口或停用插件后撤销。",
            ));
        for tool in &self.desk.tools.tools {
            let name = tool.name.clone();
            let next = !tool.allowed;
            let mut line = row().flex_none().gap_3().child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tool.label.clone()),
                    )
                    .child(hint(format!("{}  ·  {}", name, tool.description))),
            );
            if !tool.available {
                line = line.child(hint(if name.starts_with("kb_") {
                    "请先启用知识库"
                } else if name.starts_with("markdown_") {
                    "请启用 Markdown 并选择目录"
                } else {
                    "请安装 Windows 文字识别语言包"
                }));
            }
            if tool.available || tool.allowed {
                let desc = tool.description.clone();
                line=line.child(small(cx,format!("allow-{name}"),if next{"允许"}else{"已允许 · 关闭"},!next,move|s,_,cx|{
                    let op=Action::Allow{name:name.clone(),enabled:next};
                    if next&&(name.starts_with("kb_")||name.starts_with("markdown_")||matches!(name.as_str(),"clipboard_get_recent"|"clipboard_search"|"screen_capture_region")){
                        s.confirm(format!("本窗口内允许以下操作？\\n\\n{desc}\\n\\n开启 MCP 后，持有连接凭据的客户端也可以执行该操作，直到关闭窗口或撤销权限。"),cx,move|s,_,cx|submit(s,op,cx))
                    }else{submit(s,op,cx)}
                }));
            }
            list = list.child(line);
        }
        list
    }

    fn local_trial(&self, cx: &mut Ctx) -> Div {
        let panel = &self.desk.tools_panel;
        let mut body = card().flex_none().gap_3().child(title("本机试用"));
        if panel.active.is_empty() {
            return body.child(label("请先在上方允许一个工具。"));
        }
        let mut tabs = row().flex_wrap();
        for tool in self
            .desk
            .tools
            .tools
            .iter()
            .filter(|t| t.available && t.allowed)
        {
            let name = tool.name.clone();
            tabs = tabs.child(small(
                cx,
                format!("trial-{name}"),
                tool.label.clone(),
                panel.active == name,
                move |s, w, cx| {
                    let panel = &mut s.desk.tools_panel;
                    panel.active = name.clone();
                    panel
                        .path
                        .update(cx, |f, cx| f.set_value(String::new(), w, cx));
                    panel
                        .output
                        .update(cx, |f, cx| f.set_value(String::new(), w, cx));
                    cx.notify()
                },
            ));
        }
        body = body.child(tabs);
        let ocr = panel.active == "image_ocr";
        if ocr {
            body=body.child(label("按 Win + Shift + S 截取区域后识别剪贴板图片、一键全屏截图识别，或选择本机 PNG/JPG/WebP/BMP/GIF 图片。"));
            let tools_view = &self.desk.tools;
            let mut lang_row = row().flex_wrap().child(hint("识别语言：")).child(small(
                cx,
                "ocr-lang-auto",
                "自动（中文优先）",
                tools_view.ocr_language.is_empty(),
                |s, _, cx| submit(s, Action::SetOcrLanguage(String::new()), cx),
            ));
            for (li, tag) in tools_view.ocr_languages.iter().enumerate() {
                let selected = tools_view.ocr_language.eq_ignore_ascii_case(tag);
                let val = tag.clone();
                lang_row = lang_row.child(small(
                    cx,
                    format!("ocr-lang-{li}"),
                    tag.clone(),
                    selected,
                    move |s, _, cx| submit(s, Action::SetOcrLanguage(val.clone()), cx),
                ));
            }
            body = body.child(lang_row);
        } else if panel.active == "markdown_list" {
            body = body.child(hint("列出授权范围内的 Markdown 文件，最多 256 个。"));
        } else if panel.active.starts_with("markdown_") || panel.active.starts_with("kb_") {
            let key = match panel.active.as_str() {
                "kb_read" => "检索结果中的引用路径，例如 kb/123/1",
                "kb_search" => "检索关键词",
                "kb_ingest_text" => "标题（选填）",
                _ => "文件名，例如 会议记录.md",
            };
            body = body.child(hint(key)).child(kit::input(&panel.path));
            if matches!(panel.active.as_str(), "markdown_create" | "kb_ingest_text") {
                body = body.child(kit::textarea(&panel.input).h(px(110.)));
            }
        } else {
            body = body.child(kit::textarea(&panel.input).h(px(110.)));
        }
        body.child(
            row()
                .flex_wrap()
                .child(btn(
                    cx,
                    "trial-run",
                    if ocr {
                        "识别剪贴板图片"
                    } else {
                        "运行"
                    },
                    true,
                    |s, w, cx| s.trial_tool(w, cx),
                ))
                .when(ocr, |r| {
                    r.child(btn(
                        cx,
                        "ocr-capture",
                        "全屏截图识别",
                        false,
                        |s, _, cx| submit(s, Action::CaptureScreen, cx),
                    ))
                    .child(btn(
                        cx,
                        "ocr-disk",
                        "选择图片识别",
                        false,
                        |s, _, cx| {
                            s.pick(Pick::Open, cx, |s, p, _, cx| {
                                let lang = (!s.desk.tools.ocr_language.is_empty())
                                    .then(|| s.desk.tools.ocr_language.clone());
                                submit(
                                    s,
                                    Action::RecognizeFileWithLang {
                                        path: p,
                                        language: lang,
                                    },
                                    cx,
                                )
                            })
                        },
                    ))
                })
                .child(btn(cx, "trial-copy", "复制结果", false, |s, _, cx| {
                    let value = s.desk.tools_panel.output.read(cx).value().to_string();
                    if value.is_empty() {
                        return s.alert("没有可复制的结果", cx);
                    }
                    cx.write_to_clipboard(ClipboardItem::new_string(value));
                    s.desk.tools.notice = "已复制处理结果".into();
                    cx.notify()
                }))
                .child(small(
                    cx,
                    "trial-clear",
                    "清空输入与结果",
                    false,
                    |s, w, cx| {
                        let old = &s.desk.tools_panel;
                        let active = old.active.clone();
                        s.desk.tools_panel = Panel {
                            active,
                            ..Panel::new(w, cx)
                        };
                        s.desk.tools.notice.clear();
                        cx.notify()
                    },
                )),
        )
        .child(kit::textarea(&panel.output).readonly(!ocr).h(px(125.)))
        .when(ocr, |b| {
            b.child(
                row()
                    .child(hint("文件名"))
                    .child(div().flex_1().child(kit::input(&panel.path)))
                    .child(btn(
                        cx,
                        "ocr-save",
                        "保存为 Markdown",
                        true,
                        |s, _, cx| {
                            let panel = &s.desk.tools_panel;
                            if !s
                                .desk
                                .tools
                                .tools
                                .iter()
                                .any(|t| t.name == "markdown_create" && t.allowed && t.available)
                            {
                                return s.alert("请先选择 AI 工具目录并允许新建 Markdown", cx);
                            }
                            let text = panel.output.read(cx).value().to_string();
                            let mut path = panel.path.read(cx).value().trim().to_owned();
                            if path.is_empty() {
                                path = format!(
                                    "文字识别-{}",
                                    chrono::Local::now().format("%Y%m%d-%H%M%S")
                                );
                            }
                            if !path.to_ascii_lowercase().ends_with(".md") {
                                path.push_str(".md");
                            }
                            let msg = format!("将文字保存到 AI 工具目录的新文件 {path}？");
                            s.confirm(msg, cx, move |s, _, cx| {
                                submit(
                                    s,
                                    Action::Document {
                                        name: "markdown_create".into(),
                                        path,
                                        text,
                                    },
                                    cx,
                                )
                            })
                        },
                    )),
            )
        })
    }

    fn tool_calls(&self, cx: &mut Ctx) -> Div {
        let generation = self.desk.tools_panel.generation;
        let calls = &self.desk.tools.calls;
        let mut body = card()
            .flex_none()
            .gap_3()
            .child(
                row()
                    .flex_wrap()
                    .child(title("最近调用"))
                    .child(div().flex_1())
                    .child(small(
                        cx,
                        "mcp-refresh",
                        "刷新记录",
                        true,
                        |s, _, cx| submit(s, Action::Refresh, cx),
                    ))
                    .child(small(cx, "mcp-clear", "清空记录", false, |s, _, cx| {
                        submit(s, Action::ClearCalls, cx)
                    })),
            )
            .child(hint(
                "仅在当前进程中保留最近 200 条调用的工具名、来源、时间、耗时与状态。",
            ));
        if calls.is_empty() {
            return body.child(label("暂无记录"));
        }
        let loaded = self.desk.tools_panel.shown.min(calls.len());
        for call in calls.iter().take(loaded) {
            body = body.child(
                row()
                    .flex_wrap()
                    .child(hint(date(call.time)))
                    .child(badge(if call.remote { "MCP" } else { "本机" }))
                    .child(label(call.name.clone()).text_color(rgb(kit::tokens().text)))
                    .child(div().flex_1())
                    .child(hint(format!("{} ms", call.duration_ms)))
                    .child(badge(call.status.clone())),
            );
        }
        body.child(kit::more(
            cx,
            "calls-end",
            loaded,
            Some(calls.len()),
            self.busy,
            false,
            move |s, _, cx| {
                let p = &mut s.desk.tools_panel;
                if p.generation == generation && p.shown == loaded {
                    p.shown += 10;
                    cx.notify()
                }
            },
        ))
    }

    pub(super) fn tools_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let mut page = col().flex_none().gap_4().pb_5();
        if !self.desk.tools.notice.is_empty() {
            page = page.child(
                label(self.desk.tools.notice.clone())
                    .px_3()
                    .py_2()
                    .bg(rgb(kit::tokens().selected))
                    .text_color(gpui::rgb(kit::tokens().accent))
                    .rounded(kit::radius()),
            );
        }
        page.child(self.local_listener(cx))
            .child(self.tool_directory(cx))
            .child(self.tool_permissions(cx))
            .child(self.local_trial(cx))
            .child(self.tool_calls(cx))
    }
}
