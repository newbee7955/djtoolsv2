use super::*;

use super::seek::{parse_seek_input, position};
impl Desktop {
    pub(super) fn smb_seek_from_input(&mut self, cx: &mut Ctx) {
        let Some(vi) = self.desk.smb.video_info.clone() else {
            return;
        };
        let raw = self.desk.smb_panel.seek_input.read(cx).value().to_string();
        let Some(pos) = parse_seek_input(&raw) else {
            self.alert("请输入有效的跳转时间（例如 01:30 或 90）", cx);
            return;
        };
        let clamped = if vi.duration_secs > 0.0 {
            pos.min(vi.duration_secs)
        } else {
            pos
        };
        self.smb_seek_to(clamped, cx);
    }

    fn smb_finish_seek(&mut self, e: &MouseUpEvent, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        if p.scrub.take().is_some() {
            let (left, width) = p.seek_rect.get();
            if let Some(target) = position(e.position.x.into(), left, width, p.video_dur) {
                self.smb_seek_to(target, cx);
            }
            cx.notify();
        }
    }
    fn smb_toggle_playback(&mut self, sid: u64, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let p = &mut self.desk.smb_panel;
        if p.video_playing {
            p.video_playing = false;
            self.smb_dispatch(SmbOp::VideoPause { session_id: sid }, cx);
        } else {
            let start = if p.video_pos >= p.video_dur && p.video_dur > 0. {
                0.
            } else {
                p.video_pos
            };
            self.smb_seek_to(start, cx);
        }
    }
    pub(super) fn smb_seek_to(&mut self, pos: f64, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let Some(vi) = self.desk.smb.video_info.clone() else {
            return;
        };
        if !vi.can_play {
            self.alert(
                "未检测到 FFmpeg，无法在窗口内解码跳转；请复制串流地址用外部播放器打开",
                cx,
            );
            return;
        }
        let target = if vi.duration_secs > 0. {
            pos.clamp(0., (vi.duration_secs - 0.1).max(0.))
        } else {
            pos.max(0.)
        };
        self.desk.smb_panel.video_error = None;
        self.desk.smb_panel.video_pos = target;
        self.desk.smb_panel.video_playing = true;
        self.smb_dispatch(
            SmbOp::VideoPlay {
                profile_id: vi.profile_id,
                path: vi.path,
                position_secs: target,
                session_id: vi.session_id,
            },
            cx,
        );
    }

