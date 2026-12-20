use super::{layout::*, *};
mod continuation;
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
    let mut tags = c.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>();
    if !c.category.is_empty() {
        tags.insert(0, c.category.clone())
    }
    if c.source.starts_with("工作区-") {
        tags.push(short(&c.reference, 60))
    } else if !c.source.is_empty() {
        let site = c.source.split_once('-').map(|v| v.0).unwrap_or(&c.source);
        if site != c.category {
            tags.push(site.to_owned())
        }
    }
    tags.push(format!("v{}   {}", c.version, date(c.updated_at)));
    tags.join("   ·   ")
}
impl Desktop {
    pub(crate) fn query_changed(&mut self, cx: &mut Ctx) {
        if self.desk.page != Page::Library
            || self.desk.filter != Filter::Search
            || self.desk.options.semantic
        {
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
        let facets = self.facets(cx);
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
    pub(crate) fn locate_citation(&mut self, w: &mut Window, cx: &mut Ctx) {
        let Some((id, version, excerpt)) = self.desk.filters_panel.focal.take() else {
            return;
        };
        let Some(card) = self.desk.lib.selected.as_ref().filter(|c| c.id == id) else {
            return;
        };
        if card.version != version
            || card.published != Some(version)
            || card.paused
            || card.trashed
            || card.archived
            || card.private
        {
            self.notice = "当前版本已变化或不可用，已打开资料供核对".into();
            return;
        }
        let Some(pos) = card.body.find(&excerpt).filter(|_| !excerpt.is_empty()) else {
            self.notice = "未找到原摘录，请核对正文".into();
            return;
        };
        self.compose(true, w, cx);
        self.desk.next = Some(Page::Compose);
        self.desk.body.update(cx, |f, cx| {
            f.set_selected_range(pos..pos + excerpt.len(), cx);
            f.focus(w, cx);
        });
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
        stack()
            .p_6()
            .child(
                row()
                    .child(title(if self.desk.editing.is_some() {
                        "编辑资料"
                    } else {
                        "新建资料"
                    }))
                    .child(div().flex_1())
                    .child(btn(cx, "cancel-note", "取消", false, |s, _, cx| {
                        s.confirm("放弃未提交的表单？", cx, |s, w, cx| {
                            s.back_notes(w, cx)
                        })
                    }))
                    .child(btn(
                        cx,
                        "commit-note",
                        "保存并送审",
                        true,
                        |s, _, cx| s.commit_note(cx),
                    )),
            )
            .child(self.field("title"))
            .child(
                row()
                    .child(div().flex_1().child(self.field("category")))
                    .child(div().flex_1().child(self.field("tags")))
                    .child(btn(
                        cx,
                        "private-note",
                        if self.desk.private {
                            "已标记私密"
                        } else {
                            "标记私密"
                        },
                        self.desk.private,
                        |s, _, cx| {
                            s.desk.private = !s.desk.private;
                            cx.notify()
                        },
                    )),
            )
            .child(stack().child(kit::textarea(&self.desk.body).h(relative(1.))))
            .child(hint(
                "待审内容和私密资料不进入问答。修改已发布资料后，审核通过前仍使用上一个合格版本。",
            ))
    }
    fn article_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let Some(c) = &self.desk.lib.selected else {
            return stack().child(label("资料已失效"));
        };
        let id = c.id;
        let version = c.version;
        let mut actions = row()
            .flex_wrap()
            .child(btn(cx, "note-back", "←  返回", false, |s, w, cx| {
                s.back_notes(w, cx)
            }))
            .child(badge(status(c)))
            .child(div().flex_1());
        if self.desk.lib.historical {
            actions = actions.child(btn(
                cx,
                "restore-snapshot",
                "恢复此版本",
                true,
                move |s, _, cx| s.restore_record_version(id, version, cx),
            ))
        } else if self.desk.return_to != Page::Ask && !self.desk.lib.versions.is_empty() {
            actions = actions.child(btn(
                cx,
                "origin-details",
                "查看来源",
                false,
                move |s, _, cx| {
                    s.request(
                        Op::Sources(Box::new(dj_studio::sources::Op::Inspect(id))),
                        Some(Page::Connections),
                        cx,
                    )
                },
            ))
        }
        let mut changes = vec![];
        if self.desk.return_to == Page::Ask
            || self.desk.lib.versions.is_empty()
            || self.desk.lib.historical
        {
            actions = actions.child(btn(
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
            changes.push(("恢复", A::Restore));
        } else {
            if c.review {
                changes.push(("发布", A::Publish));
                changes.push(("撤回", A::Withdraw));
                if c.published.is_some() {
                    changes.push(("驳回更新", A::Reject))
                }
            } else if c.published != Some(c.version) {
                changes.push(("提交审核", A::Submit))
            }
            if c.published.is_some() {
                changes.push(if c.paused {
                    ("恢复使用", A::Resume)
                } else {
                    ("暂停", A::Pause)
                });
            }
            changes.push((
                if c.private { "解除私密" } else { "私密" },
                A::Private(!c.private),
            ));
            changes.push((
                if c.favorite { "取消收藏" } else { "收藏" },
                A::Favorite(!c.favorite),
            ));
            changes.push(("归档", A::Archive));
            changes.push(("移除", A::Trash));
            actions = actions.child(btn(cx, "edit-note", "编辑", false, |s, w, cx| {
                s.compose(true, w, cx)
            }));
        }
        for (i, (t, a)) in changes.into_iter().enumerate() {
            actions = actions.child(btn(
                cx,
                format!("change{i}"),
                t,
                matches!(a, A::Publish | A::Submit | A::Restore),
                move |s, _, cx| s.change(id, a, cx),
            ))
        }
        if !c.private && !c.trashed && !c.archived && !c.paused && c.published == Some(version) {
            actions = actions.child(btn(cx, "out-note", "导出", false, move |s, _, cx| {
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
            }))
        }
        let mut history = col()
            .id("timeline")
            .overflow_y_scrollbar()
            .w(px(212.))
            .gap_2()
            .border_l_1()
            .border_color(rgb(kit::tokens().border))
            .pl_4();
        if let Some(n) = c.published {
            history = history.child(badge(format!("已发布版本   v{n}")))
        }
        if !c.reference.is_empty() && c.source != "本地文件" {
            history = history.child(hint(format!("来源   {}", short(&c.reference, 46))))
        }
        if !self.desk.lib.versions.is_empty() {
            history = history.child(label("版本记录"));
        }
        for v in &self.desk.lib.versions {
            let n = v.version;
            history = history.child(side(
                cx,
                format!("ver{n}"),
                format!("v{n}   {}", date(v.created_at)),
                n == version,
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
            history = history.child(label("时间线").pt_3());
        }
        for e in &self.desk.lib.timeline {
            history = history.child(
                hint(format!(
                    "{}\n{}  ·  v{}",
                    e.label,
                    date(e.created_at),
                    e.version
                ))
                .pb_2(),
            );
        }
        stack()
            .p_5()
            .child(actions)
            .child(title(short(&c.title, 75)))
            .child(hint(detail(c)))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .gap_4()
                    .child(
                        col()
                            .id("article")
                            .flex_1()
                            .overflow_y_scrollbar()
                            .child(md(&c.body)),
                    )
                    .child(history),
            )
    }
    fn summarize_results(&mut self, cx: &mut Ctx) {
        self.desk.filters_panel.folded = false;
        let Some(model) = self.desk.ai.chat("chat-summary") else {
            return self.alert("请先在应用设置的 AI 服务中配置问答或摘要模型", cx);
        };
        let items: Vec<_> = self
            .desk
            .lib
            .cards
            .iter()
            .take(kb::PAGE_SIZE)
            .map(|c| (c.id, c.version))
            .collect();
        let text = format!(
            "允许向 {} 的 {} 发送本次检索词及前 {} 篇已发布结果的标题和正文摘录（共最多 12600 字，均分）并生成摘要？",
            model.base_url,
            model.model,
            items.len()
        );
        let op = Op::Digest {
            selection: dj_studio::selection(model),
            query: self.desk.query.clone(),
            items,
        };
        self.confirm(text, cx, move |s, _, cx| s.request(op, None, cx))
    }
    fn note_row(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let d = &self.desk;
        let Some(c) = d.lib.cards.get(i) else {
            return self.kb_more(Feed::Notes, cx);
        };
        let id = c.id;
        let version = c.version;
        col()
            .flex_none()
            .id(format!("note-{id}"))
            .p_4()
            .gap_2()
            .rounded(kit::radius())
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
            .border_b_1()
            .border_color(rgb(kit::tokens().border))
            .hover(|d| d.bg(rgb(kit::tokens().hover)))
            .child(
                row()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_1()
                            .line_clamp(1)
                            .child(highlighted(&c.title, &d.query)),
                    )
                    .when(c.favorite, |d| d.child(hint("已收藏")))
                    .child(badge(status(c))),
            )
            .child(
                div()
                    .text_size(kit::font(-1.))
                    .child(highlighted(&c.summary, &d.query))
                    .line_clamp(2),
            )
            .child(
                row()
                    .child(div().flex_1().child(hint(detail(c)).line_clamp(1)))
                    .when(d.filter == Filter::Search, |r| {
                        let origin = d.sources.local.iter().find(|o| o.id == id);
                        r.child(small(
                            cx,
                            format!("source-{id}"),
                            origin.map_or("检查来源".to_string(), |o| o.status.clone()),
                            false,
                            move |s, _, cx| {
                                cx.stop_propagation();
                                s.request(
                                    Op::Sources(Box::new(dj_studio::sources::Op::Inspect(id))),
                                    None,
                                    cx,
                                );
                            },
                        ))
                        .when(
                            origin.is_some_and(|o| o.status == "有更新"),
                            |r| {
                                r.child(small(
                                    cx,
                                    format!("sync-{id}"),
                                    "同步原文",
                                    true,
                                    move |s, _, cx| {
                                        cx.stop_propagation();
                                        s.confirm(
                                            "读取已变化的原文件并生成待审核版本？",
                                            cx,
                                            move |s, _, cx| {
                                                s.request(
                                                    Op::Sources(Box::new(
                                                        dj_studio::sources::Op::Resync(
                                                            vec![id],
                                                            None,
                                                        ),
                                                    )),
                                                    None,
                                                    cx,
                                                )
                                            },
                                        )
                                    },
                                ))
                            },
                        )
                    }),
            )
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
            }))
            .into_any_element()
    }
    fn collection(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let v = &d.lib;
        let mut menu = rail()
            .id("note-menu")
            .overflow_y_scrollbar()
            .child(hint("资料管理"));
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
            menu = menu.child(side(
                cx,
                format!("notes{i}"),
                t,
                d.filter == f,
                move |s, w, cx| {
                    if f != Filter::Search {
                        s.set("query", "", w, cx)
                    }
                    s.list_notes(f, 0, cx)
                },
            ))
        }
        let list = if v.cards.is_empty() {
            col()
                .items_center()
                .justify_center()
                .flex_1()
                .gap_3()
                .child(title(match d.filter {
                    Filter::Search => "没有匹配的已发布资料",
                    Filter::Review => "暂无待审核资料",
                    _ => "暂无资料",
                }))
                .child(label(if d.filter == Filter::Search {
                    "试试其他关键词，或收录并发布更多资料。"
                } else {
                    "新建资料、导入本地文件，或在文件工作区收录目录。"
                }))
        } else {
            self.kb_rows(Feed::Notes)
                .render(v.cards.len() + 1, cx, Self::note_row)
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .when(!matches!(d.filter, Filter::Search | Filter::Review), |v| {
                v.child(menu)
            })
            .child(
                stack()
                    .p_5()
                    .child(
                        row()
                            .flex_wrap()
                            .flex_none()
                            .child(title(match d.filter {
                                Filter::Search => {
                                    if d.options.semantic {
                                        "混合检索"
                                    } else {
                                        "检索已发布资料"
                                    }
                                }
                                Filter::Review => "待审核资料",
                                _ => "资料管理",
                            }))
                            .child(div().flex_1())
                            .when(d.filter == Filter::Search && !v.cards.is_empty(), |r| {
                                r.child(btn(cx, "digest", "摘要", false, |s, _, cx| {
                                    s.summarize_results(cx)
                                }))
                                .child(btn(
                                    cx,
                                    "ask-hits",
                                    "在此范围提问",
                                    false,
                                    |s, w, cx| {
                                        let q = s.desk.query.clone();
                                        s.set("ask", &q, w, cx);
                                        s.navigate(Page::Ask, w, cx)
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
                                "＋  新建资料",
                                true,
                                |s, w, cx| s.compose(false, w, cx),
                            )),
                    )
                    .child(
                        row()
                            .child(div().flex_1().child(self.field("query").cleanable(true)))
                            .child(btn(
                                cx,
                                "filter-notes",
                                if d.filter == Filter::Search {
                                    "检索"
                                } else {
                                    "筛选当前列表"
                                },
                                true,
                                |s, _, cx| s.list_notes(s.desk.filter, 0, cx),
                            )),
                    )
                    .when(d.filter == Filter::Search, |v| {
                        v.child(self.filters_view(cx))
                    })
                    .when(!d.partial.is_empty(), |v| {
                        v.child(label(d.partial.clone()).line_clamp(4))
                    })
                    .when_some(d.digest.as_ref(), |v, t| {
                        v.child(
                            card()
                                .flex_none()
                                .id("kb-summary")
                                .max_h(px(210.))
                                .overflow_y_scrollbar()
                                .child(
                                    row()
                                        .child(title("检索摘要"))
                                        .child(div().flex_1())
                                        .child(small(
                                            cx,
                                            "digest-fold",
                                            if d.filters_panel.folded {
                                                "展开"
                                            } else {
                                                "折叠"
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
                                )
                                .when(!d.filters_panel.folded, |card| {
                                    card.child(md(&t.answer)).child(hint(
                                        t.citations
                                            .iter()
                                            .enumerate()
                                            .map(|(i, c)| format!("[{}] {}", i + 1, c.title))
                                            .collect::<Vec<_>>()
                                            .join("   "),
                                    ))
                                }),
                        )
                    })
                    .child(list)
                    .child(hint(format!("共 {} 篇", v.total))),
            )
    }
    fn knowledge_tab(&mut self, n: usize, w: &mut Window, cx: &mut Ctx) {
        if self.desk.page == Page::Compose {
            self.confirm(
                "离开后未提交的表单将被清空，继续？",
                cx,
                move |s, w, cx| s.switch_tab(n, w, cx),
            )
        } else {
            self.switch_tab(n, w, cx)
        }
    }
    fn switch_tab(&mut self, n: usize, w: &mut Window, cx: &mut Ctx) {
        match n {
            0 => {
                self.set("query", "", w, cx);
                self.list_notes(Filter::Search, 0, cx)
            }
            2 => self.navigate(Page::Records, w, cx),
            3 => self.navigate(Page::Capture, w, cx),
            6 => self.navigate(Page::Timeline, w, cx),
            7 => self.navigate(Page::Agents, w, cx),
            1 => self.navigate(Page::Ask, w, cx),
            4 => self.navigate(Page::Connections, w, cx),
            _ => self.navigate(Page::KnowledgeSettings, w, cx),
        }
    }
    pub(super) fn library_view(&self, cx: &mut Ctx) -> AnyElement {
        let d = &self.desk;
        let current = match d.page {
            Page::Records => 2,
            Page::Capture => 3,
            Page::Timeline => 6,
            Page::Agents => 7,
            Page::Ask => 1,
            Page::Connections => 4,
            Page::KnowledgeSettings => 5,
            Page::Article if d.return_to == Page::Ask => 1,
            Page::Compose => 3,
            _ => match d.filter {
                Filter::Search => 0,
                Filter::Review => 3,
                _ => 2,
            },
        };
        let mut tabs = row()
            .flex_wrap()
            .min_h(px(48.))
            .py_1()
            .px_5()
            .flex_none()
            .border_b_1()
            .border_color(rgb(kit::tokens().border));
        for (i, t) in [
            "知识检索",
            "AI 问答",
            "资料管理",
            "收录与审核",
            "数据来源",
            "知识库设置",
            "时间线",
            "AI 会话",
        ]
        .into_iter()
        .enumerate()
        {
            tabs = tabs.child(small(
                cx,
                format!("kb-tab-{i}"),
                t,
                i == current,
                move |s, w, cx| s.knowledge_tab(i, w, cx),
            ))
        }
        let content = match d.page {
            Page::Compose => self.compose_view(cx).into_any_element(),
            Page::Article => self.article_view(cx).into_any_element(),
            Page::Connections => self.sources_view(cx).into_any_element(),
            Page::Records | Page::Timeline => self.records_view(cx).into_any_element(),
            Page::Capture => self.capture_view(cx).into_any_element(),
            Page::Agents => self.agents_view(cx).into_any_element(),
            Page::Ask => self.chat(cx).into_any_element(),
            Page::KnowledgeSettings => self.knowledge_settings(cx).into_any_element(),
            _ => self.collection(cx).into_any_element(),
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
