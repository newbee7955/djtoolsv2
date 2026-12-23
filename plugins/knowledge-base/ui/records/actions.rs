use super::*;

fn applicable(card: &kb::Card, action: A) -> bool {
    if card.trashed || card.archived {
        return matches!(action, A::Restore) || (card.archived && matches!(action, A::Trash));
    }
    match action {
        A::Publish => card.review && !card.private,
        A::Withdraw | A::Reject => card.review,
        A::Submit => !card.review && card.published != Some(card.version),
        A::Pause => card.published.is_some() && !card.paused,
        A::Resume => card.published.is_some() && card.paused && !card.private,
        A::Favorite(v) => card.favorite != v,
        A::Private(v) => card.private != v,
        A::Restore => false,
        A::Archive | A::Trash => true,
    }
}

impl Desktop {
    fn batch_action(&mut self, selected: Vec<Revision>, action: A, name: &str, cx: &mut Ctx) {
        if self.busy || self.desk.records_panel.keys() != selected {
            return;
        }
        let warning = match action {
            A::Publish | A::Resume | A::Private(false) => "有效发布版可用于检索、导出和问答。",
            A::Trash | A::Archive | A::Pause | A::Private(true) => "相关问答引用和索引将停用。",
            A::Reject => "如有旧发布版则退回旧版本，否则退为草稿。",
            _ => "全部资料均符合要求才会执行。",
        };
        let n = selected.len();
        self.record_confirm(
            selected,
            Edit::Act(action),
            format!("对所选 {n} 篇执行「{name}」？\n\n{warning}"),
            cx,
        )
    }

