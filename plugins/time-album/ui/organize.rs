use super::*;
use dj_studio::album::{Op as AlbumOp, PhotoFilter};

impl Desktop {
    pub(super) fn album_organize_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let cur_gen = a.source_gen;
        let mut page = col().flex_none().gap_4();

        // Duplicate / burst groups (AL-038)
        let mut dup_col = col().gap_3();
        for g in a.duplicates.iter().take(12) {
            let best_id = g.best_photo_id;
            let non_best: Vec<i64> = g
                .photos
                .iter()
                .filter(|ph| ph.id != best_id)
                .map(|ph| ph.id)
                .collect();
            let mut thumbs_row = row().flex_wrap().gap_2();
            for ph in &g.photos {
                let mut item = self.album_photo_thumb(ph, 136.0, cx);
                if ph.id == best_id {
                    item = item.child(badge("建议保留 · 清晰度优选"));
                }
                thumbs_row = thumbs_row.child(item);
            }
            dup_col = dup_col.child(
                col()
                    .gap_2()
                    .p_2()
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(rgb(kit::tokens().border))
                    .child(
                        row()
                            .gap_2()
                            .child(badge(format!(
                                "相似组 #{} · {} 张",
                                g.group_id,
                                g.photos.len()
                            )))
                            .child(div().flex_1())
                            .when(!non_best.is_empty(), |r| {
                                r.child(small(
                                    cx,
                                    format!("dup-clean-{}", g.group_id),
                                    "将非最佳照片移入回收站",
                                    false,
                                    move |s, _, cx| {
                                        s.album_dispatch(
                                            AlbumOp::TrashPhotos(non_best.clone()),
                                            cx,
                                        );
                                    },
                                ))
                            }),
                    )
                    .child(thumbs_row),
            );
        }
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .child(title(format!(
                            "重复与连拍照片分组 ({})",
                            a.duplicates.len()
                        )))
                        .child(div().flex_1())
                        .child(btn(
                            cx,
                            "org-dup-refresh",
                            "重新检测",
                            false,
                            |s, _, cx| {
                                s.album_dispatch(AlbumOp::ComputeDuplicates, cx);
                            },
                        )),
                )
                .when(a.duplicates.is_empty(), |d| {
                    d.child(label("未检测到近似重复照片（请先完成缩略图或视觉索引）。"))
                })
                .child(dup_col),
        );

        // Scene classification (AL-039)
        let mut scene_row = row().flex_wrap().gap_2();
        for b in &a.scenes {
            let tag = b.tag.clone();
            scene_row = scene_row.child(btn(
                cx,
                format!("scn-{tag}"),
                format!("{tag} ({})", b.count),
                false,
                move |s, _, cx| {
                    s.desk.album_panel.tab = dj_studio::album::Tab::Timeline;
                    s.apply_album_filter(
                        PhotoFilter {
                            smart_tag: tag.clone(),
                            ..Default::default()
                        },
                        cx,
                    );
                },
            ));
        }
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(title("自动场景归类"))
                .child(hint(format!(
                    "离线按颜色与构图分组。可在时间轴选择照片后，用视觉模型识别 {}",
                    dj_studio::album::SCENES.join("、")
                )))
                .child(scene_row),
        );

        // Multi-person group photos (AL-040)
        let mut gp_pick = row().flex_wrap().gap_1();
        for person in &a.people {
            let pid = person.id;
            let on = p.group_pick_ids.contains(&pid);
            gp_pick = gp_pick.child(small(
                cx,
                format!("org-gp-{pid}"),
                person.name.clone(),
                on,
                move |s, _, cx| {
                    if !s.desk.album_panel.group_pick_ids.remove(&pid) {
                        s.desk.album_panel.group_pick_ids.insert(pid);
                    }
                    cx.notify();
                },
            ));
        }
        let mut gp_grid = row().flex_wrap().gap_2();
        for ph in &a.group_photos {
            gp_grid = gp_grid.child(self.album_photo_thumb(ph, 140.0, cx));
        }
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .child(title("多人合照检索"))
                        .child(div().flex_1())
                        .child(btn(
                            cx,
                            "org-gp-find",
                            "查找共同出现的照片",
                            true,
                            |s, _, cx| {
                                let ids: Vec<i64> =
                                    s.desk.album_panel.group_pick_ids.iter().copied().collect();
                                s.album_dispatch(AlbumOp::QueryGroupPhotos(ids), cx);
                            },
                        )),
                )
                .child(gp_pick)
                .child(gp_grid),
        );

        // OCR Photo text scan & search (AL-041)
        let mut ocr_grid = row().flex_wrap().gap_2();
        for ph in &a.ocr_hits {
            ocr_grid = ocr_grid.child(self.album_photo_thumb(ph, 145.0, cx));
        }
        page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(title("中英文照片文字识别 (Windows OCR)"))
                        .child(badge(if a.windows_ocr_ready {
                            "系统 OCR 可用"
                        } else {
                            "缺 OCR 语言包"
                        }))
                        .child(hint(format!("待识别 {} 张", a.un_ocred_count)))
                        .child(div().flex_1())
                        .child(btn(
                            cx,
                            "org-ocr-run",
                            "启动批量 OCR 识别",
                            true,
                            move |s, _, cx| {
                                s.album_dispatch(
                                    AlbumOp::RunPhotoOcr {
                                        source_gen: cur_gen,
                                    },
                                    cx,
                                );
                            },
                        )),
                )
                .child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(kit::search(&p.ocr_query_input)))
                        .child(btn(
                            cx,
                            "org-ocr-search",
                            "检索图片内文字",
                            false,
                            |s, _, cx| {
                                let q = s
                                    .desk
                                    .album_panel
                                    .ocr_query_input
                                    .read(cx)
                                    .value()
                                    .to_string();
                                s.album_dispatch(AlbumOp::SearchPhotoOcr(q), cx);
                            },
                        )),
                )
                .child(ocr_grid),
        )
    }
}
