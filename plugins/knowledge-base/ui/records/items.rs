use super::*;

impl Desktop {
    fn kind_label(&self, kind: &str) -> String {
        super::filters::localized_filter_value(&self.desk.records.config.templates, kind)
    }
    pub(super) fn record_item(&self, item: &NoteRow, cx: &mut Ctx) -> AnyElement {
        let v = &self.desk.records;
        let p = &self.desk.records_panel;
        let c = &item.card;
        let id = c.id;
        let version = c.version;
        let name = c.title.clone();
        let selected = p.chosen.iter().position(|s| s.0 .0 == id);
        let check_label = selected.map(|i| format!("{}", i + 1)).unwrap_or_default();

        let mut heading = row()
            .w_full()
            .flex_wrap()
            .gap_2()
            .child(checkbox(
                cx,
                format!("r-check-{id}"),
                check_label,
                selected.is_some(),
                false,
                move |s, _, _, cx| s.record_pick((id, version), name.clone(), cx),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(100.))
                    .line_clamp(1)
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|d| d.border_1().border_color(rgb(kit::tokens().focus)))
                    .id(format!("r-title-{id}"))
                    .child(c.title.clone())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !s.busy {
                            s.record_open(id, None, cx)
                        }
                    })),
            );
        if c.favorite {
            heading = heading.child(
                div()
                    .flex_none()
                    .text_size(kit::font(-1.))
                    .text_color(rgb(kit::tokens().warning))
                    .child("★"),
            );
        }
        if item.score > 0 {
            heading = heading.child(
                div()
                    .id(format!("r-sim-{id}"))
                    .flex_none()
                    .tooltip(|w, cx| {
                        gpui::component::tooltip::Tooltip::new(
                            "综合文本与向量相似度分值（非准确率百分比）",
                        )
                        .build(w, cx)
                    })
                    .child(badge_tone(
                        format!("文本/向量相似度 {}", item.score),
                        BadgeTone::Accent,
                    )),
            );
        }
        if item.replaced {
            heading = heading.child(badge_tone("已被取代", BadgeTone::Warning));
        }
        if c.private && status(c) != "私密" {
            heading = heading.child(badge_tone("私密", BadgeTone::Accent));
        }
        heading = heading.child(status_badge(c));
        if !c.trashed && !c.archived && c.review && !c.private {
            heading = heading.child(small(
                cx,
                format!("r-pub-{id}"),
                "审核发布",
                false,
                move |s, _, cx| {
                    s.record_confirm(
                        vec![(id, version)],
                        Edit::Act(A::Publish),
                        format!("确认发布 v{version}？有效发布版可以参与检索和问答。"),
                        cx,
                    )
                },
            ));
        }

        let show_captured = (c.updated_at - item.captured).abs() > 120;
        let expired_hint = v.query.mode == Scope::Recent
            && !item.undo
            && !c.source.starts_with("AI 会话")
            && !c.source.starts_with("Jira-")
            && !c.source.starts_with("Confluence-");
        let meta = meta_join([
            self.kind_label(&item.kind),
            detail(c),
            if show_captured {
                format!(
                    "收录于 {} {}",
                    day(item.captured),
                    date(item.captured).split(' ').next_back().unwrap_or("")
                )
            } else {
                String::new()
            },
            if expired_hint {
                "已超 24 小时，不可撤销".into()
            } else {
                String::new()
            },
        ]);

        let mut content = kb_card_body()
            .child(heading)
            .child(
                div()
                    .text_size(kit::font(-1.))
                    .text_color(rgb(kit::tokens().text))
                    .line_clamp(2)
                    .child(short(&c.summary, 180)),
            )
            .child(hint(meta).line_clamp(1));

        if v.query.mode == Scope::Pending {
            let reason = if c.private {
                "私密资料仅支持手动归类"
            } else if c.paused {
                "已暂停，请先恢复"
            } else if c.category == "未分类" || c.category.starts_with("收件箱") {
                "收件箱 · 等待确认分类"
            } else {
                "AI 待处理"
            };
            content = content.child(row().child(badge_tone(reason, BadgeTone::Warning)));
        }
        for note in v
            .disagreements
            .iter()
            .filter(|d| d.a.0 == id || d.b.0 == id)
        {
            let (title, other) = if note.a.0 == id {
                (&note.second, note.b)
            } else {
                (&note.first, note.a)
            };
            content = content.child(hint(if note.stale {
                format!("历史分歧 · 版本已变化（v{} / v{}）", note.a.1, note.b.1)
            } else {
                format!("与《{}》 v{} 有分歧 · 未暂停", short(title, 24), other.1)
            }));
        }
        for (i, edge) in v
            .edges
            .iter()
            .enumerate()
            .filter(|(_, e)| e.source.0 == id || e.target.0 == id)
        {
            let forward = edge.source.0 == id;
            let (other, other_title) = if forward {
                (edge.target.0, &edge.second)
            } else {
                (edge.source.0, &edge.first)
            };
            let relation = if !forward && edge.relation == Relation::Replaces {
                "被新版取代"
            } else {
                edge.relation.name()
            };
            let pair = [edge.source, edge.target];
            let titles = [edge.first.clone(), edge.second.clone()];
            content = content.child(
                row()
                    .flex_wrap()
                    .gap_1()
                    .child(badge_tone(relation, BadgeTone::Neutral))
                    .child(small(
                        cx,
                        format!("r-graph-{id}-{i}"),
                        short(other_title, 24),
                        true,
                        move |s, _, cx| s.record_open(other, None, cx),
                    ))
                    .child(small(
                        cx,
                        format!("r-organize-{id}-{i}"),
                        "处理关系",
                        false,
                        move |s, _, cx| {
                            s.desk.records_panel.chosen =
                                pair.iter().copied().zip(titles.iter().cloned()).collect();
                            s.desk.records_panel.section = Section::Compare;
                            s.desk.records.suggestion = None;
                            s.desk.records.assessment = None;
                            cx.notify()
                        },
                    )),
            );
        }

        let owner = cx.weak_entity();
        let published = c.published;
        let active = !c.trashed && !c.archived;
        let can_ai = active && !c.private && !c.paused;
        let not_trashed = !c.trashed;
        let is_pending = v.query.mode == Scope::Pending;
        let is_recent = v.query.mode == Scope::Recent;
        let can_undo = item.undo;
        let is_agent = c.source.starts_with("AI 会话");
        let is_connector = c.source.starts_with("Jira-") || c.source.starts_with("Confluence-");
        let short_title = short(&c.title, 48);

        kit::row_actions(
            surface_card(format!("r-card-{id}"), selected.is_some()).child(content),
            format!("r-more-{id}"),
            "更多操作",
            move |mut menu, _, _| {
                let open_owner = owner.clone();
                menu = menu.item(kit::menu_item("打开资料", move |_, _, cx| {
                    let _ = open_owner.update(cx, |s, cx| {
                        if !s.busy {
                            s.record_open(id, None, cx)
                        }
                    });
                }));
                if let Some(n) = published {
                    let pub_owner = owner.clone();
                    menu = menu.item(kit::menu_item(
                        format!("查看发布版 v{n}"),
                        move |_, _, cx| {
                            let _ = pub_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.record_open(id, Some(n), cx)
                                }
                            });
                        },
                    ));
                }
                if can_ai {
                    let ai_owner = owner.clone();
                    let st = short_title.clone();
                    menu = menu.item(kit::menu_item(
                        if is_pending {
                            "补做 AI 归类"
                        } else {
                            "AI 归类"
                        },
                        move |_, _, cx| {
                            let _ = ai_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.record_assist(vec![((id, version), st.clone())], cx)
                                }
                            });
                        },
                    ));
                    let sim_owner = owner.clone();
                    menu = menu.item(kit::menu_item("查相似", move |_, _, cx| {
                        let _ = sim_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.record_mode(Scope::Similar(id), cx)
                            }
                        });
                    }));
                }
                if not_trashed {
                    let topic_owner = owner.clone();
                    menu = menu.item(kit::menu_item("主题演变", move |_, _, cx| {
                        let _ = topic_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.record_mode(Scope::Topic(id), cx)
                            }
                        });
                    }));
                }
                if is_recent {
                    if can_undo {
                        let undo_owner = owner.clone();
                        menu = menu.item(kit::menu_item("撤销收录", move |_, _, cx| {
                            let _ = undo_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.record_confirm(
                                        vec![(id, version)],
                                        Edit::Undo,
                                        "撤销本次收录并将当前资料移入回收站？已发布内容和相关引用会停用。"
                                            .into(),
                                        cx,
                                    )
                                }
                            });
                        }));
                    } else if is_agent {
                        let ag_owner = owner.clone();
                        menu = menu.item(kit::menu_item("管理会话", move |_, w, cx| {
                            let _ = ag_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.go(Page::Agents, w, cx)
                                }
                            });
                        }));
                    } else if is_connector {
                        let conn_owner = owner.clone();
                        menu = menu.item(kit::menu_item("管理来源", move |_, w, cx| {
                            let _ = conn_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.go(Page::Connections, w, cx)
                                }
                            });
                        }));
                    }
                }
                menu
            },
        )
        .into_any_element()
    }

    pub(super) fn record_activity(&self, i: usize, cx: &mut Ctx) -> Div {
        let t = kit::tokens();
        let mut line = col().w_full().gap_2().flex_none();
        let events = &self.desk.records.events;
        let e = &events[i];
        let group = day(e.time);
        if i == 0 || day(events[i - 1].time) != group {
            line = line.child(
                row()
                    .w_full()
                    .mt_2()
                    .gap_2()
                    .child(badge_tone(group, BadgeTone::Accent))
                    .child(div().h(px(1.)).flex_1().bg(rgb(t.border_subtle()))),
            );
        }
        let id = e.id;
        let version = e.version;
        let tone = event_tone(&e.label);
        let accent_bar = match tone {
            BadgeTone::Success => t.success,
            BadgeTone::Warning => t.warning,
            BadgeTone::Danger => t.danger,
            BadgeTone::Accent => t.accent,
            BadgeTone::Neutral => t.border,
        };
        let meta = meta_join([
            e.source.clone(),
            e.category.clone(),
            self.kind_label(&e.kind),
            format!("v{version}"),
        ]);
        let ev_row = row()
            .id(format!("r-ev-row-{i}"))
            .w_full()
            .flex_none()
            .items_center()
            .gap_3()
            .px_3()
            .py_2()
            .rounded(kit::radius())
            .bg(rgb(t.panel))
            .border_1()
            .border_color(rgb(t.border_subtle()))
            .hover(|d| d.bg(rgb(t.hover)))
            .child(
                div()
                    .flex_none()
                    .w(px(3.))
                    .h(px(34.))
                    .rounded_full()
                    .bg(rgb(accent_bar)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(44.))
                    .text_size(kit::font(-1.))
                    .text_color(rgb(t.muted))
                    .child(date(e.time).split(' ').next_back().unwrap_or("").to_owned()),
            )
            .child(badge_tone(e.label.clone(), tone))
            .child(
                col()
                    .flex_1()
                    .min_w_0()
                    .gap(px(2.))
                    .child(
                        row()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .line_clamp(1)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .id(format!("r-ev-title-{i}"))
                                    .child(e.title.clone())
                                    .on_click(cx.listener(move |s, _, _, cx| {
                                        if !s.busy {
                                            s.record_open(id, None, cx)
                                        }
                                    })),
                            )
                            .when(e.private, |r| {
                                r.child(badge_tone("私密", BadgeTone::Accent))
                            }),
                    )
                    .child(hint(meta).line_clamp(1)),
            )
            .child(small(
                cx,
                format!("r-ev-open-{i}"),
                "打开",
                false,
                move |s, _, cx| s.record_open(id, None, cx),
            ));

        let owner = cx.weak_entity();
        let replacement = e.replacement.clone();
        line.child(kit::row_actions(
            ev_row,
            format!("r-ev-more-{i}"),
            "更多操作",
            move |mut menu, _, _| {
                let ver_owner = owner.clone();
                menu = menu.item(kit::menu_item(
                    format!("查看版本 v{version}"),
                    move |_, _, cx| {
                        let _ = ver_owner.update(cx, |s, cx| {
                            if !s.busy {
                                s.record_open(id, Some(version), cx)
                            }
                        });
                    },
                ));
                let topic_owner = owner.clone();
                menu = menu.item(kit::menu_item("主题演变", move |_, _, cx| {
                    let _ = topic_owner.update(cx, |s, cx| {
                        if !s.busy {
                            s.record_mode(Scope::Topic(id), cx)
                        }
                    });
                }));
                if let Some((next, next_title)) = replacement.clone() {
                    let next_owner = owner.clone();
                    menu = menu.item(kit::menu_item(
                        format!("查看新版 · {}", short(&next_title, 18)),
                        move |_, _, cx| {
                            let _ = next_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.record_open(next, None, cx)
                                }
                            });
                        },
                    ));
                }
                menu
            },
        ))
    }
}
