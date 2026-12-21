use super::*;

impl Desktop {
    fn assign_ai(&mut self, scene: &'static str, id: String, cx: &mut Ctx) {
        let mut roles = self.desk.ai.roles.clone();
        match scene {
            "chat" => roles.chat = id,
            "vision" => roles.vision = id,
            _ if id.is_empty() => {
                roles.scenes.remove(scene);
            }
            _ => {
                roles.scenes.insert(scene.into(), id);
            }
        }
        self.send_ai(Action::Assign(roles), cx);
    }
    fn ai_choice(&self, scene: &'static str, name: &'static str, cx: &mut Ctx) -> Div {
        let ai = &self.desk.ai;
        let vision = api::needs_vision(scene);
        let expanded = self.desk.ai_panel.chooser == Some(scene);
        let selected = match scene {
            "chat" => Some(&ai.roles.chat),
            "vision" => Some(&ai.roles.vision),
            _ => ai.roles.scenes.get(scene),
        }
        .filter(|id| !id.is_empty());
        let fallback = match scene {
            "chat" => "不分配",
            "vision" => "跟随支持图片的对话模型",
            _ if vision => "跟随默认视觉",
            _ => "跟随默认对话",
        };
        let current = selected
            .and_then(|id| ai.provider(id))
            .map(|p| {
                format!(
                    "{}  ·  {}",
                    short(&p.name, 18),
                    if p.enabled {
                        short(&p.model, 20)
                    } else {
                        "已停用".into()
                    }
                )
            })
            .unwrap_or_else(|| {
                if let Some(p) = ai.chat(scene) {
                    format!("{fallback} · {}", short(&p.name, 16))
                } else {
                    format!("{fallback} · 暂不可用")
                }
            });
        let mut area = col().flex_none().gap_1().child(
            row()
                .child(div().text_size(kit::font(0.)).child(name))
                .child(div().flex_1())
                .child(small(
                    cx,
                    format!("role-{scene}"),
                    format!("{current}  {}", if expanded { "▴" } else { "▾" }),
                    expanded,
                    move |s, _, cx| {
                        s.desk.ai_panel.chooser = (!expanded).then_some(scene);
                        cx.notify();
                    },
                )),
        );
        if expanded {
            let mut options = col()
                .flex_none()
                .gap_1()
                .p_2()
                .rounded(kit::radius())
                .bg(rgb(kit::tokens().sidebar))
                .child(row().child(small(
                    cx,
                    "ai-default",
                    fallback,
                    selected.is_none(),
                    move |s, _, cx| s.assign_ai(scene, String::new(), cx),
                )));
            for (idx, p) in ai
                .providers
                .iter()
                .enumerate()
                .filter(|(_, p)| p.enabled && (!vision || p.vision))
            {
                let id = p.id.clone();
                let text = format!(
                    "{}   ·   {}   ·   {}",
                    short(&p.name, 22),
                    short(&p.model, 26),
                    if p.local { "本机" } else { "远程" }
                );
                options = options.child(row().child(small(
                    cx,
                    format!("role-p-{idx}"),
                    text,
                    selected == Some(&id),
                    move |s, _, cx| s.assign_ai(scene, id.clone(), cx),
                )));
            }
            area = area.child(options);
        }
        area
    }
    pub(super) fn ai_roles(&self, cx: &mut Ctx) -> Div {
        let defaults=card().flex_none().gap_2().child(heading("默认模型"))
            .child(hint("选择后立即保存。停用模型会暂停其已分配的场景，图片相关场景只能分配给支持图片的模型。"))
            .child(self.ai_choice("chat","对话",cx)).child(self.ai_choice("vision","视觉",cx));
        let mut scenes = card()
            .flex_none()
            .gap_2()
            .child(heading("按场景指定"))
            .child(hint(
                "未单独分配的场景使用默认模型。视频分析需要支持图片的模型，核对待发送内容并确认后才发起请求。",
            ));
        for (id, name) in api::SCENES {
            scenes = scenes.child(self.ai_choice(id, name, cx))
        }
        col().gap_3().child(defaults).child(scenes)
    }

