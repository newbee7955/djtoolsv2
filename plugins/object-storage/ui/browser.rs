use super::*;
fn is_picture(key: &str) -> bool {
    key.rsplit_once('.').is_some_and(|(_, ext)| {
        matches!(
            ext.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp"
        )
    })
}
pub(super) fn size(n: u64) -> String {
    for (shift, unit) in [(30, "GiB"), (20, "MiB"), (10, "KiB")] {
        if n >= 1u64 << shift {
            return format!("{:.1} {unit}", n as f64 / (1u64 << shift) as f64);
        }
    }
    format!("{n} B")
}
fn clock(ms: u64) -> String {
    format!("{:02}:{:02}", ms / 60000, ms / 1000 % 60)
}
pub(super) fn ordered(p: &Panel, v: &StorageView) -> Vec<usize> {
    let mut items: Vec<_> = (0..v.items.len()).collect();
    items.sort_unstable_by(|&ai, &bi| {
        let (a, b) = (&v.items[ai], &v.items[bi]);
        b.folder.cmp(&a.folder).then_with(|| {
            let order = match p.sort {
                1 => a.size.cmp(&b.size),
                2 => a.modified.cmp(&b.modified),
                _ => a.key.cmp(&b.key),
            }
            .then_with(|| a.key.cmp(&b.key));
            if p.desc {
                order.reverse()
            } else {
                order
            }
        })
    });
    items
}
#[derive(Clone, Copy)]
enum EntryCommand {
    Open,
    Download,
    Direct,
    Temporary,
    Details,
    Rename,
    Delete,
}

const SORTS: [(&str, u8, bool); 6] = [
    ("按名称 ↑", 0, false),
    ("按名称 ↓", 0, true),
    ("按大小 ↓", 1, true),
    ("按大小 ↑", 1, false),
    ("按时间 ↓", 2, true),
    ("按时间 ↑", 2, false),
];

