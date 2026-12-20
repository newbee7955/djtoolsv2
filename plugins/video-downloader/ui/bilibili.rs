use super::*;
use dj_studio::downloader::{quality_label, BiliEnqueuePage, Op as DlOp, BILI_QUALITY_OPTIONS};

impl Desktop {
    pub(super) fn dl_parse_bili(&mut self, cx: &mut Ctx) {
        let input = self.desk.dl_panel.bili_input.read(cx).value().to_string();
        if input.trim().is_empty() {
            self.alert("请先输入 B 站视频链接、BV 号或 av 号", cx);
            return;
        }
        self.dl_dispatch(DlOp::ParseBili { input }, cx);
    }

    pub(super) fn bili_tab_view(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.dl_panel;
        let dl = &self.desk.dl;

        let mut container = col().flex_none().gap_4();

        if !dl.ffmpeg.available {
            container = container.child(
                row()
                    .p_3()
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(gpui::rgb(kit::tokens().warning))
                    .bg(gpui::rgb(kit::warning_bg()))
                    .gap_3()
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::rgb(kit::tokens().warning))
                                    .child("当前未检测到 FFmpeg，已自动启用免混流单流模式（480P / 720P）"),
                            )
                            .child(hint("如需下载 1080P+ / 4K 高清视频流并自动混流，请前往「应用设置 → FFmpeg 组件」选择或检测 FFmpeg。")),
                    )
                    .child(btn(cx, "bili-open-settings", "前往应用设置", false, |s, _, cx| {
                        if let Err(e) = dj_plugin_service::open(Some("settings")) {
                            s.alert(e.to_string(), cx);
                        }
                    }))
                    .child(btn(cx, "bili-recheck-ff", "重新检测", false, |s, _, cx| {
                        s.dl_dispatch(DlOp::CheckFfmpeg, cx);
                    })),
            );
        } else {
            container = container.child(
                row()
                    .px_3()
                    .py_2()
                    .rounded(kit::radius())
                    .bg(gpui::rgb(kit::tokens().selected))
                    .gap_2()
                    .child(badge("FFmpeg 已就绪"))
                    .child(hint(dl.ffmpeg.detail.clone()))
                    .child(div().flex_1())
                    .child(small(
                        cx,
                        "bili-ff-recheck",
                        "重新检测",
                        false,
                        |s, _, cx| {
                            s.dl_dispatch(DlOp::CheckFfmpeg, cx);
                        },
                    )),
            );
        }

        container = container.child(
            card()
                .flex_none()
                .gap_3()
                .child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(kit::input(&p.bili_input).cleanable(true)))
                        .child(btn(cx, "bili-parse-btn", "开始解析", true, |s, _, cx| {
                            s.dl_parse_bili(cx);
                        }))
                        .when(dl.bili_info.is_some(), |d| {
                            d.child(btn(cx, "bili-clear-btn", "清空", false, |s, w, cx| {
                                s.desk.dl_panel.bili_input.update(cx, |f, cx| f.set_value("", w, cx));
                                s.dl_dispatch(DlOp::ClearBili, cx);
                            }))
                        }),
                )
                .child(hint("支持 www.bilibili.com/video/BV...、b23.tv 短链、BV 号与 av 号，输入后可直接按回车解析。")),
        );

        if let Some(info) = &dl.bili_info {
            let selected_pages: Vec<_> = info
                .pages
                .iter()
                .filter(|pg| *p.bili_selected.get(&pg.cid).unwrap_or(&true))
                .collect();
            let selected_count = selected_pages.len();

            let info_card = card()
                .flex_none()
                .gap_2()
                .child(
                    row().gap_2().child(badge(info.bvid.clone())).child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::BOLD)
                            .text_size(kit::font(2.))
                            .child(info.title.clone()),
                    ),
                )
                .child(hint(format!(
                    "UP 主: {}  ·  共 {} 集  ·  {}",
                    info.owner.name,
                    info.pages.len(),
                    if dl.ffmpeg.available {
                        "FFmpeg 混流模式（支持 1080P60/1080P）"
                    } else {
                        "单流降级模式"
                    }
                )))
                .when(!info.desc.trim().is_empty(), |d| {
                    d.child(label(short(&info.desc, 140)))
                });

            let mut quality_row = row().flex_wrap().gap_2().child(hint("目标清晰度："));
            for (qn, label_str) in BILI_QUALITY_OPTIONS {
                quality_row = quality_row.child(small(
                    cx,
                    format!("bili-qn-{qn}"),
                    label_str,
                    p.bili_quality == qn,
                    move |s, _, cx| {
                        s.desk.dl_panel.bili_quality = qn;
                        cx.notify();
                    },
                ));
            }
            if !dl.ffmpeg.available && p.bili_quality > 64 {
                quality_row = quality_row.child(hint(format!(
                    "（无 FFmpeg 时将由接口自动回退至可用单流档位，目标 {}）",
                    quality_label(p.bili_quality)
                )));
            }

            let mut pages_card = card().flex_none().gap_3().child(quality_row).child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!(
                                "分集列表（已选 {selected_count} / {} 项）",
                                info.pages.len()
                            )),
                    )
                    .child(btn(cx, "bili-sel-all", "全选", false, |s, _, cx| {
                        if let Some(info) = &s.desk.dl.bili_info {
                            for pg in &info.pages {
                                s.desk.dl_panel.bili_selected.insert(pg.cid, true);
                            }
                        }
                        cx.notify();
                    }))
                    .child(btn(
                        cx,
                        "bili-sel-none",
                        "取消全选",
                        false,
                        |s, _, cx| {
                            if let Some(info) = &s.desk.dl.bili_info {
                                for pg in &info.pages {
                                    s.desk.dl_panel.bili_selected.insert(pg.cid, false);
                                }
                            }
                            cx.notify();
                        },
                    ))
                    .child(btn(cx, "bili-sel-inv", "反选", false, |s, _, cx| {
                        if let Some(info) = &s.desk.dl.bili_info {
                            for pg in &info.pages {
                                let cur = s
                                    .desk
                                    .dl_panel
                                    .bili_selected
                                    .get(&pg.cid)
                                    .copied()
                                    .unwrap_or(true);
                                s.desk.dl_panel.bili_selected.insert(pg.cid, !cur);
                            }
                        }
                        cx.notify();
                    }))
                    .child(btn(
                        cx,
                        "bili-dl-selected",
                        format!("一键下载选中的 {selected_count} 项"),
                        true,
                        |s, _, cx| {
                            let Some(info) = s.desk.dl.bili_info.clone() else {
                                return;
                            };
                            let qn = s.desk.dl_panel.bili_quality;
                            let pages: Vec<BiliEnqueuePage> = info
                                .pages
                                .iter()
                                .filter(|pg| {
                                    *s.desk.dl_panel.bili_selected.get(&pg.cid).unwrap_or(&true)
                                })
                                .map(|pg| BiliEnqueuePage {
                                    cid: pg.cid,
                                    page: pg.page,
                                    part: pg.part.clone(),
                                })
                                .collect();
                            if pages.is_empty() {
                                s.alert("请至少选择一个分集", cx);
                                return;
                            }
                            s.dl_dispatch(
                                DlOp::EnqueueBili {
                                    bvid: info.bvid,
                                    title: info.title,
                                    author: info.owner.name,
                                    quality: qn,
                                    pages,
                                },
                                cx,
                            );
                        },
                    )),
            );

            let loaded = p.bili_limit.min(info.pages.len());
            for (idx, pg) in info.pages.iter().take(loaded).enumerate() {
                let checked = *p.bili_selected.get(&pg.cid).unwrap_or(&true);
                let cid = pg.cid;
                pages_card = pages_card.child(
                    row()
                        .id(("bili-page", idx))
                        .p_2()
                        .rounded(kit::radius())
                        .border_1()
                        .border_color(gpui::rgb(if checked {
                            kit::tokens().accent
                        } else {
                            kit::tokens().border
                        }))
                        .bg(gpui::rgb(if checked {
                            kit::tokens().hover
                        } else {
                            kit::tokens().panel
                        }))
                        .gap_2()
                        .child(small(
                            cx,
                            format!("bili-chk-{idx}"),
                            if checked { "已选" } else { "未选" },
                            checked,
                            move |s, _, cx| {
                                let v = s
                                    .desk
                                    .dl_panel
                                    .bili_selected
                                    .get(&cid)
                                    .copied()
                                    .unwrap_or(true);
                                s.desk.dl_panel.bili_selected.insert(cid, !v);
                                cx.notify();
                            },
                        ))
                        .child(badge(format!("P{}", pg.page)))
                        .child(div().flex_1().line_clamp(1).child(pg.part.clone()))
                        .child(hint(format!("CID: {}", pg.cid))),
                );
            }

            let sig = p.last_bili_sig.clone();
            pages_card = pages_card.child(kit::more(
                cx,
                "bili-end",
                loaded,
                Some(info.pages.len()),
                self.busy,
                false,
                move |s, _, cx| {
                    let p = &mut s.desk.dl_panel;
                    if p.platform == Platform::Bilibili
                        && p.bili_limit == loaded
                        && p.last_bili_sig == sig
                    {
                        p.bili_limit += 24;
                        cx.notify()
                    }
                },
            ));
            container = container.child(info_card).child(pages_card);
        }

        container
    }
}
