use super::*;
use gpui_kit::base::input::{Redo, Undo};

impl Desktop {
    pub(in super::super) fn composing_markdown(&self, cx: &App) -> bool {
        self.desk.doc.is_some()
            && if self.desk.mode == Mode::Instant {
                self.desk.inline.read(cx).is_composing()
            } else {
                self.desk.editor.read(cx).is_composing()
            }
    }
    pub(in super::super) fn init_editor(&mut self, w: &mut Window, cx: &mut Ctx) {
        cx.observe_window_activation(w, |s, w, cx| {
            if w.is_window_active()
                && !s.busy
                && !s.composing_markdown(cx)
                && s.desk.page == Page::Editor
            {
                if let Some(d) = &s.desk.doc {
                    s.request(
                        Op::Files(F::Probe {
                            path: d.path.clone(),
                            version: d.version.clone(),
                        }),
                        None,
                        cx,
                    )
                } else {
                    s.request(Op::Settings, None, cx)
                }
            }
        })
        .detach();
        cx.subscribe_in(&self.desk.inline, w, |s, field, e: &InputEvent, w, cx| {
            if !matches!(e, InputEvent::Change) || s.desk.mode != Mode::Instant {
                return;
            }
            let value = field.read(cx).value().to_string();
            let range = s.desk.inline_range.clone();
            let current = s.text(cx);
            if current.get(range.clone()).is_none_or(|old| old == value) {
                return;
            }
            let end = range.start + value.len();
            s.desk.editor.update(cx, |f, cx| {
                f.set_selected_range(range, cx);
                f.replace(value, w, cx);
            });
            s.desk.inline_range.end = end;
            cx.notify();
        })
        .detach();
    }
    pub(in super::super) fn load_external(
        &mut self,
        mut d: fs::Document,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let path = d.path.clone();
        d.draft = None;
        self.fill_editor(d, None, w, cx);
        self.dispatch(Op::Files(F::DiscardDraft { path }), cx)
    }
    pub(super) fn md_selection(&self, cx: &App) -> std::ops::Range<usize> {
        if self.desk.mode == Mode::Instant {
            let r = self.desk.inline.read(cx).selected_range();
            let base = self.desk.inline_range.start;
            base + r.start..base + r.end
        } else {
            self.desk.editor.read(cx).selected_range()
        }
    }
    // GPUI clears both history stacks when set_readonly(true) is rendered.
    // Keep the live editor during saves and normal background drafts. For
    // operations that can replace a document, temporarily show inert text
    // without changing the editor entity (also covers activation probes).
    pub(super) fn writing_input(&self, inline: bool, cx: &App) -> AnyElement {
        let field = if inline {
            &self.desk.inline
        } else {
            &self.desk.editor
        };
        let locked = self.busy
            && !self.desk.saving_document
            && (self.desk.drafting.is_none() || self.desk.finish || self.desk.after.is_some());
        if locked {
            let value = field.read(cx).value().to_string();
            return div()
                .overflow_hidden()
                .min_w_0()
                .p_2()
                .when(inline, |d| d.h(px(96.)))
                .when(!inline, |d| d.h(relative(1.)))
                .child(value[..value.floor_char_boundary(8192)].to_owned())
                .into_any_element();
        }
        if inline {
            kit::textarea(field).h(px(96.)).into_any_element()
        } else {
            kit::textarea(field).h(relative(1.)).into_any_element()
        }
    }

    pub(super) fn undo_edit(&mut self, redo: bool, w: &mut Window, cx: &mut Ctx) {
        let field = if self.desk.mode == Mode::Instant {
            &self.desk.inline
        } else {
            &self.desk.editor
        };
        field.update(cx, |f, cx| f.focus(w, cx));
        if redo {
            w.dispatch_action(Box::new(Redo), cx)
        } else {
            w.dispatch_action(Box::new(Undo), cx)
        }
    }
    pub(super) fn propose_selection(&mut self, cx: &mut Ctx) {
        let value = self.text(cx);
        let Some(selected) = value
            .get(self.md_selection(cx))
            .filter(|v| !v.trim().is_empty())
        else {
            self.alert("请先选中要收录的文字", cx);
            return;
        };
        let text = selected.to_owned();
        let title = format!("{} · 摘录", name(&self.desk.doc.as_ref().unwrap().path));
        self.confirm(
            format!("仅将所选的 {} 个字符送入知识库待审？", text.chars().count()),
            cx,
            move |s, _, cx| s.request(Op::Propose { title, text }, None, cx),
        )
    }
    pub(super) fn activate_line(&mut self, offset: usize, w: &mut Window, cx: &mut Ctx) {
        let value = self.text(cx);
        let at = value.floor_char_boundary(offset);
        let start = value[..at].rfind('\n').map_or(0, |p| p + 1);
        let end = value[at..].find('\n').map_or(value.len(), |n| n + at);
        let line = value[start..end].trim_end_matches('\r');
        self.desk.inline_range = start..start + line.len();
        self.desk
            .inline_scroll
            .scroll_to_item(value[..start].rmatch_indices('\n').take(101).count());
        let pos = (at - start).min(line.len());
        self.desk.inline.update(cx, |f, cx| {
            f.set_value(line.to_owned(), w, cx);
            f.set_selected_range(pos..pos, cx);
            f.focus(w, cx);
        });
        cx.notify()
    }
    pub(super) fn inline_view(&self, text: &str, cx: &mut Ctx) -> impl IntoElement {
        let active = &self.desk.inline_range;
        let mut list = col()
            .flex_1()
            .min_w_0()
            .id("inline-preview")
            .track_scroll(&self.desk.inline_scroll).vertical_scrollbar(&self.desk.inline_scroll)
            .overflow_y_scroll()
            .gap_2()
            .px_3();
        // Bound the rows allocated per keystroke even in a 512 KiB file
        // containing only newlines. The active edit may span pasted lines.
        let mut prior = text[..active.start].rmatch_indices('\n').skip(100);
        let first = prior.next().map_or(0, |(at, _)| at + 1);
        if first > 0 {
            let prev = prior.next().map_or(0, |(at, _)| at + 1);
            list = list.child(small(cx, "earlier", "上一段", false, move |s, w, cx| {
                s.activate_line(prev, w, cx)
            }))
        }
        let mut i = first;
        let mut after = 0;
        while i <= text.len() {
            let end = if i == active.start {
                active.end
            } else {
                text[i..].find('\n').map_or(text.len(), |n| i + n)
            };
            let line = text[i..end].trim_end_matches('\r');
            if i > active.start {
                after += 1;
                if after > 100 {
                    list = list.child(small(cx, "later", "下一段", false, move |s, w, cx| {
                        s.activate_line(i, w, cx)
                    }));
                    break;
                }
            }
            if i == active.start {
                list = list.child(self.writing_input(true, cx));
            } else {
                let mut entry = div()
                    .id(("line", i))
                    .min_h(px(22.))
                    .min_w_0()
                    .flex_none()
                    .cursor_text()
                    .on_click(cx.listener(move |s, _, w, cx| {
                        if !s.busy {
                            s.activate_line(i, w, cx)
                        }
                    }));
                if !line.trim().is_empty() {
                    entry = entry.child(md::render_preview(line))
                }
                list = list.child(entry);
            }
            if end >= text.len() {
                break;
            }
            i = end
                + if text[end..].starts_with("\r\n") {
                    2
                } else {
                    1
                };
        }
        list
    }
}

use gpui::component::scroll::ScrollableElement as _;
