use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::album::Op as AlbumOp;

impl Desktop {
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
                        .child(title("本地视频关键帧索引与画面搜索"))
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
                .children(a.videos.iter().map(|v| {
                    let vid = v.id;
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(badge(v.status.clone()))
                        .child(label(format!("{} · {} 帧", v.title, v.indexed_frames)).flex_1())
                        .child(small(
                            cx,
                            format!("vid-idx-{vid}"),
                            "抽取关键帧",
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
                                s.desk.album_panel.active_video_id = Some(vid);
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

        // Search bar
        page = page.child(
            card().flex_none().gap_2().child(
                row()
                    .gap_2()
                    .child(div().flex_1().child(kit::search(&p.video_query_input)))
                    .child(btn(
                        cx,
                        "vid-search",
                        "搜索视频画面",
                        true,
                        |s, _, cx| {
                            let q = s
                                .desk
                                .album_panel
                                .video_query_input
                                .read(cx)
                                .value()
                                .to_string();
                            s.album_dispatch(AlbumOp::SearchVideos(q), cx);
                        },
                    )),
            ),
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
                        s.desk.album_panel.active_video_id = Some(vid);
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
                .child(hits_grid),
        )
    }
}
