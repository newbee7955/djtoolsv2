use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::album::Op as AlbumOp;

impl Desktop {
    pub(super) fn search_album_video(&mut self, cx: &mut Ctx) {
        let query = self
            .desk
            .album_panel
            .video_query_input
            .read(cx)
            .value()
            .to_string();
        self.album_dispatch(AlbumOp::SearchVideos(query), cx);
    }

    pub(super) fn album_video_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let mut page = col().flex_none().gap_4();

        page = page.child(
            card()
                .flex_none()
                .gap_3()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(title("本地视频"))
                        .child(badge(if a.ffmpeg_ready {
                            "FFmpeg 已就绪"
                        } else {
                            "缺少 FFmpeg · 请在设置中配置"
                        }))
                        .child(div().flex_1())
                        .child(btn(
                            cx,
                            "vid-add",
                            "添加本地视频文件",
                            true,
                            |s, _, cx| {
                                s.pick(Pick::Open, cx, |s, path, _, cx| {
                                    s.album_dispatch(AlbumOp::AddLocalVideo(path), cx);
                                });
                            },
                        )),
                )
                .when(a.videos.is_empty(), |d| {
                    d.child(hint(if a.active_source_id.is_none() {
                        "请先在「来源与云存储」中添加或选择相册，再添加本地视频。"
                    } else {
                        "添加视频后，FFmpeg 就绪且后台空闲时会自动抽取关键帧。每两秒取一帧。"
                    }))
                })
                .children(a.videos.iter().map(|v| {
                    let vid = v.id;
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(badge(match v.status.as_str() {
                            "indexed" if v.indexed_frames > 0 => "可检索",
                            "partial" | "paused" | "indexing" => "部分索引",
                            _ => "待抽帧",
                        }))
                        .child(label(format!("{} · {} 帧", v.title, v.indexed_frames)).flex_1())
                        .child(small(
                            cx,
                            format!("vid-idx-{vid}"),
                            if v.indexed_frames == 0 {
                                "抽取关键帧"
                            } else {
                                "重新抽取"
                            },
                            false,
                            move |s, _, cx| {
                                s.album_dispatch(
                                    AlbumOp::IndexVideo {
                                        video_id: vid,
                                        resume: true,
                                    },
                                    cx,
                                );
                            },
                        ))
                        .child(small(
                            cx,
                            format!("vid-play-{vid}"),
                            "从头播放",
                            false,
                            move |s, _, cx| {
                                s.album_dispatch(
                                    AlbumOp::VideoOpen {
                                        video_id: vid,
                                        seek_secs: 0.0,
                                    },
                                    cx,
                                );
                            },
                        ))
                        .child(small(
                            cx,
                            format!("vid-rm-{vid}"),
                            "移除",
                            false,
                            move |s, _, cx| {
                                s.album_dispatch(AlbumOp::RemoveVideo(vid), cx);
                            },
                        ))
                })),
        );

        let mode = if !a.ai_enabled {
            "可搜视频名、色彩、标签和已识别的文字。在「发现与搜图」授权智能分析后可使用本地模型。"
        } else if !a.vision_model_ready {
            "可搜视频名、色彩、标签和已识别的文字。在应用设置安装智能搜图模型后可按画面内容搜索。"
        } else {
            "按画面内容、文字或视频名搜索。首次检索会在本机补建索引，取消后可接着建。"
        };
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(170.))
                                .child(kit::search(&p.video_query_input)),
                        )
                        .child(btn(
                            cx,
                            "vid-search",
                            "搜索视频画面",
                            true,
                            |s, _, cx| s.search_album_video(cx),
                        ))
                        .when(a.video_searching, |d| {
                            d.child(small(
                                cx,
                                "vid-cancel",
                                "取消搜索",
                                false,
                                |s, _, cx| {
                                    s.album_dispatch(AlbumOp::CancelVideoSearch, cx);
                                },
                            ))
                        }),
                )
                .child(hint(mode))
                .when(!a.video_note.is_empty(), |d| {
                    d.child(label(a.video_note.clone()))
                }),
        );

        // Video player pane (AL-047)
        if let Some(vid) = p.active_video_id {
            page = page.child(
                card()
                    .flex_none()
                    .gap_2()
                    .child(
                        row()
                            .gap_2()
                            .child(title("视频播放器"))
                            .child(badge(format!("{:.1}s / {:.1}s", p.video_pos, p.video_dur)))
                            .child(div().flex_1())
                            .child(small(
                                cx,
                                "vid-pp",
                                if p.video_playing { "暂停" } else { "播放" },
                                true,
                                |s, _, cx| {
                                    s.album_dispatch(AlbumOp::VideoPlayPause, cx);
                                },
                            ))
                            .child(div().w(px(110.)).child(kit::input(&p.video_seek_input)))
                            .child(small(cx, "vid-seek", "跳转", false, |s, _, cx| {
                                if let Ok(sec) = s
                                    .desk
                                    .album_panel
                                    .video_seek_input
                                    .read(cx)
                                    .value()
                                    .trim()
                                    .parse::<f64>()
                                {
                                    s.album_dispatch(AlbumOp::VideoSeek(sec), cx);
                                }
                            }))
                            .child(small(cx, "vid-stop", "停止", false, |s, _, cx| {
                                s.desk.album_panel.active_video_id = None;
                                kit::release_image(&mut s.desk.album_panel.video_frame, cx);
                                s.album_dispatch(AlbumOp::VideoStop, cx);
                            })),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(360.))
                            .bg(rgb(0x161918))
                            .rounded(kit::radius())
                            .flex()
                            .items_center()
                            .justify_center()
                            .when_some(p.video_frame.clone(), |d, im| {
                                d.child(img(im).w_full().h_full().object_fit(ObjectFit::Contain))
                            })
                            .when(p.video_frame.is_none(), |d| {
                                d.child(hint(format!("正在准备视频 #{vid} 画面…")))
                            }),
                    ),
            );
        }

        // Frame search hits
        let mut hits_grid = row().flex_wrap().gap_2();
        for hit in &a.video_hits {
            let vid = hit.video_id;
            let seek = hit.timestamp_secs;
            let thumb = (!hit.thumb_b64.is_empty())
                .then(|| STANDARD.decode(&hit.thumb_b64).ok())
                .flatten()
                .map(|b| Arc::new(Image::from_bytes(ImageFormat::Jpeg, b)));
            hits_grid = hits_grid.child(
                col()
                    .id(format!("vhit-{}", hit.frame_id))
                    .w(px(190.))
                    .gap_1()
                    .p_2()
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(rgb(kit::tokens().border))
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
                    .on_click(cx.listener(move |s, _, _, cx| {
                        s.album_dispatch(
                            AlbumOp::VideoOpen {
                                video_id: vid,
                                seek_secs: seek,
                            },
                            cx,
                        );
                    }))
                    .when_some(thumb, |d, im| {
                        d.child(
                            div()
                                .w_full()
                                .h(px(110.))
                                .child(img(im).w_full().h_full().object_fit(ObjectFit::Cover)),
                        )
                    })
                    .child(badge(format!(
                        "{} @ {:.1}s",
                        short(&hit.video_title, 12),
                        seek
                    )))
                    .child(hint(short(&hit.caption, 24))),
            );
        }
        page.child(
            card()
                .flex_none()
                .gap_2()
                .child(title(format!("关键帧检索结果 ({})", a.video_hits.len())))
                .when(
                    !a.video_searching
                        && a.video_hits.is_empty()
                        && !a.video_note.is_empty()
                        && a.videos.iter().any(|v| v.indexed_frames > 0),
                    |d| {
                        d.child(hint(
                            "没有匹配的画面。可换个关键词，或清空输入再搜索以浏览关键帧。",
                        ))
                    },
                )
                .child(hits_grid),
        )
    }
}
