//! One transient top-level view. Only the controller can persist a decision.
use super::*;

struct ConfirmCard {
    owner: WeakEntity<Desktop>,
    fields: Option<[Entity<InputState>; 2]>,
    types: Vec<(String, String)>,
    kind: String,
    ai: Option<(String, String)>,
    classify: bool,
    title: String,
    count: usize,
    seconds: u8,
    hovered: bool,
    paused: bool,
    automatic: bool,
    done: bool,
    library: String,
    token: u64,
}

impl Desktop {
    pub(crate) fn enqueue_card(&mut self, action: Action, cx: &mut Ctx) {
        if self.desk.capture_panel.cards.len() >= 32 {
            return self.alert("确认队列已满，请先处理现有收录", cx);
        }
        self.desk.capture_panel.cards.push_back(action);
        self.show_cards(cx);
    }
    pub(super) fn show_cards(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.capture_panel;
        if p.floating || p.cards.is_empty() {
            return;
        }
        p.floating = true;
        cx.spawn(async move |owner, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            if owner
                .update(cx, |s, cx| {
                    if s.busy
                        || s.desk.next.is_some()
                        || s.desk.capture.preview.as_ref().is_some_and(|v| !v.settings)
                    {
                        return false;
                    }
                    let p = &mut s.desk.capture_panel;
                    if !p.floating {
                        return true;
                    }
                    let Some(action) = p.cards.front() else {
                        p.floating = false;
                        return true;
                    };
                    let (title, automatic) = match action {
                        Action::Text {
                            title,
                            body,
                            private,
                        } if !*private
                            && !s.desk.options.private_first
                            && !kb::sensitive(body)
                            && !kb::sensitive(title) =>
                        {
                            (short(title, 45), true)
                        }
                        Action::Text { .. } => ("私密或敏感文本 · 内容已隐藏".into(), false),
                        Action::Image(_) => ("剪贴板图片 · 保存时在本机识别".into(), false),
                        Action::Process { index, .. } => (
                            s.desk.capture.files.get(*index).map_or_else(
                                || "文件预览已失效".into(),
                                |f| short(f.name.rsplit(['\\', '/']).next().unwrap_or("文件"), 45),
                            ),
                            false,
                        ),
                        _ => return true,
                    };
                    let mut types = [
                        ("knowledge", "知识笔记"),
                        ("problem", "问题解决"),
                        ("reference", "参考资料"),
                        ("journal", "日志总结"),
                        ("idea", "想法待办"),
                    ]
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    .to_vec();
                    types.extend(s.desk.capture.templates.iter().cloned());
                    let card = ConfirmCard {
                        fields: None,
                        kind: String::new(),
                        types,
                        classify: false,
                        ai: if (automatic
                            || matches!(action, Action::Process { .. })
                                && !s.desk.options.private_first)
                            && s.desk.capture.prefs.ai
                        {
                            s.desk.ai.chat("classify").map(|m| {
                                (
                                    dj_studio::selection(m),
                                    format!("{} · {}", m.base_url, m.model),
                                )
                            })
                        } else {
                            None
                        },
                        owner: cx.weak_entity(),
                        title,
                        count: p.cards.len(),
                        automatic,
                        seconds: 12,
                        hovered: false,
                        paused: false,
                        done: false,
                        library: s.desk.capture.home.clone(),
                        token: p.token,
                    };
                    let bounds = Bounds::centered(None, size(px(535.), px(480.)), cx);
                    let task = gpui_kit::open_window(
                        WindowOptions {
                            kind: WindowKind::PopUp,
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            focus: false,
                            is_resizable: false,
                            ..Default::default()
                        },
                        cx,
                        move |w, cx| {
                            w.set_window_title("豆角 · 确认收录");
                            cx.new(|cx| card.start(w, cx))
                        },
                    );
                    cx.spawn(async move |owner, cx| {
                        if task.await.is_err() {
                            let _ = owner.update(cx, |s, cx| {
                                s.desk.capture_panel.floating = false;
                                s.desk.capture_panel.cards.clear();
                                s.alert("无法打开确认卡，请重新收录", cx);
                            });
                        }
                    })
                    .detach();
                    true
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach()
    }
}

impl ConfirmCard {
    fn start(mut self, w: &mut Window, cx: &mut Context<Self>) -> Self {
        self.fields = Some(["空间/分类（留空使用默认）", "标签，逗号分隔"].map(|text| {
            let entry = cx.new(|cx| InputState::new(w, cx).placeholder(text));
            cx.subscribe(&entry, |s, _, _: &InputEvent, cx| {
                s.paused = true;
                cx.notify()
            })
            .detach();
            entry
        }));
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |s, cx| s.finish(s.automatic && !s.paused, cx))
                .unwrap_or(true)
        });
        cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this
                .update_in(cx, |s, w, cx| {
                    if s.done {
                        return true;
                    }
                    let valid = s
                        .owner
                        .update(cx, |d, _| {
                            s.count = d.desk.capture_panel.cards.len();
                            d.desk.capture_panel.floating
                                && (s.library.is_empty() || s.library == d.desk.capture.home)
                                && s.token == d.desk.capture_panel.token
                        })
                        .unwrap_or(false);
                    if !valid {
                        s.done = true;
                        let _ = s.owner.update(cx, |d, cx| {
                            d.desk.capture_panel.floating = false;
                            d.show_cards(cx);
                        });
                        w.remove_window();
                        return true;
                    }
                    if s.automatic && !s.hovered && !s.paused {
                        s.seconds = s.seconds.saturating_sub(1);
                        if s.seconds == 0 && s.finish(true, cx) {
                            w.remove_window();
                            return true;
                        }
                    }
                    cx.notify();
                    false
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach();
        self
    }
    fn finish(&mut self, save: bool, cx: &mut Context<Self>) -> bool {
        if self.done {
            return true;
        }
        self.done = self
            .owner
            .update(cx, |d, cx| {
                if d.busy || d.desk.next.is_some() {
                    return false;
                }
                let p = &mut d.desk.capture_panel;
                p.floating = false;
                if p.token == self.token
                    && (self.library.is_empty() || self.library == d.desk.capture.home)
                {
                    let next = p.cards.pop_front();
                    if let (false, Some(Action::Process { index, .. })) = (save, &next) {
                        p.skip_confirmed_row(*index);
                    }
                    if let Some(action) = next.filter(|_| save) {
                        let [category, tags] = self.fields.as_ref().unwrap();
                        let meta = dj_studio::capture::Metadata {
                            category: category.read(cx).value().trim().to_string(),
                            tags: tags
                                .read(cx)
                                .value()
                                .split([',', '，'])
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(String::from)
                                .collect(),
                            kind: self.kind.clone(),
                            classify: self
                                .ai
                                .as_ref()
                                .filter(|_| self.classify)
                                .map(|v| v.0.clone()),
                        };
                        d.expect_card_result();
                        d.request(
                            Op::Capture(Box::new(Action::Confirm(Box::new(action), meta))),
                            None,
                            cx,
                        );
                    }
                }
                d.show_cards(cx);
                true
            })
            .unwrap_or(true);
        self.done
    }
}
impl Render for ConfirmCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = if !self.automatic {
            "需手动确认，关闭将取消此项".into()
        } else if self.paused || self.hovered {
            "倒计时暂停 · 关闭时手动暂停的项目将取消".into()
        } else {
            format!("{} 秒后或关闭时保存到待审核 · 悬停暂停", self.seconds)
        };
        let mut buttons = row().gap_3();
        for (id, name, save) in [("cancel", "跳过", false), ("save", "保存到待审核", true)]
        {
            buttons = buttons.child(kit::control(id, name, kit::button(save)).on_click(
                cx.listener(move |s, _, w, cx| {
                    if s.finish(save, cx) {
                        w.remove_window()
                    }
                }),
            ))
        }
        if self.automatic && !self.classify {
            buttons = buttons.child(
                kit::control(
                    "pause",
                    if self.paused { "继续" } else { "暂停" },
                    kit::Kind::Button,
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    s.paused = !s.paused;
                    cx.notify()
                })),
            )
        }
        let mut choices = row().flex_wrap().gap_1();
        for (i, (id, text)) in self.types.iter().enumerate() {
            let key = id.clone();
            choices = choices.child(
                kit::control(
                    format!("capture-type-{i}"),
                    text.clone(),
                    kit::Kind::Tab(self.kind == key),
                )
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.paused = true;
                    s.kind = key.clone();
                    cx.notify()
                })),
            );
        }
        let [category, tags] = self.fields.as_ref().unwrap();
        col()
            .id("capture-card")
            .size_full().font_family(dj_visual::FONT).text_size(kit::font(0.))
            .bg(rgb(kit::tokens().panel))
            .text_color(rgb(kit::tokens().text))
            .p_4()
            .gap_2()
            .on_hover(cx.listener(|s, over, _, cx| {
                s.hovered = *over;
                cx.notify()
            }))
            .overflow_y_scrollbar()
            .child(title(format!("确认收录 · 队列 {} 项", self.count)))
            .child(label(self.title.clone()))
            .child(hint(status))
            .child(buttons)
            .child(kit::input(category))
            .child(kit::input(tags))
            .child(choices)
            .when_some(self.ai.as_ref(),|r,(_,name)|r.child(
                kit::interactive(div().id("accept-ai")).p_2()
                .bg(rgb(if self.classify {kit::tokens().selected}else{kit::tokens().background}))
                .child(format!("{} 本次允许向 {name} 发送标题、正文最多 8000 字和普通分类模板及标签，自动归类并生成摘要（可能更改上述字段）",if self.classify{"☑"}else{"☐"}))
                .on_click(cx.listener(|s,_,_,cx|{s.paused=true;s.classify=!s.classify;cx.notify()}))))
    }
}

use gpui::component::scroll::ScrollableElement as _;
