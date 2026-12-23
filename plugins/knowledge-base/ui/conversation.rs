use super::*;
impl Desktop {
    pub(in crate::view::studio) fn ask(&mut self, cx: &mut Ctx) {
        self.ask_mode(false, false, cx)
    }
    fn ask_mode(&mut self, private: bool, rewrite: bool, cx: &mut Ctx) {
        let question = self.val("ask", cx).trim().to_string();
        if question.is_empty() {
            self.alert("请输入问题", cx);
            return;
        }
        let facets = self.facets(cx);
        if facets.invalid_dates {
            return self.alert("请修正筛选日期", cx);
        }
        if rewrite && !facets.empty() {
            return self.alert("请清空筛选条件后改写追问，或直接提问", cx);
        }
        let conversation = self
            .desk
            .lib
            .chat
            .as_ref()
            .map(|c| c.id)
            .filter(|id| !private && *id > 0);
        let d = &self.desk;
        let mut targets = Vec::new();
        let selection = if d.external {
            let Some(p) = d.ai.chat("ask") else {
                self.alert("请在应用设置的 AI 服务中为问答分配一个已启用的模型", cx);
                return;
            };
            if private {
                if !p.local {
                    return self.alert("请先在 AI 服务中将问答分配给本机回环模型", cx);
                }
                targets.push(format!("仅本次向本机模型 {}（{}）发送问题和匹配的私密及已发布资料摘录。不保存会话。请确认本机服务不会转发请求。",p.model,p.base_url));
            } else {
                targets.push(format!(
                "问答模型  {}\n{}\n发送问题和匹配的已发布资料标题、摘录。继续会话时还会发送最近的问答与早期对话摘要。",
                p.model, p.base_url
            ));
            }
            Some(dj_studio::selection(p))
        } else {
            None
        };
        if rewrite {
            targets.push("本次将使用上述模型改写检索词和增量整理较早的有效问答，再以全文检索结果回答。最多调用两次，不调用向量模型。".into());
        }
        let vectors = (!rewrite && !private && d.options.semantic).then(|| d.ai.embedding_id());
        if vectors.is_some() && self.vector_remote() {
            targets.push(format!("向量模型  {}\n仅发送问题。", self.vector_label()));
        }
        let req = if !private && selection.is_none() && vectors.is_none() && facets.empty() {
            Op::Knowledge(K::Ask {
                conversation,
                question,
            })
        } else {
            Op::AskModel {
                private,
                rewrite,
                facets: Box::new(facets),
                selection,
                vectors,
                conversation,
                question,
            }
        };
        if targets.is_empty() {
            self.desk.filters_panel.expanded = false;
            self.request(req, Some(Page::Ask), cx)
        } else {
            self.confirm(
                format!("是否允许本次提问访问以下服务？\n\n{}", targets.join("\n\n")),
                cx,
                move |s, _, cx| {
                    s.desk.filters_panel.expanded = false;
                    s.request(req, Some(Page::Ask), cx)
                },
            )
        }
    }
    fn conversation_cell(&self, index: usize, cx: &mut Ctx) -> AnyElement {
        let Some(thread) = &self.desk.lib.chat else {
            return div().w_full().into_any_element();
        };
        let transient = thread.id == 0;
        let mut inner = col().w_full().max_w(px(880.)).mx_auto().gap_3().pb_4();
        if index == 0 {
            if transient {
                inner = inner.child(banner(
                    BadgeTone::Warning,
                    "含私密资料 · 此次查证不保存，不用于后续提问",
                ));
            } else if thread.turns.is_empty() {
                inner = inner.child(label("暂无可用问答，引用的资料可能已经失效。"));
            } else {
                inner = inner.child(self.kb_more(Feed::History, cx));
                if !thread.summary.is_empty() {
                    inner = inner.child(
                        card()
                            .w_full()
                            .gap_1()
                            .child(rail_section("更早的对话摘要").px_0().pt_0())
                            .child(label(thread.summary.clone()).line_clamp(3)),
                    );
                }
            }
            return div().w_full().child(inner).into_any_element();
        }
        let i = index - 1;
        let Some(turn) = thread.turns.get(i) else {
            return div().w_full().into_any_element();
        };
        let question_box = row()
            .w_full()
            .flex_none()
            .gap_2()
            .px_3()
            .py_2()
            .rounded(kit::radius())
            .bg(rgb(kit::tokens().surface_subtle()))
            .border_1()
            .border_color(rgb(kit::tokens().border_subtle()))
            .child(badge_tone("提问", BadgeTone::Accent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(turn.question.clone()),
            );
        let mut answer_card = card()
            .w_full()
            .flex_none()
            .gap_3()
            .child(md(&turn.visible_answer()));
        if turn.retired {
            answer_card = answer_card
                .child(card_divider())
                .child(hint("引用或上文已失效 · 仅供本地回顾，不会用于追问"));
            for (j, c) in turn.citations.iter().enumerate() {
                answer_card = answer_card.child(label(format!(
                    "[{}] {} · 第 {} 版",
                    j + 1,
                    c.title,
                    c.version
                )));
            }
            return div()
                .w_full()
                .child(inner.child(question_box).child(answer_card))
                .into_any_element();
        }
        let cited = turn.source_indices();
        if !turn.citations.is_empty() && !transient {
            if cited.is_none() {
                answer_card = answer_card.child(hint("旧回答含无效引用编号，请核对原文"));
            } else if cited.as_ref().is_some_and(Vec::is_empty) {
                answer_card = answer_card.child(hint("回答未标注引用 · 下列资料仅供核对"));
            }
        }
        let mut cites = col().gap_1().w_full();
        for (j, c) in turn.citations.iter().enumerate() {
            let (id, version) = (c.id, c.version);
            let primary = transient || cited.as_ref().is_some_and(|list| list.contains(&j));
            let position = self
                .desk
                .lib
                .positions
                .get(i)
                .and_then(|v| v.get(j))
                .copied()
                .flatten();
            let mut source = row().flex_wrap().gap_1();
            if !transient {
                source = source.child(hint(if primary {
                    "回答引用"
                } else {
                    "其他参考"
                }));
            }
            let excerpt = c.excerpt.clone();
            source = source.child(small(
                cx,
                format!("ref{i}-{j}"),
                format!(
                    "{}[{}] {}",
                    if transient { "" } else { "定位 " },
                    j + 1,
                    short(&c.title, 20)
                ),
                primary,
                move |s, _, cx| {
                    if !transient {
                        return s.show_evidence(id, version, excerpt.clone(), position, cx);
                    }
                    s.desk.return_to = Page::Ask;
                    s.request(
                        Op::Knowledge(K::Version { id, version }),
                        Some(Page::Article),
                        cx,
                    )
                },
            ));
            cites = cites.child(source);
        }
        let text = turn.visible_answer();
        let question = turn.question.clone();
        let tools = row()
            .flex_wrap()
            .gap_1()
            .w_full()
            .justify_between()
            .child(div().flex_1().min_w_0().child(cites))
            .child(
                row()
                    .flex_none()
                    .gap_1()
                    .child(ghost_tool(
                        cx,
                        format!("copy-{i}"),
                        "copy",
                        "复制",
                        "复制回答内容",
                        move |s, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                            s.notice = "已复制".into();
                            cx.notify()
                        },
                    ))
                    .when(!transient, |r| {
                        r.child(ghost_tool(
                            cx,
                            format!("again-{i}"),
                            "refresh",
                            "再次提问",
                            "将此问题填入输入框",
                            move |s, w, cx| s.set("ask", &question, w, cx),
                        ))
                    }),
            );
        inner = inner
            .child(question_box)
            .child(answer_card.child(card_divider()).child(tools));
        if !transient {
            for (a, b, reason) in turn.conflicts() {
                use dj_studio::records::{Edit, Mode, Op as R, Query, Relation};
                let old = &turn.citations[a];
                let new = &turn.citations[b];
                let older = (old.id, old.version);
                let newer = (new.id, new.version);
                let heading = format!(
                    "可能冲突 · 旧《{}》与新《{}》 · {}",
                    old.title, new.title, reason
                );
                inner = inner.child(
                    banner(BadgeTone::Warning, heading)
                        .child(small(
                            cx,
                            format!("note-disagreement-{i}-{a}-{b}"),
                            "记录分歧",
                            false,
                            move |s, _, cx| {
                                s.confirm(
                                    "将两份资料标记为待核对？两份资料的当前使用状态保持不变。",
                                    cx,
                                    move |s, _, cx| {
                                        s.request(
                                            Op::Records(Box::new(R::Apply {
                                                query: Query {
                                                    mode: Mode::Topic(older.0),
                                                    ..Default::default()
                                                },
                                                selected: vec![newer, older],
                                                edit: Edit::NoteDisagreement,
                                            })),
                                            Some(Page::Records),
                                            cx,
                                        )
                                    },
                                )
                            },
                        ))
                        .child(small(
                            cx,
                            format!("evolution-{i}-{a}-{b}"),
                            "查看演变",
                            false,
                            move |s, _, cx| {
                                s.request(
                                    Op::Records(Box::new(R::Browse(Query {
                                        mode: Mode::Topic(older.0),
                                        ..Default::default()
                                    }))),
                                    Some(Page::Records),
                                    cx,
                                )
                            },
                        ))
                        .child(small(
                            cx,
                            format!("retire-{i}-{a}-{b}"),
                            "标记过时",
                            false,
                            move |s, _, cx| {
                                s.request(
                                    Op::Records(Box::new(R::Apply {
                                        query: Query {
                                            mode: Mode::Topic(older.0),
                                            ..Default::default()
                                        },
                                        selected: vec![newer, older],
                                        edit: Edit::Link(Relation::Replaces),
                                    })),
                                    Some(Page::Records),
                                    cx,
                                )
                            },
                        )),
                );
            }
        }
        div().w_full().child(inner).into_any_element()
    }
    pub(super) fn chat(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let t = kit::tokens();
        let compact = d.records_panel.compact;
        let show_menu =
            !compact || d.records_panel.show_chats || d.filters_panel.renaming_chat.is_some();
        let expanded = d.filters_panel.expanded;
        let mut list = col()
            .id("threads")
            .flex_1()
            .overflow_y_scrollbar()
            .gap(px(2.));
        for c in &d.lib.conversations {
            let id = c.id;
            let active = d.lib.chat.as_ref().is_some_and(|ch| ch.id == id);
            let title_text = c.title.clone();
            let owner = cx.weak_entity();
            let item = rail_item(
                cx,
                format!("thread-{id}"),
                short(&c.title, 14),
                None,
                active,
                0.,
                move |s, _, cx| {
                    s.desk.filters_panel.renaming_chat = None;
                    s.request(Op::ChatPage(id, 0), Some(Page::Ask), cx)
                },
            );
            let item_row = row()
                .id(format!("thread-row-{id}"))
                .w_full()
                .flex_none()
                .items_center()
                .child(div().flex_1().min_w_0().child(item));
            list = list.child(kit::row_actions(
                item_row,
                format!("thread-more-{id}"),
                "对话操作",
                move |menu, _, _| {
                    let ren_owner = owner.clone();
                    let title_for_rename = title_text.clone();
                    let del_owner = owner.clone();
                    menu.item(kit::menu_item("重命名对话", move |_, w, cx| {
                        let _ = ren_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.desk.filters_panel.renaming_chat = Some(id);
                                s.set("chat-name", &title_for_rename, w, cx);
                                cx.notify();
                            }
                        });
                    }))
                    .item(kit::menu_item("删除对话", move |_, _, cx| {
                        let _ = del_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.confirm(
                                    "删除本次对话及其摘要？删除后无法恢复。",
                                    cx,
                                    move |s, _, cx| {
                                        s.desk.filters_panel.renaming_chat = None;
                                        s.request(
                                            Op::Knowledge(K::DeleteChat { id }),
                                            Some(Page::Ask),
                                            cx,
                                        )
                                    },
                                )
                            }
                        });
                    }))
                },
            ));
        }
        let mut menu = col()
            .w(px(232.))
            .min_w(px(232.))
            .flex_none()
            .px_2()
            .py_3()
            .gap_2()
            .bg(rgb(t.sidebar))
            .border_r_1()
            .border_color(rgb(t.border_subtle()))
            .child(div().flex_none().px_1().child(btn(
                cx,
                "new-chat",
                "＋  新对话",
                true,
                |s, _, cx| {
                    s.desk.lib.chat = None;
                    s.desk.chat_id = None;
                    s.desk.filters_panel.renaming_chat = None;
                    cx.notify()
                },
            )))
            .child(rail_section("最近对话"))
            .child(list);
        if let Some(id) = d.filters_panel.renaming_chat {
            menu = menu.child(
                col()
                    .flex_none()
                    .p_2()
                    .gap_1()
                    .rounded(kit::radius())
                    .bg(rgb(t.panel))
                    .border_1()
                    .border_color(rgb(t.border_subtle()))
                    .child(self.field("chat-name"))
                    .child(
                        row()
                            .gap_1()
                            .child(small(cx, "rename-chat", "保存", true, move |s, _, cx| {
                                s.desk.filters_panel.renaming_chat = None;
                                s.request(
                                    Op::RenameChat(id, s.val("chat-name", cx)),
                                    Some(Page::Ask),
                                    cx,
                                )
                            }))
                            .child(small(
                                cx,
                                "rename-chat-cancel",
                                "取消",
                                false,
                                |s, _, cx| {
                                    s.desk.filters_panel.renaming_chat = None;
                                    cx.notify()
                                },
                            )),
                    ),
            );
        }
        let transcript = if let Some(thread) = &d.lib.chat {
            self.kb_rows(Feed::History)
                .render(thread.turns.len() + 1, cx, Self::conversation_cell)
        } else {
            col()
                .items_center()
                .justify_center()
                .flex_1()
                .min_h_0()
                .gap_2()
                .when(compact, |v| v.child(hint("先收录并发布资料，再输入问题。")))
                .when(!compact, |v| {
                    v.child(kb_empty(
                        "仅引用已发布且可用的资料。先收录、审核并发布，再输入问题。",
                        self.busy,
                    ))
                })
                .child(btn(
                    cx,
                    "review",
                    "查看已发布资料",
                    false,
                    |s, w, cx| {
                        s.set("query", "", w, cx);
                        s.list_notes(Filter::Published, 0, cx)
                    },
                ))
        };
        let header = page_header(
            row()
                .gap_2()
                .when(compact, |v| {
                    v.child(ghost_tool(
                        cx,
                        "chat-rail",
                        if show_menu { "collapse" } else { "expand" },
                        "对话",
                        if show_menu {
                            "收起最近对话"
                        } else {
                            "显示最近对话"
                        },
                        |s, _, cx| {
                            s.desk.records_panel.show_chats = !s.desk.records_panel.show_chats;
                            cx.notify();
                        },
                    ))
                })
                .when(!compact || !show_menu, |v| v.child(title("AI 问答")))
                .when(compact && !show_menu, |v| {
                    v.child(small(
                        cx,
                        "compact-new-chat",
                        "新对话",
                        false,
                        |s, _, cx| {
                            s.desk.lib.chat = None;
                            s.desk.chat_id = None;
                            s.desk.filters_panel.renaming_chat = None;
                            cx.notify();
                        },
                    ))
                })
                .when(
                    d.lib.chat.as_ref().is_some_and(|c| c.turns.len() > 3),
                    |el| {
                        el.child(small(cx, "latest", "回到最新", false, |s, _, cx| {
                            s.desk.filters_panel.lists.latest();
                            cx.notify()
                        }))
                    },
                ),
            kit::toolbar()
                .child(segmented(
                    cx,
                    "ask-mode",
                    ["本地摘录", "全局模型"],
                    usize::from(d.external),
                    |s, i, _, cx| {
                        s.desk.external = i == 1;
                        cx.notify()
                    },
                ))
                .child(btn(
                    cx,
                    "ai-settings",
                    "配置 AI 服务",
                    false,
                    |s, w, cx| s.open_ai(0, w, cx),
                )),
        );
        let main = if expanded {
            // Use the conversation area for filtering. The composer stays mounted below it.
            col()
                .id("ask-filter-scroll")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(self.filters_view(cx))
                .into_any_element()
        } else {
            col()
                .flex_1()
                .min_h_0()
                .gap_1()
                .child(self.filters_view(cx))
                .child(transcript)
                .into_any_element()
        };
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .when(show_menu, |v| v.child(menu))
            .child(
                stack()
                    .min_h_0()
                    .min_w_0()
                    .p(if compact { kit::space(1.) } else { px(20.) })
                    .gap(kit::space(if compact { 0.75 } else { 1.5 }))
                    .child(header)
                    .child(main)
                    .when(!d.partial.is_empty(), |v| {
                        v.child(card().flex_none().w_full().max_w(px(880.)).mx_auto().child(
                            label(d.partial.clone()).line_clamp(if d.records_panel.short {
                                2
                            } else {
                                6
                            }),
                        ))
                    })
                    .child(
                        col()
                            .flex_none()
                            .w_full()
                            .max_w(px(880.))
                            .mx_auto()
                            .gap_1()
                            .child(
                                row()
                                    .flex_wrap()
                                    .flex_none()
                                    .w_full()
                                    .gap_2()
                                    .child(div().flex_1().min_w(px(160.)).child(self.field("ask")))
                                    .child(btn(cx, "ask", "提问 ↵", true, |s, _, cx| {
                                        s.ask(cx)
                                    })),
                            )
                            .child(
                                row()
                                    .flex_wrap()
                                    .w_full()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        hint(if d.external {
                                            d.ai.chat("ask")
                                                .map(|p| {
                                                    format!(
                                                        "{} · {}（发送前会确认目标地址）",
                                                        p.name, p.model
                                                    )
                                                })
                                                .unwrap_or_else(|| {
                                                    "尚未分配问答模型，请先配置 AI 服务。"
                                                        .to_string()
                                                })
                                        } else if d.options.semantic {
                                            format!(
                                                "原文摘录 · 混合检索使用 {}",
                                                self.vector_label()
                                            )
                                        } else {
                                            "在本机检索并摘录原文，点击引用可核对来源。".to_string()
                                        })
                                        .flex_1()
                                        .min_w_0()
                                        .line_clamp(2),
                                    )
                                    .child(
                                        row()
                                            .gap_1()
                                            .child(small(
                                                cx,
                                                "ask-private",
                                                if d.external {
                                                    "本机模型含私密"
                                                } else {
                                                    "摘录含私密"
                                                },
                                                false,
                                                |s, _, cx| s.ask_mode(true, false, cx),
                                            ))
                                            .when(
                                                d.external
                                                    && d.lib
                                                        .chat
                                                        .as_ref()
                                                        .is_some_and(|t| t.id > 0),
                                                |r| {
                                                    r.child(small(
                                                        cx,
                                                        "rewrite",
                                                        "改写追问",
                                                        false,
                                                        |s, _, cx| s.ask_mode(false, true, cx),
                                                    ))
                                                },
                                            ),
                                    ),
                            ),
                    ),
            )
    }
}

use gpui::component::scroll::ScrollableElement as _;
