use super::{layout::*, *};
impl Desktop {
    pub(super) fn browse(&mut self, dir: String, cx: &mut Ctx) {
        self.desk.list = List::Folder;
        self.request(Op::Files(F::List { dir }), Some(Page::Files), cx)
    }
    pub(super) fn begin_name(&mut self, op: Name, w: &mut Window, cx: &mut Ctx) {
        if self.desk.files.read_only {
            self.alert("当前目录只读。请先返回本机工作区，或以读写方式打开目录", cx);
            return;
        }
        let prefix = if self.desk.files.dir.is_empty() {
            String::new()
        } else {
            format!("{}/", self.desk.files.dir)
        };
        let v = match op {
            Name::New => format!("{prefix}未命名.md"),
            Name::Folder => format!("{prefix}新建文件夹"),
            Name::Move => self.desk.selected.clone(),
            Name::Copy => format!("{prefix}副本-{}", name(&self.desk.selected)),
        };
        self.desk.op = Some(op);
        self.desk.page = Page::Files;
        self.set("path", &v, w, cx);
        self.desk.fields["path"].update(cx, |f, cx| {
            f.focus(w, cx);
            let from = if v.starts_with(&prefix) {
                prefix.len()
            } else {
                0
            };
            f.set_selected_range(from..v.len(), cx)
        });
        cx.notify()
    }
    pub(super) fn commit_name(&mut self, cx: &mut Ctx) {
        let Some(op) = self.desk.op else { return };
        let path = self.val("path", cx).trim().replace('\\', "/");
        if path.is_empty() {
            self.alert("请输入名称", cx);
            return;
        }
        let cmd = match op {
            Name::New => {
                let path = if name(&path).contains('.') {
                    path
                } else {
                    format!("{path}.md")
                };
                F::Create {
                    path,
                    text: String::new(),
                }
            }
            Name::Folder => F::Mkdir { path },
            Name::Move => F::Move {
                path: self.desk.selected.clone(),
                to: path,
            },
            Name::Copy => F::Copy {
                path: self.desk.selected.clone(),
                to: path,
            },
        };
        self.desk.list = List::Folder;
        self.request(Op::Files(cmd), None, cx)
    }
    pub(super) fn search_files(&mut self, cx: &mut Ctx) {
        let query = self.val("files", cx).trim().to_owned();
        if query.is_empty() {
            self.browse(String::new(), cx);
            return;
        }
        self.desk.list = List::Search;
        self.request(Op::Files(F::Search { query }), Some(Page::Files), cx)
    }
    fn mount(&mut self, write: bool, cx: &mut Ctx) {
        self.pick(Pick::Directory, cx, move |s, path, _, cx| {
            s.confirm(
                format!(
                    "{}以下目录？\n\n{path}\n\n授权到窗口关闭为止。{}",
                    if write {
                        "允许读写"
                    } else {
                        "只读打开"
                    },
                    if write {
                        "后续保存或移动会改变所选文件。"
                    } else {
                        "原文件不会被修改。"
                    }
                ),
                cx,
                move |s, _, cx| {
                    s.desk.list = List::Folder;
                    s.request(Op::Mount { path, write }, Some(Page::Files), cx)
                },
            )
        })
    }
    fn open_path(&mut self, path: String, dir: bool, text: bool, cx: &mut Ctx) {
        if dir {
            self.browse(path, cx)
        } else if text {
            self.request(Op::Files(F::Open { path }), None, cx)
        } else {
            self.desk.selected = path;
            self.alert("非文本文件可导出或通过知识库导入解析", cx)
        }
    }
    pub(super) fn files_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let v = &d.files;
        let mut menu = rail().child(hint("位置").mb_1());
        for (i, (a, t)) in [
            (List::Folder, "全部文件"),
            (List::Recent, "最近打开"),
            (List::Starred, "我的收藏"),
            (List::Drafts, "恢复草稿"),
            (List::Trash, "回收站"),
        ]
        .into_iter()
        .enumerate()
        {
            menu = menu.child(side(
                cx,
                format!("filter{i}"),
                t,
                d.list == a,
                move |s, _, cx| {
                    s.desk.list = a;
                    s.desk.op = None;
                    s.request(
                        Op::Files(F::List { dir: String::new() }),
                        Some(Page::Files),
                        cx,
                    )
                },
            ))
        }
        menu = menu
            .child(div().flex_1())
            .child(hint("工作目录"))
            .child(side(cx, "home", "豆角本地目录", false, |s, _, cx| {
                s.desk.list = List::Folder;
                s.request(Op::Files(F::Home), Some(Page::Files), cx)
            }))
            .child(side(
                cx,
                "ro",
                "打开目录 · 只读",
                false,
                |s, _, cx| s.mount(false, cx),
            ))
            .child(side(
                cx,
                "rw",
                "打开目录 · 读写",
                false,
                |s, _, cx| s.mount(true, cx),
            ));
        let mut header = row()
            .child(title(match d.list {
                List::Folder => "文件工作区",
                List::Recent => "最近打开",
                List::Drafts => "恢复草稿",
                List::Trash => "回收站",
                List::Search => "搜索结果",
                List::Starred => "我的收藏",
            }))
            .child(badge(if v.read_only { "只读" } else { "可读写" }))
            .child(div().flex_1());
        if !v.read_only {
            header = header
                .child(btn(cx, "import", "导入文件", false, |s, _, cx| {
                    s.pick(Pick::Open, cx, |s, path, _, cx| {
                        s.desk.list = List::Folder;
                        s.request(
                            Op::Import {
                                path,
                                dir: s.desk.files.dir.clone(),
                            },
                            None,
                            cx,
                        )
                    })
                }))
                .child(btn(cx, "mkdir", "新建文件夹", false, |s, w, cx| {
                    s.begin_name(Name::Folder, w, cx)
                }))
                .child(btn(cx, "new", "＋  新建文档", true, |s, w, cx| {
                    s.begin_name(Name::New, w, cx)
                }));
        }
        let mut pane = stack()
            .p_5()
            .child(header)
            .child(hint(format!("{}   /   {}", v.root, v.dir)).line_clamp(1))
            .child(
                row()
                    .child(div().flex_1().child(self.field("files").cleanable(true)))
                    .child(btn(cx, "search", "搜索", false, |s, _, cx| {
                        s.search_files(cx)
                    }))
                    .child(btn(cx, "refresh-folder", "刷新", false, |s, _, cx| {
                        s.browse(s.desk.files.dir.clone(), cx)
                    }))
                    .when(!v.dir.is_empty(), |r| {
                        r.child(btn(cx, "up", "上一级", false, |s, _, cx| {
                            s.browse(
                                s.desk
                                    .files
                                    .dir
                                    .rsplit_once('/')
                                    .map(|p| p.0.to_string())
                                    .unwrap_or_default(),
                                cx,
                            )
                        }))
                    }),
            );
        if let Some(op) = d.op {
            pane = pane.child(
                row()
                    .p_2()
                    .bg(rgb(kit::tokens().sidebar))
                    .rounded(kit::radius())
                    .child(label(match op {
                        Name::New => "新建文档",
                        Name::Folder => "新建目录",
                        Name::Move => "移动或重命名",
                        Name::Copy => "复制到",
                    }))
                    .child(div().flex_1().child(self.field("path")))
                    .child(btn(cx, "commit", "确定", true, |s, _, cx| {
                        s.commit_name(cx)
                    }))
                    .child(btn(cx, "dismiss", "取消", false, |s, _, cx| {
                        s.desk.op = None;
                        cx.notify()
                    })),
            );
        }
        if !d.selected.is_empty() && d.list != List::Trash {
            let p = d.selected.clone();
            let entry = v.entries.iter().find(|a| a.path == p);
            let is_dir = entry.is_some_and(|a| a.is_dir);
            let mut bar = row().flex_wrap().child(badge(short(&name(&p), 16)));
            if entry.is_some_and(|a| a.is_text || a.is_dir) {
                bar = bar.child(small(
                    cx,
                    "ingest",
                    "收录到知识库",
                    false,
                    |s, _, cx| s.ingest(cx),
                ))
            }
            if !is_dir {
                bar = bar.child(small(cx, "export", "导出副本", false, |s, _, cx| {
                    let p = s.desk.selected.clone();
                    s.pick(
                        Pick::Save(p.rsplit('.').next().unwrap_or("txt").to_owned()),
                        cx,
                        move |s, target, _, cx| s.request(Op::Export { path: p, target }, None, cx),
                    )
                }))
            }
            if !v.read_only {
                bar = bar
                    .child(small(cx, "rename", "移动 / 改名", false, |s, w, cx| {
                        s.begin_name(Name::Move, w, cx)
                    }))
                    .child(small(cx, "copy", "复制到", false, |s, w, cx| {
                        s.begin_name(Name::Copy, w, cx)
                    }))
                    .child(small(cx, "trash", "移至回收站", false, |s, _, cx| {
                        let path = s.desk.selected.clone();
                        s.confirm(
                            format!("将 {path} 移至本工作区的回收站？"),
                            cx,
                            move |s, _, cx| {
                                s.request(Op::Files(F::Trash { path }), Some(Page::Files), cx)
                            },
                        )
                    }));
            }
            pane = pane.child(bar)
        }
        let mut list = col().id("file-rows").overflow_y_scrollbar().flex_1();
        let mut count = 0;
        if d.list == List::Trash {
            for (i, r) in v.trash.iter().enumerate() {
                count += 1;
                let id = r.id.clone();
                list = list.child(
                    row()
                        .flex_none()
                        .border_b_1()
                        .border_color(rgb(kit::tokens().border))
                        .py_3()
                        .child(div().flex_1().child(r.path.clone()))
                        .child(hint(date(r.created as i64 / 1000)))
                        .child(btn(
                            cx,
                            format!("restore{i}"),
                            "恢复",
                            false,
                            move |s, _, cx| {
                                s.request(
                                    Op::Files(F::Restore { id: id.clone() }),
                                    Some(Page::Files),
                                    cx,
                                )
                            },
                        )),
                );
            }
        } else {
            let paths = match d.list {
                List::Starred => Some(&v.favorites),
                List::Recent => Some(&v.recent),
                List::Drafts => Some(&v.drafts),
                _ => None,
            };
            let rows = if let Some(paths) = paths {
                paths
                    .iter()
                    .map(|path| {
                        v.entries
                            .iter()
                            .find(|a| &a.path == path)
                            .cloned()
                            .unwrap_or_else(|| fs::FileEntry {
                                path: path.clone(),
                                name: path.clone(),
                                is_text: true,
                                ..Default::default()
                            })
                    })
                    .collect()
            } else {
                v.entries.clone()
            };
            for (i, f) in rows.into_iter().enumerate() {
                count += 1;
                let p = f.path.clone();
                let id = p.clone();
                let fav = p.clone();
                let folder = f.is_dir;
                let can = f.is_text;
                let star = v.favorites.contains(&p);
                let detail = if !f.snippet.is_empty() {
                    f.snippet.clone()
                } else if paths.is_some() || d.list == List::Search {
                    p.clone()
                } else {
                    String::new()
                };
                let mut text = col().flex_1().child(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .line_clamp(1)
                        .child(f.name),
                );
                if !detail.is_empty() {
                    text = text.child(hint(short(&detail, 90)).line_clamp(1))
                }
                let kind = if folder {
                    "目录"
                } else if can {
                    "文本"
                } else {
                    "文件"
                };
                let context_path = p.clone();
                list = list.child(
                    row()
                        .id(("file-context", i))
                        .on_mouse_down(
                            MouseButton::Right,
                            cx.listener(move |s, _, _, cx| {
                                if !s.busy {
                                    s.desk.selected = context_path.clone();
                                    s.ingest(cx)
                                }
                            }),
                        )
                        .py_2()
                        .px_2()
                        .flex_none()
                        .border_b_1()
                        .border_color(rgb(kit::tokens().border))
                        .when(d.selected == p, |r| r.bg(rgb(kit::tokens().selected)))
                        .child(badge(kind))
                        .child(
                            text.id(("item", i))
                                .cursor_pointer().tab_index(0).focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
                                .hover(|x| x.text_color(gpui::rgb(kit::tokens().accent)))
                                .on_click(cx.listener(move |s, _, _, cx| {
                                    if !s.busy {
                                        s.open_path(p.clone(), folder, can, cx)
                                    }
                                })),
                        )
                        .when(f.modified > 0, |r| {
                            r.child(hint(date(f.modified as i64 / 1000)))
                        })
                        .when(!folder && f.size > 0, |r| {
                            r.child(hint(format!("{:.1} KB", f.size as f64 / 1024.)).w(px(74.)))
                        })
                        .child(small(
                            cx,
                            format!("star{i}"),
                            if star { "已收藏" } else { "收藏" },
                            star,
                            move |s, _, cx| {
                                s.request(
                                    Op::Files(F::Favorite { path: fav.clone() }),
                                    Some(Page::Files),
                                    cx,
                                )
                            },
                        ))
                        .child(small(
                            cx,
                            format!("fileop{i}"),
                            "操作",
                            d.selected == id,
                            move |s, _, cx| {
                                s.desk.op = None;
                                s.desk.selected = if s.desk.selected == id {
                                    String::new()
                                } else {
                                    id.clone()
                                };
                                cx.notify()
                            },
                        )),
                );
            }
        }
        if count == 0 {
            list = list.child(
                col()
                    .items_center()
                    .justify_center()
                    .flex_1()
                    .gap_3()
                    .child(title(if d.list == List::Folder {
                        "这个目录还是空的"
                    } else {
                        "暂无内容"
                    }))
                    .child(label(if d.list == List::Folder {
                        "新建 Markdown 文档，或打开已有的本地目录。"
                    } else {
                        "可返回全部文件继续浏览。"
                    })),
            )
        }
        pane = pane.child(list).child(
            row()
                .child(hint(format!(
                    "{} 项{}",
                    count,
                    if v.truncated {
                        "  ·  列表已截断，请缩小范围"
                    } else {
                        ""
                    }
                )))
                .child(div().flex_1())
                .child(small(
                    cx,
                    "batch",
                    "预览收录此目录",
                    false,
                    |s, _, cx| {
                        s.desk.selected.clear();
                        s.ingest(cx)
                    },
                )),
        );
        div().flex().min_h_0().flex_1().child(menu).child(pane)
    }
    fn ingest(&mut self, cx: &mut Ctx) {
        let p = if self.desk.selected.is_empty() {
            self.desk.files.dir.clone()
        } else {
            self.desk.selected.clone()
        };
        self.confirm(
            format!(
                "读取“{}”下符合条件的文本并预览收录？仅处理已保存的文件。",
                if p.is_empty() { "当前工作区" } else { &p }
            ),
            cx,
            move |s, _, cx| s.request(Op::PreviewBatch(vec![p]), None, cx),
        )
    }
}

use gpui::component::scroll::ScrollableElement as _;
