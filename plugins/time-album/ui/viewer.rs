use super::*;
use dj_studio::album::Op as AlbumOp;

impl Desktop {
    pub(super) fn start_slides(&mut self, start: usize, count: Option<usize>, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let ids = &self.desk.album.timeline_ids;
        let p = &mut self.desk.album_panel;
        p.playlist = if let Some(n) = count {
            ids.iter().skip(start).take(n).copied().collect()
        } else {
            ids.iter()
                .skip(start)
                .chain(ids.iter().take(start))
                .copied()
                .collect()
        };
        if let Some(&first) = p.playlist.first() {
            p.slideshow = true;
            p.paused = false;
            p.elapsed = 0;
            self.album_dispatch(AlbumOp::OpenPhoto(first), cx);
        }
    }

    pub(super) fn album_viewer_modal(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let Some(detail) = &a.selected_photo else {
            return div();
        };
        let card_info = &detail.card;
        let pid = card_info.id;
        // A re-decoded large preview must not replace the available thumbnail
        // with a blank frame. Both layers use the same pan, zoom and aspect.
        let thumbnail = (p.turns == 0)
            .then(|| p.thumbs.get(&(card_info.source_id.clone(), pid)).cloned())
            .flatten();
        let has_preview = thumbnail.is_some() || p.original_img.is_some();
        let waiting_original = p.original_img.is_none() && !p.original_failed;
        let preview = thumbnail.into_iter().chain(p.original_img.clone());

        // Find prev / next IDs inside active timeline sections
        let flat = if p.slideshow {
            &p.playlist
        } else {
            &a.timeline_ids
        };
        let file_name = card_info.file_name.clone();
        let pos = flat.iter().position(|&id| id == pid);
        let prev_id = pos
            .and_then(|i| i.checked_sub(1))
            .and_then(|i| flat.get(i).copied());
        let next_id = pos.and_then(|i| flat.get(i + 1).copied());

        let prev_id = prev_id.or_else(|| {
            if p.slideshow {
                flat.last().copied()
            } else {
                None
            }
        });
        let next_id = next_id.or_else(|| {
            if p.slideshow {
                flat.first().copied()
            } else {
                None
            }
        });
        let mut tags_row = row().flex_wrap().gap_1();
        for t in &card_info.custom_tags {
            let tag = t.clone();
            tags_row = tags_row.child(small(
                cx,
                format!("rm-tag-{t}"),
                format!("{t} ✕"),
                false,
                move |s, _, cx| {
                    s.album_dispatch(
                        AlbumOp::RemoveCustomTag {
                            photo_id: pid,
                            tag: tag.clone(),
                        },
                        cx,
                    );
                },
            ));
        }

        let mut people_links = row().flex_wrap().gap_1();
        for person in &a.people {
            let person_id = person.id;
            let linked = detail.faces.iter().any(|f| f.person_id == Some(person_id));
            people_links = people_links.child(small(
                cx,
                format!("vw-p-{person_id}"),
                if linked {
                    format!("✓ {}", person.name)
                } else {
                    person.name.clone()
                },
                linked,
                move |s, _, cx| {
                    if linked {
                        s.album_dispatch(
                            AlbumOp::RemovePhotoFromPerson {
                                photo_id: pid,
                                person_id,
                            },
                            cx,
                        );
                    } else {
                        s.album_dispatch(
                            AlbumOp::AssignPhotoToPerson {
                                photo_id: pid,
                                person_id,
                            },
                            cx,
                        );
                    }
                },
            ));
        }

        let scale = p.zoom_pct as f32 / 100.;
        let (dx, dy) = p.pan;
        div()
            .absolute()
            .inset_0()
            .track_focus(&p.viewer_focus)
            .on_key_down(cx.listener(move |s,e:&KeyDownEvent,w,cx|{
                if !s.desk.album_panel.viewer_focus.is_focused(w) || s.busy {return;}
                match e.keystroke.key.as_str(){
                    "left"=>if let Some(id)=prev_id{s.album_dispatch(AlbumOp::OpenPhoto(id),cx);},
                    "right"=>if let Some(id)=next_id{s.album_dispatch(AlbumOp::OpenPhoto(id),cx);},
                    "space" if s.desk.album_panel.slideshow=>{s.desk.album_panel.paused=!s.desk.album_panel.paused;cx.notify();},
                    _=>return,
                }
                cx.stop_propagation();
            }))
            .bg(kit::scrim())
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                row()
                    .w_full()
                    .h_full()
                    .bg(rgb(kit::tokens().panel))
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(rgb(kit::tokens().border))
                    .overflow_hidden()
                    .child(
                        col()
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .min_h_0()
                            .bg(rgb(0x161918))
                            .p_3()
                            .gap_2()
                            .child(
                                row().flex_wrap().flex_none()
                                    .bg(rgb(kit::tokens().panel)).rounded(kit::radius()).p_1()
                                    .gap_2()
                                    .when_some(prev_id, |r, prev| {
                                        r.child(btn(cx, "vw-prev", "← 上一张", false, move |s, _, cx| {
                                            s.album_dispatch(AlbumOp::OpenPhoto(prev), cx);
                                        }))
                                    })
                                    .when_some(next_id, |r, next| {
                                        r.child(btn(cx, "vw-next", "下一张 →", false, move |s, _, cx| {
                                            s.album_dispatch(AlbumOp::OpenPhoto(next), cx);
                                        }))
                                    })
                                    .child(small(cx, "vw-zout", "缩小", false, |s, _, cx| {
                                        s.desk.album_panel.zoom_pct = s.desk.album_panel.zoom_pct.saturating_sub(25).max(20);
                                        cx.notify();
                                    }))
                                    .child(badge(format!("{}%", p.zoom_pct)))
                                    .child(small(cx, "vw-zin", "放大", false, |s, _, cx| {
                                        s.desk.album_panel.zoom_pct = (s.desk.album_panel.zoom_pct + 25).min(800);
                                        cx.notify();
                                    }))
                                    .child(small(cx, "vw-reset", "复位", false, move |s, _, cx| {
                                        let p=&mut s.desk.album_panel;p.zoom_pct=100;p.pan=(0.,0.);
                                        if p.turns!=0{p.turns=0;s.album_dispatch(AlbumOp::RotatePreview(pid,0),cx);}
                                        cx.notify();
                                    }))
                                    .child(small(cx,"vw-rotate","旋转 90°",false,move |s,_,cx|{
                                        if s.busy{return}
                                        let turns=(s.desk.album_panel.turns+1)%4;
                                        s.desk.album_panel.turns=turns;
                                        s.album_dispatch(AlbumOp::RotatePreview(pid,turns),cx);
                                    }))
                                    .when(!p.slideshow,|r|r.child(small(cx,"vw-start","从此放映",false,move|s,_,cx|{
                                        if let Some(i)=pos{s.start_slides(i,None,cx);}
                                        else{let p=&mut s.desk.album_panel;p.playlist=vec![pid];p.playlist.extend(&s.desk.album.timeline_ids);p.paused=false;p.elapsed=0;p.slideshow=true;cx.notify();}
                                    })))
                                    .when(p.slideshow,|r|r.child(small(cx,"vw-pause",if p.paused{"继续"}else{"暂停"},true,|s,_,cx|{s.desk.album_panel.paused=!s.desk.album_panel.paused;cx.notify();}))
                                        .child(small(cx,"vw-interval",format!("{} 秒",p.interval),false,|s,_,cx|{let p=&mut s.desk.album_panel;p.interval=match p.interval{3=>5,5=>10,_=>3};p.elapsed=0;cx.notify();})))
                                    .child(div().flex_1())
                                    .child(btn(cx, "vw-close", "关闭 (Esc)", false, |s, _, cx| {
                                        s.album_dispatch(AlbumOp::ClosePhoto, cx);
                                    })),
                            )
                            .child(
                                div().relative().flex_1().min_h_0().overflow_hidden()
                                    .on_scroll(cx.listener(|s,e:&ScrollEvent,_,cx|{
                                        cx.stop_propagation();
                                        let p=&mut s.desk.album_panel;
                                        p.zoom_pct=if e.delta.pixel_delta(px(20.)).y>px(0.){(p.zoom_pct+20).min(800)}else{p.zoom_pct.saturating_sub(20).max(20)};
                                        cx.notify();
                                    }))
                                    .on_mouse_down(MouseButton::Left,cx.listener(|s,e:&MouseDownEvent,_,_|s.desk.album_panel.dragging=Some(e.position)))
                                    .on_mouse_move(cx.listener(|s,e:&MouseMoveEvent,_,cx|{
                                        let p=&mut s.desk.album_panel;
                                        if !e.dragging(){p.dragging=None;return;}
                                        if let Some(prev)=p.dragging.replace(e.position){
                                            p.pan.0+=f32::from(e.position.x-prev.x);p.pan.1+=f32::from(e.position.y-prev.y);cx.notify();
                                        }
                                    }))
                                    .children(preview.map(|im|div().absolute().inset_0().left(px(dx)).top(px(dy)).right(px(-dx)).bottom(px(-dy))
                                        .child(img(im).absolute().left(relative((1.-scale)/2.)).top(relative((1.-scale)/2.)).w(relative(scale)).h(relative(scale)).object_fit(ObjectFit::Contain))))
                                    .when(!has_preview && waiting_original, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(kit::empty("正在加载原图…", true)),
                                        )
                                    })
                                    .when(!has_preview && p.original_failed, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .inset_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(kit::empty(
                                                    "原图加载失败，请检查来源连接或目录是否可访问",
                                                    false,
                                                )),
                                        )
                                    })
                                    .when(has_preview && waiting_original, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top(kit::space(1.))
                                                .right(kit::space(1.))
                                                .child(badge("原图加载中…")),
                                        )
                                    })
                                    .when(has_preview && p.original_failed, |d| {
                                        d.child(
                                            div()
                                                .absolute()
                                                .top(kit::space(1.))
                                                .right(kit::space(1.))
                                                .child(badge_tone("原图加载失败", BadgeTone::Warning)),
                                        )
                                    }),
                            ),
                    )
                    .when(!p.slideshow,|d|d.child(
                        col()
                            .id("viewer-meta-scroll")
                            .h_full()
                            .w(px(330.))
                            .flex_none()
                            .overflow_y_scrollbar()
                            .p_4()
                            .gap_3()
                            .border_l_1()
                            .border_color(rgb(kit::tokens().border))
                            .child(title(card_info.file_name.clone()))
                            .child(hint(format!(
                                "{} · {}×{} · {:.1} KB",
                                card_info.date_day,
                                card_info.width,
                                card_info.height,
                                detail.size_bytes as f64 / 1024.0
                            )))
                            .when(!detail.model.is_empty(), |d| {
                                d.child(hint(format!(
                                    "{} {} · {} {} {} {}",
                                    detail.make, detail.model, detail.f_number, detail.exposure, detail.iso, detail.focal_length
                                )))
                            })
                            .when(!card_info.place_name.is_empty(), |d| {
                                d.child(badge(format!("地点：{}", card_info.place_name)))
                            })
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("人物标记与关联"))
                                    .child(people_links),
                            )
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("标签"))
                                    .when(!card_info.smart_tags.is_empty(), |d| {
                                        d.child(hint(format!("智能：{}", card_info.smart_tags.join(" · "))))
                                    })
                                    .child(tags_row)
                                    .child(
                                        row()
                                            .gap_1()
                                            .child(div().flex_1().child(kit::input(&p.new_tag_input)))
                                            .child(small(cx, "vw-add-tag", "添加", true, move |s, w, cx| {
                                                let tag = s.desk.album_panel.new_tag_input.read(cx).value().to_string();
                                                s.desk.album_panel.new_tag_input.update(cx, |i, cx| i.set_value(String::new(), w, cx));
                                                s.album_dispatch(AlbumOp::AddCustomTag { photo_id: pid, tag }, cx);
                                            })),
                                    ),
                            )
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("AI 视觉解读与以图找相似"))
                                    .when(!card_info.ai_caption.is_empty(), |d| d.child(label(card_info.ai_caption.clone())))
                                    .when(!a.ai_answer.is_empty(), |d| d.child(badge(a.ai_answer.clone())))
                                    .child(kit::input(&p.ai_question_input))
                                    .child(
                                        row()
                                            .flex_wrap()
                                            .gap_1()
                                            .child(small(cx, "vw-ai-ask", "发送 AI 分析", true, move |s, _, cx| {
                                                let Some(model) = s.desk.ai.chat("vision") else {
                                                    return s.alert("请先在「设置 -> 全局 AI 服务」配置支持视觉的模型", cx);
                                                };
                                                let sel = dj_studio::selection(model);
                                                let q = s.desk.album_panel.ai_question_input.read(cx).value().to_string();
                                                let msg = format!("确认使用视觉模型进行分析？\n将向模型发送当前照片的缩放图和提问。");
                                                s.confirm(msg, cx, move |s, _, cx| {
                                                    s.album_dispatch(
                                                        AlbumOp::AnalyzePhotoWithAi {
                                                            photo_id: pid,
                                                            selection: Some(sel),
                                                            question: (!q.trim().is_empty()).then_some(q),
                                                        },
                                                        cx,
                                                    );
                                                });
                                            }))
                                            .child(small(cx, "vw-similar", "查找相似", false, move |s, _, cx| {
                                                s.desk.album_panel.tab = dj_studio::album::Tab::Discover;
                                                s.album_dispatch(AlbumOp::FindSimilarToPhoto(pid), cx);

                                            })),
                                    ),
                            )
                            .child(
                                card()
                                    .flex_none()
                                    .gap_2()
                                    .child(label("文件操作"))
                                    .child(
                                        row()
                                            .gap_1()
                                            .child(div().flex_1().child(kit::input(&p.rename_input)))
                                            .child(small(cx, "vw-rename", "重命名", false, move |s, _, cx| {
                                                let new_name = s.desk.album_panel.rename_input.read(cx).value().to_string();
                                                s.album_dispatch(AlbumOp::RenamePhoto { photo_id: pid, new_name }, cx);
                                            })),
                                    )
                                    .child(
                                        row()
                                            .flex_wrap()
                                            .gap_1()
                                            .child(small(cx,"vw-copy-name","复制文件名",false,move |_,_,cx|cx.write_to_clipboard(ClipboardItem::new_string(file_name.clone()))))
                                            .child(small(cx,"vw-copy-image","复制原图",false,move |s,_,cx|{
                                                s.album_dispatch(AlbumOp::CopyOriginal(pid),cx);
                                            }))
                                            .child(small(cx, "vw-copy-path", "复制路径", false, move |s, _, cx| {
                                                s.album_dispatch(AlbumOp::CopyFilePath(pid), cx);
                                            }))
                                            .child(small(cx, "vw-reveal", "打开所在目录", false, move |s, _, cx| {
                                                s.album_dispatch(AlbumOp::RevealInExplorer(pid), cx);
                                            }))
                                            .child(small(cx, "vw-trash", "移入回收站", false, move |s, _, cx| {
                                                s.album_dispatch(AlbumOp::TrashPhotos(vec![pid]), cx);
                                            })),
                                    ),
                            ),
                    )),
            )
    }
}

use gpui::component::scroll::ScrollableElement as _;
