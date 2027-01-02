//! One transient top-level view. Only the controller can persist a decision.
use super::*;

struct ConfirmCard {
    owner: WeakEntity<Desktop>,
    focus: FocusHandle,
    fields: Option<[Entity<InputState>; 2]>,
    types: Vec<(String, String)>,
    kind: String,
    ai: Option<(String, String)>,
    classify: bool,
    title: String,
    preview: Option<String>,
    show_preview: bool,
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
                    let (title, preview, automatic) = match action {
                        Action::Text {
                            title,
                            body,
                            private,
                        } if !*private
                            && !s.desk.options.private_first
                            && !kb::sensitive(body)
                            && !kb::sensitive(title) =>
                        {
                            let body_preview = {
                                let trimmed = body.trim();
                                (!trimmed.is_empty()).then(|| short(trimmed, 600))
                            };
                            (short(title, 45), body_preview, true)
                        }
                        Action::Text { .. } => {
                            ("私密或敏感文本 · 内容已隐藏".into(), None, false)
                        }
                        Action::Image(_) => {
                            ("剪贴板图片 · 保存时在本机识别".into(), None, false)
                        }
                        Action::Process { index, .. } => {
                            let file = s.desk.capture.files.get(*index);
                            let name = file.map_or_else(
                                || "文件预览已失效".into(),
                                |f| short(f.name.rsplit(['\\', '/']).next().unwrap_or("文件"), 45),
                            );
                            let info = file.map(|f| {
                                format!(
                                    "{}\n大小约 {} KiB · {}",
                                    f.name,
                                    f.size.div_ceil(1024),
                                    f.status
                                )
                            });
                            (name, info, false)
                        }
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
                        focus: cx.focus_handle(),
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
                        preview,
                        show_preview: false,
                        count: p.cards.len(),
                        automatic,
                        seconds: 12,
                        hovered: false,
                        paused: false,
                        done: false,
                        library: s.desk.capture.home.clone(),
                        token: p.token,
                    };
                    let card_size = size(px(436.), px(372.));
                    let bounds = popup_bounds(card_size, cx);
                    let task = gpui_kit::open_window(
                        WindowOptions {
                            kind: WindowKind::PopUp,
                            window_bounds: Some(WindowBounds::Windowed(bounds)),
                            focus: false,
                            is_resizable: true,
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

fn popup_bounds(card_size: gpui::Size<Pixels>, cx: &App) -> Bounds<Pixels> {
    let Some(display) = cx.primary_display() else {
        return Bounds::centered(None, card_size, cx);
    };
    let area = display.bounds();
    let margin_r = px(16.);
    let margin_b = px(64.);
    let x = (area.origin.x + area.size.width - card_size.width - margin_r).max(area.origin.x);
    let y = (area.origin.y + area.size.height - card_size.height - margin_b).max(area.origin.y);
    Bounds::new(point(x, y), card_size)
}

impl ConfirmCard {
    fn start(mut self, w: &mut Window, cx: &mut Context<Self>) -> Self {
        self.focus = cx.focus_handle();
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
        // OS close (× / Alt+F4) must always cancel rather than auto-saving.
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |s, cx| s.finish(false, cx))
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
    fn skip_all(&mut self, cx: &mut Context<Self>) -> bool {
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
                    while let Some(next) = p.cards.pop_front() {
                        if let Action::Process { index, .. } = next {
                            p.skip_confirmed_row(index);
                        }
                    }
                }
                cx.notify();
                true
            })
            .unwrap_or(true);
        self.done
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
        use gpui::component::{
            button::{Button, ButtonVariants as _},
            menu::{DropdownMenu, PopupMenuItem},
        };
        let t = kit::tokens();
        let status = if !self.automatic {
            "需手动确认 · 关闭或 Esc 跳过 · Ctrl+Enter 保存".into()
        } else if self.paused || self.hovered {
            "倒计时暂停 · 关闭或 Esc 跳过 · Ctrl+Enter 保存".into()
        } else {
            format!("{} 秒后自动保存到待审核 · 悬停/Space 暂停 · 关闭/Esc 跳过", self.seconds)
        };
        let mut buttons = row().flex_wrap().gap_2();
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
        if self.count > 1 {
            buttons = buttons.child(
                kit::control("cancel-all", "全部跳过", kit::Kind::Button).on_click(
                    cx.listener(|s, _, w, cx| {
                        if s.skip_all(cx) {
                            w.remove_window()
                        }
                    }),
                ),
            );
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
        let mut type_items: Vec<(String, String)> = vec![(String::new(), "默认类型".into())];
        type_items.extend(self.types.iter().cloned());
        let active_type = type_items.iter().position(|(id, _)| *id == self.kind);
        let type_label = active_type
            .and_then(|i| type_items.get(i))
            .map(|(_, text)| text.clone())
            .unwrap_or_else(|| "默认类型".into());
        let weak_type = cx.weak_entity();
        let type_select = row()
            .gap_2()
            .child(hint("类型"))
            .child(
                Button::new("capture-type-select")
                    .outline()
                    .compact()
                    .cursor_pointer()
                    .h(kit::height(-8))
                    .min_w(px(150.))
                    .px(kit::space(1.25))
                    .child(
                        row()
                            .w_full()
                            .justify_between()
                            .gap(kit::space(1.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(kit::font(-1.))
                                    .text_color(rgb(t.text))
                                    .child(type_label),
                            )
                            .child(kit::glyph("chevron-down", t.muted, 14.)),
                    )
                    .dropdown_menu(move |mut menu, _, _| {
                        for (i, (id, text)) in type_items.iter().enumerate() {
                            let weak = weak_type.clone();
                            let key = id.clone();
                            menu = menu.item(
                                PopupMenuItem::new(text.clone())
                                    .checked(active_type == Some(i))
                                    .on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |s, cx| {
                                            s.paused = true;
                                            s.kind = key.clone();
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            );
        let preview_section = self.preview.as_ref().map(|body| {
            let expanded = self.show_preview;
            let mut box_el = col().w_full().gap_1().child(
                kit::control(
                    "capture-preview-toggle",
                    if expanded { "收起正文预览" } else { "展开正文预览" },
                    kit::Kind::Tab(expanded),
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    s.paused = true;
                    s.show_preview = !s.show_preview;
                    cx.notify();
                })),
            );
            if expanded {
                box_el = box_el.child(
                    div()
                        .w_full()
                        .max_h(px(110.))
                        .overflow_y_scrollbar()
                        .p_2()
                        .rounded(kit::radius())
                        .border_1()
                        .border_color(rgb(t.border_subtle()))
                        .bg(rgb(t.background))
                        .text_size(kit::font(-1.))
                        .text_color(rgb(t.text))
                        .child(body.clone()),
                );
            }
            box_el
        });
        let [category, tags] = self.fields.as_ref().unwrap();
        col()
            .id("capture-card")
            .track_focus(&self.focus)
            .size_full()
            .font_family(dj_visual::FONT)
            .text_size(kit::font(0.))
            .bg(rgb(t.panel))
            .text_color(rgb(t.text))
            .p_4()
            .gap_2()
            .on_hover(cx.listener(|s, over, _, cx| {
                s.hovered = *over;
                cx.notify()
            }))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let key = e.keystroke.key.as_str();
                let mods = &e.keystroke.modifiers;
                if key == "escape" {
                    if s.finish(false, cx) {
                        w.remove_window();
                    }
                    cx.stop_propagation();
                } else if key == "enter" && mods.control {
                    if s.finish(true, cx) {
                        w.remove_window();
                    }
                    cx.stop_propagation();
                } else if key == "space" && !mods.control && !mods.alt && !mods.shift {
                    let editing = s.fields.as_ref().is_some_and(|fs| {
                        fs.iter()
                            .any(|f| f.read(cx).focus_handle(cx).is_focused(w))
                    });
                    if !editing && s.automatic && !s.classify {
                        s.paused = !s.paused;
                        cx.notify();
                        cx.stop_propagation();
                    }
                }
            }))
            .overflow_y_scrollbar()
            .child(
                row()
                    .w_full()
                    .justify_between()
                    .gap_2()
                    .child(title(format!("确认收录 · 队列 {} 项", self.count)))
                    .child(badge_tone(
                        if self.automatic { "自动倒计时" } else { "需手动确认" },
                        if self.automatic {
                            BadgeTone::Accent
                        } else {
                            BadgeTone::Warning
                        },
                    )),
            )
            .child(label(self.title.clone()))
            .child(hint(status))
            .when_some(preview_section, |r, el| r.child(el))
            .child(buttons)
            .child(kit::input(category))
            .child(kit::input(tags))
            .child(type_select)
            .when_some(self.ai.as_ref(), |r, (_, name)| {
                let checked = self.classify;
                let indicator = row()
                    .flex_none()
                    .justify_center()
                    .size(px(18.))
                    .mt(px(2.))
                    .rounded(px((t.radius / 2).clamp(3, 5) as f32))
                    .border_1()
                    .bg(rgb(if checked { t.button } else { t.panel }))
                    .border_color(rgb(if checked { t.button } else { t.border }))
                    .when(checked, |d| {
                        d.child(kit::glyph("check", t.on_button, 12.))
                    });
                r.child(
                    kit::interactive(
                        div()
                            .id("accept-ai")
                            .flex()
                            .items_start()
                            .gap(kit::space(1.))
                            .p_2()
                            .rounded(kit::radius())
                            .border_1()
                            .border_color(rgb(if checked { t.focus } else { t.border_subtle() }))
                            .bg(rgb(if checked { t.selected } else { t.background })),
                    )
                    .child(indicator)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(kit::font(-1.))
                            .child(format!(
                                "本次允许向 {name} 发送标题、正文最多 8000 字和普通分类模板及标签，自动归类并生成摘要（可能更改上述字段）"
                            )),
                    )
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.paused = true;
                        s.classify = !s.classify;
                        cx.notify()
                    })),
                )
            })
    }
}

use gpui::component::scroll::ScrollableElement as _;