    pub(super) fn record_confirm(
        &mut self,
        selected: Vec<Revision>,
        edit: Edit,
        message: String,
        cx: &mut Ctx,
    ) {
        let mut query = self.desk.records.query.clone();
        query.offset = 0;
        if matches!(edit, Edit::Link(Relation::Conflict | Relation::Replaces)) {
            send(
                self,
                R::Apply {
                    query,
                    selected,
                    edit,
                },
                cx,
            );
            return;
        }
        match &edit {
            Edit::Rename(..) => query.category.clear(),
            Edit::Retag(..) => query.tag.clear(),
            _ => {}
        }
        self.confirm(message, cx, move |s, _, cx| {
            s.desk.records_panel.keep = false;
            send(
                s,
                R::Apply {
                    query,
                    selected,
                    edit,
                },
                cx,
            )
        })
    }
    pub(super) fn record_assist(&mut self, chosen: Vec<(Revision, String)>, cx: &mut Ctx) {
        let (scene, description) = match chosen.len() {
            1 => (
                "classify",
                "发送所选资料的标题和最多 8000 字正文、普通空间名称、类型模板及可用发布版的常用分类和标签，生成归类建议。",
            ),
            2 => (
                "relation",
                "发送两篇资料的标题和分别最多 2000 字、1500 字正文，判断关联、重复或冲突。",
            ),
            _ => return self.alert("归类选一篇，关系判断选两篇", cx),
        };
        let Some(provider) = self.desk.ai.chat(scene) else {
            return self.alert(
                "请在应用设置的 AI 服务中设置归类或关系模型，也可使用默认对话模型",
                cx,
            );
        };
        let selection = dj_studio::selection(provider);
        let names = chosen
            .iter()
            .map(|c| format!("《{}》 v{}", short(&c.1, 36), c.0 .1))
            .collect::<Vec<_>>()
            .join("\n");
        let prompt=format!("本次允许访问模型 {} 吗？\n{}\n\n{description}\n{names}\n\n正文可能包含待审稿，短文可能完整发送。私密或暂停的资料会被阻止。结果需确认后应用。",provider.model,provider.base_url);
        self.confirm(prompt, cx, move |s, _, cx| {
            let selected = chosen.iter().map(|c| c.0).collect();
            let query = s.desk.records.query.clone();
            s.desk.records.suggestion = None;
            s.desk.records.assessment = None;
            s.desk.records.selection.clear();
            let p = &mut s.desk.records_panel;
            p.section = if chosen.len() == 1 {
                Section::Organize
            } else {
                Section::Compare
            };
            p.chosen = chosen;
            p.keep = true;
            send(
                s,
                R::Assist {
                    query,
                    selected,
                    selection,
                },
                cx,
            )
        });
    }
    pub(super) fn record_selection(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.records_panel;
        let v = &self.desk.records;
        let n = p.chosen.len();
        let mut line = row().flex_none().flex_wrap().w_full().gap_2();
        if v.total > 0 && (!p.compact || n == 0) {
            let selected = p.chosen.iter().map(|c| c.0 .0).collect::<HashSet<_>>();
            let all = v
                .rows
                .iter()
                .take(kb::MAX_ITEMS)
                .all(|r| selected.contains(&r.card.id));
            line = line.child(checkbox(
                cx,
                "r-page-toggle",
                if all {
                    "取消选择".into()
                } else if v.rows.len() > kb::MAX_ITEMS {
                    format!("选择前 {} 项", kb::MAX_ITEMS)
                } else {
                    "选择已加载项".into()
                },
                all,
                false,
                move |s, _, _, cx| {
                    let ids = &s.desk.records.rows;
                    let p = &mut s.desk.records_panel;
                    let loaded = ids
                        .iter()
                        .take(kb::MAX_ITEMS)
                        .map(|r| r.card.id)
                        .collect::<HashSet<_>>();
                    p.chosen.retain(|c| !loaded.contains(&c.0 .0));
                    if !all {
                        p.chosen.extend(
                            ids.iter()
                                .take(kb::MAX_ITEMS.saturating_sub(p.chosen.len()))
                                .map(|r| ((r.card.id, r.card.version), r.card.title.clone())),
                        );
                    }
                    s.desk.records.suggestion = None;
                    s.desk.records.assessment = None;
                    p.section = Section::List;
                    cx.notify()
                },
            ));
        }
        if n == 0 {
            if p.compact {
                return line;
            }
            let tip = match v.query.mode {
                Scope::Pending => "可手动移动分类或逐篇确认补做 AI 归类。",
                Scope::Recent => "普通收录 24 小时内可撤销，会话与连接器请在来源页处理。",
                Scope::Duplicates => "同名或相同正文仅供排查，请核对原文后处理。",
                Scope::Topic(_) => "按时间正序排列。点击关系可以跳转到另一篇。",
                _ => "选择资料后可批量处理，依次选两篇可判断关系或合并。",
            };
            return line.child(hint(tip).line_clamp(1));
        }
        line = line
            .px_3()
            .py_1()
            .rounded(kit::radius())
            .bg(rgb(kit::tokens().surface_subtle()))
            .border_1()
            .border_color(rgb(kit::tokens().border_subtle()))
            .child(badge_tone(format!("已选 {n} 项"), BadgeTone::Accent))
            .child(small(cx, "r-clear", "清空", false, |s, _, cx| {
                s.desk.records_panel.chosen.clear();
                s.desk.records_panel.section = Section::List;
                s.desk.records.suggestion = None;
                s.desk.records.assessment = None;
                cx.notify()
            }));
        for (i, (section, name)) in [
            (Section::Manage, "审核与状态"),
            (Section::Organize, "整理"),
            (Section::Compare, "关系与合并"),
        ]
        .into_iter()
        .enumerate()
        {
            if section == Section::Compare && n != 2 {
                continue;
            }
            line = line.child(small(
                cx,
                format!("r-act-{i}"),
                name,
                p.section == section,
                move |s, _, cx| {
                    s.desk.records_panel.section = if s.desk.records_panel.section == section {
                        Section::List
                    } else {
                        section
                    };
                    cx.notify()
                },
            ));
        }
        if n <= 2 {
            line = line.child(small(
                cx,
                "r-ask",
                if n == 1 { "AI 归类" } else { "AI 判断" },
                false,
                |s, _, cx| s.record_assist(s.desk.records_panel.chosen.clone(), cx),
            ));
        }
        line.child(small(
            cx,
            "r-export",
            "导出发布版",
            false,
            |s, _, cx| {
                let selected = s.desk.records_panel.keys();
                s.pick(Pick::Save("md".into()), cx, move |s, target, _, cx| {
                    send(s, R::Export { selected, target }, cx)
                })
            },
        ))
    }
    pub(super) fn record_tools(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.records_panel;
        let n = p.chosen.len();
        let mut panel = filter_panel();
        let names = p
            .chosen
            .iter()
            .take(3)
            .enumerate()
            .map(|(i, (key, name))| {
                let details = self
                    .desk
                    .records
                    .rows
                    .iter()
                    .find(|r| (r.card.id, r.card.version) == *key)
                    .map(|r| {
                        format!(
                            " · {} · 涉及 {} 轮问答",
                            date(r.card.updated_at),
                            r.affected_turns
                        )
                    })
                    .unwrap_or_default();
                format!("{} · {} v{}{}", i + 1, short(name, 36), key.1, details)
            })
            .collect::<Vec<_>>()
            .join("     ");
        if !p.compact || p.section != Section::Manage {
            panel = panel.child(
                hint(if n > 3 {
                    format!("{names} 等 {n} 篇")
                } else {
                    names.clone()
                })
                .line_clamp(2),
            );
        }
        if let Some((kind, reason)) = &self.desk.records.assessment {
            panel = panel.child(label(format!("AI 判断为{kind}。{reason}")));
        }
        if let Some(sug) = &self.desk.records.suggestion {
            panel = panel
                .child(badge(format!(
                    "建议 · {}   {}   {}",
                    sug.title, sug.category, sug.kind
                )))
                .child(label(format!(
                    "{}\n{}",
                    sug.summary,
                    sug.tags
                        .iter()
                        .map(|t| format!("#{t}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                )));
            for (key, values) in &sug.fields {
                panel = panel.child(hint(format!("{key}   {}", values.join(" · "))).line_clamp(4));
            }
            let mut line = row().flex_wrap();
            for new in [false, true] {
                if new && sug.suggested.is_none() {
                    continue;
                }
                let new_type = sug
                    .suggested
                    .as_ref()
                    .map(|t| format!("采纳新模板「{}」并应用", t.label));
                let text = if new {
                    new_type.unwrap()
                } else {
                    "按现有模板应用".to_string()
                };
                let a = sug.clone();
                line = line.child(btn(
                    cx,
                    format!("r-accept-{new}"),
                    text,
                    !new,
                    move |s, _, cx| {
                        s.record_confirm(
                            s.desk.records.selection.clone(),
                            Edit::Accept(a.clone(), new),
                            "应用建议并将整理结果作为新版本送审？原始正文将保留在「原文」一节。"
                                .into(),
                            cx,
                        )
                    },
                ));
            }
            panel = panel.child(line.child(small(
                cx,
                "r-ignore",
                "忽略建议",
                false,
                |s, _, cx| {
                    s.desk.records.suggestion = None;
                    cx.notify()
                },
            )));
        }
        match p.section {
            Section::Manage => {
                let mut buttons = row().flex_wrap().gap_1();
                let keys = p.keys();
                let cards: Vec<_> = keys
                    .iter()
                    .filter_map(|key| {
                        self.desk
                            .records
                            .rows
                            .iter()
                            .map(|r| &r.card)
                            .find(|c| (c.id, c.version) == *key)
                    })
                    .collect();
                let actions: Vec<_> = [
                    (A::Publish, "审核发布"),
                    (A::Reject, "驳回修订"),
                    (A::Withdraw, "撤回草稿"),
                    (A::Submit, "提交审核"),
                    (A::Pause, "暂停"),
                    (A::Resume, "恢复使用"),
                    (A::Favorite(true), "收藏"),
                    (A::Favorite(false), "取消收藏"),
                    (A::Private(true), "设为私密"),
                    (A::Private(false), "解除私密"),
                    (A::Archive, "归档"),
                    (A::Trash, "移入回收站"),
                    (A::Restore, "恢复资料"),
                ]
                .into_iter()
                .filter(|(action, _)| {
                    !keys.is_empty()
                        && cards.len() == keys.len()
                        && cards.iter().all(|c| applicable(c, *action))
                })
                .collect();
                for (i, &(action, name)) in actions.iter().take(2).enumerate() {
                    let selected = keys.clone();
                    buttons = buttons.child(small(
                        cx,
                        format!("r-batch-{i}"),
                        name,
                        i == 0,
                        move |s, _, cx| s.batch_action(selected.clone(), action, name, cx),
                    ));
                }
                if actions.len() > 2 {
                    let owner = cx.weak_entity();
                    buttons = buttons.child(kit::dropdown(
                        "r-more-state",
                        "更多操作",
                        move |mut menu, _, _| {
                            for &(action, name) in &actions[2..] {
                                let weak = owner.clone();
                                let selected = keys.clone();
                                menu = menu.item(kit::menu_item(name, move |_, _, cx| {
                                    let _ = weak.update(cx, |s, cx| {
                                        s.batch_action(selected.clone(), action, name, cx)
                                    });
                                }));
                            }
                            menu
                        },
                    ));
                } else if actions.is_empty() {
                    buttons = buttons.child(hint("没有共同可用的操作，请刷新资料或调整选择。"));
                }
                panel = panel.child(buttons);
            }
            Section::Organize => {
                let mut actions = row().gap_1().flex_wrap();
                for (i, name) in ["移动分类", "添加标签", "移除标签", "更改类型"]
                    .into_iter()
                    .enumerate()
                {
                    actions=actions.child(small(cx,format!("r-batch-edit-{i}"),name,false,move|s,_,cx|{
                        let value=s.desk.records_panel.val("value",cx);
                        if value.is_empty(){return s.alert("请先填写分类路径、标签或类型标识",cx)}
                        let prompt=format!("对所选 {n} 篇执行「{name}」？\n\n{value}\n修改将送审，已发布版本保留至审核通过。");
                        let edit=match i{0=>Edit::Move(value),1=>Edit::AddTag(value),2=>Edit::RemoveTag(value),_=>Edit::Type(value)};
                        s.record_confirm(s.desk.records_panel.keys(),edit,prompt,cx)
                    }));
                }
                panel = panel.child(p.input("value")).child(actions).child(hint(
                    "空间与分类用 / 分隔。标签每次填写一个。下方可快速填入已有空间或类型。",
                ));
                let mut options = row().flex_wrap().gap_1();
                for (i, (name, value)) in self
                    .desk
                    .records
                    .config
                    .spaces
                    .keys()
                    .map(|s| (s, s))
                    .chain(
                        self.desk
                            .records
                            .config
                            .templates
                            .iter()
                            .map(|t| (&t.label, &t.id)),
                    )
                    .enumerate()
                {
                    let value = value.clone();
                    options = options.child(small(
                        cx,
                        format!("r-choice-{i}"),
                        name.clone(),
                        false,
                        move |s, w, cx| s.desk.records_panel.set("value", &value, w, cx),
                    ))
                }
                panel = panel.child(options);
            }
            Section::Compare if n == 2 => {
                panel = panel.child(
                    row()
                        .flex_wrap()
                        .child(hint("第一篇为新材料，第二篇为原有资料。"))
                        .child(small(cx, "r-swap", "交换顺序", false, |s, _, cx| {
                            s.desk.records_panel.chosen.reverse();
                            s.desk.records.assessment = None;
                            cx.notify()
                        })),
                );
                let mut buttons = row().flex_wrap().gap_1();
                for (i, (name, edit, tip)) in [
                    (
                        "记录分歧",
                        Edit::NoteDisagreement,
                        "仅绑定这两个版本，保留发布状态和原引用。",
                    ),
                    (
                        "解除分歧",
                        Edit::ClearDisagreement,
                        "仅解除所选版本的分歧，不自动恢复暂停的资料。",
                    ),
                    ("关联补充", Edit::Link(Relation::Related), "建立双向关联。"),
                    (
                        "确认冲突并暂停第二篇",
                        Edit::Link(Relation::Conflict),
                        "将第二篇标为过时并暂停使用，旧引用失效。解除冲突后可手动恢复。",
                    ),
                    (
                        "标记重复",
                        Edit::Link(Relation::Duplicate),
                        "记录重复关系，保留两篇资料。",
                    ),
                    (
                        "取代旧版",
                        Edit::Link(Relation::Replaces),
                        "第一篇须为可用发布版，第二篇将暂停使用，旧引用失效。",
                    ),
                    (
                        "合并到第二篇",
                        Edit::Merge,
                        "将第一篇原文追加到第二篇并送审，保留两篇和旧版本。",
                    ),
                    (
                        "撤销合并",
                        Edit::UndoMerge,
                        "按原合并顺序选择。恢复合并前的正文、审核状态和关联，保留历史修订。",
                    ),
                    (
                        "解除关系",
                        Edit::Unlink,
                        "解除两篇之间的关系，已暂停的旧版仍需手动恢复。",
                    ),
                ]
                .into_iter()
                .enumerate()
                {
                    let prompt = format!("确认「{name}」？\n\n{names}\n\n{tip}");
                    buttons = buttons.child(small(
                        cx,
                        format!("r-rel-{i}"),
                        name,
                        i == 0,
                        move |s, _, cx| {
                            s.record_confirm(
                                s.desk.records_panel.keys(),
                                edit.clone(),
                                prompt.clone(),
                                cx,
                            )
                        },
                    ));
                }
                panel = panel.child(buttons);
            }
            _ => {}
        }
        panel
    }
}

#[cfg(test)]
mod tests {
    use super::{applicable, kb, A};

    #[test]
    fn review_actions_follow_the_current_revision_and_privacy() {
        let mut card = kb::Card {
            id: 1,
            version: 1,
            published: None,
            title: String::new(),
            body: String::new(),
            summary: String::new(),
            category: String::new(),
            tags: vec![],
            source: String::new(),
            reference: String::new(),
            review: true,
            private: false,
            favorite: false,
            paused: false,
            archived: false,
            trashed: false,
            updated_at: 0,
        };
        assert!(applicable(&card, A::Publish) && applicable(&card, A::Reject));
        assert!(!applicable(&card, A::Submit) && !applicable(&card, A::Resume));
        assert!(applicable(&card, A::Favorite(true)));
        assert!(!applicable(&card, A::Favorite(false)));
        let pending = card.clone();
        card.private = true;
        assert!(![&pending, &card]
            .iter()
            .all(|item| applicable(item, A::Publish)));
        assert!([&pending, &card]
            .iter()
            .all(|item| applicable(item, A::Withdraw)));
        card.review = false;
        card.published = Some(1);
        card.paused = true;
        assert!(!applicable(&card, A::Submit) && !applicable(&card, A::Resume));
        card.private = false;
        assert!(applicable(&card, A::Resume));
        card.archived = true;
        assert!(applicable(&card, A::Restore) && applicable(&card, A::Trash));
        card.archived = false;
        card.trashed = true;
        assert!(applicable(&card, A::Restore) && !applicable(&card, A::Trash));
    }
}
