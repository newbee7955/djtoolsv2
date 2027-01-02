use super::*;
impl Desktop {
    pub(in crate::view::studio) fn ask(&mut self, cx: &mut Ctx) {
        self.ask_mode(false, false, cx)
    }
    fn current_qa_trust(&self, private: bool, rewrite: bool) -> Option<filters::QaTrust> {
        let d = &self.desk;
        let chat_model = d.external.then(|| d.ai.chat("ask")).flatten();
        let selection = chat_model.map(dj_studio::selection);
        let chat_endpoint = chat_model.map(|p| p.base_url.clone());
        let vectors = (!private && d.options.semantic && self.vector_remote())
            .then(|| d.ai.embedding_id())
            .filter(|k| !k.is_empty());
        let vector_endpoint = vectors.as_ref().map(|_| match d.ai.roles.mode {
            dj_studio::ai::EmbeddingMode::Local => String::new(),
            dj_studio::ai::EmbeddingMode::Ollama => d.ai.roles.ollama_url.clone(),
            dj_studio::ai::EmbeddingMode::Remote => d
                .ai
                .provider(&d.ai.roles.remote)
                .map(|p| p.base_url.clone())
                .unwrap_or_default(),
        });
        if selection.is_none() && vectors.is_none() {
            return None;
        }
        Some(filters::QaTrust {
            selection,
            chat_endpoint,
            vectors,
            vector_endpoint,
            private,
        })
    }
    fn ask_mode(&mut self, private: bool, rewrite: bool, cx: &mut Ctx) {
        let question = self.val("ask", cx).trim().to_string();
        if question.is_empty() {
            self.alert("请输入问题", cx);
            return;
        }
        let facets = self.facets_for(true, cx);
        if facets.invalid_dates {
            return self.alert("请修正筛选日期", cx);
        }
        let d = &self.desk;
        let uses_ai = d.external || (!private && d.options.semantic);
        if uses_ai && !d.capture.prefs.ai {
            self.alert("知识库 AI 已停用。请在收录与审核中启用，或切换为本地摘录与全文检索", cx);
            return;
        }
        let conversation = self
            .desk
            .lib
            .chat
            .as_ref()
            .map(|c| c.id)
            .filter(|id| !private && *id > 0);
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
        let vectors = (!private && d.options.semantic)
            .then(|| d.ai.embedding_id())
            .filter(|k| !k.is_empty());
        if rewrite {
            let mode = if vectors.is_some() {
                "当前筛选范围内的混合检索"
            } else {
                "当前筛选范围内的全文检索"
            };
            targets.push(format!(
                "本次将使用上述模型改写检索词和增量整理较早的有效问答，再以{mode}结果回答。最多调用两次。"
            ));
        }
        if vectors.is_some() && self.vector_remote() {
            targets.push(format!("向量模型  {}\n仅发送问题。", self.vector_label()));
        }
        let trust_key = self.current_qa_trust(private, rewrite);
        let trusted = trust_key.is_some()
            && self.desk.filters_panel.trusted_qa.as_ref() == trust_key.as_ref();
        if !trusted {
            self.desk.filters_panel.trusted_qa = None;
        }
        let committed_facets = facets.clone();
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
        if targets.is_empty() || trusted {
            self.desk.filters_panel.set_expanded(true, false);
            self.desk.filters_panel.committed_qa = Some(committed_facets);
            self.request(req, Some(Page::Ask), cx)
        } else {
            self.confirm(
                format!(
                    "是否允许本次提问访问以下服务？\n\n{}\n\n提示：若需连续多轮提问免重复确认，可在提问框下方勾选「本会话内信任此模型/地址」。",
                    targets.join("\n\n")
                ),
                cx,
                move |s, _, cx| {
                    s.desk.filters_panel.set_expanded(true, false);
                    s.desk.filters_panel.committed_qa = Some(committed_facets);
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
                answer_card = answer_card.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(badge_tone("引用编号无效", BadgeTone::Warning))
                        .child(hint("旧回答含无效引用编号，请核对原文")),
                );
            } else if turn.is_uncited() {
                answer_card = answer_card.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(badge_tone("未标注引用", BadgeTone::Warning))
                        .child(hint("回答未标注引用编号，下列资料仅供核对")),
                );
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
            let has_jump = position.is_some() || !excerpt.trim().is_empty();
            source = source.child(small(
                cx,
                format!("ref{i}-{j}"),
                format!(
                    "{}[{}] {}",
                    if transient && !has_jump {
                        ""
                    } else {
                        "定位 "
                    },
                    j + 1,
                    short(&c.title, 20)
                ),
                primary,
                move |s, _, cx| {
                    if !transient {
                        return s.show_evidence(id, version, excerpt.clone(), position, cx);
                    }
                    if has_jump {
                        return s.show_private_evidence(id, version, excerpt.clone(), position, cx);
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
                            move |s, w, cx| {
                                let existing = s.val("ask", cx);
                                if !existing.trim().is_empty() && existing.trim() != question.trim()
                                {
                                    let q = question.clone();
                                    s.confirm(
                                        "提问框已有未发送内容，替换为该问题？",
                                        cx,
                                        move |s, w, cx| s.set("ask", &q, w, cx),
                                    );
                                } else {
                                    s.set("ask", &question, w, cx);
                                }
                            },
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
    pub(super) fn start_new_chat(&mut self, w: &mut Window, cx: &mut Ctx) {
        let prev = self.desk.chat_id.unwrap_or(0);
        let draft = self.val("ask", cx);
        self.desk.filters_panel.save_ask_draft(prev, draft);
        self.desk.lib.chat = None;
        self.desk.chat_id = None;
        self.desk.filters_panel.renaming_chat = None;
        let restored = self.desk.filters_panel.ask_draft(0);
        self.set("ask", &restored, w, cx);
        cx.notify();
    }
    pub(super) fn chat(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let t = kit::tokens();
        let compact = d.records_panel.compact;
        let show_menu =
            !compact || d.records_panel.show_chats || d.filters_panel.renaming_chat.is_some();
        let expanded = d.filters_panel.is_expanded(true);
        let ask_model = d.ai.chat("ask");
        let ai_ready = d.capture.prefs.ai && ask_model.is_some();
        let trust_key = self.current_qa_trust(false, false);
        let trusted = trust_key.is_some()
            && d.filters_panel.trusted_qa.as_ref() == trust_key.as_ref();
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
                    let prev = s.desk.chat_id.unwrap_or(0);
                    let draft = s.val("ask", cx);
                    s.desk.filters_panel.save_ask_draft(prev, draft);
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
        let menu_w = if compact { px(200.) } else { px(232.) };
        let mut menu = col()
            .w(menu_w)
            .min_w(menu_w)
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
                |s, w, cx| s.start_new_chat(w, cx),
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
                .gap_3()
                .child(
                    card()
                        .w_full()
                        .max_w(px(520.))
                        .gap_2()
                        .child(section_title("开始基于资料的问答"))
                        .child(hint("1. 收录或导入资料  →  2. 审核并发布  →  3. 检索与提问"))
                        .child(hint("默认在本机摘录原文；如需使用大模型回答，可在应用设置中配置 AI 服务。"))
                        .child(
                            kb_btn_bar()
                                .child(btn(
                                    cx,
                                    "review",
                                    "查看已发布资料",
                                    false,
                                    |s, _, cx| {
                                        use dj_studio::records::{Op as R, Query};
                                        s.request(
                                            Op::Records(Box::new(R::Browse(Query {
                                                filter: Filter::Published,
                                                ..Default::default()
                                            }))),
                                            Some(Page::Records),
                                            cx,
                                        )
                                    },
                                ))
                                .when(!ai_ready, |r| {
                                    r.child(btn(
                                        cx,
                                        "qa-empty-ai-setup",
                                        "前往 AI 设置",
                                        false,
                                        |s, w, cx| s.open_ai(1, w, cx),
                                    ))
                                }),
                        ),
                )
        };
        let header = page_header(
            row()
                .flex_wrap()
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
                        |s, w, cx| s.start_new_chat(w, cx),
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
                    [
                        "本地摘录",
                        if ai_ready {
                            "全局模型"
                        } else if !d.capture.prefs.ai {
                            "全局模型（AI 已停用）"
                        } else {
                            "全局模型（未配置）"
                        },
                    ],
                    usize::from(d.external && ai_ready),
                    move |s, i, _, cx| {
                        if i == 1 && !s.desk.capture.prefs.ai {
                            s.alert("知识库 AI 已停用，请先在收录与审核中启用", cx);
                            return;
                        }
                        if i == 1 && s.desk.ai.chat("ask").is_none() {
                            s.alert("请先在应用设置的 AI 服务中分配问答模型", cx);
                            return;
                        }
                        s.desk.external = i == 1;
                        cx.notify()
                    },
                ))
                .child(btn(
                    cx,
                    "ai-settings",
                    "配置 AI 服务",
                    false,
                    |s, w, cx| s.open_ai(1, w, cx),
                )),
        );
        let filter_drawer = if expanded {
            col()
                .id("ask-filter-drawer")
                .flex_none()
                .w_full()
                .max_h(px(if d.records_panel.short { 150. } else { 230. }))
                .overflow_y_scrollbar()
                .child(self.filters_view(cx))
                .into_any_element()
        } else {
            col()
                .flex_none()
                .w_full()
                .child(self.filters_view(cx))
                .into_any_element()
        };
        let main = col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap_1()
            .child(filter_drawer)
            .child(transcript);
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
                                            .flex_wrap()
                                            .flex_none()
                                            .gap_1()
                                            .when_some(trust_key.clone(), |r, key| {
                                                r.child(checkbox(
                                                    cx,
                                                    "qa-trust-session",
                                                    "本会话内信任此模型/地址",
                                                    trusted,
                                                    false,
                                                    move |s, checked, _, cx| {
                                                        s.desk.filters_panel.trusted_qa =
                                                            checked.then_some(key.clone());
                                                        s.notice = if checked {
                                                            "已在当前会话内信任此模型与地址（变更或关闭后自动失效）"
                                                        } else {
                                                            "已撤销本会话信任，下次发送前将确认"
                                                        }
                                                        .into();
                                                        cx.notify();
                                                    },
                                                ))
                                            })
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
