use super::*;

#[derive(Clone, Copy)]
enum LibraryAction {
    New(Name),
    External,
    Home,
    Mount,
    Import,
    Reveal,
    Workspace,
    Export,
    Autosave,
}

impl Desktop {
    pub(in super::super) fn open_external_document(&mut self, cx: &mut Ctx) {
        self.pick(Pick::Open, cx, |s, path, _, cx| {
            s.ask_user(
                "在所选文件的目录中启用读写？选择“取消”将以只读方式打开。",
                cx,
                move |s, write, _, cx| {
                    s.request(
                        Op::OpenExternal {
                            path,
                            write,
                            new_text: None,
                        },
                        None,
                        cx,
                    )
                },
            )
        })
    }

    pub(in super::super) fn begin_document_name(&mut self, op: Name, w: &mut Window, cx: &mut Ctx) {
        if self.desk.files.read_only {
            self.alert("当前目录只读，请先切换至可写目录。", cx);
            return;
        }
        let value = match op {
            Name::New => format!("笔记-{}", chrono::Local::now().format("%Y%m%d-%H%M%S")),
            Name::Folder => String::new(),
            Name::Move | Name::Copy => {
                let Some(d) = &self.desk.doc else { return };
                if matches!(op, Name::Move) {
                    if self.desk.dirty {
                        self.alert("请先保存修改再改名。", cx);
                        return;
                    }
                    d.path.clone()
                } else {
                    format!("副本-{}", name(&d.path))
                }
            }
        };
        self.desk.op = Some(op);
        self.desk.pane = Pane::Documents;
        self.set("path", &value, w, cx);
        self.desk.fields["path"].update(cx, |f, cx| {
            f.focus(w, cx);
            f.select_all(w, cx)
        });
        cx.notify();
    }
    pub(in super::super) fn commit_document_name(&mut self, cx: &mut Ctx) {
        let Some(op) = self.desk.op else { return };
        if self.desk.files.read_only || self.busy {
            return;
        }
        let mut path = self.val("path", cx).trim().replace('\\', "/");
        if path.is_empty() {
            self.alert("请填写名称或相对路径。", cx);
            return;
        }
        if !path.contains('/') && !self.desk.files.dir.is_empty() {
            path = format!("{}/{path}", self.desk.files.dir);
        }
        if !matches!(op, Name::Folder) && !name(&path).contains('.') {
            path.push_str(".md")
        }
        let action = match op {
            Name::New => F::Create {
                path,
                text: String::new(),
            },
            Name::Folder => F::Mkdir { path },
            Name::Move => {
                if self.desk.dirty {
                    self.alert("请先保存修改。", cx);
                    return;
                }
                let Some(d) = &self.desk.doc else { return };
                F::RenameDocument {
                    path: d.path.clone(),
                    to: path,
                    version: d.version.clone(),
                }
            }
            Name::Copy => F::Create {
                path,
                text: self.text(cx),
            },
        };
        self.request(Op::Files(action), None, cx)
    }
    pub(in super::super) fn dismiss_document_panel(
        &mut self,
        w: &mut Window,
        cx: &mut Ctx,
    ) -> bool {
        if self.desk.op.take().is_some() {
            self.desk.fields["files"].update(cx, |f, cx| f.focus(w, cx));
        } else if self.desk.doc.is_none() || self.desk.pane == Pane::Documents {
            if !self.val("files", cx).is_empty() {
                self.set("files", "", w, cx);
            } else if self.desk.doc.is_some() {
                self.close_document_panel(w, cx);
            } else {
                return false;
            }
        } else {
            return false;
        }
        cx.notify();
        true
    }
    pub(super) fn close_document_panel(&mut self, w: &mut Window, cx: &mut Ctx) {
        self.desk.op = None;
        self.desk.pane = Pane::Write;
        if !matches!(self.desk.mode, Mode::Preview | Mode::Instant) {
            self.desk.editor.update(cx, |f, cx| f.focus(w, cx));
        }
        cx.notify()
    }
    fn library_action(&mut self, action: LibraryAction, w: &mut Window, cx: &mut Ctx) {
        use LibraryAction::*;
        if self.busy {
            return;
        }
        match action {
            New(op) => self.begin_document_name(op, w, cx),
            External => self.open_external_document(cx),
            Home => self.request(Op::Files(F::Home), None, cx),
            Mount => self.confirm(
                "授权读写所选工作区直到关闭窗口？",
                cx,
                |s, _, cx| {
                    s.pick(Pick::Directory, cx, |s, path, _, cx| {
                        s.request(Op::Mount { path, write: true }, None, cx)
                    })
                },
            ),
            Import => self.pick(Pick::Open, cx, |s, path, _, cx| {
                s.request(
                    Op::Import {
                        path,
                        dir: s.desk.files.dir.clone(),
                    },
                    None,
                    cx,
                )
            }),
            Reveal => self.request(
                Op::Files(F::Reveal {
                    path: self.desk.files.dir.clone(),
                }),
                None,
                cx,
            ),
            Workspace => self.go(Page::Files, w, cx),
            Export => self.save_copy(false, cx),
            Autosave => {
                self.desk.autosave = !self.desk.autosave;
                if self.desk.autosave && self.desk.dirty {
                    self.save(cx)
                }
                cx.notify()
            }
        }
    }
    fn directory_menu(&self, cx: &Ctx) -> impl IntoElement {
        use LibraryAction::*;
        let owner = cx.weak_entity();
        let editing = self.desk.doc.is_some();
        let write = !self.desk.files.read_only;
        let auto = self.desk.autosave;
        kit::dropdown("md-dir-options", "目录操作", move |menu, _, _| {
            let item = |text: &'static str, action: LibraryAction| {
                let owner = owner.clone();
                kit::menu_item(text, move |_, w, cx| {
                    let _ = owner.update(cx, |s, cx| s.library_action(action, w, cx));
                })
            };
            let mut menu = menu;
            if editing {
                menu = menu.item(item("打开外部文件    Ctrl+O", External));
            }
            if write {
                menu = menu
                    .item(item("新建文件夹", New(Name::Folder)))
                    .item(item("导入文件副本", Import));
            }
            if editing {
                if write {
                    menu = menu
                        .item(item("重命名当前文档", New(Name::Move)))
                        .item(item("另存并打开副本", New(Name::Copy)))
                        .item(item(
                            if auto {
                                "关闭自动保存"
                            } else {
                                "开启自动保存"
                            },
                            Autosave,
                        ));
                }
                menu = menu.item(item("导出 Markdown", Export));
            }
            menu.separator()
                .item(item("回到本机目录", Home))
                .item(item("切换工作目录…", Mount))
                .item(item("在资源管理器中打开", Reveal))
                .item(item("打开文件工作区", Workspace))
        })
    }
    fn document_indices(&self, cx: &App) -> Vec<usize> {
        let q = self.val("files", cx).trim().to_lowercase();
        self.desk
            .files
            .entries
            .iter()
            .enumerate()
            .filter(|(_, f)| {
                (f.is_dir || f.is_text) && (q.is_empty() || f.name.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect()
    }
    pub(in super::super) fn first_document(&mut self, w: &mut Window, cx: &mut Ctx) {
        if let Some(index) = self.document_indices(cx).first() {
            let f = &self.desk.files.entries[*index];
            self.open_list_entry(f.path.clone(), f.is_dir, w, cx);
        }
    }
    fn open_list_entry(&mut self, path: String, dir: bool, w: &mut Window, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        if !dir && self.desk.doc.as_ref().is_some_and(|d| d.path == path) {
            self.close_document_panel(w, cx);
            return;
        }
        self.request(
            Op::Files(if dir {
                F::List { dir: path }
            } else {
                F::Open { path }
            }),
            None,
            cx,
        )
    }
    fn trash_document(&mut self, path: String, cx: &mut Ctx) {
        if self.busy || self.desk.files.read_only {
            return;
        }
        let affected = path.to_lowercase();
        if self.desk.dirty
            && self.desk.doc.as_ref().is_some_and(|d| {
                let current = d.path.to_lowercase();
                current == affected || current.starts_with(&format!("{affected}/"))
            })
        {
            self.alert("请先保存当前文档。", cx);
            return;
        }
        self.confirm(
            format!("将「{path}」移到工作区回收站？"),
            cx,
            move |s, _, cx| s.request(Op::Files(F::Trash { path }), None, cx),
        )
    }
    fn document_line(&self, index: usize, cx: &mut Ctx) -> AnyElement {
        let Some(f) = self.desk.files.entries.get(index) else {
            return div().into_any_element();
        };
        let t = kit::tokens();
        let dir = f.is_dir;
        let path = f.path.clone();
        let active = self.desk.doc.as_ref().is_some_and(|d| d.path == path);
        let compact = self.desk.doc.is_some();
        let modified = if f.modified == 0 {
            String::new()
        } else {
            date(f.modified as i64 / 1000)
        };
        let size = if dir {
            "文件夹".to_owned()
        } else if f.size < 1024 {
            format!("{} B", f.size)
        } else {
            format!("{:.1} KB", f.size as f64 / 1024.)
        };
        let help = format!("{path}　{size}　{modified}");
        let dest = path.clone();
        let mut main = row()
            .id(("md-open", index))
            .h_full()
            .flex_1()
            .gap_2()
            .tab_index(0)
            .cursor_pointer()
            .focus_visible(|d| d.border_2().border_color(rgb(kit::tokens().focus)))
            .on_click(cx.listener(move |s, _, w, cx| s.open_list_entry(dest.clone(), dir, w, cx)))
            .child(kit::glyph(
                if dir { "folder" } else { "markdown-editor" },
                if active || dir { t.accent } else { t.muted },
                18.,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .font_weight(FontWeight::MEDIUM)
                    .child(f.name.clone()),
            );
        if !compact {
            main = main
                .child(label(size).text_right().w(px(80.)).truncate())
                .child(label(modified).text_right().w(px(120.)).truncate())
        }
        let line = kit::table_row(SharedString::from(format!("md-line-{path}")), active)
            .h(kit::height(4))
            .px_3()
            .gap_2()
            .child(main);
        let owner = cx.weak_entity();
        let readonly = self.desk.files.read_only;
        let root = self.desk.files.root_id.clone();
        kit::row_actions(
            line,
            SharedString::from(format!("md-more-{path}")),
            format!("文档操作 · {help}"),
            move |menu, _, _| {
                let item = |text: &'static str, trash: bool| {
                    let owner = owner.clone();
                    let path = path.clone();
                    let root = root.clone();
                    kit::menu_item(text, move |_, w, cx| {
                        let _ = owner.update(cx, |s, cx| {
                            if s.desk.files.root_id != root
                                || !s
                                    .desk
                                    .files
                                    .entries
                                    .iter()
                                    .any(|e| e.path == path && e.is_dir == dir)
                            {
                                return;
                            }
                            if trash {
                                s.trash_document(path.clone(), cx)
                            } else {
                                s.open_list_entry(path.clone(), dir, w, cx)
                            }
                        });
                    })
                };
                let menu = menu.item(item(
                    if dir {
                        "进入文件夹"
                    } else {
                        "打开文档"
                    },
                    false,
                ));
                if readonly {
                    menu
                } else {
                    menu.separator().item(item("移到回收站…", true))
                }
            },
        )
        .into_any_element()
    }

    pub(in super::super) fn documents(&self, cx: &mut Ctx) -> impl IntoElement {
        let files = &self.desk.files;
        let compact = self.desk.doc.is_some();
        let rows = self.document_indices(cx);
        let t = kit::tokens();
        let mut actions = kit::group();
        if !compact {
            actions = actions.child(kit::tool(
                cx,
                "external",
                "external",
                "打开文件",
                "Ctrl+O",
                kit::ActionStyle::Normal,
                |s, _, cx| s.open_external_document(cx),
            ));
        }
        if !files.read_only {
            actions = actions.child(kit::tool(
                cx,
                "create",
                "add",
                "新建笔记",
                "Ctrl+N",
                kit::ActionStyle::Primary,
                |s, w, cx| s.begin_document_name(Name::New, w, cx),
            ));
        }
        let mut page = col().flex_1().gap(kit::space(1.25));
        if compact {
            page = page.child(kit::toolbar().justify_between().child(actions).child(small(
                cx,
                "hide-browser",
                "收起",
                false,
                |s, w, cx| s.close_document_panel(w, cx),
            )));
        } else {
            page = page.child(
                kit::toolbar()
                    .justify_between()
                    .child(
                        row()
                            .child(kit::glyph("markdown-editor", t.accent, 24.))
                            .child(title("Markdown 编辑器")),
                    )
                    .child(actions),
            );
        }
        let full = format!("{} / {}", files.root, files.dir);
        let root = files
            .root
            .trim_end_matches(['\\', '/'])
            .rsplit(['\\', '/'])
            .next()
            .unwrap_or_default();
        let caption = if files.dir.is_empty() {
            if root == "documents" {
                "本机文档".into()
            } else {
                root.to_owned()
            }
        } else {
            files.dir.replace('/', " / ")
        };
        let mut crumbs = row()
            .flex_1()
            .when(!files.dir.is_empty(), |d| {
                d.child(small(cx, "up", "上一级", false, |s, _, cx| {
                    let dir = s
                        .desk
                        .files
                        .dir
                        .rsplit_once('/')
                        .map_or("", |v| v.0)
                        .to_owned();
                    s.request(Op::Files(F::List { dir }), None, cx)
                }))
            })
            .child(kit::glyph("folder", t.muted, 17.))
            .child(
                div()
                    .id("md-loc")
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(caption)
                    .tooltip(move |w, cx| {
                        gpui::component::tooltip::Tooltip::new(full.clone()).build(w, cx)
                    }),
            );
        if !compact {
            crumbs = crumbs.child(badge(format!("{} 项", rows.len())))
        }
        if files.read_only {
            crumbs = crumbs.child(badge("只读"));
        }
        let mut card = col()
            .flex_1()
            .bg(rgb(t.panel))
            .rounded(kit::radius())
            .border_1()
            .border_color(rgb(t.border));
        let mut controls = col()
            .flex_none()
            .gap_2()
            .p_3()
            .border_b_1()
            .border_color(rgb(t.border));
        let mut nav = row().child(crumbs);
        if !compact {
            nav = nav.child(
                div()
                    .w(px(260.))
                    .max_w(relative(0.42))
                    .child(self.field("files")),
            )
        }
        controls = controls.child(nav.child(self.directory_menu(cx)));
        if compact {
            controls = controls.child(self.field("files"));
        }
        if let Some(op) = self.desk.op {
            let caption = match op {
                Name::New => "创建笔记",
                Name::Folder => "创建文件夹",
                Name::Move => "确认改名",
                Name::Copy => "保存副本",
            };
            controls = controls.child(
                kit::toolbar()
                    .gap_2()
                    .child(div().flex_1().min_w(px(154.)).child(self.field("path")))
                    .child(
                        kit::group()
                            .child(btn(cx, "submit-name", caption, true, |s, _, cx| {
                                s.commit_document_name(cx)
                            }))
                            .child(small(cx, "cancel-name", "取消", false, |s, w, cx| {
                                s.dismiss_document_panel(w, cx);
                            })),
                    ),
            );
        }
        card = card.child(controls);
        if rows.is_empty() {
            let filtered = !self.val("files", cx).trim().is_empty();
            card = card.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(kit::glyph(
                        if filtered { "search" } else { "folder" },
                        t.muted,
                        30.,
                    ))
                    .child(label(if filtered {
                        "没有匹配的名称"
                    } else if files.read_only {
                        "此目录没有可阅读的文档"
                    } else {
                        "还没有笔记，可以新建或打开文件"
                    }))
                    .when(filtered, |d| {
                        d.child(btn(
                            cx,
                            "clear-doc-filter",
                            "清除搜索",
                            false,
                            |s, w, cx| {
                                s.set("files", "", w, cx);
                                cx.notify();
                            },
                        ))
                    }),
            );
        } else {
            let scroll = &self.desk.document_scroll;
            card = card.child(
                col()
                    .relative()
                    .flex_1()
                    .child(
                        uniform_list(
                            "md-list",
                            rows.len(),
                            cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                                range
                                    .filter_map(|i| rows.get(i))
                                    .map(|i| s.document_line(*i, cx))
                                    .collect::<Vec<_>>()
                            }),
                        )
                        .track_scroll(scroll)
                        .w_full()
                        .flex_1()
                        .min_h_0(),
                    )
                    .vertical_scrollbar(scroll),
            );
        }
        page.child(card)
    }
}
