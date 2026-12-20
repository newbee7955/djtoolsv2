use super::{layout::*, *};
use dj_studio::analyzer::{
    Component, ComponentAction, Op as V, Settings, BUDGETS, MODELS, MODEL_SIZES,
};
use gpui::component::scroll::ScrollableElement as _;
use kit::{tool, toolbar, ActionStyle as Style};
use std::{collections::BTreeSet, path::PathBuf};

const LANG_LABELS: [&str; 5] = ["自动检测", "中文", "英文", "日语", "韩语"];
const BUDGET_LABELS: [&str; 4] = ["快速 8", "均衡 24", "精细 96", "上限 500"];
const ENGINE_LABELS: [&str; 3] = ["自动回退", "Whisper.cpp", "FFmpeg"];
const QUALITIES: [(u32, &str); 5] = [
    (116, "最高画质"),
    (80, "1080p"),
    (64, "720p"),
    (32, "480p"),
    (16, "360p"),
];

pub(crate) struct Panel {
    page: usize,
    link: Entity<InputState>,
    system: Entity<TextareaState>,
    prompt: Entity<TextareaState>,
    text: Entity<TextareaState>,
    ask: Entity<TextareaState>,
    selection: BTreeSet<usize>,
    quality: u32,
    config: Settings,
    initialized: bool,
    previous: (u64, String),
    include: bool,
    reuse: bool,
    attach: bool,
    raw: bool,
    thinking: bool,
    sheet: usize,
    zoom: f32,
    full: bool,
    original: bool,
    pan: (f32, f32),
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
    polling: bool,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            page: 0,
            link: cx.new(|cx| {
                InputState::new(w, cx).placeholder("粘贴 BV 号、B 站短链、合集或抖音分享链接")
            }),
            system: cx.new(|cx| TextareaState::new(w, cx).placeholder("每次分析使用的系统提示词")),
            prompt: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder("仅本次分析，例如提取步骤和注意事项")
            }),
            text: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder("没有字幕，可手动填写或仅发送分镜")
            }),
            ask: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder("基于首版报告和本视频的历史追问继续提问")
            }),
            selection: Default::default(),
            quality: 80,
            config: Settings::default(),
            initialized: false,
            previous: Default::default(),
            include: true,
            reuse: false,
            attach: false,
            raw: false,
            thinking: false,
            sheet: 0,
            zoom: 1.,
            full: false,
            original: false,
            pan: (0., 0.),
            drag: None,
            focus: cx.focus_handle(),
            polling: false,
        }
    }
    fn zoom(&mut self, factor: f32) {
        let before = self.zoom;
        self.zoom = (self.zoom * factor).clamp(0.2, 8.);
        self.pan.0 *= self.zoom / before;
        self.pan.1 *= self.zoom / before;
    }
    fn reset(&mut self, original: bool) {
        self.pan = (0., 0.);
        self.zoom = 1.;
        self.original = original;
        self.drag = None;
    }
}

fn choose_videos(owner: isize) -> Vec<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut buffer = vec![0u16; 65536];
    let mut dialog = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as _,
        lpstrFile: buffer.as_mut_ptr(),
        nMaxFile: buffer.len() as u32,
        lpstrTitle: windows_sys::core::w!("选择一个或多个视频"),
        lpstrFilter: windows_sys::core::w!(
            "视频文件\0*.mp4;*.mkv;*.mov;*.avi;*.webm;*.m4v;*.flv;*.wmv;*.mpeg;*.mpg;*.ts;*.mts;*.m2ts;*.3gp;*.ogv\0所有文件\0*.*\0"
        ),
        Flags: OFN_EXPLORER
            | OFN_ALLOWMULTISELECT
            | OFN_FILEMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    // The owner belongs to the common dialog session. The buffer outlives this call.
    if unsafe { GetOpenFileNameW(&mut dialog) } == 0 {
        return vec![];
    }
    let mut parts = buffer
        .split(|&n| n == 0)
        .take_while(|v| !v.is_empty())
        .map(String::from_utf16_lossy);
    let Some(first) = parts.next() else {
        return vec![];
    };
    let mut files = parts
        .map(|file| PathBuf::from(&first).join(file).display().to_string())
        .collect::<Vec<_>>();
    if files.is_empty() {
        files.push(first)
    }
    files
}

fn action(
    cx: &Ctx,
    id: impl Into<SharedString>,
    caption: &'static str,
    op: V,
    enabled: bool,
) -> impl IntoElement {
    let icon = match &op {
        V::Run(_) => "play",
        V::Remove(_) => "trash",
        V::Enqueue { .. } => "add",
        V::SaveOnly(_) | V::SaveChat(_) => "save",
        V::Probe => "refresh",
        V::Ingest { .. } => "book",
        V::Reveal(_) => "folder",
        V::Runtime => "external",
        _ => "check",
    };
    tool(
        cx,
        id,
        icon,
        caption,
        "",
        Style::enabled(enabled),
        move |s, _, cx| s.analyzer_run_guarded(op.clone(), cx),
    )
}

fn copy(cx: &Ctx, id: &'static str, name: &'static str, body: &str) -> impl IntoElement {
    let text = body.to_owned();
    tool(
        cx,
        id,
        "copy",
        name,
        "",
        Style::enabled(!text.is_empty()),
        move |s, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
            s.notice = "已复制".into();
            cx.notify()
        },
    )
}

impl Desktop {
    fn analyzer_has_dirty_chat(&self, op: &V) -> bool {
        self.desk.analyzer.tasks.iter().any(|task| {
            task.chat_dirty
                && match op {
                    V::Remove(Some(id)) | V::Run(Some(id)) => task.id == *id,
                    V::Remove(None) => task.finished,
                    V::Run(None) => !task.review && (!task.finished || task.incomplete),
                    _ => false,
                }
        })
    }

    fn analyzer_run_guarded(&mut self, op: V, cx: &mut Ctx) {
        if self.analyzer_has_dirty_chat(&op) {
            self.confirm_danger(
                "未保存追问提醒",
                "这项操作会丢弃未保存的追问内容。仍要继续？",
                "继续执行",
                cx,
                move |s, _, cx| s.analyzer_dispatch(op, cx),
            )
        } else {
            self.analyzer_dispatch(op, cx)
        }
    }

    fn analyzer_save_prefs(&mut self, update: impl FnOnce(&mut Settings), cx: &mut Ctx) {
        if self.desk.analyzer.busy {
            return;
        }
        update(&mut self.desk.analyzer_panel.config);
        let mut cfg = self.desk.analyzer_panel.config.clone();
        cfg.system = self.desk.analyzer.settings.system.clone();
        self.analyzer_dispatch(V::Configure(cfg), cx);
    }

