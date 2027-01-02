use super::{layout::*, *};
mod attribution;
mod chrome;
use chrome::*;
mod continuation;
mod evidence;
mod processing;
use continuation::{Feed, Rows};
fn highlighted(text: &str, query: &str) -> StyledText {
    let mut ranges = Vec::new();
    let lower = text.to_ascii_lowercase();
    for word in query.split_whitespace().take(20) {
        for (start, hit) in lower.match_indices(&word.to_ascii_lowercase()) {
            ranges.push(start..start + hit.len());
        }
    }
    ranges.sort_by_key(|r| r.start);
    let mut end = 0;
    StyledText::new(text.to_owned()).with_highlights(ranges.into_iter().filter_map(|r| {
        if r.start < end {
            return None;
        }
        end = r.end;
        Some((
            r,
            HighlightStyle {
                background_color: Some(rgb(kit::tokens().selected).into()),
                color: Some(rgb(kit::tokens().on_selected).into()),
                ..Default::default()
            },
        ))
    }))
}
fn status(c: &kb::Card) -> &'static str {
    if c.trashed {
        "回收站"
    } else if c.archived {
        "归档"
    } else if c.private {
        "私密"
    } else if c.paused {
        "已暂停"
    } else if c.review {
        "待审核"
    } else if c.published == Some(c.version) {
        "已发布"
    } else {
        "草稿"
    }
}
fn detail(c: &kb::Card) -> String {
    let mut parts = Vec::new();
    if !c.category.is_empty() {
        parts.push(c.category.clone());
    }
    if c.source.starts_with("工作区-") {
        parts.push(short(&c.reference, 60));
    } else if !c.source.is_empty() {
        let site = c.source.split_once('-').map(|v| v.0).unwrap_or(&c.source);
        if site != c.category {
            parts.push(site.to_owned());
        }
    }
    for t in &c.tags {
        parts.push(format!("#{t}"));
    }
    parts.push(format!("v{}", c.version));
    parts.push(date(c.updated_at));
    meta_join(parts)
}
impl Desktop {
    pub(crate) fn query_changed(&mut self, cx: &mut Ctx) {
        if self.desk.page != Page::Library || self.desk.filter != Filter::Search {
            return;
        }
        self.desk.filters_panel.last_search_query = self.val("query", cx);
        if self.desk.options.semantic {
            return;
        }
        self.desk.filters_panel.sequence += 1;
        let seq = self.desk.filters_panel.sequence;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(340))
                .await;
            if this
                .update(cx, |s, cx| {
                    let d = &s.desk;
                    if seq != d.filters_panel.sequence
                        || d.options.semantic
                        || d.page != Page::Library
                        || d.filter != Filter::Search
                        || d.query == s.val("query", cx)
                    {
                        return true;
                    }
                    if s.busy {
                        return false;
                    }
                    s.list_notes(Filter::Search, 0, cx);
                    true
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach()
    }
    pub(super) fn list_notes(&mut self, filter: Filter, offset: usize, cx: &mut Ctx) {
        let query = self.val("query", cx);
        if filter == Filter::Search {
            self.desk.filters_panel.last_search_query = query.clone();
        }
        let facets = self.facets_for(false, cx);
        let hybrid = self.desk.options.semantic && !query.trim().is_empty();
        if filter == Filter::Search && (hybrid || !facets.empty()) {
            if facets.invalid_dates {
                return self.alert("请修正筛选日期", cx);
            }
            let op = Op::Hybrid {
                key: hybrid.then(|| self.desk.ai.embedding_id()),
                facets: Box::new(facets),
                query: query.clone(),
                offset,
            };
            if hybrid && self.vector_remote() {
                self.confirm(
                    format!(
                        "允许本次向以下向量模型发送检索词？\n\n{}\n\n{}",
                        self.vector_label(),
                        query
                    ),
                    cx,
                    move |s, _, cx| s.run_list(filter, query, op, cx),
                );
                return;
            }
            self.run_list(filter, query, op, cx)
        } else {
            let op = Op::Knowledge(K::List {
                filter,
                query: query.clone(),
                offset,
            });
            self.run_list(filter, query, op, cx)
        }
    }
    fn run_list(&mut self, filter: Filter, query: String, op: Op, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        self.desk.filters_panel.lists.begin(filter, query, &op);
        self.desk.return_to = Page::Library;
        self.request(op, Some(Page::Library), cx)
    }
    fn back_notes(&mut self, w: &mut Window, cx: &mut Ctx) {
        if matches!(
            self.desk.return_to,
            Page::Records | Page::Timeline | Page::Capture | Page::Connections | Page::Agents
        ) {
            let p = self.desk.return_to;
            self.navigate(p, w, cx);
            return;
        }
        if self.desk.return_to == Page::Ask || self.desk.return_to == Page::Editor {
            let p = self.desk.return_to;
            self.desk.return_to = Page::Library;
            if p == Page::Ask {
                if let Some(id) = self.desk.chat_id.filter(|id| *id > 0) {
                    if self.desk.lib.chat.as_ref().is_some_and(|c| c.id == id) {
                        self.desk.page = Page::Ask;
                        cx.notify();
                        return;
                    }
                    self.request(Op::ChatPage(id, 0), Some(Page::Ask), cx);
                    return;
                }
            }
            self.go(p, w, cx)
        } else {
            self.list_notes(self.desk.filter, 0, cx)
        }
    }
    fn change(&mut self, id: i64, action: A, cx: &mut Ctx) {
        let confirm = match action {
            A::Publish => {
                Some("确认发布这版资料？仅已发布、非私密且未暂停的内容会参与检索和问答。")
            }
            A::Trash => Some("确认移入知识库回收站？相关问答引用将失效。"),
            A::Reject => Some("放弃本次待审改动并恢复上个发布版本？"),
            A::Private(false) => Some("解除私密标记后，合格的发布版本可以参与检索和问答。继续？"),
            _ => None,
        };
        let req = Op::Knowledge(K::Change { id, action });
        if let Some(message) = confirm {
            self.confirm(message, cx, move |s, _, cx| {
                s.request(req, Some(Page::Article), cx)
            })
        } else {
            self.request(req, Some(Page::Article), cx)
        }
    }
    fn compose(&mut self, edit: bool, w: &mut Window, cx: &mut Ctx) {
        let card = self.desk.lib.selected.clone().filter(|_| edit);
        self.desk.editing = card.as_ref().map(|c| c.id);
        self.desk.private = card
            .as_ref()
            .map_or(self.desk.options.private_first, |c| c.private);
        self.set(
            "title",
            card.as_ref().map(|c| c.title.as_str()).unwrap_or(""),
            w,
            cx,
        );
        self.set(
            "category",
            card.as_ref().map(|c| c.category.as_str()).unwrap_or(""),
            w,
            cx,
        );
        self.set(
            "tags",
            &card.as_ref().map(|c| c.tags.join(", ")).unwrap_or_default(),
            w,
            cx,
        );
        self.desk.body.update(cx, |f, cx| {
            f.set_value(card.map(|c| c.body).unwrap_or_default(), w, cx)
        });
        self.desk.fields["title"].update(cx, |f, cx| f.focus(w, cx));
        self.desk.filters_panel.compose_dirty = false;
        self.desk.page = Page::Compose;
        self.notice.clear();
        cx.notify()
    }
    fn commit_note(&mut self, cx: &mut Ctx) {
        let body = self.desk.body.read(cx).value().to_string();
        let tags = self
            .val("tags", cx)
            .split([',', '，'])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .collect();
        let draft = kb::Draft {
            title: self.val("title", cx),
            body,
            category: self.val("category", cx),
            tags,
            private: self.desk.private,
            reference: if self.desk.editing.is_some() {
                self.desk
                    .lib
                    .selected
                    .as_ref()
                    .map(|c| c.reference.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            },
        };
        if draft.title.trim().is_empty() || draft.body.trim().is_empty() {
            self.alert("请填写标题和正文", cx);
            return;
        }
        let cmd = if let Some(id) = self.desk.editing {
            K::Edit { id, draft }
        } else {
            K::Capture(draft)
        };
        self.request(Op::Knowledge(cmd), Some(Page::Article), cx)
    }
    fn compose_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let header = page_header(
            row().gap_2().child(title(if self.desk.editing.is_some() {
                "编辑资料"
            } else {
                "新建资料"
            })),
            kb_btn_bar()
                .child(btn(cx, "cancel-note", "取消", false, |s, w, cx| {
                    if s.desk.filters_panel.compose_dirty {
                        s.confirm("放弃未提交的表单？", cx, |s, w, cx| {
                            s.desk.filters_panel.compose_dirty = false;
                            s.back_notes(w, cx)
                        })
                    } else {
                        s.back_notes(w, cx)
                    }
                }))
                .child(btn(
                    cx,
                    "commit-note",
                    "保存并送审",
                    true,
                    |s, _, cx| s.commit_note(cx),
                )),
        );
        col().flex_1().min_h_0().p_5().child(
            page_container(960.)
                .flex_1()
                .min_h_0()
                .child(header)
                .child(
                    card()
                        .flex_1()
                        .min_h_0()
                        .gap(kit::space(1.5))
                        .child(div().flex_none().child(self.field("title")))
                        .child(
                            row()
                                .flex_wrap()
                                .flex_none()
                                .gap(kit::space(1.5))
                                .child(div().flex_1().min_w(px(160.)).child(self.field("category")))
                                .child(div().flex_1().min_w(px(160.)).child(self.field("tags")))
                                .child(checkbox(
                                    cx,
                                    "private-note",
                                    "标记为私密资料",
                                    self.desk.private,
                                    false,
                                    |s, next, _, cx| {
                                        s.desk.private = next;
                                        s.desk.filters_panel.compose_dirty = true;
                                        cx.notify()
                                    },
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_h(px(220.))
                                .w_full()
                                .child(kit::textarea(&self.desk.body).h(relative(1.))),
                        )
                        .child(hint(
                            "待审内容和私密资料不进入问答。修改已发布资料后，审核通过前仍使用上一个合格版本。",
                        )),
                ),
        )
    }
    fn article_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let Some(c) = &self.desk.lib.selected else {
            return col()
                .flex_1()
                .items_center()
                .justify_center()
                .child(kit::empty("资料已失效", self.busy));
        };
        let id = c.id;
        let version = c.version;
        let compact = self.desk.records_panel.compact;
        let show_history = !compact || self.desk.filters_panel.show_article_history;
        let left = row()
            .flex_wrap()
            .gap_2()
            .child(ghost_tool(
                cx,
                "note-back",
                "arrow-left",
                "返回",
                "返回上一页 (Alt+Left)",
                |s, w, cx| s.back_notes(w, cx),
            ))
            .child(status_badge(c))
            .when(c.favorite, |r| {
                r.child(badge_tone("已收藏", BadgeTone::Neutral))
            })
            .when(compact, |r| {
                r.child(small(
                    cx,
                    "article-history-toggle",
                    if show_history {
                        "收起版本"
                    } else {
                        "版本与时间线"
                    },
                    show_history,
                    |s, _, cx| {
                        s.desk.filters_panel.show_article_history =
                            !s.desk.filters_panel.show_article_history;
                        cx.notify();
                    },
                ))
            });

        let mut right = kb_btn_bar();
        let can_export =
            !c.private && !c.trashed && !c.archived && !c.paused && c.published == Some(version);
        let has_origin = self.desk.return_to != Page::Ask && !self.desk.lib.versions.is_empty();
        let mut overflow_actions: Vec<(&'static str, A)> = Vec::new();

        if self.desk.lib.historical {
            right = right
                .child(btn(
                    cx,
                    "open-owner",
                    "打开当前资料",
                    false,
                    move |s, _, cx| {
                        s.desk.return_to = Page::Library;
                        s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx)
                    },
                ))
                .child(btn(
                    cx,
                    "restore-snapshot",
                    "恢复此版本",
                    true,
                    move |s, _, cx| s.restore_record_version(id, version, cx),
                ));
        } else if self.desk.return_to == Page::Ask || self.desk.lib.versions.is_empty() {
            right = right.child(btn(
                cx,
                "open-owner",
                "打开当前资料",
                false,
                move |s, _, cx| {
                    s.desk.return_to = Page::Library;
                    s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx)
                },
            ));
        } else if c.trashed || c.archived {
            right = right.child(btn(
                cx,
                "change-restore",
                "恢复",
                true,
                move |s, _, cx| s.change(id, A::Restore, cx),
            ));
        } else {
            let primary_action = if c.review {
                Some(("发布", A::Publish))
            } else if c.published != Some(c.version) {
                Some(("提交审核", A::Submit))
            } else {
                None
            };
            if let Some((label, act)) = primary_action {
                right = right
                    .child(btn(cx, "edit-note", "编辑", false, |s, w, cx| {
                        s.compose(true, w, cx)
                    }))
                    .child(btn(cx, "change-primary", label, true, move |s, _, cx| {
                        s.change(id, act, cx)
                    }));
            } else {
                right = right.child(btn(cx, "edit-note", "编辑", true, |s, w, cx| {
                    s.compose(true, w, cx)
                }));
            }
            if c.review {
                overflow_actions.push(("撤回", A::Withdraw));
                if c.published.is_some() {
                    overflow_actions.push(("驳回更新", A::Reject));
                }
            }
            if c.published.is_some() {
                overflow_actions.push(if c.paused {
                    ("恢复使用", A::Resume)
                } else {
                    ("暂停", A::Pause)
                });
            }
            overflow_actions.push((
                if c.private {
                    "解除私密"
                } else {
                    "设为私密"
                },
                A::Private(!c.private),
            ));
            overflow_actions.push((
                if c.favorite { "取消收藏" } else { "收藏" },
                A::Favorite(!c.favorite),
            ));
            overflow_actions.push(("归档", A::Archive));
            overflow_actions.push(("移入回收站", A::Trash));
        }

        if has_origin || can_export || !overflow_actions.is_empty() {
            let owner = cx.weak_entity();
            let show_origin = has_origin && !self.desk.lib.historical;
            right = right.child(kit::dropdown(
                "article-more",
                "更多操作",
                move |mut menu, _, _| {
                    if show_origin {
                        let owner = owner.clone();
                        menu = menu.item(kit::menu_item("查看来源", move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.request(
                                        Op::Sources(Box::new(dj_studio::sources::Op::Inspect(id))),
                                        Some(Page::Connections),
                                        cx,
                                    )
                                }
                            });
                        }));
                    }
                    if can_export {
                        let owner = owner.clone();
                        menu = menu.item(kit::menu_item("导出 Markdown", move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.pick(Pick::Save("md".into()), cx, move |s, target, _, cx| {
                                        s.dispatch(
                                            Op::ExportNote {
                                                id,
                                                version,
                                                target,
                                            },
                                            cx,
                                        )
                                    })
                                }
                            });
                        }));
                    }
                    for (text, action) in overflow_actions.iter().copied() {
                        let owner = owner.clone();
                        menu = menu.item(kit::menu_item(text, move |_, _, cx| {
                            let _ = owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.change(id, action, cx)
                                }
                            });
                        }));
                    }
                    menu
                },
            ));
        }

        let mut history = col()
            .id("timeline")
            .overflow_y_scrollbar()
            .w(px(228.))
            .flex_none()
            .p_3()
            .gap_1()
            .bg(rgb(kit::tokens().sidebar))
            .border_l_1()
            .border_color(rgb(kit::tokens().border_subtle()));
        if let Some(n) = c.published {
            history = history.child(
                div()
                    .px_2()
                    .pb_1()
                    .child(badge_tone(format!("已发布版本 v{n}"), BadgeTone::Success)),
            );
        }
        if !c.reference.is_empty() && c.source != "本地文件" {
            history = history.child(
                div()
                    .px_2()
                    .pb_2()
                    .child(hint(format!("来源 · {}", short(&c.reference, 46)))),
            );
        }
        if !self.desk.lib.versions.is_empty() {
            history = history.child(rail_section("版本记录"));
        }
        for v in &self.desk.lib.versions {
            let n = v.version;
            history = history.child(rail_item(
                cx,
                format!("ver{n}"),
                format!("v{n} · {}", date(v.created_at)),
                None,
                n == version,
                0.,
                move |s, _, cx| {
                    s.request(
                        Op::Knowledge(K::Version { id, version: n }),
                        Some(Page::Article),
                        cx,
                    )
                },
            ));
        }
        if !self.desk.lib.timeline.is_empty() {
            history = history.child(rail_section("时间线").mt_2());
        }
        for e in &self.desk.lib.timeline {
            history = history.child(
                col()
                    .flex_none()
                    .px_2()
                    .py_1()
                    .gap(px(2.))
                    .child(
                        div()
                            .text_size(kit::font(-1.))
                            .font_weight(FontWeight::MEDIUM)
                            .child(e.label.clone()),
                    )
                    .child(hint(format!("{} · v{}", date(e.created_at), e.version))),
            );
        }

        let bar = row()
            .flex_none()
            .w_full()
            .px_5()
            .py(kit::space(1.25))
            .bg(rgb(kit::tokens().panel))
            .border_b_1()
            .border_color(rgb(kit::tokens().border_subtle()))
            .child(page_header(left, right));

        col().flex_1().min_h_0().w_full().child(bar).child(
            div()
                .flex()
                .flex_1()
                .min_h_0()
                .w_full()
                .child(
                    col()
                        .id("article")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .p_6()
                        .child(
                            col()
                                .w_full()
                                .max_w(px(820.))
                                .mx_auto()
                                .gap_3()
                                .child(
                                    div()
                                        .text_size(kit::font(8.))
                                        .font_weight(FontWeight::BOLD)
                                        .child(short(&c.title, 96)),
                                )
                                .child(hint(detail(c)))
                                .child(card_divider())
                                .child(md(&c.body)),
                        ),
                )
                .when(show_history, |el| el.child(history)),
        )
    }
    fn summarize_results(&mut self, cx: &mut Ctx) {
        self.desk.filters_panel.folded = false;
        let Some(model) = self.desk.ai.chat("chat-summary") else {
            return self.alert("请先在应用设置的 AI 服务中配置问答或摘要模型", cx);
        };
        if self.desk.lib.page_nonce == 0
            || self.val("query", cx) != self.desk.query
            || self.facets_for(false, cx) != self.desk.filters_panel.lists.scope()
        {
            return self.alert("检索条件已变化，请重新检索后生成摘要", cx);
        }
        let (items, count) = self.digest_selection();
        if items.is_empty() {
            return self.alert("请至少选择一篇有可核对原文的资料", cx);
        }
        let mode = if self.desk.query.trim().is_empty() {
            "开头预览"
        } else {
            "命中原文"
        };
        let skipped = self.desk.lib.total.saturating_sub(items.len());
        let text = format!(
            "向 {} 的 {} 发送检索词、所选 {} 篇的标题和{mode}，生成摘要？\n\n最多 {count} 段、共 12600 字。未选择或超出首批范围的 {skipped} 篇不会发送。可取消勾选缩小范围。",
            model.base_url,
            model.model,
            items.len()
        );
        let op = Op::DigestPage {
            selection: dj_studio::selection(model),
            nonce: self.desk.lib.page_nonce,
            items,
        };
        self.confirm(text, cx, move |s, _, cx| s.request(op, None, cx))
    }
    fn note_row(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let d = &self.desk;
        let Some(c) = d.lib.cards.get(i) else {
            return full_cell(self.kb_more(Feed::Notes, cx)).into_any_element();
        };
        let id = c.id;
        let version = c.version;
        let is_search = d.filter == Filter::Search;
        let unavailable = is_search && d.filters_panel.evidence.unavailable((id, version));
        let origin_status = is_search
            .then(|| d.sources.local.iter().find(|o| o.id == id))
            .flatten()
            .map(|o| o.status.clone());
        let has_update = origin_status.as_deref() == Some("有更新");

        let body = kb_card_body()
            .id(format!("note-open-{id}"))
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|el| el.border_1().border_color(rgb(kit::tokens().focus)))
            .child(
                row()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .min_w_0()
                            .line_clamp(1)
                            .child(highlighted(&c.title, &d.query)),
                    )
                    .when(c.favorite, |r| {
                        r.child(
                            div()
                                .flex_none()
                                .text_size(kit::font(-1.))
                                .text_color(rgb(kit::tokens().warning))
                                .child("★"),
                        )
                    })
                    .when(has_update, |r| {
                        r.child(badge_tone("原文有更新", BadgeTone::Warning))
                    })
                    .child(if unavailable {
                        badge_tone("不可核对", BadgeTone::Warning)
                    } else {
                        status_badge(c)
                    }),
            )
            .child(
                div()
                    .text_size(kit::font(-1.))
                    .text_color(rgb(kit::tokens().text))
                    .line_clamp(2)
                    .child(highlighted(&c.summary, &d.query)),
            )
            .child(hint(detail(c)).line_clamp(1))
            .on_click(cx.listener(move |s, _, _, cx| {
                if !s.busy {
                    s.desk.return_to = Page::Library;
                    let op = if matches!(s.desk.filter, Filter::Search | Filter::Published) {
                        K::Citation { id, version }
                    } else {
                        K::Open { id }
                    };
                    s.request(Op::Knowledge(op), Some(Page::Article), cx)
                }
            }));

        let card_el = surface_card(format!("note-{id}"), false)
            .child(body)
            .when(is_search && d.lib.page_nonce != 0, |el| {
                el.child(self.hit_details(i, c, cx))
            });
        if is_search {
            let owner = cx.weak_entity();
            let check_label = origin_status
                .as_deref()
                .map(|s| format!("检查来源（{s}）"))
                .unwrap_or_else(|| "检查来源".into());
            let wrapped = kit::row_actions(
                card_el,
                format!("note-more-{id}"),
                "更多操作",
                move |mut menu, _, _| {
                    let open_owner = owner.clone();
                    menu = menu.item(kit::menu_item("打开资料", move |_, _, cx| {
                        let _ = open_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.desk.return_to = Page::Library;
                                s.request(
                                    Op::Knowledge(K::Citation { id, version }),
                                    Some(Page::Article),
                                    cx,
                                )
                            }
                        });
                    }));
                    let check_owner = owner.clone();
                    menu = menu.item(kit::menu_item(check_label.clone(), move |_, _, cx| {
                        let _ = check_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.request(
                                    Op::Sources(Box::new(dj_studio::sources::Op::Inspect(id))),
                                    None,
                                    cx,
                                );
                            }
                        });
                    }));
                    if has_update {
                        let sync_owner = owner.clone();
                        menu = menu.item(kit::menu_item("同步原文", move |_, _, cx| {
                            let _ = sync_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.confirm(
                                        "读取已变化的原文件并生成待审核版本？",
                                        cx,
                                        move |s, _, cx| {
                                            s.request(
                                                Op::Sources(Box::new(
                                                    dj_studio::sources::Op::Resync(vec![id], None),
                                                )),
                                                None,
                                                cx,
                                            )
                                        },
                                    )
                                }
                            });
                        }));
                    }
                    menu
                },
            );
            full_cell(wrapped).into_any_element()
        } else {
            full_cell(card_el).into_any_element()
        }
    }
    fn collection(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let v = &d.lib;
        let is_search = d.filter == Filter::Search;
        let compact = d.records_panel.compact;
        let has_menu = !matches!(d.filter, Filter::Search | Filter::Review);
        let show_menu = has_menu && (!compact || d.filters_panel.show_collection_menu);
        let menu_w = if compact { px(200.) } else { px(232.) };
        let mut menu = col()
            .id("note-menu")
            .w(menu_w)
            .min_w(menu_w)
            .flex_none()
            .px_2()
            .py_3()
            .gap(px(2.))
            .bg(rgb(kit::tokens().sidebar))
            .border_r_1()
            .border_color(rgb(kit::tokens().border_subtle()))
            .overflow_y_scrollbar()
            .child(rail_section("资料筛选"));
        for (i, (f, t)) in [
            (Filter::All, "全部资料"),
            (Filter::Published, "已发布"),
            (Filter::Draft, "草稿"),
            (Filter::Paused, "已暂停"),
            (Filter::Private, "私密"),
            (Filter::Favorite, "我的收藏"),
            (Filter::Archived, "归档"),
            (Filter::Trash, "回收站"),
        ]
        .into_iter()
        .enumerate()
        {
            menu = menu.child(rail_item(
                cx,
                format!("notes{i}"),
                t,
                None,
                d.filter == f,
                0.,
                move |s, w, cx| {
                    if f != Filter::Search {
                        s.set("query", "", w, cx)
                    }
                    s.list_notes(f, 0, cx)
                },
            ))
        }
        let list = if v.cards.is_empty() {
            if is_search {
                let is_exact = v.exact;
                let has_semantic = d.options.semantic;
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(kb_empty(
                        if is_exact {
                            "当前范围没有这张已发布的工单，可改查全文相关资料"
                        } else {
                            "没有匹配的已发布资料，可调整关键词或筛选范围"
                        },
                        self.busy,
                    ))
                    .child(
                        kb_btn_bar()
                            .when(is_exact, |r| {
                                r.child(btn(
                                    cx,
                                    "empty-related",
                                    "查找全文相关资料",
                                    true,
                                    |s, _, cx| {
                                        let query = s.desk.query.clone();
                                        let facets = Box::new(s.desk.filters_panel.lists.scope());
                                        let op = Op::RelatedText {
                                            facets,
                                            query: query.clone(),
                                            offset: 0,
                                        };
                                        s.run_list(Filter::Search, query, op, cx);
                                    },
                                ))
                            })
                            .child(btn(
                                cx,
                                "empty-clear-search",
                                "清空关键词与筛选",
                                !is_exact,
                                |s, w, cx| {
                                    s.set("query", "", w, cx);
                                    s.desk.filters_panel.last_search_query.clear();
                                    s.desk.filters_panel.clear_scope(false, w, cx);
                                    s.list_notes(Filter::Search, 0, cx);
                                },
                            ))
                            .when(has_semantic && !is_exact, |r| {
                                r.child(btn(
                                    cx,
                                    "empty-switch-fts",
                                    "切换到全文检索",
                                    false,
                                    |s, _, cx| {
                                        let opts = Options {
                                            semantic: false,
                                            ..s.desk.options
                                        };
                                        s.set_options(opts, cx);
                                    },
                                ))
                            })
                            .child(btn(
                                cx,
                                "empty-import",
                                "导入文件",
                                false,
                                |s, _, cx| {
                                    s.pick(Pick::Open, cx, |s, path, _, cx| {
                                        s.start_scan(vec![path], cx)
                                    })
                                },
                            )),
                    )
            } else if d.filter == Filter::All && v.total == 0 {
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(
                        card()
                            .w_full()
                            .max_w(px(540.))
                            .gap_2()
                            .child(section_title("欢迎使用知识库"))
                            .child(hint("1. 收录或导入本地文件  →  2. 审核并发布  →  3. 检索与问答"))
                            .child(hint("默认全程本机运行；如需使用大模型或向量检索，可在应用设置中按需配置。"))
                            .child(
                                kb_btn_bar()
                                    .child(btn(
                                        cx,
                                        "empty-import",
                                        "导入文件",
                                        false,
                                        |s, _, cx| {
                                            s.pick(Pick::Open, cx, |s, path, _, cx| {
                                                s.start_scan(vec![path], cx)
                                            })
                                        },
                                    ))
                                    .child(btn(
                                        cx,
                                        "empty-create",
                                        "新建资料",
                                        true,
                                        |s, w, cx| s.compose(false, w, cx),
                                    ))
                                    .child(btn(
                                        cx,
                                        "empty-open-ai",
                                        "前往 AI 设置",
                                        false,
                                        |s, w, cx| s.open_ai(0, w, cx),
                                    )),
                            ),
                    )
            } else {
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(kb_empty(
                        match d.filter {
                            Filter::Review => "暂无待审核资料",
                            _ => "暂无资料，可新建或导入本地文件",
                        },
                        self.busy,
                    ))
                    .child(
                        kb_btn_bar()
                            .child(btn(
                                cx,
                                "empty-import",
                                "导入文件",
                                false,
                                |s, _, cx| {
                                    s.pick(Pick::Open, cx, |s, path, _, cx| {
                                        s.start_scan(vec![path], cx)
                                    })
                                },
                            ))
                            .child(btn(cx, "empty-create", "新建资料", true, |s, w, cx| {
                                s.compose(false, w, cx)
                            })),
                    )
            }
        } else {
            self.kb_rows(Feed::Notes)
                .render(v.cards.len() + 1, cx, Self::note_row)
        };
        let heading_text = match d.filter {
            Filter::Search => {
                if v.exact {
                    "工单检索"
                } else if d.filters_panel.lists.related() {
                    "相关资料"
                } else if d.options.semantic {
                    "混合检索"
                } else {
                    "知识检索"
                }
            }
            Filter::Review => "待审核资料",
            _ => "资料管理",
        };
        let header = page_header(
            row()
                .flex_wrap()
                .gap_2()
                .when(has_menu && compact, |r| {
                    r.child(small(
                        cx,
                        "collection-menu-toggle",
                        if show_menu { "收起筛选" } else { "筛选" },
                        show_menu,
                        |s, _, cx| {
                            s.desk.filters_panel.show_collection_menu =
                                !s.desk.filters_panel.show_collection_menu;
                            cx.notify();
                        },
                    ))
                })
                .child(title(heading_text))
                .child(badge_tone(format!("共 {} 篇", v.total), BadgeTone::Neutral)),
            kb_btn_bar()
                .when(is_search && !v.cards.is_empty(), |r| {
                    r.child(btn(cx, "digest", "生成摘要", false, |s, _, cx| {
                        s.summarize_results(cx)
                    }))
                    .child(btn(
                        cx,
                        "ask-hits",
                        "在此范围提问",
                        false,
                        |s, w, cx| {
                            let q = s.desk.query.clone();
                            let existing = s.val("ask", cx);
                            if !existing.trim().is_empty() && existing.trim() != q.trim() {
                                s.confirm(
                                    "提问框已有未发送内容，替换为当前检索词并带入筛选范围？",
                                    cx,
                                    move |s, w, cx| {
                                        s.desk.filters_panel.copy_search_to_qa(w, cx);
                                        s.set("ask", &q, w, cx);
                                        s.navigate(Page::Ask, w, cx);
                                    },
                                );
                            } else {
                                s.desk.filters_panel.copy_search_to_qa(w, cx);
                                s.set("ask", &q, w, cx);
                                s.navigate(Page::Ask, w, cx);
                            }
                        },
                    ))
                })
                .child(btn(cx, "import-note", "导入文件", false, |s, _, cx| {
                    s.pick(Pick::Open, cx, |s, path, _, cx| {
                        s.start_scan(vec![path], cx)
                    })
                }))
                .child(btn(
                    cx,
                    "create-note",
                    "新建资料",
                    !is_search,
                    |s, w, cx| s.compose(false, w, cx),
                )),
        );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .when(show_menu, |v| v.child(menu))
            .child(
                stack()
                    .p(if compact { kit::space(1.25) } else { px(20.) })
                    .gap(kit::space(1.5))
                    .child(header)
                    .child(
                        row()
                            .flex_wrap()
                            .flex_none()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .child(self.field("query").cleanable(true)),
                            )
                            .when(is_search && d.options.semantic, |r| {
                                r.child(badge_tone("按 Enter 检索", BadgeTone::Neutral))
                            })
                            .child(btn(
                                cx,
                                "filter-notes",
                                if is_search { "检索" } else { "筛选" },
                                is_search,
                                |s, _, cx| s.list_notes(s.desk.filter, 0, cx),
                            )),
                    )
                    .when(is_search, |v| v.child(self.filters_view(cx)))
                    .when(is_search, |v| v.child(self.search_info(cx)))
                    .when(!d.partial.is_empty(), |v| {
                        v.child(banner(BadgeTone::Accent, short(&d.partial, 240)))
                    })
                    .when_some(d.digest.as_ref(), |v, t| {
                        v.child(
                            card()
                                .flex_none()
                                .w_full()
                                .gap_2()
                                .child(page_header(
                                    section_title("检索摘要"),
                                    kb_btn_bar()
                                        .child(small(
                                            cx,
                                            "digest-fold",
                                            if d.filters_panel.folded {
                                                "展开"
                                            } else {
                                                "收起"
                                            },
                                            false,
                                            |s, _, cx| {
                                                s.desk.filters_panel.folded =
                                                    !s.desk.filters_panel.folded;
                                                cx.notify()
                                            },
                                        ))
                                        .child(small(
                                            cx,
                                            "digest-close",
                                            "关闭",
                                            false,
                                            |s, _, cx| {
                                                s.desk.digest = None;
                                                cx.notify()
                                            },
                                        ))
                                        .child(btn(
                                            cx,
                                            "digest-chat",
                                            "转入问答",
                                            true,
                                            |s, _, cx| {
                                                s.request(Op::ContinueDigest, Some(Page::Ask), cx)
                                            },
                                        )),
                                ))
                                .when(!d.filters_panel.folded, |card| {
                                    let (summary_note, cited_idx, other_idx) =
                                        attribution::digest_groups(
                                            t.citations.len(),
                                            t.source_indices().as_deref(),
                                            self.digest_selection().1,
                                        );
                                    let max_digest_h = if d.records_panel.short {
                                        110.
                                    } else if d.records_panel.compact {
                                        150.
                                    } else {
                                        220.
                                    };
                                    let mut cites_bar = col().flex_none().gap_1().w_full();
                                    cites_bar = cites_bar.child(hint(summary_note));
                                    for (group_label, indices, is_primary) in [
                                        ("摘要引用", cited_idx, true),
                                        ("其他参考", other_idx, false),
                                    ] {
                                        if indices.is_empty() {
                                            continue;
                                        }
                                        let mut r = row()
                                            .flex_wrap()
                                            .gap_1()
                                            .child(hint(format!("{group_label}：")));
                                        for j in indices {
                                            let Some(c) = t.citations.get(j) else {
                                                continue;
                                            };
                                            let (id, version) = (c.id, c.version);
                                            let excerpt = c.excerpt.clone();
                                            let label = format!(
                                                "[{}] {} · v{}",
                                                j + 1,
                                                short(&c.title, 16),
                                                version
                                            );
                                            r = r.child(small(
                                                cx,
                                                format!("digest-ref-{j}"),
                                                label,
                                                is_primary,
                                                move |s, _, cx| {
                                                    s.show_evidence(
                                                        id,
                                                        version,
                                                        excerpt.clone(),
                                                        None,
                                                        cx,
                                                    );
                                                },
                                            ));
                                        }
                                        cites_bar = cites_bar.child(r);
                                    }
                                    card.child(card_divider()).child(
                                        col()
                                            .id("summary-body")
                                            .max_h(px(max_digest_h))
                                            .overflow_y_scrollbar()
                                            .gap_2()
                                            .child(md(&t.visible_answer()))
                                            .child(cites_bar),
                                    )
                                }),
                        )
                    })
                    .child(list),
            )
    }
    fn knowledge_tab(&mut self, n: usize, w: &mut Window, cx: &mut Ctx) {
        if self.desk.page == Page::Compose && self.desk.filters_panel.compose_dirty {
            self.confirm(
                "离开后未提交的表单将被清空，继续？",
                cx,
                move |s, w, cx| {
                    s.desk.filters_panel.compose_dirty = false;
                    s.switch_tab(n, w, cx)
                },
            )
        } else {
            self.switch_tab(n, w, cx)
        }
    }
    fn switch_tab(&mut self, n: usize, w: &mut Window, cx: &mut Ctx) {
        match n {
            0 => {
                let last = self.desk.filters_panel.last_search_query.clone();
                self.set("query", &last, w, cx);
                self.list_notes(Filter::Search, 0, cx)
            }
            1 => self.navigate(Page::Ask, w, cx),
            2 => self.navigate(Page::Records, w, cx),
            3 => self.navigate(Page::Timeline, w, cx),
            4 => self.navigate(Page::Capture, w, cx),
            5 => self.navigate(Page::Agents, w, cx),
            6 => self.navigate(Page::Connections, w, cx),
            _ => self.navigate(Page::KnowledgeSettings, w, cx),
        }
    }
    pub(super) fn kb_shortcut_back(&mut self, w: &mut Window, cx: &mut Ctx) -> bool {
        if self.desk.filters_panel.evidence.is_reading() {
            self.desk.filters_panel.evidence.close_reading();
            cx.notify();
            return true;
        }
        if self.desk.page == Page::Article {
            self.back_notes(w, cx);
            return true;
        }
        if self.desk.page == Page::Compose {
            if self.desk.filters_panel.compose_dirty {
                self.confirm("放弃未提交的表单？", cx, |s, w, cx| {
                    s.desk.filters_panel.compose_dirty = false;
                    s.back_notes(w, cx);
                });
            } else {
                self.back_notes(w, cx);
            }
            return true;
        }
        false
    }
    pub(super) fn kb_shortcut_escape(&mut self, cx: &mut Ctx) -> bool {
        if self.desk.filters_panel.evidence.is_reading() {
            self.desk.filters_panel.evidence.close_reading();
            cx.notify();
            return true;
        }
        if self.desk.filters_panel.renaming_chat.take().is_some() {
            cx.notify();
            return true;
        }
        let is_qa = self.desk.page == Page::Ask;
        if matches!(self.desk.page, Page::Library | Page::Ask)
            && self.desk.filters_panel.is_expanded(is_qa)
        {
            self.desk.filters_panel.set_expanded(is_qa, false);
            cx.notify();
            return true;
        }
        false
    }
    pub(super) fn kb_shortcut_ctrl(
        &mut self,
        key: &str,
        w: &mut Window,
        cx: &mut Ctx,
    ) -> bool {
        match key {
            "f" if self.desk.page == Page::Library => {
                self.desk.fields["query"].update(cx, |f, cx| {
                    f.focus(w, cx);
                    f.select_all(w, cx);
                });
                true
            }
            "f" if self.desk.page == Page::Ask => {
                let next = !self.desk.filters_panel.is_expanded(true);
                self.desk.filters_panel.set_expanded(true, next);
                cx.notify();
                true
            }
            "n" if self.desk.page == Page::Ask => {
                self.start_new_chat(w, cx);
                true
            }
            "n" if matches!(
                self.desk.page,
                Page::Library | Page::Records | Page::Timeline
            ) =>
            {
                self.compose(false, w, cx);
                true
            }
            "s" if self.desk.page == Page::Compose => {
                self.commit_note(cx);
                true
            }
            _ => false,
        }
    }
    pub(crate) fn knowledge_layout(&mut self, size: gpui::Size<Pixels>) {
        let panel = &mut self.desk.records_panel;
        panel.compact = kit::compact_pane(size);
        panel.short = size.height < px(560.);
    }
    pub(super) fn library_view(&self, cx: &mut Ctx) -> AnyElement {
        let d = &self.desk;
        let current = match d.page {
            Page::Ask => 1,
            Page::Records => 2,
            Page::Timeline => 3,
            Page::Capture | Page::Compose => 4,
            Page::Agents => 5,
            Page::Connections => 6,
            Page::KnowledgeSettings => 7,
            Page::Article => match d.return_to {
                Page::Ask => 1,
                Page::Timeline => 3,
                Page::Capture | Page::Compose => 4,
                Page::Agents => 5,
                Page::Connections => 6,
                Page::Records => 2,
                _ => match d.filter {
                    Filter::Search => 0,
                    Filter::Review => 4,
                    _ => 2,
                },
            },
            _ => match d.filter {
                Filter::Search => 0,
                Filter::Review => 4,
                _ => 2,
            },
        };
        let capture_label = if d.capture.reviews > 0 {
            format!("收录与审核 ({})", d.capture.reviews)
        } else {
            "收录与审核".into()
        };
        let mut tabs = row()
            .flex_wrap()
            .flex_none()
            .w_full()
            .min_h(px(44.))
            .py(kit::space(0.75))
            .px_3()
            .gap(px(2.))
            .bg(rgb(kit::tokens().panel))
            .border_b_1()
            .border_color(rgb(kit::tokens().border_subtle()));
        for (i, icon, t) in [
            (0usize, "search", "知识检索".to_string()),
            (1, "message", "AI 问答".to_string()),
            (2, "book", "资料管理".to_string()),
            (3, "clock", "时间线".to_string()),
        ] {
            tabs = tabs.child(nav_tab(
                cx,
                format!("kb-tab-{i}"),
                icon,
                t,
                i == current,
                move |s, w, cx| s.knowledge_tab(i, w, cx),
            ));
        }
        if d.records_panel.compact {
            let owner = cx.weak_entity();
            let more = [
                capture_label,
                "AI 会话".into(),
                "数据来源".into(),
                "知识库设置".into(),
            ];
            let label = if current >= 4 {
                more[current - 4].clone()
            } else {
                "更多".to_string()
            };
            tabs = tabs.child(div().flex_1()).child(kit::dropdown(
                "kb-tabs-more",
                label,
                move |mut menu, _, _| {
                    for (j, name) in more.iter().enumerate() {
                        let weak = owner.clone();
                        menu = menu.item(kit::menu_item(name.clone(), move |_, w, cx| {
                            let _ = weak.update(cx, |s, cx| {
                                if !s.busy {
                                    s.knowledge_tab(j + 4, w, cx)
                                }
                            });
                        }));
                    }
                    menu
                },
            ));
        } else {
            tabs = tabs.child(compact_divider());
            for (i, icon, t) in [
                (4usize, "upload", capture_label),
                (5, "tray", "AI 会话".to_string()),
                (6, "server", "数据来源".to_string()),
            ] {
                tabs = tabs.child(nav_tab(
                    cx,
                    format!("kb-tab-{i}"),
                    icon,
                    t,
                    i == current,
                    move |s, w, cx| s.knowledge_tab(i, w, cx),
                ));
            }
            tabs = tabs.child(div().flex_1().min_w(px(8.))).child(nav_tab(
                cx,
                "kb-tab-7",
                "settings",
                "知识库设置",
                current == 7,
                |s, w, cx| s.knowledge_tab(7, w, cx),
            ));
        }
        let content = if let Some(readonly) = self.readonly_evidence(cx) {
            readonly
        } else {
            match d.page {
                Page::Compose => self.compose_view(cx).into_any_element(),
                Page::Article => self.article_view(cx).into_any_element(),
                Page::Connections => self.sources_view(cx).into_any_element(),
                Page::Records | Page::Timeline => self.records_view(cx).into_any_element(),
                Page::Capture => self.capture_view(cx).into_any_element(),
                Page::Agents => self.agents_view(cx).into_any_element(),
                Page::Ask => self.chat(cx).into_any_element(),
                Page::KnowledgeSettings => self.knowledge_settings(cx).into_any_element(),
                _ => self.collection(cx).into_any_element(),
            }
        };
        col()
            .min_h_0()
            .flex_1()
            .child(tabs)
            .child(content)
            .into_any_element()
    }
}
fn md(s: &str) -> AnyElement {
    dj_markdown::render_preview(s)
}
pub(super) mod agents;
pub(super) mod capture;
mod conversation;
pub(super) mod filters;
mod options;
pub(super) mod records;
pub(super) mod sources;

use gpui::component::scroll::ScrollableElement as _;
