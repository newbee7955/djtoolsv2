use super::*;

impl Desktop {
    fn kind_label(&self, kind: &str) -> String {
        self.desk
            .records
            .config
            .templates
            .iter()
            .find(|t| t.id == kind)
            .map(|t| t.label.clone())
            .unwrap_or_else(|| kind.into())
    }
    pub(super) fn record_item(&self, item: &NoteRow, cx: &mut Ctx) -> Div {
        let v = &self.desk.records;
        let p = &self.desk.records_panel;
        let c = &item.card;
        let id = c.id;
        let version = c.version;
        let name = c.title.clone();
        let selected = p.chosen.iter().position(|s| s.0 .0 == id);
        let mut info = row()
            .gap_1()
            .flex_wrap()
            .child(small(
                cx,
                format!("r-check-{id}"),
                selected
                    .map(|i| format!("✓ {}", i + 1))
                    .unwrap_or_else(|| "选择".into()),
                selected.is_some(),
                move |s, _, cx| s.record_pick((id, version), name.clone(), cx),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w(px(90.))
                    .line_clamp(1)
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .tab_index(0)
                    .focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
                    .id(format!("r-title-{id}"))
                    .child(c.title.clone())
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if !s.busy {
                            s.record_open(id, None, cx)
                        }
                    })),
            );
        if c.favorite {
            info = info.child(hint("★"))
        }
        if item.score > 0 {
            info = info.child(badge(format!("相似 {}%", item.score)))
        }
        if item.replaced {
            info = info.child(badge("已被取代"))
        }
        if c.private && status(c) != "私密" {
            info = info.child(badge("私密"))
        }
        info = info.child(badge(status(c))).child(small(
            cx,
            format!("r-open-{id}"),
            "查看",
            false,
            move |s, _, cx| s.record_open(id, None, cx),
        ));
        let mut content = col()
            .flex_none()
            .gap_2()
            .p_3()
            .border_1()
            .border_color(rgb(kit::tokens().border))
            .rounded(kit::radius())
            .when(selected.is_some(), |d| d.bg(rgb(kit::tokens().selected)))
            .child(info)
            .child(
                hint(format!(
                    "{}  ·  {}  ·  收录于 {} {}",
                    self.kind_label(&item.kind),
                    detail(c),
                    day(item.captured),
                    date(item.captured).split(' ').next_back().unwrap_or("")
                ))
                .line_clamp(2),
            )
            .child(label(short(&c.summary, 172)).line_clamp(2));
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
            content = content.child(hint(reason))
        }
        let mut controls = row().flex_wrap().gap_1();
        if !c.trashed && !c.archived {
            if c.review && !c.private {
                controls = controls.child(small(
                    cx,
                    format!("r-pub-{id}"),
                    "审核发布",
                    true,
                    move |s, _, cx| {
                        s.record_confirm(
                            vec![(id, version)],
                            Edit::Act(A::Publish),
                            format!("确认发布 v{version}？有效发布版可以参与检索和问答。"),
                            cx,
                        )
                    },
                ))
            }
            if let Some(n) = c.published {
                controls = controls.child(small(
                    cx,
                    format!("r-published-{id}"),
                    format!("发布版 v{n}"),
                    false,
                    move |s, _, cx| s.record_open(id, Some(n), cx),
                ));
            }
            if !c.private && !c.paused {
                let short_title = short(&c.title, 48);
                controls = controls
                    .child(small(
                        cx,
                        format!("r-ai-{id}"),
                        if v.query.mode == Scope::Pending {
                            "补做 AI 归类"
                        } else {
                            "AI 归类"
                        },
                        false,
                        move |s, _, cx| {
                            s.record_assist(vec![((id, version), short_title.clone())], cx)
                        },
                    ))
                    .child(small(
                        cx,
                        format!("r-similar-{id}"),
                        "查相似",
                        false,
                        move |s, _, cx| s.record_mode(Scope::Similar(id), cx),
                    ));
            }
        }
        if !c.trashed {
            controls = controls.child(small(
                cx,
                format!("r-topic-{id}"),
                "主题演变",
                false,
                move |s, _, cx| s.record_mode(Scope::Topic(id), cx),
            ));
        }
        if v.query.mode == Scope::Recent {
            if item.undo {
                controls = controls.child(small(
                    cx,
                    format!("r-undo-{id}"),
                    "撤销收录",
                    false,
                    move |s, _, cx| {
                        s.record_confirm(
                            vec![(id, version)],
                            Edit::Undo,
                            "撤销本次收录并将当前资料移入回收站？已发布内容和相关引用会停用。"
                                .into(),
                            cx,
                        )
                    },
                ));
            } else if c.source.starts_with("AI 会话") {
                controls = controls.child(small(
                    cx,
                    format!("r-evidence-{id}"),
                    "管理会话",
                    false,
                    |s, w, cx| s.go(Page::Agents, w, cx),
                ));
            } else if c.source.starts_with("Jira-") || c.source.starts_with("Confluence-") {
                controls = controls.child(small(
                    cx,
                    format!("r-link-{id}"),
                    "管理来源",
                    false,
                    |s, w, cx| s.go(Page::Connections, w, cx),
                ));
            } else {
                controls = controls.child(hint("已超 24 小时"))
            }
        }
        content = content.child(controls);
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
                    .child(hint(relation))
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
            )
        }
        content
    }

    pub(super) fn record_activity(&self, i: usize, cx: &mut Ctx) -> Div {
        let mut line = col().gap_2().flex_none();
        let events = &self.desk.records.events;
        let e = &events[i];
        let group = day(e.time);
        if i == 0 || day(events[i - 1].time) != group {
            line = line.child(
                row()
                    .mt_2()
                    .child(badge(group))
                    .child(div().h(px(1.)).flex_1().bg(rgb(kit::tokens().border))),
            );
        }
        let id = e.id;
        let version = e.version;
        let mut heading = row()
            .flex_wrap()
            .gap_2()
            .child(hint(
                date(e.time).split(' ').next_back().unwrap_or("").to_owned(),
            ))
            .child(badge(e.label.clone()))
            .child(
                div()
                    .flex_1()
                    .line_clamp(1)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(e.title.clone()),
            );
        if e.private {
            heading = heading.child(badge("私密"))
        }
        let mut controls = row()
            .flex_wrap()
            .gap_1()
            .child(
                hint(short(
                    &format!(
                        "{} · {} · {}",
                        e.source,
                        e.category,
                        self.kind_label(&e.kind)
                    ),
                    38,
                ))
                .line_clamp(1),
            )
            .child(div().flex_1())
            .child(small(
                cx,
                format!("r-ev-ver-{i}"),
                format!("v{version}"),
                false,
                move |s, _, cx| s.record_open(id, Some(version), cx),
            ))
            .child(small(
                cx,
                format!("r-ev-topic-{i}"),
                "主题演变",
                true,
                move |s, _, cx| s.record_mode(Scope::Topic(id), cx),
            ))
            .child(small(
                cx,
                format!("r-ev-open-{i}"),
                "打开",
                false,
                move |s, _, cx| s.record_open(id, None, cx),
            ));
        if let Some((next, title)) = &e.replacement {
            let next = *next;
            controls = controls.child(small(
                cx,
                format!("r-ev-next-{i}"),
                format!("新版 · {}", short(title, 16)),
                false,
                move |s, _, cx| s.record_open(next, None, cx),
            ));
        }
        line = line.child(
            col()
                .flex_none()
                .px_3()
                .gap_1()
                .border_l_1()
                .border_color(rgb(kit::tokens().border))
                .child(heading)
                .child(controls),
        );
        line
    }
}