    pub(super) fn smb_text_modal(&self, cx: &mut Ctx) -> Div {
        let (Some(tp), Some(area)) = (&self.desk.smb_panel.text, &self.desk.smb_panel.text_area)
        else {
            return div();
        };
        let pid = self.desk.smb.active_profile_id.clone().unwrap_or_default();
        let path = tp.path.clone();
        let copy_area = area.clone();

        div()
            .absolute()
            .inset_0()
            .bg(kit::scrim())
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                card()
                    .w(px(760.))
                    .h(px(540.))
                    .gap_3()
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::BOLD)
                                    .line_clamp(1)
                                    .child(tp.name.clone()),
                            )
                            .child(badge(tp.encoding.clone()))
                            .when(tp.truncated, |d| d.child(badge("已截断前 512 KB")))
                            .child(hint(format_bytes(tp.size)))
                            .child(btn(
                                cx,
                                "smb-txt-copy",
                                "复制全文",
                                false,
                                move |s, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(
                                        copy_area.read(cx).value().to_string(),
                                    ));
                                    s.notice = "已复制文本内容到剪贴板".into();
                                    cx.notify();
                                },
                            ))
                            .child(btn(
                                cx,
                                "smb-txt-dl",
                                "下载到本地",
                                false,
                                move |s, _, cx| {
                                    s.desk.smb_panel.show_transfers = true;
                                    s.smb_dispatch(
                                        SmbOp::StartDownload {
                                            profile_id: pid.clone(),
                                            remote_path: path.clone(),
                                            save_path: None,
                                        },
                                        cx,
                                    );
                                },
                            ))
                            .child(btn(
                                cx,
                                "smb-txt-close",
                                "关闭 (Esc)",
                                true,
                                |s, _, cx| {
                                    s.smb_close_preview(cx);
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .child(kit::textarea(area).readonly(true).h(relative(1.))),
                    ),
            )
    }

    pub(super) fn smb_image_modal(&self, cx: &mut Ctx) -> Div {
        let Some(ip) = &self.desk.smb_panel.picture else {
            return div();
        };
        let pid = self.desk.smb.active_profile_id.clone().unwrap_or_default();
        let path = ip.path.clone();

        let p = &self.desk.smb_panel;
        let picture = if p.picture_error.is_some() {
            None
        } else {
            p.preview_image
                .clone()
                .or_else(|| p.thumbs.get(&ip.path).cloned())
        };
        let loading = p.preview_image.is_none() && p.picture_error.is_none();
        let retry = ip.clone();
        let message = match p.picture_percent {
            Some(100) => "正在解码图片…",
            Some(_) => "正在读取原图…",
            None => "正在连接共享目录…",
        };
        div()
            .absolute()
            .inset_0()
            .bg(kit::scrim())
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                card()
                    .w(px(780.))
                    .max_w_full()
                    .h(px(560.))
                    .max_h_full()
                    .gap_3()
                    .child(
                        row()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::BOLD)
                                    .line_clamp(1)
                                    .child(ip.name.clone()),
                            )
                            .child(hint(format_bytes(ip.size)))
                            .child(btn(
                                cx,
                                "smb-img-dl",
                                "下载到本地",
                                false,
                                move |s, _, cx| {
                                    s.desk.smb_panel.show_transfers = true;
                                    s.smb_dispatch(
                                        SmbOp::StartDownload {
                                            profile_id: pid.clone(),
                                            remote_path: path.clone(),
                                            save_path: None,
                                        },
                                        cx,
                                    );
                                },
                            ))
                            .child(btn(
                                cx,
                                "smb-img-close",
                                "关闭 (Esc)",
                                true,
                                |s, _, cx| {
                                    s.smb_close_preview(cx);
                                },
                            )),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .rounded(kit::radius())
                            .bg(gpui::rgb(kit::tokens().sidebar))
                            .flex()
                            .items_center()
                            .justify_center()
                            .overflow_hidden()
                            .when_some(picture, |d, image| {
                                d.child(img(image).w_full().h_full().object_fit(ObjectFit::Contain))
                            })
                            .when_some(p.picture_error.clone(), |d, reason| {
                                d.child(col().gap_3().items_center().child(hint(reason)).child(
                                    btn(
                                        cx,
                                        "smb-preview-retry",
                                        "重新加载",
                                        true,
                                        move |s, _, cx| {
                                            s.smb_open_picture(retry.clone(), cx);
                                        },
                                    ),
                                ))
                            }),
                    )
                    .when(loading, |d| {
                        d.child(
                            col()
                                .gap_1()
                                .child(
                                    row()
                                        .gap_2()
                                        .child(kit::glyph("loader", kit::tokens().accent, 15.))
                                        .child(hint(message))
                                        .when_some(p.picture_percent, |r, percent| {
                                            r.child(badge(format!("{percent}%")))
                                        }),
                                )
                                .child(kit::progress_bar(p.picture_percent)),
                        )
                    }),
            )
    }

    pub(super) fn smb_video_modal(&self, cx: &mut Ctx) -> Div {
        let Some(vi) = &self.desk.smb.video_info else {
            return div();
        };
        let p = &self.desk.smb_panel;
        let pid = vi.profile_id.clone();
        let path = vi.path.clone();
        let url = vi.stream_url.clone();
        let url_ext = vi.stream_url.clone();
        let sid = vi.session_id;
        let dur = p.video_dur.max(vi.duration_secs);
        let seek_rect = p.seek_rect.clone();
        let pos = p.scrub.unwrap_or(p.video_pos);
        let ratio = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        div()
            .absolute()
            .inset_0()
            .bg(kit::scrim())
            .flex()
            .items_center()
            .justify_center()
            .p_5()
            .child(
                card()
                    .size_full().when(!p.expanded,|d|d.max_w(px(820.)).max_h(px(610.)))
                    .gap_3()
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(div().flex_1().font_weight(FontWeight::BOLD).line_clamp(1).child(vi.name.clone()))
                            .child(small(cx,"smb-expand",if p.expanded{"还原"}else{"最大化"},false,|s,_,cx|{s.desk.smb_panel.expanded=!s.desk.smb_panel.expanded;cx.notify();}))
                            .child(btn(cx, "smb-vid-copy", "复制串流地址", false, move |s, _, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                                s.notice = "已复制串流地址，可在 PotPlayer / VLC 中打开网络串流播放".into();
                                cx.notify();
                            }))
                            .child(btn(cx, "smb-vid-ext", "外部播放器打开", false, move |s, _, cx| {
                                s.smb_dispatch(SmbOp::OpenExternalStream { url: url_ext.clone() }, cx);
                            }))
                            .child(btn(cx, "smb-vid-revoke", "撤销串流授权", false, {
                                let pid_r = pid.clone();
                                move |s, _, cx| {
                                    s.desk.smb_panel.video_playing = false;
                                    kit::release_image(&mut s.desk.smb_panel.video_frame, cx);
                                    s.smb_dispatch(SmbOp::RevokeStreams { profile_id: pid_r.clone() }, cx);
                                }
                            }))
                            .child(btn(cx, "smb-vid-dl", "下载到本地", false, {
                                let pid_d = pid.clone();
                                let path_d = path.clone();
                                move |s, _, cx| {
                                    s.desk.smb_panel.show_transfers = true;
                                    s.smb_dispatch(
                                        SmbOp::StartDownload {
                                            profile_id: pid_d.clone(),
                                            remote_path: path_d.clone(),
                                            save_path: None,
                                        },
                                        cx,
                                    );
                                }
                            }))
                            .child(btn(cx, "smb-vid-close", "关闭 (Esc)", true, move |s, _, cx| {
                                s.desk.smb_panel.video_playing = false;
                                kit::release_image(&mut s.desk.smb_panel.video_frame, cx);
                                s.desk.smb.video_info = None;
                                s.smb_dispatch(SmbOp::VideoStop { session_id: sid }, cx);
                            })),
                    )
                    .child(hint(p.video_error.clone().unwrap_or_else(||vi.note.clone())))
                    .child(
                        div()
                            .flex_1()
                            .min_h_0()
                            .rounded(kit::radius())
                            .bg(gpui::rgb(0x111615)).id("smb-video-surface").cursor_pointer().tab_index(0).focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus))).on_click(cx.listener(move|s,_,_,cx|s.smb_toggle_playback(sid,cx)))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if let Some(frame) = p.video_frame.clone() {
                                img(frame)
                                    .w_full()
                                    .h_full()
                                    .object_fit(ObjectFit::Contain)
                                    .into_any_element()
                            } else {
                                col()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        label(if vi.can_play {
                                            if p.video_playing{"正在缓冲视频…"}else{"点击画面重试播放，或下载到本地查看"}
                                        } else {
                                            "未检测到 FFmpeg：可复制串流地址用 PotPlayer / VLC 播放，或配置 FFmpeg"
                                        })
                                        .text_color(gpui::rgb(0xd1dcd8)),
                                    )
                                    .when(!vi.can_play, |d| {
                                        d.child(btn(cx, "smb-vid-settings", "前往应用设置配置 FFmpeg", false, |s, _, cx| {
                                            if let Err(e) = dj_plugin_service::open(Some("settings")) {
                                                s.alert(e.to_string(), cx);
                                            }
                                        }))
                                    })
                                    .into_any_element()
                            }),
                    )
                    .child(
                        col()
                            .gap_2()
                            .child(
                                div().w_full().py_2().cursor_pointer().tab_index(0).focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
                                    .on_children_prepainted(move|bounds,_,_|{
                                        if let Some(rect)=bounds.first(){seek_rect.set((rect.origin.x.into(),rect.size.width.into()));}
                                    })
                                    .on_mouse_down(MouseButton::Left,cx.listener(move |s,e:&MouseDownEvent,_,cx|{
                                        if s.busy{return;}
                                        let p=&mut s.desk.smb_panel;
                                        let (left,width)=p.seek_rect.get();
                                        p.scrub=position(e.position.x.into(),left,width,dur);cx.notify();
                                    }))
                                    .on_mouse_move(cx.listener(move|s,e:&MouseMoveEvent,_,cx|{
                                        let p=&mut s.desk.smb_panel;
                                        if p.scrub.is_some() && e.dragging(){
                                            let (left,width)=p.seek_rect.get();
                                            p.scrub=position(e.position.x.into(),left,width,dur);cx.notify();
                                        }
                                    }))
                                    .on_mouse_up(MouseButton::Left,cx.listener(|s,e:&MouseUpEvent,_,cx|s.smb_finish_seek(e,cx)))
                                    .on_mouse_up_out(MouseButton::Left,cx.listener(|s,e:&MouseUpEvent,_,cx|s.smb_finish_seek(e,cx)))
                                    .child(div().w_full().h(px(8.)).rounded_full().bg(gpui::rgb(kit::tokens().border))
                                        .child(div().h_full().rounded_full().w(relative(ratio)).bg(gpui::rgb(kit::tokens().accent)))),
                            )
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(btn(
                                        cx,
                                        "smb-vid-toggle",
                                        if p.video_playing { "暂停" } else { "播放" },
                                        true,
                                        move|s,_,cx|s.smb_toggle_playback(sid,cx),
                                    ))
                                    .child(small(cx, "smb-vid-back15", "-15s", false, move |s, _, cx| {
                                        let target = (s.desk.smb_panel.video_pos - 15.0).max(0.0);
                                        s.smb_seek_to(target, cx);
                                    }))
                                    .child(small(cx, "smb-vid-fwd15", "+15s", false, move |s, _, cx| {
                                        let target = s.desk.smb_panel.video_pos + 15.0;
                                        s.smb_seek_to(target, cx);
                                    }))
                                    .when(dur > 0.0, |d| {
                                        d.child(small(cx, "smb-vid-p0", "0%", false, |s, _, cx| s.smb_seek_to(0.0, cx)))
                                            .child(small(cx, "smb-vid-p25", "25%", false, move |s, _, cx| s.smb_seek_to(dur * 0.25, cx)))
                                            .child(small(cx, "smb-vid-p50", "50%", false, move |s, _, cx| s.smb_seek_to(dur * 0.50, cx)))
                                            .child(small(cx, "smb-vid-p75", "75%", false, move |s, _, cx| s.smb_seek_to(dur * 0.75, cx)))
                                    })
                                    .child(hint(format!("{} / {}", format_time_secs(pos), format_time_secs(dur))))
                                    .child(div().w(px(120.)).child(kit::input(&p.seek_input)))
                                    .child(small(cx, "smb-vid-jump", "跳转", false, |s, _, cx| {
                                        s.smb_seek_from_input(cx);
                                    })),
                            ),
                    ),
            )
    }
}
