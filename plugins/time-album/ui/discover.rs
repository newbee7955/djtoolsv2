use super::*;
use dj_studio::album::Op as AlbumOp;

impl Desktop {
    fn search_album_file(&mut self, path: String, cx: &mut Ctx) {
        let p = &self.desk.album_panel;
        let year = p.visual_year_input.read(cx).value().trim().to_string();
        let person_ids = p.discover_people.iter().copied().collect();
        self.desk.album_panel.search_people = false;
        self.album_dispatch(
            AlbumOp::VisualSearchImage {
                path,
                year,
                person_ids,
            },
            cx,
        );
    }
    pub(super) fn search_album_text(&mut self, cx: &mut Ctx) {
        let p = &self.desk.album_panel;
        let query = p.visual_query_input.read(cx).value().to_string();
        let year = p.visual_year_input.read(cx).value().trim().to_string();
        let person_ids = p.discover_people.iter().copied().collect();
        self.desk.album_panel.search_people = false;
        self.album_dispatch(
            AlbumOp::VisualSearchText {
                query,
                year,
                person_ids,
            },
            cx,
        );
    }
    pub(super) fn album_discover_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let cur_gen = a.source_gen;
        let mut page = col()
            .flex_none()
            .gap_4()
            .on_drop(cx.listener(|s, files: &ExternalPaths, _, cx| {
                if let [path] = files.paths() {
                    s.search_album_file(path.to_string_lossy().into_owned(), cx);
                } else {
                    s.alert("请一次拖入一张本地参考图片", cx);
                }
            }))
            .child(hint(
                "拖入一张图片查找相似照片。文字、人物和年份可以组合搜索。",
            ));

