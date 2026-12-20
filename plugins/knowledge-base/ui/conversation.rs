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
            self.request(req, Some(Page::Ask), cx)
        } else {
            self.confirm(
                format!("是否允许本次提问访问以下服务？\n\n{}", targets.join("\n\n")),
                cx,
                move |s, _, cx| s.request(req, Some(Page::Ask), cx),
            )
        }
    }
    fn conversation_cell(&self, index: usize, cx: &mut Ctx) -> AnyElement {
        let Some(thread) = &self.desk.lib.chat else {
            return div().into_any_element();
        };
        let transient = thread.id == 0;
        let mut transcript = col().gap_3().pb_4();
        if index == 0 {
            if transient {
                transcript = transcript.child(hint("含私密资料 · 此次查证不保存，不用于后续提问"));
            } else if thread.turns.is_empty() {
                transcript = transcript.child(label("暂无可用问答。引用的资料可能已经失效。"));
            } else {
                transcript = transcript.child(self.kb_more(Feed::History, cx));
                if !thread.summary.is_empty() {
                    transcript = transcript.child(
                        card()
                            .child(label("更早的对话摘要"))
                            .child(label(thread.summary.clone()).line_clamp(3)),
                    );
                }
            }
            return transcript.into_any_element();
        }
        let i = index - 1;
        let Some(turn) = thread.turns.get(i) else {
            return div().into_any_element();
        };
        let answer = col()
            .flex_none()
            .gap_3()
            .child(
                row().child(badge("问题")).child(
                    div()
                        .flex_1()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(turn.question.clone()),
                ),
            )
            .child(
                col()
                    .flex_none()
                    .border_l_2()
                    .border_color(rgb(kit::tokens().focus))
                    .pl_4()
                    .child(md(&turn.visible_answer())),
            );
        if turn.retired {
            let mut history = answer.child(hint("引用或上文已失效 · 仅供本地回顾，不会用于追问"));
            for (j, c) in turn.citations.iter().enumerate() {
                history = history.child(label(format!(
                    "[{}] {} · 第 {} 版",
                    j + 1,
                    c.title,
                    c.version
                )));
            }
            return transcript.child(history).into_any_element();
        }
        let mut cites = row().flex_wrap();
        for (j, c) in turn.citations.iter().enumerate() {
            let (id, version) = (c.id, c.version);
            cites = cites.child(small(
                cx,
                format!("ref{i}-{j}"),
                format!("[{}] {}", j + 1, short(&c.title, 20)),
                true,
                move |s, _, cx| {
                    s.desk.return_to = Page::Ask;
                    s.request(
                        Op::Knowledge(if transient {
                            K::Version { id, version }
                        } else {
                            K::Citation { id, version }
                        }),
                        Some(Page::Article),
                        cx,
                    )
                },
            ));
            if !transient {
                let excerpt = c.excerpt.clone();
                cites = cites.child(small(
                    cx,
                    format!("locate-{i}-{j}"),
                    format!("定位并编辑 [{}]", j + 1),
                    false,
                    move |s, _, cx| {
                        s.desk.filters_panel.focal = Some((id, version, excerpt.clone()));
                        s.desk.return_to = Page::Ask;
                        s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx);
                    },
                ));
            }
        }
        let text = turn.visible_answer();
        let question = turn.question.clone();
        cites = cites
            .child(small(
                cx,
                format!("copy-{i}"),
                "复制回答",
                false,
                move |s, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                    s.notice = "已复制".into();
                    cx.notify()
                },
            ))
            .when(!transient, |r| {
                r.child(small(
                    cx,
                    format!("again-{i}"),
                    "再次提问",
                    false,
                    move |s, w, cx| s.set("ask", &question, w, cx),
                ))
            });
        transcript = transcript.child(answer.child(cites));
        if !transient {
            for (a, b, reason) in turn.conflicts() {
                use dj_studio::records::{Edit, Mode, Op as R, Query, Relation};
                let old = &turn.citations[a];
                let new = &turn.citations[b];
                let older = (old.id, old.version);
                let newer = (new.id, new.version);
                let heading = format!("可能冲突 · 旧《{}》与新《{}》", old.title, new.title);
                let prompt = format!(
                    "确认《{}》取代《{}》？旧资料将暂停使用，相关问答引用失效。",
                    new.title, old.title
                );
                transcript = transcript.child(
                    card()
                        .flex_none()
                        .child(label(heading))
                        .child(hint(reason))
                        .child(
                            row()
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
                                    "标记旧资料过时",
                                    false,
                                    move |s, _, cx| {
                                        s.confirm(prompt.clone(), cx, move |s, _, cx| {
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
                                        })
                                    },
                                )),
                        ),
                );
            }
        }

        transcript.into_any_element()
    }
    pub(super) fn chat(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let mut list = col().id("threads").flex_1().overflow_y_scrollbar().gap_1();
        for c in &d.lib.conversations {
            let id = c.id;
            list = list.child(side(
                cx,
                format!("thread-{id}"),
                short(&c.title, 9),
                d.lib.chat.as_ref().is_some_and(|t| t.id == id),
                move |s, _, cx| s.request(Op::ChatPage(id, 0), Some(Page::Ask), cx),
            ))
        }
        let mut menu = rail()
            .child(btn(cx, "new-chat", "＋  新对话", true, |s, _, cx| {
                s.desk.lib.chat = None;
                s.desk.chat_id = None;
                cx.notify()
            }))
            .child(hint("最近对话").mt_2())
            .child(list);
        if let Some(c) = d.lib.chat.as_ref().filter(|t| t.id > 0) {
            let id = c.id;
            menu = menu.child(self.field("chat-name")).child(small(
                cx,
                "rename-chat",
                "重命名",
                false,
                move |s, _, cx| {
                    s.request(
                        Op::RenameChat(id, s.val("chat-name", cx)),
                        Some(Page::Ask),
                        cx,
                    )
                },
            ));
            menu = menu.child(btn(
                cx,
                "remove-chat",
                "删除本次对话",
                false,
                move |s, _, cx| {
                    s.confirm(
                        "删除本次对话及其摘要？删除后无法恢复。",
                        cx,
                        move |s, _, cx| {
                            s.request(Op::Knowledge(K::DeleteChat { id }), Some(Page::Ask), cx)
                        },
                    )
                },
            ));
        }
        let transcript = if let Some(thread) = &d.lib.chat {
            self.kb_rows(Feed::History)
                .render(thread.turns.len() + 1, cx, Self::conversation_cell)
        } else {
            col()
                .items_center()
                .justify_center()
                .flex_1()
                .gap_3()
                .child(title("从你的资料中查找答案"))
                .child(label(
                    "仅引用已发布且可用的资料。先收录、审核并发布，再输入问题。",
                ))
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
        div().flex().flex_1().min_h_0().child(menu).child(
            stack()
                .p_5()
                .child(
                    row()
                        .flex_wrap()
                        .flex_none()
                        .child(title("AI 问答"))
                        .when(
                            d.lib.chat.as_ref().is_some_and(|c| c.turns.len() > 3),
                            |el| {
                                el.child(small(cx, "latest", "回到最新", false, |s, _, cx| {
                                    s.desk.filters_panel.lists.latest();
                                    cx.notify()
                                }))
                            },
                        )
                        .child(div().flex_1())
                        .child(small(
                            cx,
                            "extract",
                            "本地摘录",
                            !d.external,
                            |s, _, cx| {
                                s.desk.external = false;
                                cx.notify()
                            },
                        ))
                        .child(small(
                            cx,
                            "model",
                            "全局模型",
                            d.external,
                            |s, _, cx| {
                                s.desk.external = true;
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
                )
                .child(self.filters_view(cx))
                .child(transcript)
                .when(!d.partial.is_empty(), |v| {
                    v.child(
                        card()
                            .max_h(px(172.))
                            .id("answer-progress")
                            .overflow_y_scrollbar()
                            .child(label(d.partial.clone())),
                    )
                })
                .child(
                    row()
                        .flex_wrap()
                        .flex_none()
                        .child(div().flex_1().min_w(px(145.)).child(self.field("ask")))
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
                            d.external && d.lib.chat.as_ref().is_some_and(|t| t.id > 0),
                            |r| {
                                r.child(small(cx, "rewrite", "改写追问", false, |s, _, cx| {
                                    s.ask_mode(false, true, cx)
                                }))
                            },
                        )
                        .child(btn(cx, "ask", "提问  ↵", true, |s, _, cx| s.ask(cx))),
                )
                .child(hint(if d.external {
                    d.ai.chat("ask")
                        .map(|p| format!("{}  ·  {}    发送前会确认目标地址。", p.name, p.model))
                        .unwrap_or_else(|| "尚未分配问答模型，请先配置 AI 服务。".to_string())
                } else if d.options.semantic {
                    format!("原文摘录  ·  混合检索使用 {}", self.vector_label())
                } else {
                    "在本机检索并摘录原文。点击引用可核对来源。".to_string()
                })),
        )
    }
}

use gpui::component::scroll::ScrollableElement as _;
