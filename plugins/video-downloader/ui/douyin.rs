use super::*;
use dj_studio::downloader::{
    format_duration, format_fans_count, AuthState, DouyinEnqueueItem, DouyinResultKind,
    DouyinSubTab, DouyinVideoItem, Op as DlOp,
};
use gpui::component::scroll::ScrollableElement as _;

impl Desktop {
    pub(super) fn dl_parse_douyin(&mut self, cx: &mut Ctx) {
        let input = self.desk.dl_panel.douyin_input.read(cx).value().to_string();
        if input.trim().is_empty() {
            self.alert("请输入有效的抖音作品、合集、专题或主页链接", cx);
            return;
        }
        self.dl_dispatch(DlOp::ParseDouyin { input }, cx);
    }

    pub(super) fn dl_search_users(&mut self, cx: &mut Ctx) {
        let keyword = self.desk.dl_panel.search_input.read(cx).value().to_string();
        if keyword.trim().is_empty() {
            self.alert("请输入创作者昵称或抖音号", cx);
            return;
        }
        self.dl_dispatch(DlOp::SearchDouyinUsers { keyword }, cx);
    }

    fn enqueue_douyin_items(&mut self, items: Vec<DouyinVideoItem>, from_user: bool, cx: &mut Ctx) {
        let p = &self.desk.dl_panel;
        let sel_map = if from_user {
            &p.user_selected
        } else {
            &p.parse_selected
        };
        let q_map = if from_user {
            &p.user_quality
        } else {
            &p.parse_quality
        };
        let chosen: Vec<DouyinEnqueueItem> = items
            .into_iter()
            .filter(|it| *sel_map.get(&it.aweme_id).unwrap_or(&true))
            .map(|it| {
                let url = q_map
                    .get(&it.aweme_id)
                    .cloned()
                    .unwrap_or_else(|| it.selected_quality_url.clone());
                let quality_label = it
                    .qualities
                    .iter()
                    .find(|q| q.url == url)
                    .map(|q| q.label.clone())
                    .unwrap_or_default();
                DouyinEnqueueItem {
                    aweme_id: it.aweme_id,
                    title: it.title,
                    author_name: it.author_name,
                    duration: it.duration,
                    url,
                    quality_label,
                }
            })
            .collect();
        if chosen.is_empty() {
            self.alert("请至少勾选一个要下载的作品", cx);
            return;
        }
        self.dl_dispatch(DlOp::EnqueueDouyin { items: chosen }, cx);
    }

    fn render_douyin_item_card(
        &self,
        item: &DouyinVideoItem,
        from_user: bool,
        idx: usize,
        cx: &mut Ctx,
    ) -> Div {
        let p = &self.desk.dl_panel;
        let selected = if from_user {
            *p.user_selected.get(&item.aweme_id).unwrap_or(&true)
        } else {
            *p.parse_selected.get(&item.aweme_id).unwrap_or(&true)
        };
        let current_url = if from_user {
            p.user_quality
                .get(&item.aweme_id)
                .cloned()
                .unwrap_or_else(|| item.selected_quality_url.clone())
        } else {
            p.parse_quality
                .get(&item.aweme_id)
                .cloned()
                .unwrap_or_else(|| item.selected_quality_url.clone())
        };
        let aweme_id = item.aweme_id.clone();
        let dur = format_duration(item.duration);
        let mut meta = format!("作者: {}", item.author_name);
        if !dur.is_empty() {
            meta.push_str(&format!("  ·  时长: {dur}"));
        }
        if !item.ratio.is_empty() {
            meta.push_str(&format!("  ·  {}", item.ratio));
        }

        let mut box_row = row()
            .flex_wrap()
            .p_3()
            .rounded(kit::radius())
            .border_1()
            .border_color(gpui::rgb(if selected {
                kit::tokens().accent
            } else {
                kit::tokens().border
            }))
            .bg(gpui::rgb(if selected {
                kit::tokens().hover
            } else {
                kit::tokens().panel
            }))
            .gap_3()
            .child(small(
                cx,
                format!("dy-chk-{from_user}-{idx}"),
                if selected { "已选" } else { "未选" },
                selected,
                {
                    let aid = aweme_id.clone();
                    move |s, _, cx| {
                        let map = if from_user {
                            &mut s.desk.dl_panel.user_selected
                        } else {
                            &mut s.desk.dl_panel.parse_selected
                        };
                        let v = map.get(&aid).copied().unwrap_or(true);
                        map.insert(aid.clone(), !v);
                        cx.notify();
                    }
                },
            ))
            .child(
                col()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .font_weight(FontWeight::MEDIUM)
                            .line_clamp(1)
                            .child(item.title.clone()),
                    )
                    .child(hint(meta).line_clamp(1)),
            );

