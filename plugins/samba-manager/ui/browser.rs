use super::*;
use crate::dialog::Pick;

use std::rc::Rc;

#[derive(Default)]
pub(super) struct Order {
    key: Option<(usize, String, SortBy, bool)>,
    indices: Rc<Vec<usize>>,
}

type VisibleMedia = Rc<std::cell::RefCell<Vec<usize>>>;

impl Desktop {
    // GPUI lays out off-screen children too. The effective clip at prepaint
    // accounts for both the viewport and nested scroll containers.
    fn smb_thumbnail(&self, ent: &SambaEntry, idx: usize, visible: &VisibleMedia, cx: &Ctx) -> Div {
        let p = &self.desk.smb_panel;
        let image = is_image_ext(&ent.ext);
        let video = is_video_ext(&ent.ext);
        let kind = if ent.is_dir {
            "目录"
        } else if image {
            "图片"
        } else if video {
            "视频"
        } else if is_text_ext(&ent.ext) {
            "文本"
        } else {
            "文件"
        };
        let mut tile = div()
            .relative()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(kit::radius())
            .bg(gpui::rgb(kit::tokens().sidebar))
            .overflow_hidden();
        tile = if p.view_mode == ViewMode::Grid {
            tile.w_full().h(px(108.))
        } else {
            tile.w(px(68.)).h(px(44.))
        };
        let visible = visible.clone();
        let view = cx.weak_entity();
        let dir_gen = self.desk.smb.dir_gen;
        tile = tile.child(
            canvas(
                move |bounds, w, cx| {
                    if !bounds.intersects(&w.content_mask().bounds) {
                        return;
                    }
                    let first = visible.borrow().is_empty();
                    visible.borrow_mut().push(idx);
                    if first {
                        w.defer(cx, move |_, cx| {
                            let _ = view.update(cx, |s, cx| {
                                s.smb_visible_thumbnails(dir_gen, &visible.borrow(), cx)
                            });
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        if ent.is_dir || !(image || video) {
            return tile.child(badge(kind));
        }
        if let Some(t) = p.thumbs.get(&ent.path) {
            let colors = kit::tokens();
            let large = p.view_mode == ViewMode::Grid;
            tile.child(img(t.clone()).size_full().object_fit(ObjectFit::Contain))
                .when(video, |d| {
                    // Type remains distinguishable once the fallback badge disappears.
                    d.child(
                        div()
                            .absolute()
                            .bottom(kit::space(0.5))
                            .right(kit::space(0.5))
                            .rounded_full()
                            .bg(gpui::rgb(colors.button))
                            .size(px(if large { 24. } else { 16. }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(kit::glyph(
                                "play",
                                colors.on_button,
                                if large { 15. } else { 11. },
                            )),
                    )
                })
        } else if p.pending.contains(&ent.path) {
            tile.child(badge("加载中…"))
        } else {
            tile.child(badge(kind))
        }
    }

    fn smb_visible_thumbnails(&mut self, dir_gen: u64, visible: &[usize], cx: &mut Ctx) {
        if self.busy || self.desk.smb.dir_gen != dir_gen {
            return;
        }
        let Some(profile_id) = self.desk.smb.active_profile_id.clone() else {
            return;
        };
        let p = &mut self.desk.smb_panel;
        if p.hidden
            || p.modal != ModalKind::None
            || self.desk.smb.video_info.is_some()
            || p.picture.is_some()
            || p.text.is_some()
        {
            return;
        }
        let indices = p.order.borrow().indices.clone();
        let Some(&last) = visible.last() else {
            return;
        };
        p.visible_ids.clear();
        p.visible_ids.extend(
            visible
                .iter()
                .filter_map(|&i| indices.get(i).copied())
                .take(32),
        );
        // Prioritize the rows on screen, then at most two adjacent files.
        // Limit the working set below the cache budget to prevent eviction loops.
        let wanted: Vec<_> = visible
            .iter()
            .copied()
            .chain(last + 1..last + 3)
            .filter_map(|i| indices.get(i).and_then(|&index| p.entries.get(index)))
            .filter(|e| !e.is_dir && (is_image_ext(&e.ext) || is_video_ext(&e.ext)))
            .take(192)
            .collect();
        p.thumbs.set_budget(
            ((wanted.len() + 4) * (256 << 10)).clamp(8 << 20, 48 << 20),
            cx,
        );
        if !p.pending.is_empty() && !wanted.iter().any(|e| p.pending.contains(&e.path)) {
            p.pending.clear();
            self.smb_dispatch(SmbOp::CancelThumbnails { dir_gen }, cx);
            return;
        }
        p.failures
            .retain(|path| wanted.iter().any(|e| &e.path == path));
        let mut items = Vec::new();
        for entry in wanted {
            if p.pending.len() >= 10 {
                break;
            }
            if p.thumbs.contains_key(&entry.path)
                || p.failures.contains(&entry.path)
                || !p.pending.insert(entry.path.clone())
            {
                continue;
            }
            items.push(api::ThumbRequestItem {
                path: entry.path.clone(),
                ext: entry.ext.clone(),
                size: entry.size,
                mtime_ms: entry.mtime_ms,
            });
        }
        if !items.is_empty() {
            self.smb_dispatch(
                SmbOp::RequestThumbnails {
                    profile_id,
                    dir_gen,
                    items,
                },
                cx,
            );
        }
    }

    fn filtered_sorted_entries(&self, cx: &App) -> Rc<Vec<usize>> {
        let p = &self.desk.smb_panel;
        let q = p.search_input.read(cx).value().trim().to_ascii_lowercase();
        let key = (p.entries.len(), q, p.sort_by, p.sort_asc);
        let mut order = p.order.borrow_mut();
        if order.key.as_ref() == Some(&key) {
            return order.indices.clone();
        }
        if order
            .key
            .as_ref()
            .is_some_and(|old| old.1 != key.1 || old.2 != key.2 || old.3 != key.3)
        {
            p.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
        let mut items: Vec<usize> = p
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| key.1.is_empty() || e.name.to_ascii_lowercase().contains(&key.1))
            .map(|(i, _)| i)
            .collect();
        items.sort_by(|&i, &j| {
            let a = &p.entries[i];
            let b = &p.entries[j];
            if a.is_dir != b.is_dir {
                return b.is_dir.cmp(&a.is_dir);
            }
            let cmp = match p.sort_by {
                SortBy::Name => a
                    .name
                    .bytes()
                    .map(|v| v.to_ascii_lowercase())
                    .cmp(b.name.bytes().map(|v| v.to_ascii_lowercase())),
                SortBy::Size => a.size.cmp(&b.size),
                SortBy::Mtime => a.mtime_ms.cmp(&b.mtime_ms),
            };
            if p.sort_asc {
                cmp
            } else {
                cmp.reverse()
            }
        });
        order.key = Some(key);
        order.indices = Rc::new(items);
        order.indices.clone()
    }

    fn on_entry_click(&mut self, pid: String, ent: SambaEntry, cx: &mut Ctx) {
        if !ent.is_dir && is_image_ext(&ent.ext) {
            self.smb_open_picture(ent, cx);
            return;
        }
        if self.busy {
            return;
        }
        if ent.is_dir {
            let next_gen = self.desk.smb.dir_gen + 1;
            self.smb_dispatch(
                SmbOp::ListDir {
                    profile_id: pid,
                    path: ent.path,
                    dir_gen: next_gen,
                },
                cx,
            );
        } else if is_text_ext(&ent.ext) {
            self.smb_dispatch(
                SmbOp::PreviewText {
                    profile_id: pid,
                    path: ent.path,
                },
                cx,
            );
        } else if is_video_ext(&ent.ext) {
            self.smb_dispatch(
                SmbOp::OpenVideo {
                    profile_id: pid,
                    path: ent.path,
                },
                cx,
            );
        } else {
            self.smb_dispatch(
                SmbOp::StartDownload {
                    profile_id: pid,
                    remote_path: ent.path,
                    save_path: None,
                },
                cx,
            );
        }
    }

    fn smb_entry(
        &self,
        ent: &SambaEntry,
        idx: usize,
        pid: &str,
        visible: &VisibleMedia,
        grid: bool,
        cx: &Ctx,
    ) -> Div {
        let thumb_box = self.smb_thumbnail(ent, idx, visible, cx);
        let ent_click = ent.clone();
        let ent_dl = ent.clone();
        let ent_ren = ent.clone();
        let ent_del = ent.clone();
        let id_c = pid.to_owned();
        let id_d = pid.to_owned();
        let id_x = pid.to_owned();
        if grid {
            col()
                .w(px(176.))
                .flex_none()
                .p_2()
                .gap_1()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(kit::tokens().border))
                .bg(gpui::rgb(kit::tokens().panel))
                .child(
                    div()
                        .id(("smb-grid-open", idx))
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|d| {
                            d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.on_entry_click(id_c.clone(), ent_click.clone(), cx);
                        }))
                        .child(thumb_box),
                )
                .child(
                    div()
                        .text_size(kit::font(-1.))
                        .font_weight(FontWeight::MEDIUM)
                        .line_clamp(1)
                        .child(ent.name.clone()),
                )
                .child(hint(if ent.is_dir {
                    "文件夹".to_string()
                } else {
                    format_bytes(ent.size)
                }))
                .child(
                    row()
                        .gap_1()
                        .when(!ent.is_dir, |r| {
                            r.child(small(
                                cx,
                                format!("smb-gdl-{idx}"),
                                "下载",
                                false,
                                move |s, _, cx| {
                                    s.smb_dispatch(
                                        SmbOp::StartDownload {
                                            profile_id: id_d.clone(),
                                            remote_path: ent_dl.path.clone(),
                                            save_path: None,
                                        },
                                        cx,
                                    );
                                },
                            ))
                        })
                        .child(small(
                            cx,
                            format!("smb-gren-{idx}"),
                            "改名",
                            false,
                            move |s, w, cx| {
                                s.smb_open_rename(ent_ren.clone(), w, cx);
                            },
                        ))
                        .child(small(
                            cx,
                            format!("smb-gdel-{idx}"),
                            "删除",
                            false,
                            move |s, _, cx| {
                                let target = ent_del.clone();
                                let pid_del = id_x.clone();
                                s.confirm(
                                    format!("确定永久删除「{}」？", target.name),
                                    cx,
                                    move |s, _, cx| {
                                        s.smb_dispatch(
                                            SmbOp::DeleteItem {
                                                profile_id: pid_del,
                                                path: target.path,
                                                is_dir: target.is_dir,
                                            },
                                            cx,
                                        );
                                    },
                                );
                            },
                        )),
                )
        } else {
            row()
                .w_full()
                .gap_3()
                .px_3()
                .py_2()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(kit::tokens().border))
                .bg(gpui::rgb(kit::tokens().panel))
                .child(thumb_box)
                .child(
                    div()
                        .id(("smb-list-open", idx))
                        .flex_1()
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|d| {
                            d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.on_entry_click(id_c.clone(), ent_click.clone(), cx);
                        }))
                        .child(div().line_clamp(1).child(ent.name.clone())),
                )
                .child(hint(if ent.is_dir {
                    "-".to_string()
                } else {
                    format_bytes(ent.size)
                }))
                .when(!ent.is_dir, |r| {
                    r.child(small(
                        cx,
                        format!("smb-ldl-{idx}"),
                        "下载",
                        false,
                        move |s, _, cx| {
                            s.smb_dispatch(
                                SmbOp::StartDownload {
                                    profile_id: id_d.clone(),
                                    remote_path: ent_dl.path.clone(),
                                    save_path: None,
                                },
                                cx,
                            );
                        },
                    ))
                })
                .child(small(
                    cx,
                    format!("smb-lren-{idx}"),
                    "改名",
                    false,
                    move |s, w, cx| {
                        s.smb_open_rename(ent_ren.clone(), w, cx);
                    },
                ))
                .child(small(
                    cx,
                    format!("smb-ldel-{idx}"),
                    "删除",
                    false,
                    move |s, _, cx| {
                        let target = ent_del.clone();
                        let pid_del = id_x.clone();
                        s.confirm(
                            format!("确定永久删除「{}」？", target.name),
                            cx,
                            move |s, _, cx| {
                                s.smb_dispatch(
                                    SmbOp::DeleteItem {
                                        profile_id: pid_del,
                                        path: target.path,
                                        is_dir: target.is_dir,
                                    },
                                    cx,
                                );
                            },
                        );
                    },
                ))
        }
    }

    pub(super) fn smb_browser(&self, cx: &mut Ctx) -> Div {
        let smb = &self.desk.smb;
        let p = &self.desk.smb_panel;

        let Some(pid) = smb.active_profile_id.clone() else {
            return col()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .p_6()
                .gap_3()
                .child(title("未连接 Samba 共享"))
                .child(hint("请在左侧选择一个配置点击连接，或新建 Samba 配置。"))
                .child(small(
                    cx,
                    "smb-empty-add",
                    "新建连接",
                    true,
                    |s, w, cx| {
                        s.smb_open_new_profile(w, cx);
                    },
                ));
        };

        if smb.conn_status != ConnStatus::Connected {
            let status_desc = match &smb.conn_status {
                ConnStatus::Connecting => "正在连接共享，请稍候…".to_string(),
                ConnStatus::Error(err) => format!("连接失败: {err}"),
                ConnStatus::Disconnected => {
                    "当前配置未连接，点击左侧配置或下方按钮重连。".to_string()
                }
                ConnStatus::Connected => String::new(),
            };
            return col()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .p_6()
                .gap_3()
                .child(title("等待共享就绪"))
                .child(hint(status_desc))
                .child(small(cx, "smb-retry-conn", "连接此共享", true, {
                    let id = pid.clone();
                    move |s, _, cx| {
                        s.smb_dispatch(SmbOp::Connect { id: id.clone() }, cx);
                    }
                }));
        }

        // Breadcrumb + path editor bar
        let path_bar = if p.editing_path {
            row()
                .gap_2()
                .flex_1()
                .child(div().flex_1().child(kit::input(&p.path_input)))
                .child(small(cx, "smb-path-go", "跳转", true, {
                    let id = pid.clone();
                    move |s, _, cx| {
                        let clean = s
                            .desk
                            .smb_panel
                            .path_input
                            .read(cx)
                            .value()
                            .trim()
                            .trim_matches(['/', '\\'])
                            .to_string();
                        s.desk.smb_panel.editing_path = false;
                        let next_gen = s.desk.smb.dir_gen + 1;
                        s.smb_dispatch(
                            SmbOp::ListDir {
                                profile_id: id.clone(),
                                path: clean,
                                dir_gen: next_gen,
                            },
                            cx,
                        );
                    }
                }))
                .child(small(cx, "smb-path-cancel", "取消", false, |s, _, cx| {
                    s.desk.smb_panel.editing_path = false;
                    cx.notify();
                }))
        } else {
            let mut crumbs = row().gap_1().flex_1().overflow_x_hidden().child(small(
                cx,
                "smb-crumb-root",
                "根目录",
                smb.current_path.is_empty(),
                {
                    let id = pid.clone();
                    move |s, _, cx| {
                        let next_gen = s.desk.smb.dir_gen + 1;
                        s.smb_dispatch(
                            SmbOp::ListDir {
                                profile_id: id.clone(),
                                path: String::new(),
                                dir_gen: next_gen,
                            },
                            cx,
                        );
                    }
                },
            ));
            let mut acc = String::new();
            for (i, seg) in smb
                .current_path
                .split('/')
                .filter(|s| !s.is_empty())
                .enumerate()
            {
                if !acc.is_empty() {
                    acc.push('/');
                }
                acc.push_str(seg);
                let target = acc.clone();
                let id = pid.clone();
                crumbs = crumbs.child(hint("/")).child(small(
                    cx,
                    format!("smb-crumb-{i}"),
                    seg.to_string(),
                    target == smb.current_path,
                    move |s, _, cx| {
                        let next_gen = s.desk.smb.dir_gen + 1;
                        s.smb_dispatch(
                            SmbOp::ListDir {
                                profile_id: id.clone(),
                                path: target.clone(),
                                dir_gen: next_gen,
                            },
                            cx,
                        );
                    },
                ));
            }
            crumbs.child(small(
                cx,
                "smb-edit-path",
                "输入路径",
                false,
                |s, w, cx| {
                    let cur = s.desk.smb.current_path.clone();
                    s.desk.smb_panel.editing_path = true;
                    s.desk.smb_panel.path_input.update(cx, |f, cx| {
                        f.set_value(cur, w, cx);
                        f.focus(w, cx);
                    });
                    cx.notify();
                },
            ))
        };

        let active_transfers = smb
            .transfers
            .iter()
            .filter(|t| t.status == TransferStatus::Transferring)
            .count();
        let transfer_label = if active_transfers > 0 {
            format!("传输队列 ({active_transfers})")
        } else {
            format!("传输队列 ({})", smb.transfers.len())
        };

        let toolbar = row()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(gpui::rgb(kit::tokens().border))
            .child(small(cx, "smb-up", "上级", false, |s, _, cx| {
                s.smb_navigate_up(cx);
            }))
            .child(small(cx, "smb-refresh", "刷新", false, {
                let id = pid.clone();
                move |s, _, cx| {
                    let cur = s.desk.smb.current_path.clone();
                    let next_gen = s.desk.smb.dir_gen + 1;
                    s.smb_dispatch(
                        SmbOp::ListDir {
                            profile_id: id.clone(),
                            path: cur,
                            dir_gen: next_gen,
                        },
                        cx,
                    );
                }
            }))
            .child(path_bar)
            .child(div().w(px(160.)).child(kit::search(&p.search_input)));

        let action_bar = row()
            .gap_2()
            .px_4()
            .py_2()
            .border_b_1()
            .border_color(gpui::rgb(kit::tokens().border))
            .child(small(cx, "smb-upload", "上传文件", true, {
                let id = pid.clone();
                move |s, _, cx| {
                    let remote_dir = s.desk.smb.current_path.clone();
                    let profile_id = id.clone();
                    s.pick(Pick::Open, cx, move |s, local_path, _, cx| {
                        s.smb_dispatch(
                            SmbOp::StartUpload {
                                profile_id,
                                local_path,
                                remote_dir,
                                overwrite: false,
                            },
                            cx,
                        );
                    });
                }
            }))
            .child(small(
                cx,
                "smb-mkdir",
                "新建文件夹",
                false,
                |s, w, cx| {
                    s.smb_open_mkdir(w, cx);
                },
            ))
            .child(small(
                cx,
                "smb-sort-name",
                if p.sort_by == SortBy::Name {
                    if p.sort_asc {
                        "名称 ↑"
                    } else {
                        "名称 ↓"
                    }
                } else {
                    "名称"
                },
                p.sort_by == SortBy::Name,
                |s, _, cx| {
                    let p = &mut s.desk.smb_panel;
                    if p.sort_by == SortBy::Name {
                        p.sort_asc = !p.sort_asc;
                    } else {
                        p.sort_by = SortBy::Name;
                        p.sort_asc = true;
                    }
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "smb-sort-size",
                if p.sort_by == SortBy::Size {
                    if p.sort_asc {
                        "大小 ↑"
                    } else {
                        "大小 ↓"
                    }
                } else {
                    "大小"
                },
                p.sort_by == SortBy::Size,
                |s, _, cx| {
                    let p = &mut s.desk.smb_panel;
                    if p.sort_by == SortBy::Size {
                        p.sort_asc = !p.sort_asc;
                    } else {
                        p.sort_by = SortBy::Size;
                        p.sort_asc = false;
                    }
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "smb-sort-mtime",
                if p.sort_by == SortBy::Mtime {
                    if p.sort_asc {
                        "时间 ↑"
                    } else {
                        "时间 ↓"
                    }
                } else {
                    "时间"
                },
                p.sort_by == SortBy::Mtime,
                |s, _, cx| {
                    let p = &mut s.desk.smb_panel;
                    if p.sort_by == SortBy::Mtime {
                        p.sort_asc = !p.sort_asc;
                    } else {
                        p.sort_by = SortBy::Mtime;
                        p.sort_asc = false;
                    }
                    cx.notify();
                },
            ))
            .child(div().flex_1())
            .child(small(
                cx,
                "smb-view-toggle",
                if p.view_mode == ViewMode::Grid {
                    "切换列表"
                } else {
                    "切换网格"
                },
                false,
                |s, _, cx| {
                    s.desk.smb_panel.view_mode = match s.desk.smb_panel.view_mode {
                        ViewMode::Grid => ViewMode::List,
                        ViewMode::List => ViewMode::Grid,
                    };
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "smb-open-dl",
                "下载目录",
                false,
                |s, _, cx| {
                    s.smb_dispatch(SmbOp::OpenDownloadDir, cx);
                },
            ))
            .child(small(
                cx,
                "smb-toggle-transfers",
                transfer_label,
                p.show_transfers,
                |s, _, cx| {
                    s.desk.smb_panel.show_transfers = !s.desk.smb_panel.show_transfers;
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "smb-set-sync-dir",
                "设为同步目录…",
                false,
                {
                    let id = pid.clone();
                    move |s, w, cx| {
                        let cur = s.desk.smb.current_path.clone();
                        s.smb_open_new_sync_rule(Some(id.clone()), Some(cur), w, cx);
                    }
                },
            ));

        let order = self.filtered_sorted_entries(cx);
        let grid = p.view_mode == ViewMode::Grid;
        let columns = if grid { p.grid_columns } else { 1 };
        let row_count = order.len().div_ceil(columns);
        let mut body = col()
            .id("smb-entry-scroll")
            .relative()
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .vertical_scrollbar(&p.scroll);
        let weak = cx.weak_entity();
        body = body.child(
            canvas(
                move |bounds, w, cx| {
                    let next = (((f32::from(bounds.size.width) - 18.) / 186.).floor() as usize)
                        .clamp(1, 32);
                    if grid && columns != next {
                        w.defer(cx, move |_, cx| {
                            let _ = weak.update(cx, |s, cx| {
                                let panel = &mut s.desk.smb_panel;
                                let anchor = {
                                    let state = panel.scroll.0.borrow();
                                    let height = state.last_item_size.map_or(1., |v| {
                                        (f32::from(v.contents.height) / row_count.max(1) as f32)
                                            .max(1.)
                                    });
                                    (-f32::from(state.base_handle.offset().y) / height) as usize
                                        * panel.grid_columns
                                };
                                panel.grid_columns = next;
                                panel
                                    .scroll
                                    .scroll_to_item_strict(anchor / next, ScrollStrategy::Top);
                                cx.notify();
                            });
                        });
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        );
        if row_count == 0 {
            if !smb.more_entries {
                body = body.child(hint("当前目录为空或无匹配项。").p_4());
            }
        } else {
            body = body.child(
                uniform_list(
                    "smb-virtual-rows",
                    row_count,
                    cx.processor(move |s, range: std::ops::Range<usize>, _, cx| {
                        let visible = VisibleMedia::default();
                        range
                            .map(|r| {
                                let mut line = div()
                                    .flex()
                                    .w_full()
                                    .gap(px(10.))
                                    .px(px(14.))
                                    .pb(px(if grid { 10. } else { 4. }));
                                for idx in (r * columns)..((r + 1) * columns).min(order.len()) {
                                    let Some(ent) = s.desk.smb_panel.entries.get(order[idx]) else {
                                        continue;
                                    };
                                    line =
                                        line.child(s.smb_entry(ent, idx, &pid, &visible, grid, cx));
                                }
                                line
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&p.scroll)
                .size_full()
                .pt(px(14.)),
            );
        }
        let dir_gen = smb.dir_gen;
        let loaded = p.entries.len();
        col()
            .flex_1()
            .min_h_0()
            .child(toolbar)
            .child(action_bar)
            .when(p.missing_ffmpeg, |d| {
                d.child(
                    hint("部分视频无法生成缩略图。请在应用设置中安装或校验 FFmpeg，再刷新目录。")
                        .px_3(),
                )
            })
            .child(body)
            .when(smb.more_entries && !p.hidden, |d| {
                d.child(kit::more(
                    cx,
                    "smb-more",
                    loaded,
                    None,
                    self.busy,
                    p.loading_entries,
                    move |s, _, cx| {
                        if !s.busy
                            && s.desk.smb.dir_gen == dir_gen
                            && s.desk.smb.more_entries
                            && s.desk.smb_panel.entries.len() == loaded
                            && !s.desk.smb_panel.hidden
                        {
                            s.desk.smb_panel.loading_entries = true;
                            s.smb_dispatch(SmbOp::NextEntries { dir_gen }, cx);
                        }
                    },
                ))
            })
    }

    pub(super) fn smb_transfer_drawer(&self, cx: &mut Ctx) -> Div {
        let transfers = &self.desk.smb.transfers;
        let mut list = col()
            .id("smb-transfer-list")
            .max_h(px(176.))
            .overflow_y_scrollbar()
            .gap_1();
        if transfers.is_empty() {
            list = list.child(hint("暂无上传 / 下载传输记录。").p_2());
        } else {
            for (idx, t) in transfers.iter().enumerate() {
                let kind = match t.kind {
                    api::TransferKind::Upload => "上传",
                    api::TransferKind::Download => "下载",
                };
                let status = match t.status {
                    TransferStatus::Transferring => format!("{}% ({})", t.progress, t.speed),
                    TransferStatus::Completed => "已完成".to_string(),
                    TransferStatus::Failed => {
                        format!("失败: {}", t.error.as_deref().unwrap_or("未知错误"))
                    }
                    TransferStatus::Cancelled => "已取消".to_string(),
                };
                let tid = t.id.clone();
                list = list.child(
                    row()
                        .gap_2()
                        .px_2()
                        .py_1()
                        .rounded(kit::radius())
                        .bg(gpui::rgb(kit::tokens().panel))
                        .border_1()
                        .border_color(gpui::rgb(kit::tokens().border))
                        .child(badge(kind))
                        .child(div().flex_1().line_clamp(1).child(t.file_name.clone()))
                        .child(hint(format!(
                            "{} / {}",
                            format_bytes(t.transferred_bytes),
                            format_bytes(t.total_bytes)
                        )))
                        .child(hint(status))
                        .when(t.status == TransferStatus::Transferring, |r| {
                            let id = tid.clone();
                            r.child(small(
                                cx,
                                format!("smb-tcancel-{idx}"),
                                "取消",
                                false,
                                move |s, _, cx| {
                                    s.smb_dispatch(
                                        SmbOp::CancelTransfer {
                                            task_id: id.clone(),
                                        },
                                        cx,
                                    );
                                },
                            ))
                        }),
                );
            }
        }

        col()
            .border_t_1()
            .border_color(gpui::rgb(kit::tokens().border))
            .bg(gpui::rgb(kit::tokens().sidebar))
            .p_3()
            .gap_2()
            .child(
                row()
                    .gap_2()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("传输队列"))
                    .child(div().flex_1())
                    .child(small(
                        cx,
                        "smb-tclear",
                        "清理已完成",
                        false,
                        |s, _, cx| {
                            s.smb_dispatch(SmbOp::ClearFinishedTransfers, cx);
                        },
                    ))
                    .child(small(cx, "smb-thide", "收起", false, |s, _, cx| {
                        s.desk.smb_panel.show_transfers = false;
                        cx.notify();
                    })),
            )
            .child(list)
    }
}

use gpui::component::scroll::ScrollableElement as _;
