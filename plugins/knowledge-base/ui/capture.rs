//! Capture preview, import queue, native integration and per-profile preferences.
use super::*;
use dj_studio::capture::{Op as Action, Prefs, Queued};
use std::collections::{HashSet, VecDeque};
mod clipboard;
mod floating;

pub(crate) struct Panel {
    pub(super) policy: super::processing::Form,
    pub(super) archive: Option<bool>,
    cards: VecDeque<Action>,
    floating: bool,
    clipboard_files: bool,
    category: Entity<InputState>,
    confirmed_nonce: Option<u64>,
    private: bool,
    batch: (String, bool),
    classify: Option<String>,
    clip: Entity<InputState>,
    shot_key: Entity<InputState>,
    limit: Entity<InputState>,
    selected: HashSet<usize>,
    pending: VecDeque<usize>,
    interrupted_pending: usize,
    last_prefs: Option<(String, String, String)>,
    token: u64,

    shot: Option<u32>,
    history_filter: usize,
    history: continuation::Batch,
}
impl Panel {
    pub(super) fn skip_confirmed_row(&mut self, index: usize) {
        self.selected.remove(&index);
        self.prune_pending();
    }

    // Deselecting revokes the current batch grant. Selecting a row again
    // requires a new batch, including a new confirmation for AI processing.
    fn prune_pending(&mut self) {
        self.pending.retain(|i| self.selected.contains(i));
        if self.pending.is_empty() {
            self.classify = None;
        }
    }

    pub(crate) fn failed(&mut self) {
        self.clipboard_files = false;
        self.pending.clear();
    }