        if item.qualities.len() > 1 {
            let mut q_row = row().flex_wrap().max_w_full().gap_1();
            for (qi, q) in item.qualities.iter().enumerate() {
                let is_curr = q.url == current_url;
                let aid = aweme_id.clone();
                let qurl = q.url.clone();
                q_row = q_row.child(small(
                    cx,
                    format!("dy-q-{from_user}-{idx}-{qi}"),
                    q.label.clone(),
                    is_curr,
                    move |s, _, cx| {
                        let map = if from_user {
                            &mut s.desk.dl_panel.user_quality
                        } else {
                            &mut s.desk.dl_panel.parse_quality
                        };
                        map.insert(aid.clone(), qurl.clone());
                        cx.notify();
                    },
                ));
            }
            box_row = box_row.child(q_row);
        } else if let Some(q) = item.qualities.first() {
            box_row = box_row.child(badge(q.label.clone()));
        }
        box_row
    }

    fn creator_row(&self, idx: usize, cx: &mut Ctx) -> Div {
        let p = &self.desk.dl_panel;
        let dl = &self.desk.dl;
        let row = col().h(kit::height(88)).pr_3().py_1();
        if let Some(item) = p.videos.get(idx) {
            return row.child(self.render_douyin_item_card(item, true, idx, cx));
        }
        let loaded = p.videos.len();
        let cursor = dl.user_cursor;
        let Some(uid) = p.creator.clone() else {
            return row;
        };
        row.child(kit::more(
            cx,
            "dy-creator-end",
            loaded,
            (!dl.user_has_more).then_some(loaded),
            self.busy,
            p.pending_cursor == Some(cursor),
            move |s, _, cx| {
                let p = &mut s.desk.dl_panel;
                let dl = &s.desk.dl;
                if !s.resting
                    && !s.busy
                    && p.platform == Platform::Douyin
                    && p.douyin_sub == DouyinSubTab::Search
                    && p.creator.as_ref() == Some(&uid)
                    && dl.user_has_more
                    && dl.user_cursor == cursor
                    && p.videos.len() == loaded
                {
                    p.pending_cursor = Some(cursor);
                    s.dl_dispatch(
                        DlOp::LoadDouyinUserPosts {
                            sec_uid: uid.clone(),
                            cursor,
                            append: true,
                        },
                        cx,
                    )
                }
            },
        ))
    }
    pub(super) fn douyin_tab_view(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.dl_panel;
        let dl = &self.desk.dl;

        let (state_text, state_ok) = match dl.auth.state {
            AuthState::Authorized => ("抖音在线检查通过", true),
            AuthState::Expired => ("抖音授权已失效，请重新保存 Cookie", false),
            AuthState::Unknown => ("已保存 · 待验证", false),
            AuthState::Unauthorized => ("未授权，部分合集和主页可能受限", false),
        };

        let mut auth_card = card()
            .flex_none()
            .gap_3()
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        div()
                            .size(px(10.))
                            .rounded_full()
                            .bg(gpui::rgb(if state_ok {
                                kit::tokens().success
                            } else {
                                kit::tokens().warning
                            })),
                    )
                    .child(div().font_weight(FontWeight::MEDIUM).child(state_text))
                    .child(div().flex_1())
                    .child(btn(
                        cx,
                        "dy-auth-check",
                        if dl.auth.state == AuthState::Unauthorized {
                            "网页登录"
                        } else {
                            "在线检查"
                        },
                        false,
                        |s, _, cx| {
                            if s.desk.dl.auth.state == AuthState::Unauthorized {
                                s.desk.dl_panel.auth_open = true;
                                s.dl_dispatch(DlOp::OpenDouyinLoginPage, cx)
                            } else {
                                s.dl_dispatch(DlOp::CheckDouyinAuth, cx)
                            }
                        },
                    ))
                    .when(dl.auth.state != AuthState::Unauthorized, |d| {
                        d.child(btn(
                            cx,
                            "dy-auth-clear",
                            "清除授权",
                            false,
                            |s, _, cx| {
                                s.confirm(
                                    "确认清除本机保存的抖音授权 Cookie？",
                                    cx,
                                    |s, w, cx| {
                                        s.desk.dl_panel.clear_cookie_field(w, cx);
                                        s.desk.dl_panel.auth_open = false;
                                        s.dl_dispatch(DlOp::ClearDouyinAuth, cx);
                                    },
                                );
                            },
                        ))
                    })
                    .child(btn(
                        cx,
                        "dy-auth-toggle",
                        if p.auth_open {
                            "收起授权"
                        } else {
                            "授权设置"
                        },
                        !state_ok,
                        |s, w, cx| {
                            if s.desk.dl_panel.auth_open {
                                s.desk.dl_panel.clear_cookie_field(w, cx)
                            }
                            s.desk.dl_panel.auth_open = !s.desk.dl_panel.auth_open;
                            cx.notify();
                        },
                    )),
            )
            .when(
                !dl.auth.hint.is_empty()
                    && (dl.auth.state != AuthState::Unauthorized
                        || dl.auth.checked_at > 0
                        || p.auth_open),
                |d| {
                    let last = if dl.auth.checked_at > 0 {
                        format!("  ·  上次检查 {}", date(dl.auth.checked_at))
                    } else {
                        String::new()
                    };
                    d.child(hint(format!("{}{last}", dl.auth.hint)))
                },
            );

        if p.auth_open {
            auth_card = auth_card.child(
                col()
                    .p_3()
                    .rounded(kit::radius())
                    .bg(gpui::rgb(kit::tokens().sidebar))
                    .gap_2()
                    .child(hint("在系统浏览器完成登录后，可手动提供本人账号的抖音 Cookie。豆角不会读取浏览器数据。凭据由 Windows 在当前配置加密保存，在线检查和解析仅发送至允许的抖音接口。请勿分享凭据。"))
                    .child(kit::input(&p.cookie_input))
                    .child(
                        row()
                            .gap_2()
                            .child(btn(cx, "dy-open-web", "在浏览器打开抖音", false, |s, _, cx| {
                                s.dl_dispatch(DlOp::OpenDouyinLoginPage, cx);
                            }))
                            .child(btn(cx, "dy-save-cookie", "保存授权", true, |s, w, cx| {
                                let cookie = s.desk.dl_panel.cookie_input.read(cx).value().to_string();
                                s.desk.dl_panel.clear_cookie_field(w, cx);
                                s.desk.dl_panel.auth_open = false;
                                s.dl_dispatch(DlOp::SaveDouyinAuth { cookie }, cx);
                            }))
                            .child(btn(cx, "dy-cancel-cookie", "取消", false, |s, w, cx| {
                                s.desk.dl_panel.clear_cookie_field(w, cx);
                                s.desk.dl_panel.auth_open = false;
                                cx.notify();
                            })),
                    ),
            );
        }

        let sub_tabs = row()
            .gap_2()
            .child(small(
                cx,
                "dy-sub-parse",
                "作品 / 合集 / 专题解析",
                p.douyin_sub == DouyinSubTab::Parse,
                |s, _, cx| {
                    s.desk.dl_panel.douyin_sub = DouyinSubTab::Parse;
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "dy-sub-search",
                "创作者查找",
                p.douyin_sub == DouyinSubTab::Search,
                |s, _, cx| {
                    s.desk.dl_panel.douyin_sub = DouyinSubTab::Search;
                    cx.notify();
                },
            ));

        let mut container = col().flex_none().gap_4().child(auth_card).child(sub_tabs);

        match p.douyin_sub {
            DouyinSubTab::Parse => {
                container = container.child(
                    card()
                        .flex_none()
                        .gap_3()
                        .child(
                            row()
                                .gap_2()
                                .child(div().flex_1().child(kit::input(&p.douyin_input).cleanable(true)))
                                .child(btn(cx, "dy-parse-btn", "一键解析", true, |s, _, cx| {
                                    s.dl_parse_douyin(cx);
                                })),
                        )
                        .child(hint("支持单作品链接 / 分享口令、合集链接 (/collection/)、专题 (/zhuanti/) 或作者主页 (/user/)。")),
                );

                if let Some(res) = &dl.douyin_result {
                    let kind_badge = match res.kind {
                        DouyinResultKind::Video => "单作品",
                        DouyinResultKind::Mix => "合集",
                        DouyinResultKind::Zhuanti => "专题",
                        DouyinResultKind::User => "创作者主页",
                    };
                    let selected_count = res
                        .items
                        .iter()
                        .filter(|it| *p.parse_selected.get(&it.aweme_id).unwrap_or(&true))
                        .count();
                    let mut list_card = card().flex_none().gap_3().child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(badge(kind_badge))
                            .child(
                                div()
                                    .flex_1()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_clamp(1)
                                    .child(format!("{}（共 {} 项）", res.title, res.items.len())),
                            )
                            .when(res.items.len() > 1, |d| {
                                d.child(btn(cx, "dy-p-all", "全选", false, |s, _, cx| {
                                    if let Some(r) = &s.desk.dl.douyin_result {
                                        for it in &r.items {
                                            s.desk
                                                .dl_panel
                                                .parse_selected
                                                .insert(it.aweme_id.clone(), true);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(btn(cx, "dy-p-none", "取消全选", false, |s, _, cx| {
                                    if let Some(r) = &s.desk.dl.douyin_result {
                                        for it in &r.items {
                                            s.desk
                                                .dl_panel
                                                .parse_selected
                                                .insert(it.aweme_id.clone(), false);
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(btn(
                                    cx,
                                    "dy-p-inv",
                                    "反选",
                                    false,
                                    |s, _, cx| {
                                        if let Some(r) = &s.desk.dl.douyin_result {
                                            for it in &r.items {
                                                let cur = s
                                                    .desk
                                                    .dl_panel
                                                    .parse_selected
                                                    .get(&it.aweme_id)
                                                    .copied()
                                                    .unwrap_or(true);
                                                s.desk
                                                    .dl_panel
                                                    .parse_selected
                                                    .insert(it.aweme_id.clone(), !cur);
                                            }
                                        }
                                        cx.notify();
                                    },
                                ))
                            })
                            .child(btn(
                                cx,
                                "dy-p-dl",
                                format!("批量加入下载 ({selected_count})"),
                                true,
                                |s, _, cx| {
                                    if let Some(r) = s.desk.dl.douyin_result.clone() {
                                        s.enqueue_douyin_items(r.items, false, cx);
                                    }
                                },
                            )),
                    );
                    let loaded = p.parse_limit.min(res.items.len());
                    for (idx, it) in res.items.iter().take(loaded).enumerate() {
                        list_card =
                            list_card.child(self.render_douyin_item_card(it, false, idx, cx));
                    }
                    let sig = p.last_parse_sig.clone();
                    list_card = list_card.child(kit::more(
                        cx,
                        "dy-parse-end",
                        loaded,
                        Some(res.items.len()),
                        self.busy,
                        false,
                        move |s, _, cx| {
                            let p = &mut s.desk.dl_panel;
                            if p.platform == Platform::Douyin
                                && p.douyin_sub == DouyinSubTab::Parse
                                && p.parse_limit == loaded
                                && p.last_parse_sig == sig
                            {
                                p.parse_limit += 18;
                                cx.notify()
                            }
                        },
                    ));
                    container = container.child(list_card);
                }
            }
            DouyinSubTab::Search => {
                container = container.child(
                    card().flex_none().gap_3().child(
                        row()
                            .gap_2()
                            .child(div().flex_1().child(kit::search(&p.search_input)))
                            .child(btn(
                                cx,
                                "dy-search-btn",
                                "搜索创作者",
                                true,
                                |s, _, cx| {
                                    s.dl_search_users(cx);
                                },
                            )),
                    ),
                );

                if let Some(user) = &dl.selected_user {
                    let selected_count = p
                        .videos
                        .iter()
                        .filter(|it| *p.user_selected.get(&it.aweme_id).unwrap_or(&true))
                        .count();

                    let mut u_card = card().flex_none().gap_3().child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(btn(cx, "dy-u-back", "返回列表", false, |s, _, cx| {
                                s.dl_dispatch(DlOp::ClearDouyinUserSelection, cx);
                            }))
                            .child(
                                col()
                                    .flex_1()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(user.nickname.clone()),
                                    )
                                    .child(hint(format!(
                                        "抖音号: {}  ·  粉丝: {}  ·  作品: {}",
                                        if user.unique_id.is_empty() {
                                            "-"
                                        } else {
                                            &user.unique_id
                                        },
                                        format_fans_count(user.follower_count),
                                        user.aweme_count
                                    ))),
                            )
                            .child(btn(cx, "dy-u-all", "全选", false, |s, _, cx| {
                                for it in &s.desk.dl_panel.videos {
                                    s.desk
                                        .dl_panel
                                        .user_selected
                                        .insert(it.aweme_id.clone(), true);
                                }
                                cx.notify();
                            }))
                            .child(btn(cx, "dy-u-none", "取消", false, |s, _, cx| {
                                for it in &s.desk.dl_panel.videos {
                                    s.desk
                                        .dl_panel
                                        .user_selected
                                        .insert(it.aweme_id.clone(), false);
                                }
                                cx.notify();
                            }))
                            .child(btn(cx, "dy-u-inv", "反选", false, |s, _, cx| {
                                for it in &s.desk.dl_panel.videos {
                                    let cur = s
                                        .desk
                                        .dl_panel
                                        .user_selected
                                        .get(&it.aweme_id)
                                        .copied()
                                        .unwrap_or(true);
                                    s.desk
                                        .dl_panel
                                        .user_selected
                                        .insert(it.aweme_id.clone(), !cur);
                                }
                                cx.notify();
                            }))
                            .child(btn(
                                cx,
                                "dy-u-dl",
                                format!("批量加入下载 ({selected_count})"),
                                true,
                                |s, _, cx| {
                                    let list = s.desk.dl_panel.videos.clone();
                                    s.enqueue_douyin_items(list, true, cx);
                                },
                            )),
                    );
                    let list = uniform_list(
                        "dy-user-videos",
                        p.videos.len() + 1,
                        cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                            range.map(|idx| s.creator_row(idx, cx)).collect::<Vec<_>>()
                        }),
                    )
                    .w_full()
                    .flex_1()
                    .min_h_0()
                    .track_scroll(&p.user_scroll);
                    u_card = u_card.child(
                        col()
                            .relative()
                            .flex_none()
                            .h(px(370.))
                            .child(list)
                            .vertical_scrollbar(&p.user_scroll),
                    );
                    container = container.child(u_card);
                } else if !dl.douyin_users.is_empty() {
                    let mut grid = card().flex_none().gap_3().child(hint(format!(
                        "找到 {} 位创作者，同名作者可核对抖音号与作品数：",
                        dl.douyin_users.len()
                    )));
                    for (idx, u) in dl.douyin_users.iter().enumerate() {
                        let uid = if u.unique_id.is_empty() {
                            "-".to_string()
                        } else {
                            u.unique_id.clone()
                        };
                        let sec_uid = u.sec_uid.clone();
                        grid = grid.child(
                            row()
                                .p_3()
                                .rounded(kit::radius())
                                .border_1()
                                .border_color(gpui::rgb(kit::tokens().border))
                                .gap_3()
                                .child(
                                    col()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(u.nickname.clone()),
                                        )
                                        .child(hint(format!(
                                            "抖音号: {uid}  ·  粉丝: {}  ·  作品: {}",
                                            format_fans_count(u.follower_count),
                                            u.aweme_count
                                        )))
                                        .when(!u.signature.is_empty(), |d| {
                                            d.child(hint(short(&u.signature, 60)))
                                        }),
                                )
                                .child(btn(
                                    cx,
                                    format!("dy-open-user-{idx}"),
                                    "查看作品",
                                    false,
                                    move |s, _, cx| {
                                        s.dl_dispatch(
                                            DlOp::LoadDouyinUserPosts {
                                                sec_uid: sec_uid.clone(),
                                                cursor: 0,
                                                append: false,
                                            },
                                            cx,
                                        );
                                    },
                                )),
                        );
                    }
                    container = container.child(grid);
                }
            }
        }
        container
    }
}