        let ai_on = a.ai_enabled;
        page = page.child(
            card()
                .flex_none()
                .gap_3()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(title("发现与搜图"))
                        .child(badge(if ai_on {
                            "已授权端侧分析"
                        } else {
                            "默认关闭 · 需先授权开启"
                        }))
                        .when(a.vision_model_ready, |r| r.child(badge("本地模型已安装")))
                        .child(div().flex_1())
                        .child(btn(
                            cx,
                            "disc-consent",
                            if ai_on {
                                "关闭智能分析"
                            } else {
                                "授权开启智能分析"
                            },
                            !ai_on,
                            move |s, _, cx| {
                                s.album_dispatch(AlbumOp::ToggleAiConsent(!ai_on), cx);
                            },
                        )),
                )
                .child(hint(format!(
                    "语义索引 {} / {} 张 · {}",
                    a.semantic_ready,
                    a.semantic_total,
                    if !a.vision_model_ready {
                        "可按已有文字、标签和颜色查找。请在应用设置安装智能搜图模型"
                    } else if !ai_on {
                        "授权后可在本地识别画面内容"
                    } else if a.semantic_ready < a.semantic_total {
                        "搜索时可自动续建本地相册，云端相册需手动开始"
                    } else {
                        "照片有变化时只需补建新增和修改项"
                    }
                )))
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(btn(
                            cx,
                            "disc-idx",
                            if a.vision_model_ready {
                                "构建 / 续建语义索引"
                            } else {
                                "构建色彩索引"
                            },
                            true,
                            move |s, _, cx| {
                                s.album_dispatch(
                                    AlbumOp::RunVisualIndex {
                                        source_gen: cur_gen,
                                        resume: true,
                                    },
                                    cx,
                                );
                            },
                        ))
                        .child(btn(
                            cx,
                            "disc-ref-img",
                            "以图搜图（选择本地参考图）",
                            false,
                            |s, _, cx| {
                                s.pick(Pick::Open, cx, |s, path, _, cx| {
                                    s.search_album_file(path, cx);
                                });
                            },
                        )),
                ),
        );

        // Text + Year + Person visual search (AL-036)
        let mut pick_people = row().flex_wrap().gap_1().child(hint("限定人物："));
        if p.search_people {
            for person in &a.people {
                let pid = person.id;
                let on = p.discover_people.contains(&pid);
                pick_people = pick_people.child(small(
                    cx,
                    format!("disc-p-{pid}"),
                    person.name.clone(),
                    on,
                    move |s, _, cx| {
                        if !s.desk.album_panel.discover_people.remove(&pid) {
                            s.desk.album_panel.discover_people.insert(pid);
                        }
                        cx.notify();
                    },
                ));
            }
        }
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(div().flex_1().child(kit::search(&p.visual_query_input)))
                        .child(div().w(px(94.)).child(kit::input(&p.visual_year_input)))
                        .child(small(
                            cx,
                            "disc-people",
                            format!("人物 · {}", p.discover_people.len()),
                            p.search_people || !p.discover_people.is_empty(),
                            |s, _, cx| {
                                let p = &mut s.desk.album_panel;
                                p.search_people = !p.search_people;
                                cx.notify();
                            },
                        ))
                        .child(btn(cx, "disc-search", "搜索", true, |s, _, cx| {
                            s.search_album_text(cx)
                        }))
                        .child(small(cx, "disc-clear", "重置", false, |s, w, cx| {
                            let p = &mut s.desk.album_panel;
                            p.visual_query_input
                                .update(cx, |i, cx| i.set_value("", w, cx));
                            p.visual_year_input
                                .update(cx, |i, cx| i.set_value("", w, cx));
                            p.discover_people.clear();
                            p.search_people = false;
                            s.album_dispatch(AlbumOp::ClearSearch, cx);
                        })),
                )
                .when(p.search_people, |d| {
                    d.child(
                        col()
                            .max_h(px(132.))
                            .overflow_y_scrollbar()
                            .id("search-people-list")
                            .child(pick_people),
                    )
                })
                .when(!p.discover_people.is_empty(), |d| {
                    d.child(hint(format!(
                        "同框人物 · {}",
                        a.people
                            .iter()
                            .filter(|x| p.discover_people.contains(&x.id))
                            .map(|x| x.name.as_str())
                            .collect::<Vec<_>>()
                            .join("、")
                    )))
                }),
        );

        let mut grid = row().flex_wrap().gap_2();
        // Keep the nearest candidates available when a query is ambiguous,
        // but do not present the entire library as high-confidence matches.
        let best = a
            .search_results
            .iter()
            .filter_map(|card| card.similarity)
            // Exact metadata hits must not mask related semantic matches.
            .find(|&sim| sim < 1.)
            .unwrap_or(0.);
        let cutoff = (best - 0.035).max(0.648);
        let strong = a
            .search_results
            .iter()
            .take_while(|c| c.similarity.unwrap_or(0.) >= cutoff)
            .count();
        let visible = if p.broad_results {
            a.search_results.len()
        } else {
            strong
        };
        for card_item in a.search_results.iter().take(visible) {
            grid = grid.child(self.album_photo_thumb(card_item, 160.0, cx));
        }
        page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .gap_2()
                        .child(title(format!("检索结果 ({visible})")))
                        .when(a.searching, |d| d.child(badge("检索中…")))
                        .when(strong < a.search_results.len(), |d| {
                            d.child(small(
                                cx,
                                "disc-broader",
                                if p.broad_results {
                                    "仅高相关"
                                } else {
                                    "包含低相关候选"
                                },
                                p.broad_results,
                                |s, _, cx| {
                                    let p = &mut s.desk.album_panel;
                                    p.broad_results = !p.broad_results;
                                    cx.notify();
                                },
                            ))
                        }),
                )
                .when(a.searching, |d| d.child(kit::progress_bar(None)))
                .when(visible == 0 && !a.search_results.is_empty(), |d| {
                    d.child(hint("暂时没有高相关照片，可扩大范围查看最接近的候选。"))
                })
                .when(!a.search_note.is_empty(), |d| {
                    d.child(hint(a.search_note.clone()))
                })
                .when(
                    a.search_note.is_empty() && a.search_results.is_empty(),
                    |d| d.child(label("输入关键词或选择参考图开始相似照片查找。")),
                )
                .child(grid),
        )
    }
}