impl Desktop {
    fn storage_name(&mut self, key: String, w: &mut Window, cx: &mut Ctx) {
        let name = key
            .strip_prefix(&self.desk.storage.prefix)
            .unwrap_or(&key)
            .trim_end_matches('/')
            .to_owned();
        let p = &mut self.desk.storage_panel;
        p.naming = Some(key);
        p.fields[7].update(cx, |field, cx| {
            field.set_value(name, w, cx);
            field.focus(w, cx);
        });
        cx.notify()
    }
    pub(super) fn submit_storage_name(&mut self, cx: &mut Ctx) {
        if self.busy || self.desk.storage.busy {
            return;
        }
        let p = &self.desk.storage_panel;
        let Some(key) = p.naming.clone() else { return };
        let name = p.value(7, cx).trim().to_owned();
        if name.is_empty() {
            self.alert("请输入名称", cx);
            return;
        }
        if key.is_empty() {
            self.desk.storage_panel.naming = None;
            self.storage_dispatch(O::Folder(name), cx)
        } else {
            let epoch = p.epoch;
            let detail = if key.ends_with('/') {
                "仅适用于空目录。"
            } else {
                "将复制并核对大小，成功后移除旧对象。"
            };
            self.confirm(
                format!("将「{key}」重命名为「{name}」？{detail}"),
                cx,
                move |s, _, cx| {
                    if s.desk.storage_panel.epoch == epoch && !s.desk.storage.busy {
                        s.desk.storage_panel.naming = None;
                        s.storage_dispatch(O::Rename(key, name), cx);
                    }
                },
            );
        }
    }
    fn storage_delete(&mut self, keys: Vec<String>, cx: &mut Ctx) {
        let epoch = self.desk.storage_panel.epoch;
        let Some(first) = keys.first() else { return };
        self.confirm_danger(
            "删除对象",
            format!(
                "将永久删除 {} 项，包括「{first}」。仅能删除文件和空目录。",
                keys.len()
            ),
            "永久删除",
            cx,
            move |s, _, cx| {
                if !s.desk.storage.busy && s.desk.storage_panel.epoch == epoch {
                    s.desk.storage_panel.show_jobs = true;
                    s.storage_dispatch(O::Delete(keys), cx)
                }
            },
        );
    }
    fn storage_download(&mut self, keys: Vec<String>, cx: &mut Ctx) {
        let epoch = self.desk.storage_panel.epoch;
        self.pick(Pick::Directory, cx, move |s, path, _, cx| {
            if !s.desk.storage.busy && s.desk.storage_panel.epoch == epoch {
                s.desk.storage_panel.show_jobs = true;
                s.storage_dispatch(O::Download(keys, path), cx)
            }
        });
    }
    fn storage_entry_menu(
        &self,
        cx: &Ctx,
        row: Stateful<Div>,
        idx: usize,
        item: &Item,
    ) -> impl IntoElement {
        use EntryCommand::*;
        let epoch = self.desk.storage_panel.epoch;
        let key = item.key.clone();
        let folder = item.folder;
        let weak = cx.weak_entity();
        let label = if folder {
            "打开目录"
        } else if is_picture(&key) {
            "预览图片"
        } else if matches!(
            key.rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "mp4" | "mov" | "mkv" | "webm" | "avi"
        ) {
            "预览视频"
        } else {
            "查看内容"
        };
        kit::row_actions(
            row,
            ("storage-more", idx),
            "对象操作",
            move |mut menu, _, _| {
                let choice = |caption: &'static str, cmd: EntryCommand| {
                    let weak = weak.clone();
                    let key = key.clone();
                    kit::menu_item(caption, move |_, w, cx| {
                        let _ = weak.update(cx, |s, cx| {
                            let v = &s.desk.storage;
                            let p = &mut s.desk.storage_panel;
                            if s.busy
                                || v.busy
                                || p.epoch != epoch
                                || p.editing.is_some()
                                || !v.items.iter().any(|f| f.key == key)
                            {
                                return;
                            }
                            match cmd {
                                Open => s.storage_dispatch(
                                    if folder {
                                        O::Browse(v.bucket.clone(), key.clone())
                                    } else {
                                        O::Preview(key.clone())
                                    },
                                    cx,
                                ),
                                Download => s.storage_download(vec![key.clone()], cx),
                                Direct => s.storage_dispatch(O::CopyLink(key.clone(), None), cx),
                                Temporary => {
                                    s.storage_dispatch(O::CopyLink(key.clone(), Some(3600)), cx)
                                }
                                Details => {
                                    p.details = Some(key.clone());
                                    cx.notify()
                                }
                                Rename => s.storage_name(key.clone(), w, cx),
                                Delete => s.storage_delete(vec![key.clone()], cx),
                            }
                        });
                    })
                };
                menu = menu.item(choice(label, Open));
                if !folder {
                    menu = menu
                        .item(choice("下载到本地", Download))
                        .item(choice("复制临时链接（1 小时）", Temporary))
                        .item(choice("复制直链", Direct))
                        .item(choice("详情与自定义有效期", Details));
                }
                menu.item(choice(
                    if folder {
                        "重命名空目录"
                    } else {
                        "重命名"
                    },
                    Rename,
                ))
                .separator()
                .item(
                    choice(
                        if folder {
                            "删除空目录…"
                        } else {
                            "删除对象…"
                        },
                        Delete,
                    )
                    .danger(),
                )
            },
        )
    }

    pub(super) fn storage_browser(&self, cx: &Ctx) -> Div {
        let v = &self.desk.storage;
        let p = &self.desk.storage_panel;
        let t = kit::tokens();
        let normal = Style::enabled(!v.busy);
        let crumb = |id: String, label: String, path: String| {
            let bucket = v.bucket.clone();
            kit::control(
                id,
                label,
                if v.busy {
                    kit::Kind::Disabled
                } else {
                    kit::Kind::Ghost
                },
            )
            .px(kit::space(0.5))
            .max_w(px(if p.narrow { 106. } else { 168. }))
            .on_click(cx.listener(move |s, _, _, cx| {
                if !s.desk.storage.busy {
                    s.storage_dispatch(O::Browse(bucket.clone(), path.clone()), cx)
                }
            }))
        };
        let mut crumbs = row()
            .gap_0()
            .min_w_0()
            .flex_wrap()
            .flex_grow(1.)
            .child(kit::glyph("folder", t.muted, 17.))
            .child(crumb("root".into(), v.bucket.clone(), String::new()));
        let depth = v.prefix.split_terminator('/').count();
        let mut prefix = String::new();
        let visible = if p.narrow { 1 } else { 3 };
        for (i, part) in v.prefix.split_terminator('/').enumerate() {
            prefix.push_str(part);
            prefix.push('/');
            let left = depth - i;
            if left > visible + 1 {
                continue;
            }
            crumbs = crumbs.child(hint("/")).child(crumb(
                format!("crumb-{i}"),
                if left > visible {
                    "…".into()
                } else {
                    part.into()
                },
                prefix.clone(),
            ));
        }
        let order = SORTS
            .iter()
            .position(|&(_, column, desc)| column == p.sort && desc == p.desc)
            .unwrap_or_default();
        let controls = kit::group()
            .child(select(
                cx,
                "storage-order",
                SORTS[order].0,
                SORTS.map(|o| o.0),
                Some(order),
                |s, i, _, cx| {
                    let p = &mut s.desk.storage_panel;
                    let (_, column, desc) = SORTS[i];
                    p.sort = column;
                    p.desc = desc;
                    p.epoch += 1;
                    p.scroll = Default::default();
                    p.order = ordered(p, &s.desk.storage);
                    cx.notify()
                },
            ))
            .child(tool(
                cx,
                "mkdir",
                "folder",
                "新建目录",
                "创建单层目录",
                normal,
                |s, w, cx| s.storage_name(String::new(), w, cx),
            ))
            .child(tool(
                cx,
                "pick",
                "add",
                if p.uploads.is_empty() {
                    "上传"
                } else {
                    "继续添加"
                },
                "选择文件后确认上传，也可以拖入文件",
                if v.busy {
                    Style::Disabled
                } else if p.uploads.is_empty() {
                    Style::Primary
                } else {
                    Style::Normal
                },
                |s, _, cx| {
                    let epoch = s.desk.storage_panel.epoch;
                    s.pick(Pick::Open, cx, move |s, path, _, cx| {
                        if s.desk.storage_panel.epoch == epoch {
                            s.desk.storage_panel.stage(path);
                            cx.notify()
                        }
                    })
                },
            ));
        let mut body = col()
            .gap_2()
            .flex_grow(1.)
            .flex_shrink_0()
            .min_h_0()
            .child(
                toolbar()
                    .justify_between()
                    .gap_1()
                    .child(crumbs)
                    .child(controls),
            )
            .child(card_divider());
        if let Some(key) = &p.naming {
            body = body.child(
                toolbar()
                    .child(label(if key.is_empty() {
                        "新建目录"
                    } else {
                        "重命名"
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(150.))
                            .child(kit::input(&p.fields[7])),
                    )
                    .child(btn(cx, "confirm-name", "确定", false, |s, _, cx| {
                        s.submit_storage_name(cx)
                    }))
                    .child(ghost_btn(cx, "cancel-name", "取消", |s, _, cx| {
                        s.desk.storage_panel.naming = None;
                        cx.notify()
                    })),
            );
        }
        if let Some(pv) = &v.preview {
            body = body.child(self.storage_preview(cx, pv));
        }
        let mut uploads = toolbar();
        if !p.uploads.is_empty() {
            uploads = uploads
                .child(tool(
                    cx,
                    "upload",
                    "send",
                    format!("上传 {} 项", p.uploads.len()),
                    "同名对象跳过",
                    if v.busy {
                        Style::Disabled
                    } else {
                        Style::Primary
                    },
                    |s, _, cx| {
                        let files = std::mem::take(&mut s.desk.storage_panel.uploads);
                        s.desk.storage_panel.show_jobs = true;
                        s.storage_dispatch(O::Upload(files), cx)
                    },
                ))
                .child(tool(
                    cx,
                    "unselect",
                    "close",
                    "清空待上传",
                    "不删除源文件",
                    normal,
                    |s, _, cx| {
                        s.desk.storage_panel.uploads.clear();
                        cx.notify()
                    },
                ));
            let mut staged = col()
                .gap_1()
                .id("staged")
                .max_h(px(140.))
                .overflow_y_scrollbar();
            for (index, path) in p.uploads.iter().enumerate() {
                staged = staged.child(
                    row()
                        .child(tool(
                            cx,
                            format!("unstage{index}"),
                            "close",
                            "移除",
                            "从待上传列表移除",
                            normal,
                            move |s, _, cx| {
                                if index < s.desk.storage_panel.uploads.len() {
                                    s.desk.storage_panel.uploads.remove(index);
                                }
                                cx.notify()
                            },
                        ))
                        .child(label(path.clone()).truncate().flex_1()),
                );
            }
            body = body.child(
                card()
                    .flex_none()
                    .child(hint(format!("目标 · {}/{}", v.bucket, v.prefix)))
                    .child(staged),
            );
            body = body.child(uploads);
        }
        let selected = v
            .items
            .iter()
            .filter(|i| p.selected.contains(&i.key))
            .collect::<Vec<_>>();
        let keys = selected.iter().map(|i| i.key.clone()).collect::<Vec<_>>();
        let files = selected
            .iter()
            .filter(|i| !i.folder)
            .map(|i| i.key.clone())
            .collect::<Vec<_>>();
        let count = keys.len();
        if let Some(item) = p
            .details
            .as_ref()
            .and_then(|key| v.items.iter().find(|i| &i.key == key))
        {
            body = body.child(
                card()
                    .flex_none()
                    .child(
                        row()
                            .child(label(item.key.clone()).flex_1().truncate())
                            .child(ghost_btn(cx, "hide-details", "关闭详情", |s, _, cx| {
                                s.desk.storage_panel.details = None;
                                cx.notify()
                            })),
                    )
                    .child(hint(format!(
                        "{} 字节 · {} · {} · {}",
                        item.size, item.modified, item.class, item.etag
                    )))
                    .child(self.storage_links(cx, &item.key, "details")),
            );
        }
        let items = &v.items;
        let bytes = items.iter().fold(0u64, |a, i| a.saturating_add(i.size));
        let subtotal = selected.iter().fold(0u64, |a, i| a.saturating_add(i.size));
        let all = count > 0
            && count == items.len().min(200)
            && p.order.iter().take(200).all(|&i| {
                items
                    .get(i)
                    .is_some_and(|item| p.selected.contains(&item.key))
            });
        let mut selection = toolbar()
            .gap_1()
            .child(checkbox(
                cx,
                "all",
                if items.len() > 200 {
                    "前 200 项"
                } else {
                    "全选"
                },
                all,
                items.is_empty() || v.busy,
                move |s, next, _, cx| {
                    s.desk.storage_panel.selected = if next {
                        s.desk
                            .storage_panel
                            .order
                            .iter()
                            .take(200)
                            .filter_map(|&i| {
                                s.desk.storage.items.get(i).map(|item| item.key.clone())
                            })
                            .collect()
                    } else {
                        HashSet::new()
                    };
                    cx.notify()
                },
            ))
            .child(hint(if count == 0 {
                format!("{} 项 · {}", items.len(), size(bytes))
            } else {
                format!("已选 {count} 项 · {}", size(subtotal))
            }));
        if count > 0 {
            selection = selection.child(ghost_btn(
                cx,
                "clear-selected",
                "取消选择",
                |s, _, cx| {
                    s.desk.storage_panel.selected.clear();
                    cx.notify()
                },
            ));
            if !files.is_empty() {
                selection = selection.child(tool(
                    cx,
                    "download",
                    "download",
                    "下载文件",
                    "同名本地文件会跳过",
                    normal,
                    move |s, _, cx| s.storage_download(files.clone(), cx),
                ));
            }
            selection = selection.child(tool(
                cx,
                "delete",
                "trash",
                "删除",
                "仅删除文件和空目录",
                if v.busy {
                    Style::Disabled
                } else {
                    Style::Danger
                },
                move |s, _, cx| s.storage_delete(keys.clone(), cx),
            ));
        }
        selection = selection
            .child(div().flex_1())
            .child(segmented(
                cx,
                "storage-view",
                ["列表", "网格"],
                p.grid as usize,
                |s, i, _, cx| {
                    let p = &mut s.desk.storage_panel;
                    p.grid = i == 1;
                    p.epoch += 1;
                    p.scroll = Default::default();
                    if !p.grid {
                        p.images.clear(cx)
                    }
                    cx.notify()
                },
            ))
            .child(action(
                cx,
                "refresh",
                "refresh",
                "刷新",
                if v.busy {
                    Style::Disabled
                } else {
                    Style::Ghost
                },
                O::Browse(v.bucket.clone(), v.prefix.clone()),
            ));
        if p.grid {
            selection = selection.child(row().child(hint("缩略图")).child(switch(
                cx,
                "thumbs",
                p.auto_thumbs,
                v.busy,
                |s, on, _, cx| {
                    let p = &mut s.desk.storage_panel;
                    p.auto_thumbs = on;
                    p.skipped.clear();
                    p.epoch += 1;
                    if !on {
                        p.images.clear(cx);
                    }
                    cx.notify()
                },
            )));
        }
        body = body.child(selection);
        if p.grid && p.auto_thumbs {
            body = body.child(hint("仅加载可见图片，每张最多 4 MiB，可能产生流量费用。"));
        }
        if items.is_empty() && !v.more {
            return body.child(kit::empty(
                "这里还没有对象。可以上传文件或新建目录。",
                v.busy,
            ));
        }
        let cols = if p.grid { p.columns } else { 1 };
        let height = if p.grid {
            kit::height(138)
        } else {
            kit::height(4)
        };
        let count = p.order.len().div_ceil(cols) + 1;
        let list = col()
            .relative()
            .flex_1()
            .min_h(px(p.list_min))
            .child(
                uniform_list(
                    "storage-items",
                    count,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        range
                            .map(|row| s.storage_row(row, cols, height, cx))
                            .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .w_full()
                .min_h_0()
                .track_scroll(&p.scroll),
            )
            .vertical_scrollbar(&p.scroll);
        body.child(list)
    }
    fn storage_row(&self, index: usize, cols: usize, height: Pixels, cx: &Ctx) -> Div {
        let v = &self.desk.storage;
        let p = &self.desk.storage_panel;
        let start = index * cols;
        let loaded = v.items.len();
        let epoch = p.epoch;
        if start >= loaded {
            let busy = self.busy || v.busy;
            return col().h(height).child(kit::more(
                cx,
                "objects-end",
                loaded,
                (!v.more).then_some(loaded),
                busy,
                p.next.is_some() && !busy,
                move |s, _, cx| {
                    let v = &s.desk.storage;
                    let p = &mut s.desk.storage_panel;
                    if !s.resting
                        && !s.busy
                        && !v.busy
                        && v.more
                        && p.epoch == epoch
                        && p.editing.is_none()
                        && v.items.len() == loaded
                    {
                        p.next = Some(loaded);
                        s.storage_dispatch(O::More, cx)
                    }
                },
            ));
        }
        let mut rows = row().w_full().h(height).pr_3().overflow_hidden();
        let normal = Style::enabled(!v.busy);
        let browse = |path: String| O::Browse(v.bucket.clone(), path);
        for idx in start..(start + cols).min(loaded) {
            let Some(item) = p.order.get(idx).and_then(|&i| v.items.get(i)) else {
                continue;
            };
            let k = item.key.clone();
            let selected = p.selected.contains(&k);
            let name = k.strip_prefix(&v.prefix).unwrap_or(&k).to_string();
            let open = if item.folder {
                browse(k.clone())
            } else {
                O::Preview(k.clone())
            };
            let icon = if item.folder {
                "folder"
            } else if is_picture(&k) {
                "photo"
            } else {
                "text"
            };
            let tile = tool(
                cx,
                format!("open{idx}"),
                icon,
                name.trim_end_matches('/').to_owned(),
                "",
                if v.busy {
                    Style::Disabled
                } else {
                    Style::Ghost
                },
                move |s, _, cx| s.storage_dispatch(open.clone(), cx),
            )
            .min_w_0()
            .flex_1()
            .justify_start()
            .px_1();
            let check = checkbox(
                cx,
                format!("pick{idx}"),
                "",
                selected,
                v.busy,
                move |s, on, _, cx| {
                    let set = &mut s.desk.storage_panel.selected;
                    if on {
                        if set.len() >= 200 {
                            s.alert("每批最多选择 200 项", cx);
                            return;
                        }
                        set.insert(k.clone());
                    } else {
                        set.remove(&k);
                    }
                    cx.notify()
                },
            );
            let meta = if item.folder {
                "目录".into()
            } else {
                format!(
                    "{} · {}",
                    size(item.size),
                    item.modified.get(..10).unwrap_or(&item.modified)
                )
            };
            if p.grid {
                let mut tilebox = card()
                    .flex_1()
                    .min_w_0()
                    .max_w(relative(1. / cols as f32))
                    .gap(kit::space(0.55))
                    .p(kit::space(1.));
                if let Some(imgdata) = p.images.get(&item.key) {
                    tilebox = tilebox.child(
                        img(imgdata.clone())
                            .w_full()
                            .h(px(90.))
                            .object_fit(ObjectFit::Contain),
                    );
                } else {
                    if p.auto_thumbs
                        && !v.busy
                        && !self.busy
                        && !item.folder
                        && item.size <= 4 * 1024 * 1024
                        && !p.skipped.contains(&item.key)
                        && is_picture(&item.key)
                    {
                        let epoch = p.epoch;
                        tilebox =
                            tilebox
                                .relative()
                                .child(kit::visible(cx, 90., move |s, _, cx| {
                                    let p = &mut s.desk.storage_panel;
                                    let v = &s.desk.storage;
                                    if s.resting
                                        || s.busy
                                        || v.busy
                                        || p.epoch != epoch
                                        || !p.grid
                                        || !p.auto_thumbs
                                        || p.editing.is_some()
                                    {
                                        return;
                                    }
                                    let keys: Vec<_> = p
                                        .order
                                        .iter()
                                        .skip(idx)
                                        .take(8)
                                        .filter_map(|&i| v.items.get(i))
                                        .filter(|i| {
                                            !i.folder
                                                && i.size <= 4 * 1024 * 1024
                                                && is_picture(&i.key)
                                                && !p.skipped.contains(&i.key)
                                                && p.images.get(&i.key).is_none()
                                        })
                                        .map(|i| i.key.clone())
                                        .collect();
                                    if !keys.is_empty() {
                                        p.fetching = keys.clone();
                                        s.storage_dispatch(O::Thumbnails(keys), cx)
                                    }
                                }));
                    }
                    tilebox = tilebox.child(row().h(px(90.)).justify_center().child(kit::glyph(
                        if item.folder { "folder" } else { "text" },
                        kit::tokens().muted,
                        32.,
                    )));
                }
                let line = row()
                    .w_full()
                    .gap_0()
                    .id(("grid-line", idx))
                    .child(check)
                    .child(tile);
                rows = rows.child(
                    tilebox
                        .child(self.storage_entry_menu(cx, line, idx, item))
                        .child(hint(meta).truncate()),
                );
            } else {
                let bar = kit::table_row(SharedString::from(format!("row{idx}")), selected)
                    .h(height)
                    .gap_1()
                    .child(check)
                    .child(tile)
                    .child(
                        hint(if item.folder {
                            "—".into()
                        } else {
                            size(item.size)
                        })
                        .w(px(if p.narrow { 72. } else { 94. }))
                        .truncate(),
                    )
                    .when(!p.narrow, |r| {
                        r.child(
                            hint(
                                item.modified
                                    .get(..16)
                                    .unwrap_or(&item.modified)
                                    .replace('T', " "),
                            )
                            .w(px(135.))
                            .truncate(),
                        )
                    });
                rows = rows.child(self.storage_entry_menu(cx, bar, idx, item));
            }
        }
        rows
    }
    fn storage_links(&self, cx: &Ctx, key: &str, id: &str) -> Div {
        let k = key.to_string();
        let style = Style::enabled(!self.desk.storage.busy);
        toolbar()
            .child(
                div()
                    .w(px(176.))
                    .child(kit::input(&self.desk.storage_panel.fields[8])),
            )
            .child(tool(
                cx,
                format!("signed{id}"),
                "clock",
                "复制限时链接",
                "输入有效秒数，链接含公开访问标识",
                style,
                move |s, _, cx| {
                    let ttl = s.desk.storage_panel.value(8, cx);
                    let sec = if ttl.trim().is_empty() {
                        3600
                    } else {
                        ttl.trim().parse().unwrap_or(0)
                    };
                    s.storage_dispatch(O::CopyLink(k.clone(), Some(sec)), cx)
                },
            ))
            .child(action(
                cx,
                format!("direct{id}"),
                "link",
                "复制直链",
                style,
                O::CopyLink(key.to_string(), None),
            ))
    }
    fn storage_preview(&self, cx: &Ctx, pv: &dj_studio::storage::Preview) -> Div {
        let p = &self.desk.storage_panel;
        let k = pv.key.clone();
        let style = Style::enabled(!self.desk.storage.busy);
        let mut preview = card().flex_none().child(
            toolbar()
                .child(badge("预览"))
                .child(label(k.clone()).flex_1().truncate())
                .child(tool(
                    cx,
                    "download-preview",
                    "download",
                    "下载",
                    "选择目标目录",
                    style,
                    move |s, _, cx| {
                        let key = k.clone();
                        s.storage_download(vec![key], cx)
                    },
                ))
                .child(action(
                    cx,
                    "close-preview",
                    "close",
                    "关闭",
                    style,
                    O::ClosePreview,
                )),
        );
        if let Some(i) = self.desk.storage.items.iter().find(|i| i.key == pv.key) {
            preview = preview.child(hint(format!(
                "{} · {} 字节 · {}",
                pv.mime, i.size, i.modified
            )));
        }
        if let Some(text) = &pv.text {
            let value = text.clone();
            preview = preview
                .child(tool(
                    cx,
                    "copy-text",
                    "copy",
                    "复制全文",
                    "保留原始换行",
                    Style::Normal,
                    move |s, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        s.notice = "已复制全文".into();
                        cx.notify()
                    },
                ))
                .child(
                    div()
                        .id("preview-text")
                        .h(px(260.))
                        .overflow_scrollbar()
                        .child(div().flex_none().child(text.clone())),
                );
        }
        if let Some(image) = &p.image {
            let factor = p.zoom as f32 / 100.;
            let key = pv.key.clone();
            preview = preview
                .child(
                    toolbar()
                        .child(hint(format!("{} × {} · {}%", pv.width, pv.height, p.zoom)))
                        .child(tool(
                            cx,
                            "zoom-out",
                            "collapse",
                            "缩小",
                            "",
                            Style::enabled(p.zoom > 25),
                            |s, _, cx| {
                                s.desk.storage_panel.zoom -= 25;
                                cx.notify()
                            },
                        ))
                        .child(tool(
                            cx,
                            "zoom-in",
                            "expand",
                            "放大",
                            "",
                            Style::enabled(p.zoom < 400),
                            |s, _, cx| {
                                s.desk.storage_panel.zoom += 25;
                                cx.notify()
                            },
                        ))
                        .child(action(cx, "rotate", "rotate", "旋转", style, O::Rotate))
                        .child(tool(
                            cx,
                            "reset",
                            "undo",
                            "复位",
                            "重新读取原图",
                            style,
                            move |s, _, cx| {
                                s.desk.storage_panel.zoom = 100;
                                s.storage_dispatch(O::Preview(key.clone()), cx)
                            },
                        )),
                )
                .child(
                    div()
                        .id("preview-image")
                        .h(px(340.))
                        .overflow_scrollbar()
                        .child(
                            img(image.clone())
                                .flex_none()
                                .w(px(510. * factor))
                                .h(px(320. * factor))
                                .object_fit(ObjectFit::Contain),
                        ),
                );
        }
        if pv.media {
            let mut controls = toolbar()
                .child(hint(format!(
                    "{} / {}",
                    clock(pv.position_ms),
                    clock(pv.duration_ms)
                )))
                .child(action(
                    cx,
                    "rewind",
                    "arrow-left",
                    "后退 10 秒",
                    style,
                    O::Seek(pv.position_ms.saturating_sub(10000)),
                ))
                .child(action(
                    cx,
                    "play",
                    "play",
                    if pv.playing { "暂停" } else { "播放" },
                    style,
                    if pv.playing {
                        O::Pause
                    } else {
                        O::Play(pv.rate)
                    },
                ))
                .child(action(
                    cx,
                    "forward",
                    "arrow-right",
                    "前进 10 秒",
                    style,
                    O::Seek(pv.position_ms + 10000),
                ));
            for rate in [50, 100, 125, 150, 200] {
                controls = controls.child(action(
                    cx,
                    format!("rate{rate}"),
                    "clock",
                    format!("{}×", rate as f32 / 100.),
                    Style::toggle(rate == pv.rate),
                    O::Play(rate),
                ));
            }
            preview = preview.child(controls);
        }
        preview.child(self.storage_links(cx, &pv.key, "preview"))
    }
}