    pub(super) fn preview_input(&self, cx: &Ctx) -> dj_studio::processing::PreviewInput {
        dj_studio::processing::PreviewInput {
            category: self.category.read(cx).value().trim().into(),
            private: self.private,
            once: self.policy.once,
        }
    }
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            policy: Default::default(),
            cards: Default::default(),
            floating: false,
            clipboard_files: false,
            category: cx.new(|cx| InputState::new(w, cx).placeholder("空间/分类（可选）")),
            confirmed_nonce: None,
            private: false,
            batch: Default::default(),
            classify: None,
            clip: cx.new(|cx| InputState::new(w, cx).placeholder("例如 Ctrl+Shift+K")),
            shot_key: cx.new(|cx| InputState::new(w, cx).placeholder("例如 Ctrl+Shift+X")),
            limit: cx.new(|cx| InputState::new(w, cx).placeholder("MiB")),
            selected: HashSet::new(),
            pending: VecDeque::new(),
            interrupted_pending: 0,
            last_prefs: None,
            token: 0,
            archive: None,
            shot: None,
            history_filter: 0,
            history: Default::default(),
        }
    }
}
impl Desktop {
    pub(crate) fn start_scan(&mut self, paths: Vec<String>, cx: &mut Ctx) {
        self.capture_request(Action::Scan(paths), cx)
    }
    fn capture_request(&mut self, action: Action, cx: &mut Ctx) {
        if matches!(action, Action::Queue | Action::Scan(_) | Action::Retry(_))
            && self
                .desk
                .capture
                .preview
                .as_ref()
                .is_some_and(|v| !v.settings)
        {
            return self.alert("请先确认或跳过当前文件，再读取下一批。", cx);
        }
        self.request(Op::Capture(Box::new(action)), Some(Page::Capture), cx)
    }
    pub(crate) fn incoming_capture(&mut self, kind: u8, _: &mut Window, cx: &mut Ctx) {
        // Snapshot the clipboard at hotkey time. A busy controller must not
        // cause a later clipboard change to replace a queued decision.
        match kind {
            1 => {
                self.pull_clip(false, cx);
            }
            2 => self.snip(cx),
            _ => self.queue_received_files(Action::Queue, cx),
        }
    }
    fn queue_received_files(&mut self, action: Action, cx: &mut Ctx) {
        let mut action = Some(action);
        let library = self.desk.capture.home.clone();
        cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            if view
                .update(cx, |s, cx| {
                    if !library.is_empty() && s.desk.capture.home != library {
                        s.alert("知识库已切换，请重新检查右键队列或剪贴板。", cx);
                        return true;
                    }
                    let p = &mut s.desk.capture_panel;
                    if s.busy
                        || s.desk.next.is_some()
                        || s.desk.capture.preview.as_ref().is_some_and(|v| !v.settings)
                        || !p.pending.is_empty()
                        || !p.cards.is_empty()
                        // Clipboard scans replace the checklist instead of extending it.
                        || (matches!(action, Some(Action::Scan(_))) && !p.selected.is_empty())
                    {
                        return false;
                    }
                    if let Some(op) = action.take() {
                        p.clipboard_files = matches!(op, Action::Scan(_));
                        s.request(Op::Capture(Box::new(op)), None, cx);
                    }
                    true
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach()
    }
    pub(crate) fn received_capture(&mut self, w: &mut Window, cx: &mut Ctx) {
        let d = &mut self.desk;
        if d.capture.switched {
            d.lib = Default::default();
            d.chat_id = None;
            d.editing = None;
            d.query.clear();
            d.records = Default::default();
            d.records_panel = super::records::Panel::new(w, cx);
            d.sources = Default::default();
            d.sources_panel = super::sources::Panel::new(w, cx);
            d.agents = Default::default();
            d.agents_panel = super::agents::Panel::new(w, cx);
            d.capture_panel = Panel::new(w, cx);
            d.filters_panel = super::filters::Panel::new(w, cx);
            for id in ["chat-name", "ask", "query", "title", "category", "tags"] {
                if let Some(f) = d.fields.get(id) {
                    f.update(cx, |f, cx| f.set_value(String::new(), w, cx));
                }
            }
            d.body.update(cx, |v, cx| v.set_value(String::new(), w, cx));
        }
        let v = &d.capture;
        let p = &mut d.capture_panel;
        p.policy.refresh(&v.policies);
        if !v.prefs.ai {
            d.options.model_first = false;
            d.options.semantic = false;
            d.external = false;
        }
        d.count = v.vectors;
        self.notice = v.notice.clone();
        let incoming_prefs = (
            v.prefs.clipboard.clone(),
            v.prefs.screenshot.clone(),
            v.prefs.limit_mb.to_string(),
        );
        let prev_prefs = p.last_prefs.replace(incoming_prefs.clone());
        let switched = d.capture.switched;
        for (entry, value, prev) in [
            (
                &p.clip,
                &incoming_prefs.0,
                prev_prefs.as_ref().map(|x| &x.0),
            ),
            (
                &p.shot_key,
                &incoming_prefs.1,
                prev_prefs.as_ref().map(|x| &x.1),
            ),
            (
                &p.limit,
                &incoming_prefs.2,
                prev_prefs.as_ref().map(|x| &x.2),
            ),
        ] {
            let current = entry.read(cx).value().to_string();
            let dirty = prev.is_some_and(|old| current != *old && current != *value);
            if switched || prev.is_none() || !dirty {
                entry.update(cx, |f, cx| f.set_value(value.clone(), w, cx));
            }
        }
        if p.token != v.token {
            p.cards.retain(|a| !matches!(a, Action::Process { .. }));
            p.token = v.token;
            p.private = false;
            p.policy.once = None;
            p.category
                .update(cx, |f, cx| f.set_value(String::new(), w, cx));
            p.archive = None;
            p.pending.clear();
            p.interrupted_pending = 0;
            p.history.reset();
            // Never silently include an earlier scan in a new Explorer selection.
            let start = match v.queued {
                Some(Queued::Batch { start }) => start,
                Some(Queued::File(index)) => index,
                None => 0,
            };
            p.selected = v
                .files
                .iter()
                .enumerate()
                .skip(start)
                .filter(|(_, f)| !f.blocked && !f.duplicate)
                .map(|(i, _)| i)
                .collect();
        }
        if let Some(t) = v
            .preview
            .as_ref()
            .filter(|t| t.from_confirmation && Some(t.nonce) != p.confirmed_nonce)
        {
            p.confirmed_nonce = Some(t.nonce);
            p.category
                .update(cx, |f, cx| f.set_value(t.input.category.clone(), w, cx));
            p.private |= t.input.private;
            p.policy.once = t.input.once;
            if t.archive.is_some() {
                p.archive = t.archive
            }
        }
        p.selected
            .retain(|i| v.files.get(*i).is_some_and(|f| !f.blocked));
        p.prune_pending();
        if d.next.is_none() && matches!(v.queued, Some(Queued::Batch { .. })) {
            crate::dock::activate(w);
            if d.page == Page::Compose {
                self.alert(
                    "文件已就绪。请先处理当前表单，再到“收录与审核”核对文件。",
                    cx,
                );
            } else {
                d.next = Some(Page::Capture);
            }
            return;
        }
        let clipboard = std::mem::take(&mut p.clipboard_files);
        let single = match v.queued {
            Some(Queued::File(index)) if d.next.is_none() => Some(index),
            _ => None,
        };
        if clipboard || single.is_some() {
            let token = p.token;
            p.cards.extend(
                v.files
                    .iter()
                    .enumerate()
                    .filter(|(i, f)| {
                        (clipboard || single == Some(*i)) && !f.blocked && !f.duplicate
                    })
                    .map(|(index, _)| Action::Process {
                        token,
                        index,
                        archive: None,
                        vision: None,
                    }),
            );
            self.show_cards(cx);
            return;
        }
        // A card can lead to a second, non-floating decision. Make it reachable
        // before waiting for it to be resolved, including for a hidden window.
        if d.next.is_none()
            && v.preview.as_ref().is_some_and(|t| t.from_confirmation)
            && d.page != Page::Capture
        {
            crate::dock::activate(w);
            if d.page == Page::Compose {
                self.alert("请先处理当前表单，再到“收录与审核”确认文件。", cx);
            } else {
                d.next = Some(Page::Capture);
            }
            return;
        }
        if !p.pending.is_empty() && v.preview.is_none() {
            let token = p.token;
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(125))
                    .await;
                let _ = view.update(cx, |s, cx| {
                    if s.desk.capture.token != token {
                        return;
                    }
                    if s.busy || s.desk.page != Page::Capture {
                        let remaining = s.desk.capture_panel.pending.len();
                        s.desk.capture_panel.pending.clear();
                        s.desk.capture_panel.classify = None;
                        if remaining > 0 {
                            s.desk.capture_panel.interrupted_pending = remaining;
                            s.alert(
                                format!(
                                    "已暂停批量收录：切换页面或忙时剩余 {remaining} 项未处理，已撤销本次批量 AI 授权"
                                ),
                                cx,
                            );
                        }
                        return;
                    }
                    s.next_capture(cx)
                });
            })
            .detach()
        }
        self.refresh_after_card(cx);
    }
    fn next_capture(&mut self, cx: &mut Ctx) {
        self.desk.capture_panel.prune_pending();
        if let Some(index) = self.desk.capture_panel.pending.pop_front() {
            let action = Action::ProcessTo {
                token: self.desk.capture.token,
                index,
                archive: self.desk.capture_panel.archive,
                category: self.desk.capture_panel.batch.0.clone(),
                private: self.desk.capture_panel.batch.1,
            };
            let meta = dj_studio::capture::Metadata {
                classify: self.desk.capture_panel.classify.clone(),
                ..Default::default()
            };
            self.capture_request(Action::Confirm(Box::new(action), meta), cx)
        }
    }
    fn scan_card(&self, cx: &mut Ctx) -> Div {
        let v = &self.desk.capture;
        let p = &self.desk.capture_panel;
        let mut head_right = kb_btn_bar();
        for (i, text) in ["只选新增", "全选", "全不选"].into_iter().enumerate() {
            head_right =
                head_right.child(small(cx, format!("cs{i}"), text, false, move |s, _, cx| {
                    s.desk.capture_panel.selected = s
                        .desk
                        .capture
                        .files
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| {
                            !f.blocked
                                && match i {
                                    0 => !f.duplicate,
                                    1 => true,
                                    _ => false,
                                }
                        })
                        .map(|(j, _)| j)
                        .collect();
                    s.desk.capture_panel.prune_pending();
                    cx.notify()
                }));
        }
        head_right = head_right.child(small(cx, "drop-scan", "清空", false, |s, _, cx| {
            let p = &s.desk.capture_panel;
            let active = p.pending.len();
            let count = s.desk.capture.files.len();
            if active > 0 || count > 0 {
                let msg = if active > 0 {
                    format!("批量收录正在进行（剩余 {active} 项），确定停止并清空当前核对列表？")
                } else {
                    format!("清空当前 {count} 个待核对文件？不会删除磁盘原文件。")
                };
                s.confirm(msg, cx, |s, _, cx| {
                    s.desk.capture_panel.pending.clear();
                    s.desk.capture_panel.classify = None;
                    s.desk.capture_panel.interrupted_pending = 0;
                    s.capture_request(Action::DropScan, cx)
                });
            } else {
                s.capture_request(Action::DropScan, cx)
            }
        }));
        if p.pending.is_empty() && !v.preview.as_ref().is_some_and(|t| t.from_confirmation) {
            head_right = head_right.child(btn(
                cx,
                "process",
                format!("收录所选 ({})", p.selected.len()),
                true,
                |s, _, cx| {
                    let p = &mut s.desk.capture_panel;
                    let mut order: Vec<_> = p.selected.iter().copied().collect();
                    order.sort_unstable();
                    p.classify = None;
                    p.interrupted_pending = 0;
                    p.batch = (p.category.read(cx).value().to_string(), p.private);
                    p.pending = order.into();
                    s.next_capture(cx)
                },
            ));
            if v.prefs.ai
                && !p.private
                && !self.desk.options.private_first
                && !p.selected.is_empty()
            {
                head_right = head_right.child(small(
                    cx,
                    "classify-batch",
                    "收录并 AI 归类",
                    false,
                    |s, _, cx| {
                        let Some(m) = s.desk.ai.chat("classify") else {
                            return s.alert("请先在应用设置中配置归类模型", cx);
                        };
                        let key = dj_studio::selection(m);
                        let p = &s.desk.capture_panel;
                        let mut order: Vec<_> = p.selected.iter().copied().collect();
                        order.sort_unstable();
                        let token = p.token;
                        let prompt = format!("允许向 {} 的 {} 发送本批 {} 个文件中的普通新增或更新资料（标题、正文最多 8000 字、普通空间、分类、模板和标签）？自动采纳归类和摘要，失败保留原文待审。", m.base_url, m.model, order.len());
                        s.confirm(prompt, cx, move |s, _, cx| {
                            let p = &mut s.desk.capture_panel;
                            if p.token != token || p.private || !p.pending.is_empty()
                                || p.selected.len() != order.len()
                                || !order.iter().all(|i| p.selected.contains(i))
                            {
                                return s.alert("请重新确认预览", cx);
                            }
                            p.batch = (p.category.read(cx).value().to_string(),p.private);
                            p.classify = Some(key);
                            p.pending = order.into();
                            s.next_capture(cx)
                        });
                    },
                ));
            }
        } else if !p.pending.is_empty() {
            head_right = head_right.child(
                kit::control(
                    "cancel-scan",
                    format!("停止后续 ({})", p.pending.len()),
                    kit::Kind::Button,
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    s.desk.capture_panel.pending.clear();
                    s.desk.capture_panel.classify = None;
                    cx.notify()
                })),
            );
        }
        let copying = p.archive.unwrap_or(v.prefs.archive);
        let mut ui = card()
            .flex_none()
            .w_full()
            .gap_3()
            .child(page_header(
                row()
                    .gap_2()
                    .child(section_title("核对文件"))
                    .child(badge_tone(
                        format!(
                            "已选 {} / {} · 跳过 {}",
                            p.selected.len(),
                            v.files.len(),
                            v.skipped
                        ),
                        BadgeTone::Neutral,
                    )),
                head_right,
            ))
            .child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_3()
                    .child(segmented(
                        cx,
                        "batch-mode",
                        ["引用原文件", "归档副本"],
                        usize::from(copying),
                        |s, i, _, cx| {
                            s.desk.capture_panel.archive = Some(i == 1);
                            cx.notify()
                        },
                    ))
                    .child(hint(format!(
                        "超过 {} MiB 的文件仅保留引用",
                        v.prefs.limit_mb
                    ))),
            );

        if p.pending.is_empty() {
            ui = ui.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(kit::input(&p.category)),
                    )
                    .child(checkbox(
                        cx,
                        "batch-private",
                        if self.desk.options.private_first {
                            "默认私密"
                        } else {
                            "本批设为私密"
                        },
                        p.private || self.desk.options.private_first,
                        self.desk.options.private_first,
                        |s, next, _, cx| {
                            s.desk.capture_panel.private = next;
                            cx.notify()
                        },
                    )),
            );
        }
        let choices = [
            None,
            Some(dj_studio::processing::Recipe::Legacy),
            Some(dj_studio::processing::Recipe::Document),
        ];
        let labels = ["继承空间", "原方式", "制度文档"];
        let active = choices
            .iter()
            .position(|r| *r == p.policy.once)
            .unwrap_or(0);
        ui = ui
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .flex_wrap()
                    .child(hint("仅本次试跑"))
                    .child(select(
                        cx,
                        "capture-once",
                        labels[active],
                        labels,
                        Some(active),
                        move |s, i, _, cx| {
                            s.desk.capture_panel.policy.once = choices[i];
                            cx.notify()
                        },
                    ))
                    .child(hint("文件 100 MiB · 提取文本 512 KiB · 知识正文 2 MiB")),
            )
            .when(!p.pending.is_empty(), |el| {
                el.child(banner(
                    BadgeTone::Accent,
                    format!(
                        "正在批量收录（剩余 {} 项），切换标签页会暂停队列并撤销本次批量 AI 授权。",
                        p.pending.len()
                    ),
                ))
            })
            .when(p.pending.is_empty() && p.interrupted_pending > 0, |el| {
                el.child(banner(
                    BadgeTone::Warning,
                    format!(
                        "上次批量收录已暂停，仍有 {} 项未处理。可重新核对勾选后点击「收录所选」。",
                        p.interrupted_pending
                    ),
                ))
            })
            .child(self.preview_panel(cx, true))
            .child(card_divider());
        for (i, f) in v.files.iter().enumerate() {
            let mut r = row()
                .flex_none()
                .w_full()
                .gap_2()
                .py_1()
                .border_b_1()
                .border_color(rgb(kit::tokens().border_subtle()));
            if !f.blocked {
                let on = p.selected.contains(&i);
                r = r.child(checkbox(
                    cx,
                    format!("scan{i}"),
                    "",
                    on,
                    false,
                    move |s, next, _, cx| {
                        let select = &mut s.desk.capture_panel.selected;
                        if next {
                            select.insert(i);
                        } else {
                            select.remove(&i);
                        }
                        s.desk.capture_panel.prune_pending();
                        cx.notify()
                    },
                ));
            }
            if p.pending.is_empty() && !f.blocked {
                r = r.child(small(
                    cx,
                    format!("preview-{i}"),
                    "解析预览",
                    false,
                    move |s, _, cx| {
                        let p = &s.desk.capture_panel;
                        let action = Action::Preview {
                            token: s.desk.capture.token,
                            index: i,
                            category: p.category.read(cx).value().to_string(),
                            private: p.private,
                            settings: false,
                            once: p.policy.once,
                        };
                        s.desk.capture.preview = None;
                        s.capture_request(action, cx)
                    },
                ));
            }
            if f.image && !f.blocked {
                let category_filled = !p.category.read(cx).value().trim().is_empty();
                let disabled_reason = if !v.prefs.ai {
                    Some("已关闭知识库 AI 处理，请在「收录设置」中开启")
                } else if self.desk.options.private_first {
                    Some("已开启默认私密模式，禁止发送图片到外部模型")
                } else if p.private {
                    Some("本批已设为私密，取消私密后方可使用视觉模型收录")
                } else if category_filled {
                    Some("已填写空间/分类前缀，留空后方可使用视觉模型自动收录")
                } else {
                    None
                };
                if let Some(reason) = disabled_reason {
                    r = r.child(kit::tool(
                        cx,
                        format!("vision-file-{i}"),
                        "camera",
                        "视觉模型收录",
                        reason,
                        kit::ActionStyle::Disabled,
                        |_, _, _| {},
                    ));
                } else {
                    r = r.child(small(
                        cx,
                        format!("vision-file-{i}"),
                        "视觉模型收录",
                        false,
                        move |s, _, cx| {
                            let Some(model) = s.desk.ai.chat("vision-ingest") else {
                                return s.alert("请先在应用设置中分配图片收录模型", cx);
                            };
                            let msg = format!("将向 {} 的 {} 发送这一张图片的缩略图，并收录识别结果。请确认画面中没有密钥、隐私或受限内容。", model.base_url, model.model);
                            let op = Action::Process {
                                token: s.desk.capture.token,
                                index: i,
                                archive: s.desk.capture_panel.archive,
                                vision: Some(dj_studio::selection(model)),
                            };
                            s.confirm(msg, cx, move |s, _, cx| s.capture_request(op, cx));
                        },
                    ));
                }
            }
            ui = ui.child(
                r.child(div().flex_1().min_w_0().truncate().child(f.name.clone()))
                    .child(hint(format!(
                        "{} KiB · {}",
                        f.size.div_ceil(1024),
                        f.status
                    ))),
            )
        }
        ui
    }

    pub(crate) fn capture_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.capture;
        let p = &self.desk.capture_panel;
        let header = page_header(
            row().gap_2().child(title("收录与审核")).child(badge_tone(
                format!("待审核 {}", v.reviews),
                if v.reviews > 0 {
                    BadgeTone::Warning
                } else {
                    BadgeTone::Neutral
                },
            )),
            kb_btn_bar()
                .child(btn(
                    cx,
                    "review-list",
                    format!("进入待审核 ({})", v.reviews),
                    false,
                    |s, w, cx| {
                        s.set("query", "", w, cx);
                        s.list_notes(Filter::Review, 0, cx)
                    },
                ))
                .child(btn(
                    cx,
                    "capture-settings",
                    "收录设置",
                    false,
                    |s, w, cx| s.navigate(Page::KnowledgeSettings, w, cx),
                )),
        );
        let quick = card()
            .flex_none()
            .w_full()
            .gap_3()
            .child(section_title("快速收录"))
            .child(
                kit::toolbar()
                    .child(kit::tool(
                        cx,
                        "import-file",
                        "folder",
                        "选择文件",
                        "收录单个本地文件",
                        kit::ActionStyle::Primary,
                        |s, _, cx| {
                            s.pick(Pick::Open, cx, |s, path, _, cx| {
                                s.start_scan(vec![path], cx)
                            })
                        },
                    ))
                    .child(kit::tool(
                        cx,
                        "import-dir",
                        "folder",
                        "选择目录",
                        "扫描并预览目录内文件",
                        kit::ActionStyle::Normal,
                        |s, _, cx| {
                            s.pick(Pick::Directory, cx, |s, path, _, cx| {
                                s.start_scan(vec![path], cx)
                            })
                        },
                    ))
                    .child(kit::tool(
                        cx,
                        "paste-kb",
                        "clipboard",
                        "剪贴板",
                        "收录当前剪贴板内容",
                        kit::ActionStyle::Normal,
                        |s, _, cx| {
                            s.pull_clip(false, cx);
                        },
                    ))
                    .child(kit::tool(
                        cx,
                        "shot-kb",
                        "camera",
                        if p.shot.is_some() {
                            "取消截图"
                        } else {
                            "截图识别"
                        },
                        "截图并识别文字",
                        kit::ActionStyle::toggle(p.shot.is_some()),
                        |s, _, cx| {
                            if s.desk.capture_panel.shot.take().is_some() {
                                s.notice.clear();
                                cx.notify()
                            } else {
                                s.snip(cx)
                            }
                        },
                    ))
                    .child(kit::tool(
                        cx,
                        "manual-kb",
                        "edit",
                        "手动录入",
                        "新建一条知识库资料",
                        kit::ActionStyle::Normal,
                        |s, w, cx| s.compose(false, w, cx),
                    ))
                    .child(kit::tool(
                        cx,
                        "queued-files",
                        "refresh",
                        "检查右键队列",
                        "扫描资源管理器右键待收录文件",
                        kit::ActionStyle::Ghost,
                        |s, _, cx| s.capture_request(Action::Queue, cx),
                    )),
            )
            .child(hint(
                "右键单个文件会弹出确认卡。目录和多选文件在此核对，点击“收录所选”后进入待审核。",
            ));

        const HISTORY_FILTERS: [&str; 8] = [
            "全部记录",
            "文件",
            "剪贴板",
            "重复",
            "失败",
            "截图",
            "AI 会话",
            "连接器",
        ];
        let mut history = card().flex_none().w_full().gap_2().child(page_header(
            row()
                .gap_2()
                .child(section_title("最近收录"))
                .child(hint("24 小时内可撤销未改动的待审资料")),
            kb_btn_bar()
                .child(select(
                    cx,
                    "history-filter-select",
                    HISTORY_FILTERS[p.history_filter.min(7)],
                    HISTORY_FILTERS,
                    Some(p.history_filter.min(7)),
                    |s, i, _, cx| {
                        s.desk.capture_panel.history_filter = i;
                        s.desk.capture_panel.history.reset();
                        cx.notify()
                    },
                ))
                .child(ghost_tool(
                    cx,
                    "clear-history",
                    "trash",
                    "清空历史",
                    "仅清空文件、剪贴板和截图记录",
                    |s, _, cx| {
                        s.confirm(
                            "只清空文件、剪贴板和截图记录，保留资料以及会话与连接器中的发布版。清空后无法从此处撤销，继续？",
                            cx,
                            |s, _, cx| s.capture_request(Action::ClearHistory, cx),
                        )
                    },
                )),
        ));
        let jobs: Vec<_> = v
            .jobs
            .iter()
            .filter(|j| match p.history_filter {
                1 => j.path,
                2 => j.source == "剪贴板",
                5 => j.source == "截图",
                6 => j.source == "AI 会话",
                7 => j.source == "连接器",
                3 => j.state.contains("重复"),
                4 => j.state.starts_with("失败"),
                _ => true,
            })
            .collect();
        if jobs.is_empty() {
            history = history.child(kit::empty(
                if v.jobs.is_empty() {
                    "还没有收录记录。可从上方选择文件，或在知识库设置中开启右键菜单。"
                } else {
                    "没有符合当前筛选条件的记录"
                },
                false,
            ));
        }
        let loaded = p.history.loaded(15, jobs.len());
        for job in jobs.iter().take(loaded) {
            let key = job.id;
            let state_tone = if job.state.starts_with("失败") {
                BadgeTone::Danger
            } else if job.state.contains("重复") || job.state.contains("待审") {
                BadgeTone::Warning
            } else if job.state.contains("发布") || job.state.contains("完成") {
                BadgeTone::Success
            } else {
                BadgeTone::Neutral
            };
            let mut line = row()
                .id(format!("cap-row-{}-{key}", job.source))
                .flex_none()
                .w_full()
                .gap_2()
                .py_2()
                .border_b_1()
                .border_color(rgb(kit::tokens().border_subtle()))
                .child(hint(date(job.time)).flex_none())
                .child(badge_tone(job.source.clone(), BadgeTone::Neutral))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_weight(FontWeight::MEDIUM)
                        .child(job.title.clone()),
                )
                .child(badge_tone(job.state.clone(), state_tone));
            if let Some(id) = job.entry {
                line = line.child(small(
                    cx,
                    format!("doc{}-{key}", job.source),
                    "查看",
                    false,
                    move |s, _, cx| {
                        s.desk.return_to = Page::Capture;
                        s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx)
                    },
                ));
            }
            if job.entry.is_some() || job.path || job.undo {
                let owner = cx.weak_entity();
                let entry = job.entry;
                let has_path = job.path;
                let can_undo = job.undo;
                history = history.child(kit::row_actions(
                    line,
                    format!("cap-more-{}-{key}", job.source),
                    "更多操作",
                    move |mut menu, _, _| {
                        if let Some(id) = entry {
                            let near_owner = owner.clone();
                            menu = menu.item(kit::menu_item("比对与合并", move |_, _, cx| {
                                let _ = near_owner.update(cx, |s, cx| {
                                    if !s.busy {
                                        use dj_studio::records::{Mode, Op as R, Query};
                                        s.request(
                                            Op::Records(Box::new(R::Browse(Query {
                                                mode: Mode::Similar(id),
                                                ..Default::default()
                                            }))),
                                            Some(Page::Records),
                                            cx,
                                        )
                                    }
                                });
                            }));
                        }
                        if has_path {
                            let retry_owner = owner.clone();
                            menu = menu.item(kit::menu_item("重试", move |_, _, cx| {
                                let _ = retry_owner.update(cx, |s, cx| {
                                    if !s.busy {
                                        s.capture_request(Action::Retry(key), cx)
                                    }
                                });
                            }));
                        }
                        if can_undo {
                            let undo_owner = owner.clone();
                            menu = menu.item(kit::menu_item("撤销收录", move |_, _, cx| {
                                let _ = undo_owner.update(cx, |s, cx| {
                                    if !s.busy {
                                        s.confirm(
                                            "将新增资料移到回收站，已有资料撤销本次更新。确认撤销？",
                                            cx,
                                            move |s, _, cx| {
                                                s.capture_request(Action::Undo(key), cx)
                                            },
                                        )
                                    }
                                });
                            }));
                        }
                        menu
                    },
                ));
            } else {
                history = history.child(line);
            }
        }
        if !jobs.is_empty() {
            let total = jobs.len();
            let epoch = p.history.epoch;
            history = history.child(kit::more(
                cx,
                "capture-history",
                loaded,
                Some(total),
                self.busy,
                false,
                move |s, _, cx| {
                    if s.desk.page == Page::Capture
                        && s.desk
                            .capture_panel
                            .history
                            .advance(epoch, loaded, 15, total)
                    {
                        cx.notify()
                    }
                },
            ));
        }
        let mut container = page_container(1040.).child(header).child(quick);
        if !v.files.is_empty() {
            container = container.child(self.scan_card(cx));
        }
        col()
            .id(format!("capture-view-{}", p.history.epoch))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .p_5()
            .child(container.child(history))
    }
    fn update_capture_prefs(&mut self, change: impl FnOnce(&mut Prefs), cx: &mut Ctx) {
        let mut settings = self.desk.capture.prefs.clone();
        change(&mut settings);
        self.request(Op::Capture(Box::new(Action::Save(settings))), None, cx)
    }
    fn select_home(&mut self, mode: usize, cx: &mut Ctx) {
        if mode == 3 {
            self.confirm(
                "回到此配置的默认库？当前库仍会保留在原位置。",
                cx,
                |s, _, cx| {
                    s.request(
                        Op::Capture(Box::new(Action::Switch {
                            directory: None,
                            existing: false,
                            migrate: false,
                        })),
                        None,
                        cx,
                    )
                },
            );
            return;
        }
        self.pick(Pick::Directory, cx, move |s, path, _, cx| {
            let op = match mode {
                4 => Action::Snapshot(path.clone()),
                _ => Action::Switch {
                    directory: Some(path.clone()),
                    existing: mode == 2,
                    migrate: mode == 1,
                },
            };
            let title = [
                "在空目录中创建并切换到新库",
                "复制当前库到空目录并切换",
                "切换到已有的豆角 2.0 库",
                "",
                "将已发布的非私密资料导出为明文 Markdown",
            ][mode];
            let warning = if mode != 4
                && path.split(['/', '\\']).any(|part| {
                    [
                        "onedrive",
                        "icloud",
                        "dropbox",
                        "google drive",
                        "百度网盘",
                        "baidunetdisk",
                        "坚果云",
                        "我的坚果云",
                        "nutstore",
                        "syncthing",
                        "owncloud",
                        "nextcloud",
                        "mega",
                        "box sync",
                    ]
                    .iter()
                    .any(|s| part.to_lowercase().starts_with(s))
                }) {
                "\n检测到云同步目录。并发写入可能损坏数据库或泄露私密资料，建议改用本地目录。"
            } else {
                ""
            };
            s.confirm(
                format!("{title}？\n\n{path}\n原库会保留。{warning}"),
                cx,
                move |s, _, cx| s.request(Op::Capture(Box::new(op)), None, cx),
            )
        })
    }

    pub(super) fn capture_settings(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.capture;
        let p = &self.desk.capture_panel;
        let active = v.installed;
        let owner = cx.weak_entity();
        let custom = v.custom;
        let db_card = card()
            .flex_none()
            .w_full()
            .gap_3()
            .child(page_header(
                section_title("当前知识库"),
                kb_btn_bar()
                    .child(btn(
                        cx,
                        "kb-taxonomy",
                        "分类与模板",
                        false,
                        |s, w, cx| s.open_taxonomy(w, cx),
                    ))
                    .child(btn(cx, "kb-open", "打开目录", false, |s, _, cx| {
                        s.request(Op::Capture(Box::new(Action::OpenHome)), None, cx)
                    }))
                    .child(kit::dropdown(
                        "kb-db-actions",
                        "库操作",
                        move |mut menu, _, _| {
                            for (i, t) in [
                                "新建空库",
                                "复制并切换",
                                "打开已有库",
                                "回到默认库",
                                "导出 Markdown",
                            ]
                            .into_iter()
                            .enumerate()
                            {
                                if i == 3 && !custom {
                                    continue;
                                }
                                let owner = owner.clone();
                                menu = menu.item(kit::menu_item(t, move |_, _, cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        if !s.busy {
                                            s.select_home(i, cx)
                                        }
                                    });
                                }));
                            }
                            menu
                        },
                    )),
            ))
            .child(
                soft_box().child(
                    div()
                        .truncate()
                        .text_size(kit::font(-1.))
                        .child(v.home.clone()),
                ),
            )
            .child(hint(format!(
                "共 {} 篇 · 已发布 {} · 待审核 {} · 全文索引 {} 篇 / {} 块 · 向量约 {:.1} MiB",
                v.total,
                v.published,
                v.reviews,
                v.indexed,
                v.chunks,
                v.vector_bytes as f64 / 1048576.0
            )))
            .when(v.index_warning(), |r| {
                r.child(banner(
                    BadgeTone::Warning,
                    "接近 5 万块或 200 MiB 向量规模，搜索可能变慢，建议分库。",
                ))
            })
            .child(card_divider())
            .child(setting_row(
                "知识库 AI 处理",
                "启用后可在收录、归类和问答中按次确认调用模型",
                switch(cx, "kb-ai", v.prefs.ai, false, |s, next, _, cx| {
                    s.update_capture_prefs(|p| p.ai = next, cx)
                }),
            ))
            .child(card_divider())
            .child(setting_row(
                "暂停全文索引",
                "暂停自动增量写入，可随时恢复或手动重建",
                row()
                    .gap_2()
                    .child(small(
                        cx,
                        "kb-reindex",
                        "仅重建全文",
                        false,
                        |s, _, cx| s.request(Op::Capture(Box::new(Action::Reindex)), None, cx),
                    ))
                    .child(switch(
                        cx,
                        "kb-index",
                        v.prefs.paused,
                        false,
                        |s, next, _, cx| s.update_capture_prefs(|p| p.paused = next, cx),
                    )),
            ));

        let status_hint = [
            ("剪贴板", &v.prefs.clipboard),
            ("截图", &v.prefs.screenshot),
        ]
        .iter()
        .enumerate()
        .map(|(i, (lbl, k))| {
            format!(
                "{lbl}：{}",
                if k.trim().is_empty() {
                    "未设置"
                } else if v.registered[i] {
                    "已注册"
                } else {
                    "未注册，请更改并保存"
                }
            )
        })
        .collect::<Vec<_>>()
        .join(" · ");

        let capture_card = card()
            .flex_none()
            .w_full()
            .gap_3()
            .child(section_title("收录与快捷键"))
            .child(setting_row(
                "资源管理器右键收录",
                if active {
                    "已启用「收录到豆角知识库（2.0）」。移动程序前请先关闭。"
                } else {
                    "只更改当前用户的豆角 2.0 菜单。开启后可在「显示更多选项」中找到。"
                },
                switch(cx, "kb-shell", active, false, move |s, next, _, cx| {
                    s.update_capture_prefs(|p| p.enabled = next, cx)
                }),
            ))
            .child(card_divider())
            .child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_3()
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(160.))
                            .gap_1()
                            .child(hint("剪贴板快捷键"))
                            .child(kit::input(&p.clip)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(160.))
                            .gap_1()
                            .child(hint("截图识别快捷键"))
                            .child(kit::input(&p.shot_key)),
                    ),
            )
            .child(hint(status_hint))
            .child(card_divider())
            .child(setting_row(
                "文件保存方式",
                "超过上限的文件始终仅保留原路径引用",
                segmented(
                    cx,
                    "kb-archive-mode",
                    ["保留原路径", "归档副本"],
                    usize::from(v.prefs.archive),
                    |s, i, _, cx| s.update_capture_prefs(|p| p.archive = i == 1, cx),
                ),
            ))
            .child(setting_row(
                "归档副本上限（MiB）",
                "允许范围 1–1024",
                row()
                    .gap_2()
                    .child(div().w(px(96.)).child(kit::input(&p.limit)))
                    .child(btn(
                        cx,
                        "kb-hotkeys",
                        "保存收录设置",
                        true,
                        |s, _, cx| {
                            let p = &s.desk.capture_panel;
                            let Ok(limit) = p.limit.read(cx).value().trim().parse::<u32>() else {
                                return s.alert("请输入 1 到 1024 的整数", cx);
                            };
                            let clip = p.clip.read(cx).value().trim().to_string();
                            let shot = p.shot_key.read(cx).value().trim().to_string();
                            s.update_capture_prefs(
                                |p| {
                                    p.limit_mb = limit;
                                    p.clipboard = clip;
                                    p.screenshot = shot
                                },
                                cx,
                            )
                        },
                    )),
            ));

        col()
            .flex_none()
            .w_full()
            .gap_4()
            .child(db_card)
            .child(capture_card)
    }
}

use gpui::component::scroll::ScrollableElement as _;