    fn apply_vectors(&mut self, test: bool, cx: &mut Ctx) {
        let panel = &self.desk.ai_panel;
        let mut draft = panel.draft.clone();
        if draft.mode == ModeAI::Ollama {
            draft.ollama_url = panel.text("ollama", cx);
            draft.ollama_model = panel.text("embedding", cx);
        }
        if test {
            self.send_ai(Action::TestEmbedding(draft), cx)
        } else {
            self.send_ai(Action::Assign(draft), cx)
        }
    }
    pub(super) fn ai_vectors(&self, cx: &mut Ctx) -> Div {
        let panel = &self.desk.ai_panel;
        let ai = &self.desk.ai;
        let mode = panel.draft.mode;
        let mut bar = row().flex_wrap();
        for (i, (m, label)) in [
            (ModeAI::Local, "本机 ONNX"),
            (ModeAI::Ollama, "本机 Ollama"),
            (ModeAI::Remote, "远程服务"),
        ]
        .into_iter()
        .enumerate()
        {
            bar = bar.child(small(
                cx,
                format!("vec-mode-{i}"),
                label,
                m == mode,
                move |s, _, cx| {
                    s.desk.ai_panel.draft.mode = m;
                    s.desk.ai.notice.clear();
                    cx.notify()
                },
            ));
        }
        let active = match ai.roles.mode {
            ModeAI::Local => format!("ONNX · {}", ai.roles.local_model),
            ModeAI::Ollama => format!("Ollama · {}", short(&ai.roles.ollama_model, 34)),
            ModeAI::Remote => ai
                .provider(&ai.roles.remote)
                .map(|p| format!("远程 · {}", short(&p.name, 26)))
                .unwrap_or_else(|| "未选择".into()),
        };
        let mut page = card()
            .flex_none()
            .gap_3()
            .child(
                row()
                    .flex_wrap()
                    .child(heading("向量模型"))
                    .child(badge(format!("当前使用 {active}"))),
            )
            .child(hint(
                "更改向量模型后需重建知识库索引。测试只会发送固定的测试短句。",
            ))
            .child(bar);
        match mode {
            ModeAI::Local => {
                let low_ram = ai.system_total_memory_bytes > 0
                    && ai.system_total_memory_bytes < 8 * 1024 * 1024 * 1024;
                if low_ram {
                    let gb = ai.system_total_memory_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
                    page = page.child(
                        label(format!(
                            "当前系统物理内存约 {gb:.1} GiB（低于 8 GiB），建议优先选用 bge-base-zh-v1.5，避免超大模型导致内存吃紧。"
                        ))
                        .px_3()
                        .py_2()
                        .rounded(kit::radius())
                        .bg(rgb(kit::warning_bg()))
                        .text_color(rgb(kit::tokens().danger)),
                    );
                }
                for (i, (id, detail)) in api::LOCAL_MODELS
                    .into_iter()
                    .zip([
                        "中文检索 · 768 维 · 约 98 MB",
                        "中英混排与代码 · 1024 维 · 约 570 MB",
                        "长文本与代码 · 1024 维 · 约 585 MB",
                    ])
                    .enumerate()
                {
                    let selected = panel.draft.local_model == id;
                    let is_downloading =
                        self.busy && panel.downloading_model.as_deref() == Some(id);
                    let dl_pct = self.desk.busy_percent;
                    let dl_notice = self.notice.clone();
                    let mut entry = col()
                        .flex_none()
                        .gap_1()
                        .child(
                            row()
                                .flex_wrap()
                                .child(small(
                                    cx,
                                    format!("local-pick-{i}"),
                                    format!("{} {id}", if selected { "●" } else { "○" }),
                                    selected,
                                    move |s, _, cx| {
                                        s.desk.ai_panel.draft.local_model = id.into();
                                        cx.notify()
                                    },
                                ))
                                .child(hint(detail))
                                .child(div().flex_1())
                                .child(if is_downloading {
                                    badge(match dl_pct {
                                        Some(pct) => format!("下载中 {pct}%"),
                                        None => "下载中…".into(),
                                    })
                                } else if ai.local_ready[i] {
                                    badge("已就绪")
                                } else {
                                    hint("待导入")
                                })
                                .when(!ai.local_ready[i] && !is_downloading, |v| {
                                    v.child(small(cx, format!("download-{i}"), "下载", false, move |s, _, cx| {
                                        s.confirm(format!("从镜像或 Hugging Face 下载 {id} 到当前 2.0 配置？\n\n{detail}\n\n下载后会校验文件完整性。下载期间请保持窗口打开。"), cx, move |s, _, cx| s.request(dj_studio::Op::DownloadModel(id.into()), None, cx))
                                    }))
                                })
                                .when(ai.local_ready[i] && !is_downloading, |v| {
                                    v.child(small(cx, format!("local-delete-{i}"), "删除", false, move |s, _, cx| {
                                        s.confirm(
                                            format!("删除本机向量模型 {id}？删除后若需使用可重新下载或导入。"),
                                            cx,
                                            move |s, _, cx| s.send_ai(Action::DeleteLocalModel(id.into()), cx),
                                        )
                                    }))
                                })
                                .when(!is_downloading, |v| {
                                    v.child(small(cx, format!("zip-import-{i}"), "导入 ZIP", false, move |s, _, cx| {
                                        s.pick(Pick::Open, cx, move |s, directory, _, cx| s.send_ai(Action::ImportLocal { model: id.into(), directory }, cx))
                                    }))
                                    .child(small(
                                        cx,
                                        format!("local-import-{i}"),
                                        "导入目录",
                                        false,
                                        move |s, _, cx| {
                                            s.pick(Pick::Directory, cx, move |s, directory, _, cx| {
                                                s.send_ai(
                                                    Action::ImportLocal {
                                                        model: id.into(),
                                                        directory,
                                                    },
                                                    cx,
                                                )
                                            })
                                        },
                                    ))
                                }),
                        );
                    if is_downloading {
                        entry = entry.child(
                            col()
                                .flex_none()
                                .gap_1()
                                .p_2()
                                .rounded(kit::radius())
                                .bg(rgb(kit::tokens().selected))
                                .child(
                                    row()
                                        .gap_2()
                                        .child(label(dl_notice).flex_1().line_clamp(2))
                                        .child(
                                            kit::control(
                                                format!("cancel-local-dl-{i}"),
                                                "停止",
                                                kit::Kind::Button,
                                            )
                                            .on_click(cx.listener(|s, _, _, cx| {
                                                let _ = s.tx.send(Client::Cancel);
                                                s.notice = "正在取消下载…".into();
                                                cx.notify();
                                            })),
                                        ),
                                )
                                .child(kit::progress_bar(dl_pct)),
                        );
                    }
                    page = page.child(entry);
                }
                page=page.child(hint("选择含 config.json、tokenizer.json、tokenizer_config.json 和 onnx/model_quantized.onnx 的目录。导入时校验文件，并保存至 2.0 配置目录下的 models。"));
            }
            ModeAI::Ollama => {
                page = page
                    .child(
                        row()
                            .child(panel.line("ollama", "Ollama 地址 · 仅限本机"))
                            .child(btn(
                                cx,
                                "ollama-probe",
                                "检测本机服务",
                                false,
                                |s, _, cx| {
                                    let url = s.desk.ai_panel.text("ollama", cx);
                                    s.desk.ai.ollama.clear();
                                    s.send_ai(Action::ProbeOllama(url), cx);
                                },
                            )),
                    )
                    .child(row().child(panel.line("embedding", "向量模型名")));
                for (i, model) in ["bge-m3", "qwen3-embedding:0.6b"].into_iter().enumerate() {
                    page = page.child(
                        row()
                            .child(hint("推荐"))
                            .child(small(
                                cx,
                                format!("recommend-{i}"),
                                model,
                                false,
                                move |s, w, cx| s.desk.ai_panel.set("embedding", model, w, cx),
                            ))
                            .child(div().flex_1())
                            .child(small(
                                cx,
                                format!("ollama-pull-{i}"),
                                "复制安装命令",
                                false,
                                move |s, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                        "ollama pull {model}"
                                    )));
                                    s.desk.ai.notice = "已复制安装命令，请在终端中执行".into();
                                    s.desk.ai.failed = false;
                                    cx.notify()
                                },
                            )),
                    );
                }
                if !ai.ollama.is_empty() {
                    page = page.child(heading("已安装模型与运行状态"));
                    for (i, model) in ai.ollama.iter().enumerate() {
                        let id = model.id.clone();
                        page = page.child(
                            row()
                                .flex_wrap()
                                .child(small(
                                    cx,
                                    format!("ollama-pick-{i}"),
                                    short(&id, 40),
                                    false,
                                    move |s, w, cx| s.desk.ai_panel.set("embedding", &id, w, cx),
                                ))
                                .child(hint(model.detail.clone())),
                        );
                    }
                }
            }
            ModeAI::Remote => {
                page = page.child(label(
                    "索引和查询时会将文本发往所选服务，请选用支持 /embeddings 的模型。",
                ));
                if !ai.providers.iter().any(|p| p.enabled) {
                    page = page.child(row().child(btn(
                        cx,
                        "vec-add",
                        "先添加模型配置",
                        false,
                        |s, _, cx| s.ai_tab(0, cx),
                    )));
                }
                for (i, p) in ai.providers.iter().enumerate().filter(|(_, p)| p.enabled) {
                    let id = p.id.clone();
                    let selected = panel.draft.remote == id;
                    page = page.child(row().child(small(
                        cx,
                        format!("vec-remote-{i}"),
                        format!(
                            "{} {}  ·  {}",
                            if selected { "●" } else { "○" },
                            short(&p.name, 22),
                            short(&p.model, 30)
                        ),
                        selected,
                        move |s, _, cx| {
                            s.desk.ai_panel.draft.remote = id.clone();
                            cx.notify()
                        },
                    )));
                }
            }
        }
        page.child(
            row()
                .flex_wrap()
                .child(div().flex_1())
                .child(btn(cx, "vec-test", "测试向量", false, |s, _, cx| {
                    s.apply_vectors(true, cx)
                }))
                .child(btn(
                    cx,
                    "vec-save",
                    "保存向量设置",
                    true,
                    |s, _, cx| s.apply_vectors(false, cx),
                )),
        )
    }
}