    fn analyzer_confirm_install(&mut self, component: Component, cx: &mut Ctx) {
        if self.desk.analyzer.busy {
            return;
        }
        let model_idx = self.desk.analyzer_panel.config.model.min(MODELS.len() - 1);
        let (source, op) = match component {
            Component::Engine => (
                "GitHub · whisper.cpp Windows x64".into(),
                V::Install(Component::Engine),
            ),
            Component::Model => (
                format!(
                    "Hugging Face · {}（{}）",
                    MODELS[model_idx], MODEL_SIZES[model_idx]
                ),
                V::InstallModel(model_idx),
            ),
            Component::Vision => (
                "ONNX 官方仓库 · SqueezeNet（约 5 MB）".into(),
                V::Install(Component::Vision),
            ),
        };
        self.confirm(
            format!("联网获取并校验 {source}？"),
            cx,
            move |s, _, cx| s.analyzer_dispatch(op, cx),
        );
    }

    pub(crate) fn received_analyzer(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &self.desk.analyzer;
        let p = &mut self.desk.analyzer_panel;
        if !p.initialized {
            p.initialized = true;
            p.config = v.settings.clone();
            p.system.update(cx, |field, cx| {
                field.set_value(v.settings.system.clone(), w, cx)
            });
        } else if !v.busy {
            p.config.budget = v.settings.budget;
            p.config.full = v.settings.full;
            p.config.engine = v.settings.engine;
            p.config.language = v.settings.language;
            p.config.model = v.settings.model;
        }
        if p.previous.0 != v.selected || p.previous.1 != v.detail.dir {
            p.previous = (v.selected, v.detail.dir.clone());
            p.text.update(cx, |field, cx| {
                field.set_value(v.detail.transcript.clone(), w, cx)
            });
            for field in [&p.prompt, &p.ask] {
                field.update(cx, |f, cx| f.set_value(String::new(), w, cx));
            }
            p.sheet = 0;
            p.full = false;
            p.attach = false;
            p.reuse = false;
            p.include = true;
            p.reset(false);
        }
        if v.episodes.is_empty() {
            p.selection.clear()
        }
        if v.busy && !p.polling {
            p.polling = true;
            cx.spawn_in(w, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(350))
                    .await;
                if !this
                    .update_in(cx, |s, _, cx| {
                        if !s.desk.analyzer.busy {
                            s.desk.analyzer_panel.polling = false;
                            return false;
                        }
                        if !s.busy {
                            s.analyzer_dispatch(V::Refresh, cx)
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            })
            .detach();
        }
        cx.notify();
    }

    pub(crate) fn analyzer_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.analyzer;
        let p = &self.desk.analyzer_panel;
        let t = kit::tokens();

        let queue_tab = if v.tasks.is_empty() {
            "1. 队列".to_owned()
        } else {
            format!("1. 队列 ({})", v.tasks.len())
        };
        let steps = segmented(
            cx,
            "va-steps",
            [queue_tab, "2. 核对".to_owned(), "3. 报告".to_owned()],
            if p.page < 3 { p.page } else { usize::MAX },
            |s, page, _, cx| {
                s.desk.analyzer_panel.page = page;
                cx.notify();
                if page == 1 && !s.desk.analyzer.busy {
                    s.analyzer_dispatch(V::Refresh, cx)
                }
            },
        );
        let mut header_row = row()
            .flex_wrap()
            .w_full()
            .max_w(px(1080.))
            .gap(kit::space(1.5))
            .child(
                row()
                    .flex_none()
                    .gap(kit::space(1.))
                    .child(kit::glyph("video", kit::readable(t.accent), 22.))
                    .child(title("AI 视频分析")),
            )
            .child(steps)
            .child(div().flex_1())
            .child(tool(
                cx,
                "va-nav-3",
                "settings",
                "偏好与组件",
                "配置抽帧、语音转写与本机组件",
                if p.page == 3 {
                    Style::Selected
                } else {
                    Style::Ghost
                },
                |s, _, cx| {
                    s.desk.analyzer_panel.page = 3;
                    cx.notify();
                    if !s.desk.analyzer.busy {
                        s.analyzer_dispatch(V::Probe, cx)
                    }
                },
            ));
        if v.busy {
            header_row = header_row.child(tool(
                cx,
                "va-stop",
                "stop",
                "停止",
                "中断当前批次或生成",
                Style::Danger,
                |s, _, cx| s.analyzer_dispatch(V::Cancel, cx),
            ));
        }
        let header = col()
            .flex_none()
            .items_center()
            .bg(rgb(t.panel))
            .border_b_1()
            .border_color(rgb(t.border))
            .px(kit::space(2.5))
            .py(kit::space(1.5))
            .child(header_row);

        let mut content = page_container(1080.).gap(kit::space(2.));
        if v.busy {
            content = content.child(banner(BadgeTone::Accent, format!("正在处理 · {}", v.stage)));
        }
        if !v.notice.is_empty() && !(p.page == 3 && v.notice == "已保存分析偏好") {
            let tone = if v.notice.contains("失败")
                || v.notice.contains("异常")
                || v.notice.contains("无法")
                || v.notice.contains("缺少")
            {
                BadgeTone::Warning
            } else {
                BadgeTone::Neutral
            };
            content = content.child(banner(tone, v.notice.clone()));
        }
        content = match p.page {
            0 => content.child(self.analyzer_queue(cx)),
            3 => content.child(self.analyzer_settings(cx)),
            _ => {
                if let Some(task) = v.tasks.iter().find(|t| t.id == v.selected) {
                    let mut panel = content.child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .justify_between()
                            .gap(kit::space(1.5))
                            .child(
                                col()
                                    .flex_1()
                                    .min_w(px(200.))
                                    .gap(px(2.))
                                    .child(
                                        row()
                                            .gap(kit::space(1.))
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(kit::font(3.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .line_clamp(1)
                                                    .child(task.name.clone()),
                                            )
                                            .when(task.elapsed > 0, |r| {
                                                r.child(badge_tone(
                                                    format!("{} 秒", task.elapsed),
                                                    BadgeTone::Neutral,
                                                ))
                                            }),
                                    )
                                    .child(hint(task.stage.clone())),
                            )
                            .child(tool(
                                cx,
                                "va-reveal",
                                "folder",
                                "打开结果目录",
                                "在资源管理器中查看本机预处理与报告文件",
                                if !v.detail.dir.is_empty() {
                                    Style::Ghost
                                } else {
                                    Style::Disabled
                                },
                                {
                                    let id = task.id;
                                    move |s, _, cx| s.analyzer_dispatch(V::Reveal(id), cx)
                                },
                            )),
                    );
                    if p.page == 1 {
                        panel = panel.child(self.analyzer_review(cx, task.review))
                    } else {
                        panel = panel.child(self.analyzer_report(cx))
                    }
                    panel
                } else {
                    content.child(
                        card().child(
                            col()
                                .items_center()
                                .gap(kit::space(1.5))
                                .py(kit::space(3.))
                                .child(kit::empty("请先在视频队列中添加或选择任务", false))
                                .child(btn(cx, "va-back-queue", "前往视频队列", true, |s, _, cx| {
                                    s.desk.analyzer_panel.page = 0;
                                    cx.notify();
                                })),
                        ),
                    )
                }
            }
        };

        col()
            .relative()
            .min_h_0()
            .min_w_0()
            .flex_1()
            .child(header)
            .child(
                col()
                    .id(("va-page", p.page))
                    .min_h_0()
                    .flex_1()
                    .items_center()
                    .p(kit::space(2.5))
                    .overflow_y_scrollbar()
                    .child(content),
            )
            .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                if !s.desk.analyzer.busy {
                    s.desk.analyzer_panel.page = 0;
                    s.analyzer_dispatch(
                        V::Add(
                            paths
                                .paths()
                                .iter()
                                .map(|p| p.display().to_string())
                                .collect(),
                        ),
                        cx,
                    )
                }
            }))
            .when(p.full && !v.detail.sheets.is_empty(), |d| {
                d.child(self.analyzer_lightbox(cx))
            })
    }

    fn analyzer_queue(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.analyzer;
        let p = &self.desk.analyzer_panel;
        let idle = !v.busy;
        let has_finished = v.tasks.iter().any(|t| t.finished);

        let mut source_actions = toolbar()
            .w_full()
            .child(tool(
                cx,
                "va-files",
                "folder",
                "添加本地视频",
                "支持多选，也可直接拖入窗口",
                if idle { Style::Primary } else { Style::Disabled },
                |s, _, cx| {
                    s.modal(cx, choose_videos, |s, files, _, cx| {
                        if !files.is_empty() {
                            s.analyzer_dispatch(V::Add(files), cx)
                        }
                    })
                },
            ))
            .child(action(
                cx,
                "va-batch",
                "批量预处理",
                V::Run(None),
                idle && !v.tasks.is_empty(),
            ))
            .child(div().flex_1());
        if has_finished {
            source_actions = source_actions.child(tool(
                cx,
                "va-clear",
                "trash",
                "清理已结束",
                "仅从队列移除已结束项，保留磁盘文件",
                if idle { Style::Ghost } else { Style::Disabled },
                |s, _, cx| s.analyzer_run_guarded(V::Remove(None), cx),
            ));
        }

        let mut body = col().w_full().gap(kit::space(2.)).child(
            card()
                .gap(kit::space(1.5))
                .child(source_actions)
                .child(
                    row()
                        .w_full()
                        .gap(kit::space(1.))
                        .child(div().flex_1().min_w_0().child(kit::input(&p.link)))
                        .child(tool(
                            cx,
                            "va-parse",
                            "search",
                            "联网解析",
                            "仅解析所填链接",
                            Style::enabled(idle),
                            |s, _, cx| {
                                let input =
                                    s.desk.analyzer_panel.link.read(cx).value().to_string();
                                s.desk.analyzer_panel.selection.clear();
                                s.analyzer_dispatch(V::Parse(input), cx)
                            },
                        )),
                )
                .child(hint(
                    "可拖入多个本地视频。预处理仅在本机进行，不会调用 AI；在线来源将在预处理时下载。",
                )),
        );

        if !v.episodes.is_empty() {
            let q_idx = QUALITIES
                .iter()
                .position(|(q, _)| *q == p.quality)
                .unwrap_or(1);
            let q_labels: Vec<&str> = QUALITIES.iter().map(|(_, label)| *label).collect();
            let options = row()
                .flex_wrap()
                .w_full()
                .justify_between()
                .gap(kit::space(1.))
                .child(
                    row()
                        .flex_wrap()
                        .gap(kit::space(1.))
                        .child(section_title(format!(
                            "解析结果 · 已选 {} / {}",
                            p.selection.len(),
                            v.episodes.len()
                        )))
                        .child(ghost_btn(cx, "va-all", "全选", |s, _, cx| {
                            s.desk.analyzer_panel.selection =
                                (0..s.desk.analyzer.episodes.len().min(128)).collect();
                            cx.notify()
                        }))
                        .child(ghost_btn(cx, "va-none", "全不选", |s, _, cx| {
                            s.desk.analyzer_panel.selection.clear();
                            cx.notify()
                        })),
                )
                .child(
                    row()
                        .flex_wrap()
                        .gap(kit::space(1.))
                        .child(select(
                            cx,
                            "va-quality",
                            QUALITIES[q_idx].1,
                            q_labels,
                            Some(q_idx),
                            |s, i, _, cx| {
                                s.desk.analyzer_panel.quality = QUALITIES[i].0;
                                cx.notify();
                            },
                        ))
                        .child(tool(
                            cx,
                            "va-enqueue",
                            "add",
                            "加入队列",
                            "每批最多 128 项",
                            if idle && !p.selection.is_empty() {
                                Style::Primary
                            } else {
                                Style::Disabled
                            },
                            |s, _, cx| {
                                let p = &s.desk.analyzer_panel;
                                let op = V::Enqueue {
                                    indices: p.selection.iter().copied().collect(),
                                    quality: p.quality,
                                };
                                s.analyzer_dispatch(op, cx);
                            },
                        )),
                );
            let mut list = col().w_full().gap(px(2.));
            for (i, name) in v.episodes.iter().enumerate() {
                let on = p.selection.contains(&i);
                list = list.child(
                    kit::interactive(kit::table_row(("va-choice", i), on))
                        .gap(kit::space(1.))
                        .child(
                            div()
                                .flex_none()
                                .text_color(rgb(if on {
                                    kit::tokens().on_selected
                                } else {
                                    kit::tokens().muted
                                }))
                                .child(if on { "✓" } else { "○" }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .child(format!("{} · {}", i + 1, name)),
                        )
                        .on_click(cx.listener(move |s, _, _, cx| {
                            let set = &mut s.desk.analyzer_panel.selection;
                            if !set.remove(&i) {
                                set.insert(i);
                            }
                            cx.notify()
                        })),
                );
            }
            body = body.child(card().gap(kit::space(1.5)).child(options).child(list));
        }

        if v.tasks.is_empty() {
            body = body.child(card().child(kit::empty(
                "添加本地视频或联网解析链接，然后开始本机预处理。",
                false,
            )));
        } else {
            let mut list = card().gap(kit::space(1.)).child(
                row()
                    .w_full()
                    .justify_between()
                    .child(section_title(format!("视频队列（{}）", v.tasks.len())))
                    .child(hint("点击条目选中，行尾 ⋯ 可查看、重处理或移除")),
            );
            for t in &v.tasks {
                let id = t.id;
                let selected = id == v.selected;
                let target_page = if t.has_report { 2 } else { 1 };
                let (tone, badge_label) = if t.has_report && t.finished {
                    (BadgeTone::Success, "已完成")
                } else if t.review {
                    (BadgeTone::Accent, "待核对")
                } else if t.incomplete {
                    (BadgeTone::Warning, "未完成")
                } else if t.finished {
                    (BadgeTone::Neutral, "已保存")
                } else {
                    (BadgeTone::Neutral, "待处理")
                };

                let primary_btn = if t.has_report {
                    tool(
                        cx,
                        format!("va-task-primary-{id}"),
                        "book",
                        "看报告",
                        "查看分析报告与追问",
                        Style::Normal,
                        move |s, _, cx| {
                            s.desk.analyzer_panel.page = 2;
                            s.analyzer_dispatch(V::Select(id), cx)
                        },
                    )
                } else if t.review {
                    tool(
                        cx,
                        format!("va-task-primary-{id}"),
                        "check",
                        "去核对",
                        "核对字幕与分镜并发送 AI",
                        Style::Primary,
                        move |s, _, cx| {
                            s.desk.analyzer_panel.page = 1;
                            s.analyzer_dispatch(V::Select(id), cx)
                        },
                    )
                } else {
                    tool(
                        cx,
                        format!("va-task-primary-{id}"),
                        "play",
                        if t.finished { "重处理" } else { "预处理" },
                        "运行本机抽帧与字幕转写",
                        Style::enabled(idle),
                        move |s, _, cx| s.analyzer_run_guarded(V::Run(Some(id)), cx),
                    )
                };

                let item_row = kit::table_row(("va-task-row", id), selected)
                    .py(kit::space(1.))
                    .gap(kit::space(1.25))
                    .child(
                        col()
                            .id(("va-task-body", id))
                            .flex_1()
                            .min_w_0()
                            .cursor_pointer()
                            .gap(px(2.))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                if !s.busy {
                                    s.analyzer_dispatch(V::Select(id), cx);
                                }
                            }))
                            .child(
                                row()
                                    .gap(kit::space(1.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate()
                                            .child(t.name.clone()),
                                    )
                                    .child(badge_tone(badge_label, tone))
                                    .when(t.elapsed > 0, |r| {
                                        r.child(hint(format!("{}s", t.elapsed)))
                                    }),
                            )
                            .child(hint(t.stage.clone()).line_clamp(1)),
                    )
                    .child(primary_btn);

                let weak = cx.weak_entity();
                let name_for_remove = t.name.clone();
                let chat_dirty = t.chat_dirty;
                list = list.child(kit::row_actions(
                    item_row,
                    ("va-task-more", id),
                    "任务操作",
                    move |menu, _, _| {
                        let w1 = weak.clone();
                        let w2 = weak.clone();
                        let w3 = weak.clone();
                        let w4 = weak.clone();
                        let remove_name = name_for_remove.clone();
                        menu.item(kit::menu_item(
                            if target_page == 2 {
                                "查看报告与追问"
                            } else {
                                "查看核对页"
                            },
                            move |_, _, cx| {
                                let _ = w1.update(cx, |s, cx| {
                                    s.desk.analyzer_panel.page = target_page;
                                    s.analyzer_dispatch(V::Select(id), cx);
                                });
                            },
                        ))
                        .item(kit::menu_item("重新预处理", move |_, _, cx| {
                            let _ = w2.update(cx, |s, cx| {
                                if !s.desk.analyzer.busy {
                                    s.analyzer_run_guarded(V::Run(Some(id)), cx);
                                }
                            });
                        }))
                        .item(kit::menu_item("打开结果目录", move |_, _, cx| {
                            let _ = w3.update(cx, |s, cx| {
                                s.analyzer_dispatch(V::Reveal(id), cx);
                            });
                        }))
                        .item(kit::menu_item("从队列移除", move |_, _, cx| {
                            let remove_name = remove_name.clone();
                            let _ = w4.update(cx, |s, cx| {
                                if s.desk.analyzer.busy {
                                    return;
                                }
                                let detail = if chat_dirty {
                                    format!(
                                        "移除「{remove_name}」将同时丢弃未保存的追问内容（磁盘文件保留）。确认移除？"
                                    )
                                } else {
                                    format!("从队列移除「{remove_name}」？本地磁盘文件不会被删除。")
                                };
                                s.confirm_danger(
                                    "移除任务",
                                    detail,
                                    "移除",
                                    cx,
                                    move |s, _, cx| s.analyzer_dispatch(V::Remove(Some(id)), cx),
                                );
                            });
                        }))
                    },
                ));
            }
            body = body.child(list);
        }
        body
    }

    fn analyzer_settings(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.analyzer;
        let p = &self.desk.analyzer_panel;
        let cfg = &p.config;
        let t = kit::tokens();

        let budget_idx = BUDGETS.iter().position(|b| *b == cfg.budget).unwrap_or(1);
        let engine_idx = cfg.engine.min(ENGINE_LABELS.len() - 1);
        let lang_idx = cfg.language.min(LANG_LABELS.len() - 1);
        let model_idx = cfg.model.min(MODELS.len() - 1);
        let model_labels: Vec<String> = MODELS
            .iter()
            .zip(MODEL_SIZES)
            .map(|(m, sz)| format!("{m} · {sz}"))
            .collect();
        let prompt_dirty = p.system.read(cx).value().as_str() != v.settings.system.as_str();

        let left_card = card()
            .flex_auto()
            .flex_basis(px(460.))
            .flex_grow(1.25)
            .min_w(px(320.))
            .max_w_full()
            .gap(kit::space(1.5))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .flex_wrap()
                    .gap(kit::space(1.))
                    .child(
                        row()
                            .flex_none()
                            .gap(kit::space(1.))
                            .child(kit::glyph("sliders", kit::readable(t.accent), 18.))
                            .child(
                                div()
                                    .text_size(kit::font(2.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("本机预处理"),
                            ),
                    )
                    .child(badge_tone(
                        if prompt_dirty {
                            "提示词未保存"
                        } else {
                            "偏好已自动保存"
                        },
                        if prompt_dirty {
                            BadgeTone::Warning
                        } else {
                            BadgeTone::Success
                        },
                    )),
            )
            .child(section_title("画面抽帧"))
            .child(setting_row(
                "帧预算",
                "控制单个视频提取的最大关键帧上限",
                segmented(cx, "va-budget", BUDGET_LABELS, budget_idx, |s, i, _, cx| {
                    s.analyzer_save_prefs(|c| c.budget = BUDGETS[i], cx);
                }),
            ))
            .child(setting_row(
                "完整帧筛选",
                "结合系统 OCR 与 SqueezeNet 图像语义去重",
                switch(cx, "va-full", cfg.full, v.busy, |s, on, _, cx| {
                    s.analyzer_save_prefs(|c| c.full = on, cx);
                }),
            ))
            .child(card_divider())
            .child(section_title("本地转写"))
            .child(setting_row(
                "转写引擎",
                "无内嵌字幕时自动调用本机语音识别",
                segmented(cx, "va-engine", ENGINE_LABELS, engine_idx, |s, i, _, cx| {
                    s.analyzer_save_prefs(|c| c.engine = i, cx);
                }),
            ))
            .child(setting_row(
                "转写语言",
                "指定目标语言可提升准确度与速度",
                select(
                    cx,
                    "va-lang",
                    LANG_LABELS[lang_idx],
                    LANG_LABELS,
                    Some(lang_idx),
                    |s, i, _, cx| {
                        s.analyzer_save_prefs(|c| c.language = i, cx);
                    },
                ),
            ))
            .child(setting_row(
                "语音模型",
                "切换后立即保存并同步右侧模型就绪状态",
                select(
                    cx,
                    "va-model",
                    model_labels[model_idx].clone(),
                    model_labels,
                    Some(model_idx),
                    |s, i, _, cx| {
                        s.analyzer_save_prefs(|c| c.model = i, cx);
                    },
                ),
            ))
            .child(card_divider())
            .child(section_title("系统提示词"))
            .child(kit::textarea(&p.system).h(px(96.)))
            .child(
                row()
                    .w_full()
                    .flex_wrap()
                    .justify_between()
                    .gap(kit::space(1.))
                    .child(hint("每次向 AI 发送分析请求时附带的默认系统指令。"))
                    .child(
                        row()
                            .flex_none()
                            .gap(kit::space(1.))
                            .when(prompt_dirty, |r| {
                                r.child(ghost_btn(cx, "va-reset-prompt", "还原", |s, w, cx| {
                                    let saved = s.desk.analyzer.settings.system.clone();
                                    s.desk
                                        .analyzer_panel
                                        .system
                                        .update(cx, |f, cx| f.set_value(saved, w, cx));
                                    cx.notify();
                                }))
                            })
                            .child(tool(
                                cx,
                                "va-save-config",
                                "save",
                                "保存提示词",
                                "保存系统提示词用于后续分析",
                                if prompt_dirty && !v.busy {
                                    Style::Primary
                                } else {
                                    Style::Disabled
                                },
                                |s, _, cx| {
                                    let p = &s.desk.analyzer_panel;
                                    let mut cfg = p.config.clone();
                                    cfg.system = p.system.read(cx).value().to_string();
                                    s.analyzer_dispatch(V::Configure(cfg), cx);
                                },
                            )),
                    ),
            );

        let total = v.component_items.len();
        let ready_count = v.component_items.iter().filter(|c| c.ready).count();
        let summary_badge = if total == 0 {
            badge_tone(
                if v.busy { "检测中" } else { "未检测" },
                BadgeTone::Neutral,
            )
        } else if ready_count == total {
            badge_tone(format!("{ready_count}/{total} 就绪"), BadgeTone::Success)
        } else {
            badge_tone(format!("{ready_count}/{total} 就绪"), BadgeTone::Warning)
        };

        let weak = cx.weak_entity();
        let more_menu = kit::dropdown("va-comp-tools", "⋯", move |menu, _, _| {
            let w1 = weak.clone();
            let w2 = weak.clone();
            menu.item(kit::menu_item("离线导入组件包…", move |_, _, cx| {
                let _ = w1.update(cx, |s, cx| {
                    if !s.desk.analyzer.busy {
                        s.pick(Pick::Open, cx, |s, path, _, cx| {
                            s.analyzer_dispatch(V::Import(path), cx)
                        });
                    }
                });
            }))
            .item(kit::menu_item(
                "微软 VC++ x64 官方下载",
                move |_, _, cx| {
                    let _ = w2.update(cx, |s, cx| {
                        if !s.desk.analyzer.busy {
                            s.analyzer_dispatch(V::Runtime, cx);
                        }
                    });
                },
            ))
        });

        let mut right_card = card()
            .flex_auto()
            .flex_basis(px(360.))
            .flex_grow(1.0)
            .min_w(px(300.))
            .max_w_full()
            .gap(kit::space(1.5))
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .flex_wrap()
                    .gap(kit::space(1.))
                    .child(
                        row()
                            .flex_none()
                            .gap(kit::space(1.))
                            .child(kit::glyph("check", kit::readable(t.accent), 18.))
                            .child(
                                div()
                                    .text_size(kit::font(2.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("本机组件"),
                            )
                            .child(summary_badge),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap(kit::space(0.5))
                            .child(ghost_tool(
                                cx,
                                "va-check",
                                "refresh",
                                "检测",
                                "重新校验本机全部组件状态",
                                |s, _, cx| {
                                    if !s.desk.analyzer.busy {
                                        s.analyzer_dispatch(V::Probe, cx);
                                    }
                                },
                            ))
                            .child(more_menu),
                    ),
            );

        if v.component_items.is_empty() {
            if !v.components.is_empty() {
                right_card = right_card.child(label(v.components.clone()));
            } else {
                right_card = right_card.child(kit::empty(
                    if v.busy {
                        "正在检测本机组件状态…"
                    } else {
                        "点击右上角「检测」查看各组件就绪情况"
                    },
                    v.busy,
                ));
            }
        } else {
            let mut rows = col().w_full();
            for (i, item) in v.component_items.iter().enumerate() {
                let tone = if item.ready {
                    BadgeTone::Success
                } else {
                    BadgeTone::Warning
                };
                let status_text = if item.ready { "已就绪" } else { "未安装" };
                let inline_action: Option<AnyElement> = if !item.ready {
                    match item.action {
                        Some(ComponentAction::Install(Component::Engine)) => Some(
                            tool(
                                cx,
                                format!("va-install-{i}"),
                                "download",
                                "安装",
                                "联网获取并校验 Whisper 1.9.1",
                                Style::enabled(!v.busy),
                                |s, _, cx| s.analyzer_confirm_install(Component::Engine, cx),
                            )
                            .into_any_element(),
                        ),
                        Some(ComponentAction::Install(Component::Model)) => Some(
                            tool(
                                cx,
                                format!("va-install-{i}"),
                                "download",
                                "下载",
                                "联网获取并校验当前所选语音模型",
                                Style::enabled(!v.busy),
                                |s, _, cx| s.analyzer_confirm_install(Component::Model, cx),
                            )
                            .into_any_element(),
                        ),
                        Some(ComponentAction::Install(Component::Vision)) => Some(
                            tool(
                                cx,
                                format!("va-install-{i}"),
                                "download",
                                "安装",
                                "联网获取并校验 SqueezeNet 图像语义模型",
                                Style::enabled(!v.busy),
                                |s, _, cx| s.analyzer_confirm_install(Component::Vision, cx),
                            )
                            .into_any_element(),
                        ),
                        Some(ComponentAction::Runtime) => Some(
                            tool(
                                cx,
                                format!("va-install-{i}"),
                                "external",
                                "官方下载",
                                "打开微软 VC++ x64 官方下载页",
                                Style::enabled(!v.busy),
                                |s, _, cx| s.analyzer_dispatch(V::Runtime, cx),
                            )
                            .into_any_element(),
                        ),
                        Some(ComponentAction::SettingsFfmpeg) => Some(
                            tool(
                                cx,
                                format!("va-install-{i}"),
                                "settings",
                                "去配置",
                                "前往应用设置配置 FFmpeg 组件",
                                Style::enabled(!v.busy),
                                |s, w, cx| s.go(Page::Settings, w, cx),
                            )
                            .into_any_element(),
                        ),
                        None => None,
                    }
                } else {
                    None
                };

                let base_row = status_row(
                    ("va-comp", i),
                    item.name.clone(),
                    item.detail.clone(),
                    tone,
                    status_text,
                    inline_action,
                );

                if item.ready {
                    if let Some(act) = item.action {
                        let weak = cx.weak_entity();
                        rows = rows.child(kit::row_actions(
                            base_row,
                            ("va-comp-more", i),
                            "组件管理",
                            move |menu, _, _| {
                                let w_probe = weak.clone();
                                let w_act = weak.clone();
                                let menu = menu.item(kit::menu_item(
                                    "重新检测",
                                    move |_, _, cx| {
                                        let _ = w_probe.update(cx, |s, cx| {
                                            if !s.desk.analyzer.busy {
                                                s.analyzer_dispatch(V::Probe, cx);
                                            }
                                        });
                                    },
                                ));
                                match act {
                                    ComponentAction::Install(comp) => {
                                        let w_import = weak.clone();
                                        let label = if comp == Component::Model {
                                            "重新下载语音模型"
                                        } else {
                                            "重新下载并校验"
                                        };
                                        menu.item(kit::menu_item(label, move |_, _, cx| {
                                            let _ = w_act.update(cx, |s, cx| {
                                                s.analyzer_confirm_install(comp, cx);
                                            });
                                        }))
                                        .item(kit::menu_item(
                                            "离线导入替换…",
                                            move |_, _, cx| {
                                                let _ = w_import.update(cx, |s, cx| {
                                                    if !s.desk.analyzer.busy {
                                                        s.pick(
                                                            Pick::Open,
                                                            cx,
                                                            |s, path, _, cx| {
                                                                s.analyzer_dispatch(
                                                                    V::Import(path),
                                                                    cx,
                                                                )
                                                            },
                                                        );
                                                    }
                                                });
                                            },
                                        ))
                                    }
                                    ComponentAction::SettingsFfmpeg => {
                                        menu.item(kit::menu_item(
                                            "打开 FFmpeg 设置",
                                            move |_, w, cx| {
                                                let _ = w_act.update(cx, |s, cx| {
                                                    s.go(Page::Settings, w, cx);
                                                });
                                            },
                                        ))
                                    }
                                    ComponentAction::Runtime => {
                                        menu.item(kit::menu_item(
                                            "微软 VC++ x64 官方下载",
                                            move |_, _, cx| {
                                                let _ = w_act.update(cx, |s, cx| {
                                                    if !s.desk.analyzer.busy {
                                                        s.analyzer_dispatch(V::Runtime, cx);
                                                    }
                                                });
                                            },
                                        ))
                                    }
                                }
                            },
                        ));
                    } else {
                        rows = rows.child(base_row);
                    }
                } else {
                    rows = rows.child(base_row);
                }
            }
            right_card = right_card.child(rows);
        }

        right_card = right_card.child(hint(
            "优先读取视频内嵌字幕；无字幕时自动尝试本机转写。完整筛选依赖系统 OCR 与 SqueezeNet。",
        ));

        row()
            .w_full()
            .items_start()
            .flex_wrap()
            .gap(kit::space(2.))
            .child(left_card)
            .child(right_card)
    }

    fn analyzer_review(&self, cx: &mut Ctx, review: bool) -> impl IntoElement {
        let v = &self.desk.analyzer;
        let p = &self.desk.analyzer_panel;
        let d = &v.detail;
        let id = v.selected;
        if d.dir.is_empty() {
            return card()
                .child(kit::empty("预处理完成后可在这里核对字幕和分镜。", v.busy))
                .into_any_element();
        }
        let mut body = col().w_full().gap(kit::space(2.)).child(label(format!(
            "{} · {} 帧 · {} 张本地分镜 · 最多发送 {} 张",
            d.source,
            d.frames,
            d.sheets.len(),
            d.sent.len()
        )));
        if !d.notes.is_empty() {
            body = body.child(banner(BadgeTone::Warning, d.notes.clone()));
        }
        if v.binding.is_empty() {
            body = body.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap(kit::space(1.5))
                    .child(
                        div().flex_1().min_w(px(240.)).child(banner(
                            BadgeTone::Warning,
                            "尚未为视频分析配置视觉模型，请前往「应用设置 → AI 服务」配置后再发送。",
                        )),
                    )
                    .child(tool(
                        cx,
                        "va-open-settings",
                        "settings",
                        "打开应用设置",
                        "配置视频分析可用的视觉模型",
                        Style::Normal,
                        |s, w, cx| s.go(Page::Settings, w, cx),
                    )),
            );
        }
        if let Some(file) = d.sheets.get(p.sheet) {
            let preview = img(PathBuf::from(file))
                .w_full()
                .h(px(230.))
                .object_fit(ObjectFit::Contain);
            let will_send = p.include && d.sent.contains(&p.sheet);
            body = body.child(
                card()
                    .child(
                        row()
                            .w_full()
                            .flex_wrap()
                            .justify_between()
                            .gap(kit::space(1.))
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap(kit::space(0.75))
                                    .child(tool(
                                        cx,
                                        "va-prev",
                                        "chevron-left",
                                        "上一张",
                                        "",
                                        if p.sheet > 0 {
                                            Style::Ghost
                                        } else {
                                            Style::Disabled
                                        },
                                        |s, _, cx| {
                                            s.desk.analyzer_panel.sheet =
                                                s.desk.analyzer_panel.sheet.saturating_sub(1);
                                            cx.notify()
                                        },
                                    ))
                                    .child(badge_tone(
                                        format!(
                                            "{} / {} · {}",
                                            p.sheet + 1,
                                            d.sheets.len(),
                                            if will_send { "将发送" } else { "仅本地" }
                                        ),
                                        if will_send {
                                            BadgeTone::Accent
                                        } else {
                                            BadgeTone::Neutral
                                        },
                                    ))
                                    .child(tool(
                                        cx,
                                        "va-next",
                                        "chevron-right",
                                        "下一张",
                                        "",
                                        if p.sheet + 1 < d.sheets.len() {
                                            Style::Ghost
                                        } else {
                                            Style::Disabled
                                        },
                                        |s, _, cx| {
                                            s.desk.analyzer_panel.sheet += 1;
                                            cx.notify()
                                        },
                                    ))
                                    .child(ghost_tool(
                                        cx,
                                        "va-large",
                                        "eye",
                                        "放大查看",
                                        "全屏缩放浏览分镜",
                                        |s, w, cx| {
                                            let p = &mut s.desk.analyzer_panel;
                                            p.full = true;
                                            p.reset(false);
                                            p.focus.focus(w, cx);
                                            cx.notify()
                                        },
                                    )),
                            )
                            .child(checkbox(
                                cx,
                                "va-with",
                                "附带分镜发送",
                                p.include,
                                false,
                                |s, on, _, cx| {
                                    s.desk.analyzer_panel.include = on;
                                    cx.notify()
                                },
                            )),
                    )
                    .child(preview)
                    .when_some(d.timeline.get(p.sheet), |c, line| {
                        c.child(hint(format!("逐行时间 · {line}")))
                    }),
            );
        }
        let count = p.text.read(cx).value().chars().count()
            + p.prompt.read(cx).value().chars().count()
            + v.settings.system.chars().count();
        body = body.child(
            card()
                .child(section_title("核对待发送内容"))
                .child(label(v.model.clone()))
                .child(hint(format!("系统提示词 · {}", v.settings.system)))
                .child(kit::textarea(&p.text).h(px(160.)))
                .child(kit::textarea(&p.prompt).h(px(76.)))
                .child(hint(format!(
                    "约 {count} 个文字字符，另计图片。{}磁盘原稿不会随此处编辑改变。",
                    if count > 12000 {
                        "上下文较长，建议精简或取消附带分镜。"
                    } else {
                        ""
                    }
                )))
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .gap(kit::space(1.5))
                        .child(checkbox(
                            cx,
                            "va-reuse",
                            "同批复用本次提示与分镜选项",
                            p.reuse,
                            false,
                            |s, on, _, cx| {
                                s.desk.analyzer_panel.reuse = on;
                                cx.notify()
                            },
                        ))
                        .child(
                            row()
                                .flex_wrap()
                                .gap(kit::space(1.))
                                .child(action(
                                    cx,
                                    "va-local",
                                    "仅保留本地结果",
                                    V::SaveOnly(id),
                                    review && !v.busy,
                                ))
                                .child(tool(
                                    cx,
                                    "va-send",
                                    "send",
                                    "确认发送",
                                    "仅发送文字和所选分镜，不上传视频",
                                    if review && !v.busy && !v.binding.is_empty() {
                                        Style::Primary
                                    } else {
                                        Style::Disabled
                                    },
                                    move |s, _, cx| {
                                        let p = &s.desk.analyzer_panel;
                                        let v = &s.desk.analyzer;
                                        let op = V::Send {
                                            id,
                                            binding: v.binding.clone(),
                                            prompt: p.prompt.read(cx).value().to_string(),
                                            transcript: p.text.read(cx).value().to_string(),
                                            reuse: p.reuse,
                                            sheets: p.include,
                                        };
                                        let note = if p.reuse && !v.detail.same_batch.is_empty() {
                                            format!(
                                                "还将发送同批 {} 项的原字幕，沿用本次提示与分镜选项。\n{}\n",
                                                v.detail.same_batch.len(),
                                                v.detail.same_batch.join("\n")
                                            )
                                        } else {
                                            "只发送当前视频的核对内容。".into()
                                        };
                                        let frames = if p.include {
                                            format!(
                                                "本项含 {} 张分镜，每项最多 8 张。",
                                                v.detail.sent.len()
                                            )
                                        } else {
                                            "不含图片。".into()
                                        };
                                        s.confirm(
                                            format!(
                                                "向 {} 发送系统提示词、任务提示和字幕？{frames}{note}模型服务可能计费。",
                                                v.model
                                            ),
                                            cx,
                                            move |s, _, cx| {
                                                s.desk.analyzer_panel.page = 2;
                                                s.desk.analyzer_panel.reuse = false;
                                                s.analyzer_dispatch(op, cx)
                                            },
                                        )
                                    },
                                )),
                        ),
                ),
        );
        body.into_any_element()
    }

    fn analyzer_report(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.analyzer;
        let p = &self.desk.analyzer_panel;
        let d = &v.detail;
        let id = v.selected;
        let mut body = col().w_full().gap(kit::space(1.5)).child(
            row()
                .w_full()
                .flex_wrap()
                .justify_between()
                .gap(kit::space(1.))
                .child(
                    row()
                        .flex_wrap()
                        .gap(kit::space(1.))
                        .child(segmented(
                            cx,
                            "va-raw",
                            ["渲染预览", "Markdown 原文"],
                            usize::from(p.raw),
                            |s, i, _, cx| {
                                s.desk.analyzer_panel.raw = i == 1;
                                cx.notify()
                            },
                        ))
                        .child(tool(
                            cx,
                            "va-thinking",
                            if p.thinking { "eye-off" } else { "eye" },
                            "思考过程",
                            "展开或收起模型推理过程",
                            if p.thinking {
                                Style::Selected
                            } else {
                                Style::Ghost
                            },
                            |s, _, cx| {
                                let p = &mut s.desk.analyzer_panel;
                                p.thinking = !p.thinking;
                                cx.notify()
                            },
                        )),
                )
                .child(
                    row()
                        .flex_wrap()
                        .gap(kit::space(1.))
                        .child(copy(cx, "va-copy-report", "复制报告", &d.report))
                        .child(action(
                            cx,
                            "va-kb-report",
                            "收录首版报告",
                            V::Ingest { id, chat: false },
                            !v.busy && !d.report.is_empty(),
                        )),
                ),
        );
        if p.thinking {
            body = body.child(
                card()
                    .child(section_title("模型思考过程"))
                    .child(label(if d.thinking.is_empty() {
                        "模型没有返回独立思考内容".into()
                    } else {
                        d.thinking.clone()
                    })),
            )
        }
        if d.report.is_empty() {
            return body
                .child(card().child(kit::empty(
                    "在核对页确认发送后，这里会显示分析报告。",
                    v.busy,
                )))
                .into_any_element();
        }
        body = body.child(card().child(if p.raw {
            label(d.report.clone()).into_any_element()
        } else {
            dj_markdown::render_preview(&d.report)
        }));
        if !d.chat.is_empty() {
            body = body.child(
                card()
                    .child(section_title("本视频追问"))
                    .child(dj_markdown::render_preview(&d.chat))
                    .child(
                        row()
                            .w_full()
                            .flex_wrap()
                            .justify_between()
                            .gap(kit::space(1.))
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap(kit::space(1.))
                                    .child(copy(cx, "va-copy-chat", "复制追问", &d.chat))
                                    .child(action(
                                        cx,
                                        "va-save-chat",
                                        "保存追问",
                                        V::SaveChat(id),
                                        !v.busy,
                                    ))
                                    .child(action(
                                        cx,
                                        "va-kb-chat",
                                        "单独收录追问",
                                        V::Ingest { id, chat: true },
                                        !v.busy,
                                    )),
                            )
                            .child(tool(
                                cx,
                                "va-clear-chat",
                                "trash",
                                "清空追问",
                                "仅清空此视频的会话",
                                if v.busy {
                                    Style::Disabled
                                } else {
                                    Style::Danger
                                },
                                move |s, _, cx| {
                                    s.confirm_danger(
                                        "清空追问",
                                        "清空当前视频的追问记录？首版报告和已保存文件将保留。",
                                        "清空",
                                        cx,
                                        move |s, _, cx| s.analyzer_dispatch(V::ClearChat(id), cx),
                                    )
                                },
                            )),
                    ),
            )
        }
        let ask_ready = !p.ask.read(cx).value().trim().is_empty();
        body.child(
            card()
                .child(kit::textarea(&p.ask).h(px(92.)))
                .child(hint(format!(
                    "{} · 报告和历史约 {} 字符 · 当前视频可附带 {} 张分镜",
                    v.model,
                    d.report.chars().count() + d.chat.chars().count(),
                    d.sent.len()
                )))
                .child(
                    row()
                        .w_full()
                        .flex_wrap()
                        .justify_between()
                        .gap(kit::space(1.))
                        .child(checkbox(
                            cx,
                            "va-attach",
                            "附带此视频分镜",
                            p.attach,
                            false,
                            |s, on, _, cx| {
                                s.desk.analyzer_panel.attach = on;
                                cx.notify()
                            },
                        ))
                        .child(tool(
                            cx,
                            "va-ask",
                            "send",
                            "发送追问",
                            "发送报告与当前视频的追问上下文",
                            if !v.busy && !v.binding.is_empty() && ask_ready {
                                Style::Primary
                            } else {
                                Style::Disabled
                            },
                            move |s, _, cx| {
                                let p = &s.desk.analyzer_panel;
                                let v = &s.desk.analyzer;
                                let question = p.ask.read(cx).value().to_string();
                                let op = V::Ask {
                                    id,
                                    binding: v.binding.clone(),
                                    question,
                                    sheets: p.attach,
                                };
                                s.confirm(
                                    format!(
                                        "向 {} 发送报告、历史追问、本次问题和 {} 张分镜？",
                                        v.model,
                                        if p.attach { v.detail.sent.len() } else { 0 }
                                    ),
                                    cx,
                                    move |s, _, cx| s.analyzer_dispatch(op, cx),
                                )
                            },
                        )),
                ),
        )
        .into_any_element()
    }

    fn analyzer_lightbox(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.analyzer_panel;
        let d = &self.desk.analyzer.detail;
        let n = d.frames.saturating_sub(p.sheet * 9).min(9);
        let scale = p.zoom;
        let (x, y) = p.pan;
        let image = img(PathBuf::from(&d.sheets[p.sheet]))
            .object_fit(ObjectFit::Contain)
            .absolute();
        let view = if p.original {
            let (width, height) = (
                n.min(3) as f32 * 480. * scale,
                n.div_ceil(3) as f32 * 270. * scale,
            );
            div()
                .absolute()
                .left(relative(0.5))
                .top(relative(0.5))
                .child(
                    image
                        .left(px(x - width / 2.))
                        .top(px(y - height / 2.))
                        .w(px(width))
                        .h(px(height)),
                )
        } else {
            div()
                .absolute()
                .inset_0()
                .left(px(x))
                .right(px(-x))
                .top(px(y))
                .bottom(px(-y))
                .child(
                    image
                        .left(relative((1. - scale) / 2.))
                        .top(relative((1. - scale) / 2.))
                        .w(relative(scale))
                        .h(relative(scale)),
                )
        };
        col()
            .absolute()
            .inset_0()
            .bg(kit::scrim())
            .occlude()
            .p_3()
            .track_focus(&p.focus)
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, _, cx| {
                let p = &mut s.desk.analyzer_panel;
                match e.keystroke.key.as_str() {
                    "escape" => p.full = false,
                    "+" | "=" | "add" => p.zoom(1.25),
                    "-" | "subtract" => p.zoom(0.8),
                    "0" => p.reset(false),
                    "1" => p.reset(true),
                    "left" => p.sheet = p.sheet.saturating_sub(1),
                    "right" => {
                        p.sheet =
                            (p.sheet + 1).min(s.desk.analyzer.detail.sheets.len().saturating_sub(1))
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify()
            }))
            .child(
                card()
                    .flex_1()
                    .min_h_0()
                    .child(
                        row()
                            .w_full()
                            .flex_wrap()
                            .justify_between()
                            .gap(kit::space(1.))
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap(kit::space(1.))
                                    .child(badge_tone(
                                        format!("分镜 {} / {}", p.sheet + 1, d.sheets.len()),
                                        BadgeTone::Neutral,
                                    ))
                                    .child(segmented(
                                        cx,
                                        "va-lb-mode",
                                        ["适应 0", "原尺寸 1"],
                                        usize::from(p.original),
                                        |s, i, _, cx| {
                                            s.desk.analyzer_panel.reset(i == 1);
                                            cx.notify()
                                        },
                                    ))
                                    .child(stepper(
                                        cx,
                                        "va-lb-zoom",
                                        format!("{:.0}%", scale * 100.),
                                        scale > 0.21,
                                        scale < 7.99,
                                        |s, delta, _, cx| {
                                            s.desk
                                                .analyzer_panel
                                                .zoom(if delta > 0 { 1.25 } else { 0.8 });
                                            cx.notify()
                                        },
                                    )),
                            )
                            .child(ghost_tool(
                                cx,
                                "va-exit",
                                "close",
                                "关闭 Esc",
                                "退出分镜灯箱",
                                |s, _, cx| {
                                    s.desk.analyzer_panel.full = false;
                                    cx.notify()
                                },
                            )),
                    )
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .overflow_hidden()
                            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                                cx.stop_propagation();
                                s.desk.analyzer_panel.zoom(
                                    if e.delta.pixel_delta(px(20.)).y > px(0.) {
                                        1.2
                                    } else {
                                        1. / 1.2
                                    },
                                );
                                cx.notify()
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|s, e: &MouseDownEvent, _, _| {
                                    s.desk.analyzer_panel.drag = Some(e.position)
                                }),
                            )
                            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                                let p = &mut s.desk.analyzer_panel;
                                if !e.dragging() {
                                    p.drag = None;
                                    return;
                                }
                                if let Some(old) = p.drag.replace(e.position) {
                                    p.pan.0 += f32::from(e.position.x - old.x);
                                    p.pan.1 += f32::from(e.position.y - old.y);
                                    cx.notify()
                                }
                            }))
                            .child(view),
                    ),
            )
    }
}
