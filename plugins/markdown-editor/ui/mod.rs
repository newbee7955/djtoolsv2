use super::{layout::*, *};
use dj_markdown::{self as md, Command as Format};
mod documents;
mod interaction;
mod versions;
impl Desktop {
    pub(super) fn load_doc(&mut self, mut d: fs::Document, w: &mut Window, cx: &mut Ctx) {
        // A successful save must not reset selection, scroll or native undo history.
        if self.desk.saving_document
            && self.desk.doc.as_ref().is_some_and(|old| old.path == d.path)
            && d.draft.is_none()
        {
            // The editor remains live during disk I/O. Never overwrite typing
            // or an undo that happened after the submitted revision.
            self.desk.saving_document = false;
            self.desk.dirty = self.text(cx) != d.text;
            self.desk.doc = Some(d);
            self.desk.drafted = 0;
            if self.desk.dirty {
                self.notice = "已保存上一版，当前仍有新修改".into();
            } else {
                self.desk.revision += 1;
                self.notice = "已保存".into();
            }
            return;
        }
        if let Some(r) = d.draft.take().filter(|r| r.text != d.text) {
            self.ask_user(
                "发现尚未写入原文件的本地草稿。恢复到编辑器？选择“取消”将显示当前文件。",
                cx,
                move |s, yes, w, cx| {
                    s.fill_editor(d, yes.then_some(r), w, cx);
                },
            );
            return;
        }
        self.fill_editor(d, None, w, cx);
    }
    fn fill_editor(
        &mut self,
        mut d: fs::Document,
        draft: Option<fs::Draft>,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let recovery = draft.is_some();
        let content = if let Some(r) = draft {
            d.version = r.version;
            r.text
        } else {
            d.text.clone()
        };
        // A new or renamed file may no longer match the previous listing filter.
        let filter = self.val("files", cx).trim().to_lowercase();
        if !filter.is_empty() && !name(&d.path).to_lowercase().contains(&filter) {
            self.set("files", "", w, cx);
            self.desk
                .document_scroll
                .scroll_to_item(0, ScrollStrategy::Top);
        }
        self.set("path", &d.path, w, cx);
        self.set("version-name", "", w, cx);
        self.desk.autosave = false;
        self.desk.ignored_version.clear();
        if self.desk.mode == Mode::Instant {
            self.desk.mode = Mode::Split;
        }
        self.desk.doc = Some(d);
        self.desk.revision += 1;
        self.desk.drafted = 0;
        self.desk.drafting = None;
        self.desk.page = Page::Editor;
        self.desk.next = None;
        self.desk.op = None;
        self.desk.dirty = recovery;
        self.desk.checked.clear();
        self.desk.history.clear();
        self.desk.pane = Pane::Write;
        self.desk.editor.update(cx, |s, cx| {
            s.set_value(content, w, cx);
            s.set_selected_range(0..0, cx);
            s.focus(w, cx)
        });
        if recovery {
            self.notice = "已恢复草稿，请核对后保存。若源文件已变更，请另存副本。".into();
        }
    }
    pub(super) fn draft(&mut self, cx: &mut Ctx) {
        let Some(doc) = &self.desk.doc else { return };
        if self.busy || self.composing_markdown(cx) {
            return;
        }
        let path = doc.path.clone();
        let cmd = if self.desk.dirty {
            let text = self.text(cx);
            if text.len() > fs::MAX_TEXT_BYTES {
                self.failed(
                    "超过 512 KiB，无法保存草稿。可另存副本（上限 2 MiB）或缩短正文".into(),
                    cx,
                );
                return;
            }
            F::Draft {
                path,
                version: doc.version.clone(),
                text,
            }
        } else {
            if self.desk.drafted == 0 {
                return;
            }
            F::DiscardDraft { path }
        };
        self.desk.drafting = Some(self.desk.revision);
        self.dispatch(Op::Files(cmd), cx);
    }
    pub(super) fn save(&mut self, cx: &mut Ctx) {
        let Some(d) = &self.desk.doc else { return };
        if d.read_only {
            self.save_copy(false, cx);
            return;
        }
        if !self.desk.dirty {
            self.notice = "文件已是最新内容".into();
            cx.notify();
            return;
        }
        self.request(
            Op::Files(F::Save {
                path: d.path.clone(),
                version: d.version.clone(),
                text: self.text(cx),
            }),
            None,
            cx,
        )
    }
    fn save_copy(&mut self, html: bool, cx: &mut Ctx) {
        let text = self.text(cx);
        let text = if html { md::export_html(&text) } else { text };
        self.pick(
            Pick::Save(if html { "html".into() } else { "md".into() }),
            cx,
            move |s, target, _, cx| s.request(Op::SaveAs { target, text }, None, cx),
        )
    }
    pub(super) fn markup(&mut self, fmt: Format, w: &mut Window, cx: &mut Ctx) {
        if self.busy || self.composing_markdown(cx) || self.desk.mode == Mode::Preview {
            return;
        }
        let text = self.text(cx);
        let range = self.md_selection(cx);
        let change = md::edit(&text, range, fmt);
        self.replace_buffer(change.text, change.selection, w, cx)
    }
    fn replace_buffer(
        &mut self,
        value: String,
        selection: std::ops::Range<usize>,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        if value.len() > fs::MAX_TEXT_BYTES {
            self.alert("内容超过 512 KiB，无法修改", cx);
            return;
        }
        let len = self.text(cx).len();
        self.desk.editor.update(cx, |f, cx| {
            f.focus(w, cx);
            f.set_selected_range(0..len, cx);
            f.replace(value, w, cx);
            f.set_selected_range(selection.clone(), cx)
        });
        if self.desk.mode == Mode::Instant {
            self.activate_line(selection.start, w, cx);
        }
    }
    pub(super) fn find(&mut self, w: &mut Window, cx: &mut Ctx) {
        let value = self.text(cx);
        let range = self.desk.editor.read(cx).selected_range();
        if let Some(found) = md::find_next(&value, &self.val("find", cx), range.end) {
            self.desk.editor.update(cx, |f, cx| {
                f.focus(w, cx);
                f.set_selected_range(found, cx)
            });
            self.notice.clear();
            cx.notify()
        } else {
            self.alert("未找到匹配的文字", cx)
        }
    }
    fn history(&mut self, op: F, cx: &mut Ctx) {
        self.request(Op::Files(op), Some(Page::Editor), cx)
    }
    fn format_group(
        &self,
        cx: &Ctx,
        id: &'static str,
        label: &'static str,
        items: &'static [(&'static str, Format)],
    ) -> impl IntoElement {
        let owner = cx.weak_entity();
        kit::dropdown(id, label, move |mut menu, _, _| {
            for &(name, fmt) in items {
                let owner = owner.clone();
                menu = menu.item(kit::menu_item(name, move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if !s.busy {
                            s.markup(fmt, w, cx)
                        }
                    });
                }));
            }
            menu
        })
    }
    fn formats(&self, cx: &mut Ctx) -> impl IntoElement {
        use Format::*;
        let mut bar = kit::group()
            .child(small(cx, "undo", "撤销", false, |s, w, cx| {
                s.undo_edit(false, w, cx)
            }))
            .child(small(cx, "redo", "重做", false, |s, w, cx| {
                s.undo_edit(true, w, cx)
            }));
        if self.desk.pane == Pane::Table {
            for (i, (label, f)) in [
                ("插入表格", Table),
                ("上方插行", RowAbove),
                ("下方插行", RowBelow),
                ("删除行", DeleteRow),
                ("左侧插列", ColumnLeft),
                ("右侧插列", ColumnRight),
                ("删除列", DeleteColumn),
            ]
            .into_iter()
            .enumerate()
            {
                bar = bar.child(small(
                    cx,
                    format!("table-{i}"),
                    label,
                    false,
                    move |s, w, cx| s.markup(f, w, cx),
                ));
            }
            return bar;
        }
        bar = bar.child(self.format_group(
            cx,
            "titles",
            "标题",
            &[
                ("一级标题", Heading(1)),
                ("二级标题", Heading(2)),
                ("三级标题", Heading(3)),
                ("四级标题", Heading(4)),
                ("五级标题", Heading(5)),
                ("六级标题", Heading(6)),
            ],
        ));
        for (i, (label, f)) in [
            ("加粗", Bold),
            ("斜体", Italic),
            ("删除线", Strike),
            ("引用", Quote),
            ("链接", Link),
        ]
        .into_iter()
        .enumerate()
        {
            bar = bar.child(small(
                cx,
                format!("fmt{i}"),
                label,
                false,
                move |s, w, cx| s.markup(f, w, cx),
            ));
        }
        bar.child(self.format_group(
            cx,
            "lists",
            "列表与缩进",
            &[
                ("无序列表", Bullet),
                ("有序列表", Ordered),
                ("待办事项", Task),
                ("缩进", Indent),
                ("反缩进", Outdent),
            ],
        ))
        .child(self.format_group(
            cx,
            "insert",
            "插入",
            &[
                ("图片", Image),
                ("表格", Table),
                ("行内代码", InlineCode),
                ("代码块", CodeBlock),
                ("分隔线", Rule),
                ("公式", MathBlock),
                ("图表", Mermaid),
                ("块前插入", InsertBefore),
                ("块后插入", InsertAfter),
            ],
        ))
    }

    fn editor_actions(&self, cx: &Ctx) -> impl IntoElement {
        let owner = cx.weak_entity();
        let auto = self.desk.autosave;
        let readonly = self.desk.doc.as_ref().is_none_or(|d| d.read_only);
        kit::dropdown("editor-actions", "更多", move |menu, _, _| {
            let item = |caption: &'static str, action: fn(&mut Desktop, &mut Window, &mut Ctx)| {
                let owner = owner.clone();
                kit::menu_item(caption, move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| {
                        if !s.busy && s.desk.doc.is_some() {
                            action(s, w, cx)
                        }
                    });
                })
            };
            menu.item(item("打开文件    Ctrl+O", |s, _, cx| {
                s.open_external_document(cx)
            }))
            .item(
                item(
                    if auto {
                        "关闭自动保存"
                    } else {
                        "开启自动保存"
                    },
                    |s, _, cx| {
                        s.desk.autosave = !s.desk.autosave;
                        if s.desk.autosave && s.desk.dirty {
                            s.save(cx)
                        }
                        cx.notify()
                    },
                )
                .disabled(readonly),
            )
            .item(item("另存为…", |s, _, cx| {
                if s.text(cx).len() > fs::MAX_TEXT_BYTES {
                    s.save_copy(false, cx);
                    return;
                }
                s.pick(Pick::Save("md".into()), cx, |s, path, _, cx| {
                    s.confirm(
                        "创建新文件并切换至其所在目录继续编辑？将授权读写该目录，原文件保持不变。",
                        cx,
                        move |s, _, cx| {
                            s.request(
                                Op::OpenExternal {
                                    path,
                                    write: true,
                                    new_text: Some(s.text(cx)),
                                },
                                None,
                                cx,
                            )
                        },
                    )
                })
            }))
            .item(item("导出 Markdown", |s, _, cx| s.save_copy(false, cx)))
            .item(item("导出 HTML", |s, _, cx| s.save_copy(true, cx)))
            .separator()
            .item(item("复制全文", |s, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(s.text(cx)));
                s.notice = "已复制 Markdown 全文".into();
                cx.notify()
            }))
            .item(item("收录选区", |s, _, cx| s.propose_selection(cx)))
            .item(item("收录全文", |s, _, cx| {
                if let Some(doc) = &s.desk.doc {
                    let title = name(&doc.path);
                    let text = s.text(cx);
                    s.confirm(
                        "将当前编辑器中的正文作为待审资料送入知识库？此操作不会覆盖原文件。",
                        cx,
                        move |s, _, cx| {
                            s.desk.return_to = Page::Editor;
                            s.request(Op::Propose { title, text }, Some(Page::Article), cx)
                        },
                    )
                }
            }))
            .separator()
            .item(item("切换全屏", |_, w, _| w.toggle_fullscreen()))
        })
    }
    pub(super) fn editor_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let Some(d) = &self.desk.doc else {
            return stack().p_4().child(self.documents(cx));
        };
        let path = d.path.clone();
        let dirty = self.desk.dirty;
        let mode = self.desk.mode;
        let state = if d.read_only {
            "原文件只读"
        } else if dirty {
            "未写入原文件"
        } else {
            "已保存"
        };
        let text = self.text(cx);
        let stats = md::stats(&text);
        let tip = if d.read_only {
            path.clone()
        } else {
            format!("{path} · 点击重命名")
        };
        let mut top = row()
            .flex_wrap()
            .flex_none()
            .child(
                div()
                    .id("document-name")
                    .flex_1()
                    .min_w(px(85.))
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(kit::font(3.))
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .when(!d.read_only, |v| {
                        v.cursor_pointer()
                            .tab_index(0)
                            .focus_visible(|d| {
                                d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                            })
                            .on_click(cx.listener(|s, _, w, cx| {
                                if !s.busy {
                                    s.begin_document_name(Name::Move, w, cx)
                                }
                            }))
                    })
                    .child(name(&path)),
            )
            .child(badge(if !dirty && self.desk.autosave {
                "自动保存已开启"
            } else {
                state
            }));
        for (i, (m, t)) in [
            (Mode::Source, "源码"),
            (Mode::Instant, "即时"),
            (Mode::Split, "双栏"),
            (Mode::Preview, "预览"),
        ]
        .into_iter()
        .enumerate()
        {
            top = top.child(small(
                cx,
                format!("mode{i}"),
                t,
                m == mode,
                move |s, w, cx| {
                    let range = s.md_selection(cx);
                    s.desk.mode = m;
                    if m == Mode::Instant {
                        s.activate_line(range.start, w, cx)
                    } else {
                        s.desk
                            .editor
                            .update(cx, |f, cx| f.set_selected_range(range, cx))
                    }
                    cx.notify()
                },
            ))
        }
        top = top.child(self.editor_actions(cx));
        if !d.read_only {
            top = top.child(btn(cx, "save", "保存", true, |s, _, cx| s.save(cx)))
        }
        let mut tools = row().gap_1().flex_wrap();
        for (i, (p, l)) in [
            (Pane::Documents, "文档"),
            (Pane::Write, "写作"),
            (Pane::Table, "表格"),
            (Pane::Find, "查找替换"),
            (Pane::Outline, "大纲"),
            (Pane::Check, "文档检查"),
            (Pane::Versions, "版本历史"),
        ]
        .into_iter()
        .enumerate()
        {
            let file = path.clone();
            tools = tools.child(small(
                cx,
                format!("pane{i}"),
                l,
                self.desk.pane == p,
                move |s, w, cx| {
                    s.desk.op = None;
                    if p == Pane::Documents && s.desk.pane == Pane::Documents {
                        s.close_document_panel(w, cx);
                    } else if p == Pane::Documents {
                        s.desk.pane = p;
                        cx.notify()
                    } else if p == Pane::Versions {
                        s.history(F::History { path: file.clone() }, cx)
                    } else if p == Pane::Check {
                        s.request(Op::Check(s.text(cx)), None, cx)
                    } else {
                        s.desk.pane = p;
                        if p == Pane::Find {
                            s.desk.fields["find"].update(cx, |f, cx| f.focus(w, cx));
                        }
                        if matches!(p, Pane::Find | Pane::Outline)
                            && matches!(s.desk.mode, Mode::Preview | Mode::Instant)
                        {
                            s.desk.mode = Mode::Split
                        }
                        cx.notify()
                    }
                },
            ))
        }
        let summary = format!(
            "{} 字词 · {} 字符 · {} 行 · 约 {} 分钟",
            stats.words, stats.chars, stats.lines, stats.minutes
        );
        tools = tools.child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_right()
                .id("md-stats")
                .tooltip(move |w, cx| {
                    gpui::component::tooltip::Tooltip::new(summary.clone()).build(w, cx)
                })
                .child(hint(format!("{} 字符 · {} 行", stats.chars, stats.lines))),
        );
        let mut page = stack().gap(kit::space(1.)).p_3().child(top).child(tools);
        match self.desk.pane {
            Pane::Write | Pane::Table if mode != Mode::Preview => {
                page = page.child(self.formats(cx))
            }
            Pane::Find => {
                page = page.child(
                    row()
                        .child(div().flex_1().child(self.field("find")))
                        .child(div().flex_1().child(self.field("replace")))
                        .child(btn(cx, "next", "下一个", false, |s, w, cx| {
                            s.find(w, cx)
                        }))
                        .child(btn(cx, "replace-all", "全部替换", false, |s, w, cx| {
                            let (t, n) = md::replace_all(
                                &s.text(cx),
                                &s.val("find", cx),
                                &s.val("replace", cx),
                            );
                            if n > 0 {
                                s.replace_buffer(t, 0..0, w, cx)
                            } else {
                                s.alert("未找到可替换文字", cx)
                            }
                        })),
                );
            }
            Pane::Check => {
                page = page.child(
                    col()
                        .max_h(px(94.))
                        .id("checked")
                        .overflow_y_scrollbar()
                        .child(label(self.desk.checked.clone())),
                );
            }
            _ => {}
        }
        let mut area = div().flex().gap_3().flex_1().min_h_0().min_w_0();
        if self.desk.pane == Pane::Documents {
            area = area.child(
                col()
                    .w(px(282.))
                    .max_w(relative(0.44))
                    .flex_none()
                    .child(self.documents(cx)),
            );
        }
        if self.desk.pane == Pane::Outline {
            let mut list = col()
                .id("outline")
                .overflow_y_scrollbar()
                .w(px(178.))
                .flex_none();
            for (i, h) in md::outline(&text).into_iter().take(250).enumerate() {
                let offset = h.offset;
                list = list.child(small(
                    cx,
                    format!("anchor{i}"),
                    format!("{} {}", h.line, short(&h.title, 12)),
                    false,
                    move |s, w, cx| {
                        if s.desk.mode == Mode::Preview {
                            s.desk.mode = Mode::Split
                        }
                        s.desk.editor.update(cx, |f, cx| {
                            f.focus(w, cx);
                            f.set_selected_range(offset..offset, cx)
                        });
                        cx.notify()
                    },
                ))
            }
            area = area.child(list);
        }
        let mut left = None;
        if mode == Mode::Instant {
            left = Some(self.inline_view(&text, cx).into_any_element());
        } else if mode != Mode::Preview {
            left = Some(
                stack()
                    .min_w_0()
                    .child(self.writing_input(false, cx))
                    .into_any_element(),
            );
        }
        let right = if self.desk.pane == Pane::Versions {
            Some(
                stack()
                    .child(self.version_controls(d, cx))
                    .child(
                        stack().child(
                            kit::textarea(&self.desk.diff)
                                .readonly(true)
                                .h(relative(1.)),
                        ),
                    )
                    .into_any_element(),
            )
        } else if matches!(mode, Mode::Split | Mode::Preview) {
            Some(
                col()
                    .flex_1()
                    .id("preview")
                    .overflow_y_scrollbar()
                    .border_1()
                    .border_color(rgb(kit::tokens().border))
                    .rounded(kit::radius())
                    .bg(rgb(kit::tokens().panel))
                    .px_5()
                    .py_3()
                    .child(md::render_preview(&text))
                    .into_any_element(),
            )
        } else {
            None
        };
        area = match (left, right) {
            (Some(l), Some(r)) => {
                area.child(col().flex_1().child(kit::split("markdown-split", l, r)))
            }
            (Some(v), None) | (None, Some(v)) => area.child(v),
            (None, None) => area,
        };
        page.child(area)
    }
}

use gpui::component::scroll::ScrollableElement as _;
