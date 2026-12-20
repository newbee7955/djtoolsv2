use super::*;
use dj_studio::album::{DatePreset, GridDensity, Op as AlbumOp, PhotoCard};

impl Desktop {
    pub(super) fn album_photo_thumb(
        &self,
        card: &PhotoCard,
        size: f32,
        cx: &mut Ctx,
    ) -> Stateful<Div> {
        let p = &self.desk.album_panel;
        let thumb_img = p.thumbs.get(&(card.source_id.clone(), card.id)).cloned();
        let pid = card.id;
        let selected = p.selected_ids.contains(&pid);

        let mut box_el = col()
            .id(format!("album-card-{pid}"))
            .relative()
            .when(card.media_type == "image" && !self.resting, |d| {
                d.child(self.album_probe(pid, cx))
            })
            .w(px(size))
            .gap_1()
            .p_1()
            .rounded(kit::radius())
            .border_1()
            .border_color(rgb(if selected {
                kit::tokens().accent
            } else {
                kit::tokens().border
            }))
            .bg(rgb(if selected {
                kit::tokens().selected
            } else {
                kit::tokens().panel
            }))
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
            .on_click(cx.listener(move |s, _, _, cx| {
                if !s.busy {
                    s.desk.album_panel.zoom_pct = 100;
                    s.album_dispatch(AlbumOp::OpenPhoto(pid), cx);
                }
            }))
            .child(
                div()
                    .w_full()
                    .h(px(size - 16.0))
                    .rounded(kit::radius())
                    .bg(rgb(kit::tokens().sidebar))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when_some(thumb_img, |d, im| {
                        d.child(img(im).w_full().h_full().object_fit(ObjectFit::Cover))
                    })
                    .when(
                        !self
                            .desk
                            .album_panel
                            .thumbs
                            .contains_key(&(card.source_id.clone(), pid)),
                        |d| {
                            d.child(hint(if card.media_type == "video" {
                                "视频"
                            } else if p.missing.contains(&pid) {
                                "暂无预览"
                            } else {
                                "加载中"
                            }))
                        },
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .child(small(
                        cx,
                        format!("sel-{pid}"),
                        if selected { "☑" } else { "☐" },
                        selected,
                        move |s, _, cx| {
                            cx.stop_propagation();
                            if !s.desk.album_panel.selected_ids.remove(&pid) {
                                s.desk.album_panel.selected_ids.insert(pid);
                            }
                            cx.notify();
                        },
                    ))
                    .child(hint(short(&card.file_name, 14)).flex_1()),
            );

        if !card.place_name.is_empty() || !card.dominant_color.is_empty() {
            let meta = if !card.place_name.is_empty() {
                card.place_name.clone()
            } else {
                card.dominant_color.clone()
            };
            box_el = box_el.child(hint(short(&meta, 14)));
        }
        box_el
    }

    pub(super) fn album_timeline_view(&self, cx: &mut Ctx) -> Stateful<Div> {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let mut page = col()
            .flex_1()
            .p_4()
            .gap_4()
            .id("timeline-body")
            .when(!a.timeline_months.is_empty(), |d| d.pr(px(124.)))
            .overflow_y_scroll()
            .track_scroll(&p.photo_scroll);

        if a.sources.is_empty() {
            return page.vertical_scrollbar(&p.photo_scroll).child(
                card()
                    .flex_none()
                    .gap_3()
                    .child(title("欢迎使用时光相册"))
                    .child(label("支持添加本机照片文件夹，或挂载 AWS S3 / 阿里云 OSS / 腾讯云 COS / MinIO / Cloudflare R2 只读云相册。扫描与缩略图缓存均保存在当前配置私有目录下。"))
                    .child(row().gap_2().child(btn(cx, "tl-add-local", "选择本机照片目录", true, |s, _, cx| {
                        s.pick(Pick::Directory, cx, |s, path, _, cx| {
                            s.album_dispatch(AlbumOp::AddLocalSource(path), cx);
                        });
                    })).child(btn(cx, "tl-add-s3", "配置对象存储云相册", false, |s, _, cx| {
                        s.desk.album_panel.show_source_modal = true;
                        cx.notify();
                    }))),
            );
        }

        // Source switcher chips
        let mut src_bar = row().flex_wrap().gap_2().child(hint("相册来源："));
        for src in &a.sources {
            let sid = src.id.clone();
            let active = a.active_source_id.as_deref() == Some(sid.as_str());
            src_bar = src_bar.child(small(
                cx,
                format!("src-chip-{sid}"),
                format!(
                    "{} · {} ({})",
                    if src.kind == dj_studio::album::SourceKind::S3 {
                        "云"
                    } else {
                        "本机"
                    },
                    short(&src.name, 14),
                    src.photo_count
                ),
                active,
                move |s, _, cx| s.album_dispatch(AlbumOp::SelectSource(sid.clone()), cx),
            ));
        }
        page = page.child(src_bar);

        // On This Day banner (AL-010)
        if !a.on_this_day.is_empty() {
            let mut otd = row().flex_wrap().gap_2();
            for item in a.on_this_day.iter().take(6) {
                let pid = item.id;
                let image = p.thumbs.get(&(item.source_id.clone(), pid)).cloned();
                let t = kit::tokens();
                let preview = div()
                    .w_full()
                    .h(px(100.))
                    .overflow_hidden()
                    .relative()
                    .when(!self.resting, |d| d.child(self.album_probe(pid, cx)))
                    .rounded(kit::radius())
                    .bg(rgb(t.sidebar))
                    .flex()
                    .items_center()
                    .justify_center();
                let preview = if let Some(im) = image {
                    preview.child(img(im).size_full().object_fit(ObjectFit::Cover))
                } else {
                    preview.child(hint("预览照片"))
                };
                otd = otd.child(
                    col()
                        .id(format!("otd-{pid}"))
                        .flex_none()
                        .w(px(148.))
                        .p_1()
                        .gap_1()
                        .rounded(kit::radius())
                        .cursor_pointer()
                        .border_1()
                        .border_color(rgb(t.border))
                        .bg(rgb(t.panel))
                        .hover(move |d| {
                            d.bg(rgb(kit::tokens().selected))
                                .border_color(rgb(kit::tokens().accent))
                        })
                        .tab_index(0)
                        .focus_visible(|d| d.border_color(rgb(kit::tokens().focus)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !s.busy {
                                s.desk.album_panel.zoom_pct = 100;
                                s.album_dispatch(AlbumOp::OpenPhoto(pid), cx);
                            }
                        }))
                        .child(preview)
                        .child(row().justify_center().child(hint(item.date_day.clone()))),
                );
            }
            page = page.child(
                card()
                    .flex_none()
                    .gap_2()
                    .child(title("往年今日回忆"))
                    .child(otd),
            );
        }

        // Multi-condition filter bar (AL-011..AL-013)
        let f = a.filter.clone();
        let mut date_row = row().flex_wrap().gap_2();
        for (preset, label_txt) in [
            (DatePreset::All, "全部日期"),
            (DatePreset::ThisYear, "今年"),
            (DatePreset::LastYear, "去年"),
            (DatePreset::Custom, "自定义范围"),
        ] {
            let mut nf = f.clone();
            nf.date_preset = preset;
            date_row = date_row.child(small(
                cx,
                format!("dp-{preset:?}"),
                label_txt,
                f.date_preset == preset,
                move |s, _, cx| s.apply_album_filter(nf.clone(), cx),
            ));
        }

        let mut color_row = row().flex_wrap().gap_1().child(hint("主色调："));
        for c in [
            "", "红", "橙", "黄", "绿", "青", "蓝", "紫", "粉", "白", "灰", "黑",
        ] {
            let mut nf = f.clone();
            nf.color = c.to_string();
            let text = if c.is_empty() { "全部" } else { c };
            color_row = color_row.child(small(
                cx,
                format!("col-{text}"),
                text,
                f.color == c,
                move |s, _, cx| s.apply_album_filter(nf.clone(), cx),
            ));
        }

        let density_row = row()
            .flex_wrap()
            .gap_2()
            .child(hint("视图密度："))
            .child(small(
                cx,
                "dens-c",
                "紧凑",
                p.density == GridDensity::Compact,
                |s, _, cx| {
                    s.desk.album_panel.density = GridDensity::Compact;
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "dens-s",
                "标准",
                p.density == GridDensity::Standard,
                |s, _, cx| {
                    s.desk.album_panel.density = GridDensity::Standard;
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "dens-l",
                "大图",
                p.density == GridDensity::Large,
                |s, _, cx| {
                    s.desk.album_panel.density = GridDensity::Large;
                    cx.notify();
                },
            ))
            .child(small(cx, "flt-shot", "仅看截图", f.only_screenshots, {
                let mut nf = f.clone();
                nf.only_screenshots = !nf.only_screenshots;
                move |s, _, cx| s.apply_album_filter(nf.clone(), cx)
            }))
            .child(small(
                cx,
                "flt-trash",
                if f.include_deleted {
                    "查看回收站 (开启)"
                } else {
                    "回收站"
                },
                f.include_deleted,
                {
                    let mut nf = f.clone();
                    nf.include_deleted = !nf.include_deleted;
                    move |s, _, cx| s.apply_album_filter(nf.clone(), cx)
                },
            ));

        let mut filter_card = card()
            .flex_none()
            .gap_2()
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().child(kit::search(&p.search_input)))
                    .child(btn(cx, "tl-apply-search", "筛选", true, |s, _, cx| {
                        let mut nf = s.desk.album.filter.clone();
                        nf.query = s.desk.album_panel.search_input.read(cx).value().to_string();
                        if nf.date_preset == DatePreset::Custom {
                            nf.date_from = s
                                .desk
                                .album_panel
                                .date_from_input
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                            nf.date_to = s
                                .desk
                                .album_panel
                                .date_to_input
                                .read(cx)
                                .value()
                                .trim()
                                .to_string();
                        }
                        s.apply_album_filter(nf, cx);
                    }))
                    .child(btn(
                        cx,
                        "tl-reset-filter",
                        "重置全部条件",
                        false,
                        |s, w, cx| s.reset_timeline(w, cx),
                    )),
            )
            .child(date_row)
            .when(f.date_preset == DatePreset::Custom, |d| {
                d.child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(kit::input(&p.date_from_input)))
                        .child(div().flex_1().child(kit::input(&p.date_to_input))),
                )
            })
            .child(color_row)
            .child(density_row);

        if !f.smart_tag.is_empty() || !f.place_name.is_empty() || !f.person_ids.is_empty() {
            filter_card = filter_card.child(hint(format!(
                "当前附加筛选：场景[{}] 地点[{}] 人物数[{}]",
                f.smart_tag,
                f.place_name,
                f.person_ids.len()
            )));
        }
        page = page.child(filter_card);

        // Batch bar
        if !p.selected_ids.is_empty() {
            let ids: Vec<i64> = p.selected_ids.iter().copied().collect();
            let count = ids.len();
            let mut batch = row()
                .flex_wrap()
                .p_3()
                .rounded(kit::radius())
                .bg(rgb(kit::tokens().selected))
                .gap_2()
                .child(badge(format!("已选中 {count} 张照片")));
            if f.include_deleted {
                batch = batch
                    .child(btn(cx, "tl-restore", "从回收站恢复", true, {
                        let ids = ids.clone();
                        move |s, _, cx| {
                            s.desk.album_panel.selected_ids.clear();
                            s.album_dispatch(AlbumOp::RestorePhotos(ids.clone()), cx);
                        }
                    }))
                    .child(btn(cx, "tl-purge", "清理本地索引", false, {
                        let ids = ids.clone();
                        move |s, _, cx| {
                            let ids = ids.clone();
                            s.confirm(
                                "仅清除本地缩略图和索引记录（不改动源磁盘文件）？",
                                cx,
                                move |s, _, cx| {
                                    s.desk.album_panel.selected_ids.clear();
                                    s.album_dispatch(AlbumOp::PurgePhotos(ids.clone()), cx);
                                },
                            );
                        }
                    }));
            } else {
                batch = batch
                    .child(btn(
                        cx,
                        "tl-batch-vision",
                        "批量计算视觉标签",
                        false,
                        {
                            let ids = ids.clone();
                            let cur_gen = a.source_gen;
                            move |s, _, cx| {
                                s.album_dispatch(
                                    AlbumOp::RunBatchVision {
                                        source_gen: cur_gen,
                                        photo_ids: ids.clone(),
                                    },
                                    cx,
                                );
                            }
                        },
                    ))
                    .child(btn(cx,"tl-scenes","AI 场景归类",false,{
                        let ids=ids.clone();
                        move |s,_,cx|{
                            let Some(model)=s.desk.ai.chat("vision") else{return s.alert("请先在全局 AI 服务中配置视觉模型",cx)};
                            let selection=dj_studio::selection(model);
                            let ids=ids.clone();
                            s.confirm(format!("将所选 {} 张照片的缩放图逐张发送给视觉模型 {} 识别场景，可能产生费用。继续？",ids.len(),model.model),cx,move |s,_,cx|{
                                let p=&mut s.desk.album_panel;
                                p.scene_model=selection;p.scene_queue=ids;s.next_scene(cx);
                            });
                        }
                    }))
                    .child(btn(cx, "tl-batch-trash", "移入相册回收站", false, {
                        let ids = ids.clone();
                        move |s, _, cx| {
                            s.desk.album_panel.selected_ids.clear();
                            s.album_dispatch(AlbumOp::TrashPhotos(ids.clone()), cx);
                        }
                    }));
            }
            batch = batch.child(small(
                cx,
                "tl-clear-sel",
                "取消选择",
                false,
                |s, _, cx| {
                    s.desk.album_panel.selected_ids.clear();
                    cx.notify();
                },
            ));
            page = page.child(batch);
        }

        let loaded = a.sections.iter().map(|g| g.photos.len()).sum::<usize>();
        if a.total_photos > 0 {
            let start = a.timeline_start;
            let mut nav = row()
                .gap_2()
                .flex_wrap()
                .child(title("时间轴"))
                .child(badge(format!(
                    "{}–{} / {} 张",
                    start + 1,
                    (start + loaded).min(a.total_photos),
                    a.total_photos
                )))
                .child(small(cx, "tl-home", "回到顶部", false, |s, _, cx| {
                    s.desk.album_panel.scroll_epoch =
                        s.desk.album_panel.scroll_epoch.wrapping_add(1);
                    s.album_dispatch(AlbumOp::TimelinePage(0), cx)
                }))
                .child(btn(
                    cx,
                    "tl-slide",
                    "放映当前相册",
                    true,
                    |s, _, cx| s.start_slides(0, None, cx),
                ));
            if let Some(&(_, offset, n)) = a
                .timeline_months
                .iter()
                .find(|(_, off, n)| (*off..*off + *n).contains(&start))
            {
                nav = nav.child(small(
                    cx,
                    "month-show",
                    "放映此月份",
                    false,
                    move |s, _, cx| s.start_slides(offset, Some(n), cx),
                ));
            }
            page = page.child(nav.flex_none());
        }
        // Photo timeline grouped by day (AL-009)
        let card_size = match p.density {
            GridDensity::Compact => 124.0,
            GridDensity::Standard => 160.0,
            GridDensity::Large => 210.0,
        };
        if a.sections.is_empty() {
            page = page.child(card().child(label("当前筛选条件下没有匹配的照片。")));
        } else {
            let mut index = 3
                + usize::from(!a.on_this_day.is_empty())
                + usize::from(!p.selected_ids.is_empty());
            let low = p.photo_scroll.top_item().saturating_sub(2);
            let high = p.photo_scroll.bottom_item() + 3;
            let dims = (
                p.viewport.0 as usize,
                card_size as usize,
                kit::tokens().font_size as usize,
                index,
            );
            let stable = p.reflow.replace(dims) == dims;
            for sec in &a.sections {
                // A very large day is split into bounded grids. Retain measured
                // extents for clipped blocks so the scroll thumb and rail stay stable.
                for (part, photos) in sec.photos.chunks(30).enumerate() {
                    let at = index;
                    index += 1;
                    if stable && (at < low || at > high) {
                        if let Some(prev) = p
                            .photo_scroll
                            .bounds_for_item(at)
                            .filter(|b| b.size.height > px(0.))
                        {
                            page = page.child(div().h(prev.size.height).flex_none());
                            continue;
                        }
                    }
                    let mut grid = row().flex_wrap().gap_2();
                    for photo in photos {
                        grid = grid.child(self.album_photo_thumb(photo, card_size, cx));
                    }
                    page = page.child(
                        col()
                            .flex_none()
                            .gap_2()
                            .when(part == 0, |d| {
                                d.child(
                                    row()
                                        .gap_2()
                                        .child(title(sec.label.clone()))
                                        .child(badge(format!("{} 项", sec.count))),
                                )
                            })
                            .child(grid),
                    );
                }
            }
        }
        let at = a.timeline_start + loaded;
        let epoch = p.scroll_epoch;
        let generation = a.source_gen;
        if a.total_photos > 0 {
            page = page.child(kit::more(
                cx,
                "timeline-more",
                at,
                Some(a.total_photos),
                self.busy,
                p.failed_at == Some(at),
                move |s, _, cx| {
                    let p = &mut s.desk.album_panel;
                    let a = &s.desk.album;
                    if s.resting
                        || p.tab != AlbumTab::Timeline
                        || p.scroll_epoch != epoch
                        || p.append.is_some()
                        || a.source_gen != generation
                        || a.selected_photo.is_some()
                        || at
                            != a.timeline_start
                                + a.sections.iter().map(|g| g.photos.len()).sum::<usize>()
                    {
                        return;
                    }
                    let ids = a
                        .timeline_ids
                        .iter()
                        .skip(at)
                        .take(60)
                        .copied()
                        .collect::<Vec<_>>();
                    if ids.is_empty() {
                        return;
                    }
                    p.append = Some((epoch, at));
                    p.failed_at = None;
                    s.album_dispatch(
                        AlbumOp::AppendTimeline {
                            source_gen: generation,
                            start: at,
                            ids,
                        },
                        cx,
                    );
                },
            ));
        }
        // GPUI adds the scrollbar layer as a child. Keep it *after* every
        // measured block so top_item() and bounds_for_item() use the very
        // same indices as the month rail and off-screen placeholders.
        page.vertical_scrollbar(&p.photo_scroll)
    }

    pub(super) fn timeline_rail(&self, cx: &mut Ctx) -> Div {
        use gpui::component::scroll::{Scrollbar, ScrollbarMode};
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let year = |month: &str| {
            month
                .get(..4)
                .filter(|_| month.as_bytes().get(4) == Some(&b'-'))
                .unwrap_or("未知")
                .to_owned()
        };
        // Source chips, filter panel, pager and optional banners precede the daily groups.
        let before =
            3 + usize::from(!a.on_this_day.is_empty()) + usize::from(!p.selected_ids.is_empty());
        let day = p.photo_scroll.top_item().saturating_sub(before);
        let visible = a.timeline_start
            + a.sections
                .iter()
                .flat_map(|sec| sec.photos.chunks(30))
                .take(day)
                .map(|photos| photos.len())
                .sum::<usize>();
        let active = a
            .timeline_months
            .iter()
            .find(|(_, off, n)| {
                (*off..*off + *n).contains(&visible.min(a.total_photos.saturating_sub(1)))
            })
            .unwrap_or(&a.timeline_months[0]);
        let mut years = Vec::new();
        for (name, _, _) in &a.timeline_months {
            let y = year(name);
            if years.last() != Some(&y) {
                years.push(y)
            }
        }
        let in_picker = p.rail_year.as_deref() == Some("years");
        let selected = p
            .rail_year
            .as_ref()
            .filter(|y| years.contains(y))
            .cloned()
            .unwrap_or_else(|| year(&active.0));
        let mut rows = col()
            .id("calendar-items")
            .overflow_y_scroll()
            .track_scroll(&p.rail_scroll)
            .flex_1()
            .pr_2()
            .gap_1();
        if in_picker {
            for y in years.iter() {
                let show = y.clone();
                rows = rows.child(small(
                    cx,
                    format!("yr-{y}"),
                    y.clone(),
                    year(&active.0) == *y,
                    move |s, _, cx| {
                        s.desk.album_panel.rail_year = Some(show.clone());
                        s.desk.album_panel.rail_scroll = ScrollHandle::default();
                        cx.notify()
                    },
                ));
            }
        } else {
            for (name, off, n) in a
                .timeline_months
                .iter()
                .filter(|(m, _, _)| year(m) == selected)
            {
                let offset = *off;
                let on = active.1 == offset;
                let text = name
                    .get(5..)
                    .and_then(|m| m.parse::<u8>().ok())
                    .map_or("未知".into(), |m| format!("{m}月"));
                rows = rows.child(
                    row()
                        .id(format!("jump-{offset}"))
                        .h(px(30.))
                        .flex_none()
                        .px_2()
                        .gap_1()
                        .rounded(kit::radius())
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|d| {
                            d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                        })
                        .hover(|d| d.bg(rgb(kit::tokens().hover)))
                        .when(on, |d| {
                            d.bg(rgb(kit::tokens().selected))
                                .text_color(gpui::rgb(kit::tokens().on_selected))
                                .font_weight(FontWeight::SEMIBOLD)
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.album_dispatch(AlbumOp::TimelinePage(offset), cx)
                        }))
                        .child(div().size(px(6.)).rounded_full().bg(rgb(if on {
                            kit::tokens().accent
                        } else {
                            kit::tokens().border
                        })))
                        .child(div().text_size(kit::font(-1.)).child(text))
                        .child(div().flex_1())
                        .child(hint(n.to_string())),
                );
            }
        }
        let count = if in_picker {
            years.len()
        } else {
            a.timeline_months
                .iter()
                .filter(|(n, _, _)| year(n) == selected)
                .count()
        };
        let h = (count as f32 * 34. + 84.).min((p.viewport.1 - 214.).max(150.));
        col()
            .absolute()
            .right(px(12.))
            .top(px(18.))
            .w(px(102.))
            .h(px(h))
            .max_h(relative(0.92))
            .border_1()
            .border_color(rgb(kit::tokens().border))
            .bg(rgb(kit::tokens().panel))
            .rounded(kit::radius())
            .shadow_md()
            .p_1()
            .gap_1()
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(small(
                cx,
                "pick-year",
                if in_picker {
                    "返回月份".into()
                } else {
                    format!("{selected}  ▾")
                },
                true,
                move |s, _, cx| {
                    let p = &mut s.desk.album_panel;
                    p.rail_year = (!in_picker).then(|| "years".to_string());
                    p.rail_scroll = ScrollHandle::default();
                    cx.notify()
                },
            ))
            .child(
                col().relative().flex_1().child(rows).child(
                    div().absolute().inset_0().child(
                        Scrollbar::vertical(&p.rail_scroll)
                            .id("calendar-scroll")
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                ),
            )
            .child(small(cx, "rail-top", "↑ 顶部", false, |s, _, cx| {
                s.album_dispatch(AlbumOp::TimelinePage(0), cx)
            }))
    }
}

use gpui::component::scroll::ScrollableElement as _;
