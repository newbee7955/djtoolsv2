use super::*;

pub(super) fn localized_filter_value(templates: &[Template], raw: &str) -> String {
    if let Some(t) = templates.iter().find(|t| t.id == raw) {
        return t.label.clone();
    }
    match raw {
        "knowledge" => "知识笔记",
        "problem" => "问题解决",
        "reference" => "参考资料",
        "journal" => "日志总结",
        "idea" => "想法待办",
        "decision" => "用户决策",
        "implemented" => "已实施",
        "agent" => "AI 会话",
        "claude-code" => "Claude Code",
        "codex" => "Codex",
        "gemini" => "Gemini",
        "chatgpt" => "ChatGPT",
        "jira" => "Jira",
        "confluence" => "Confluence",
        other => return other.to_owned(),
    }
    .to_owned()
}

fn quick_date_range(preset: usize) -> (String, String) {
    use chrono::Datelike;
    let today = chrono::Local::now().date_naive();
    let start = match preset {
        0 => today - chrono::Duration::days(6),
        1 => today - chrono::Duration::days(29),
        _ => chrono::NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today),
    };
    (
        start.format("%Y-%m-%d").to_string(),
        today.format("%Y-%m-%d").to_string(),
    )
}

fn toggle(value: &mut String, selected: &str) {
    if value == selected {
        value.clear()
    } else {
        *value = selected.to_owned()
    }
}
impl Desktop {
    pub(super) fn record_rail(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.records;
        let p = &self.desk.records_panel;
        let query = &v.query;
        let t = kit::tokens();
        let rail_w = if p.compact { 196. } else { 232. };
        let rail_min = if p.compact { 180. } else { 232. };
        let mut nav = col()
            .id("r-rail")
            .overflow_y_scrollbar()
            .w(px(rail_w))
            .min_w(px(rail_min))
            .flex_none()
            .px_2()
            .py_3()
            .gap(px(2.))
            .bg(rgb(t.sidebar))
            .border_r_1()
            .border_color(rgb(t.border_subtle()));
        if self.desk.page == Page::Records {
            for (i, (mode, name)) in [
                (Scope::All, "全部资料"),
                (Scope::Pending, "待 AI 归类"),
                (Scope::Recent, "最近收录 · 100 篇"),
            ]
            .into_iter()
            .enumerate()
            {
                nav = nav.child(rail_item(
                    cx,
                    format!("r-mode-{i}"),
                    name,
                    None,
                    query.mode == mode,
                    0.,
                    move |s, _, cx| s.record_mode(mode, cx),
                ));
            }
            let maintenance = [
                (Scope::Duplicates, "同名或相同正文"),
                (Scope::Conflicts, "待处理冲突"),
                (Scope::History, "历史与被取代资料"),
                (Scope::Missing, "远程来源缺失"),
                (Scope::Invalid, "元数据异常"),
            ];
            let maint_active = maintenance.iter().any(|(m, _)| query.mode == *m);
            let expanded = p.show_maintenance || maint_active;
            nav = nav.child(rail_toggle(
                cx,
                "r-maint-toggle",
                "排查与维护",
                expanded,
                |s, _, cx| {
                    s.desk.records_panel.show_maintenance = !s.desk.records_panel.show_maintenance;
                    cx.notify();
                },
            ));
            if expanded {
                for (i, (mode, name)) in maintenance.into_iter().enumerate() {
                    nav = nav.child(rail_item(
                        cx,
                        format!("r-mode-{}", i + 3),
                        name,
                        None,
                        query.mode == mode,
                        8.,
                        move |s, _, cx| s.record_mode(mode, cx),
                    ));
                }
            }
            const STATUSES: &[(Filter, &str)] = &[
                (Filter::All, "全部状态"),
                (Filter::Review, "待审核"),
                (Filter::Draft, "草稿"),
                (Filter::Published, "已发布"),
                (Filter::Paused, "已暂停"),
                (Filter::Private, "私密"),
                (Filter::Favorite, "我的收藏"),
                (Filter::Archived, "归档"),
                (Filter::Trash, "回收站"),
            ];
            let st_idx = STATUSES.iter().position(|(f, _)| *f == query.filter);
            let st_label = st_idx.map(|i| STATUSES[i].1).unwrap_or("全部状态");
            nav = nav
                .child(rail_section("状态"))
                .child(div().flex_none().px_1().pb_1().child(select(
                    cx,
                    "r-status-select",
                    st_label,
                    STATUSES.iter().map(|(_, name)| *name),
                    st_idx,
                    |s, i, _, cx| {
                        if let Some(&(f, _)) = STATUSES.get(i) {
                            let mut q = s.desk.records.query.clone();
                            q.filter = f;
                            if q.filter == Filter::Private {
                                q.public_only = false;
                            }
                            if matches!(q.mode, Scope::Topic(_) | Scope::Similar(_)) {
                                q.mode = Scope::All;
                            }
                            s.record_query(q, cx);
                        }
                    },
                )));
        }
        let filter = &p.tag_filter;
        nav = nav.child(rail_section("过滤目录/标签")).child(
            div()
                .flex_none()
                .px_1()
                .pb_1()
                .child(kit::search(&p.fields["quick"])),
        );
        let mut hidden: Option<&str> = None;
        let limits = &self.desk.filters_panel.lists.rail;
        let mut paths = Vec::new();
        for (i, (cat, count)) in v.categories.iter().enumerate() {
            if !filter.is_empty() && !cat.to_lowercase().contains(filter) {
                continue;
            }
            if let Some(prefix) = hidden {
                if cat.strip_prefix(prefix).is_some_and(|s| s.starts_with('/')) {
                    continue;
                }
                hidden = None;
            }
            let folded = p.folded.contains(cat);
            if folded && filter.is_empty() {
                hidden = Some(cat)
            }
            paths.push((i, cat, count, folded));
        }
        for (i, cat, count, folded) in paths
            .iter()
            .copied()
            .take(limits[0].loaded(40, paths.len()))
        {
            let depth = cat.matches('/').count();
            let name = cat.rsplit('/').next().unwrap_or(cat);
            let private = v.config.spaces.get(cat) == Some(&true);
            let active = query.category == *cat;
            let has_children = v
                .categories
                .get(i + 1)
                .is_some_and(|(k, _)| k.strip_prefix(cat).is_some_and(|s| s.starts_with('/')));
            let display = format!("{}{}", if private { "私 · " } else { "" }, name);
            let value = cat.clone();
            let mut line = row()
                .id(format!("r-cat-row-{i}"))
                .flex_none()
                .w_full()
                .items_center()
                .gap_0()
                .pl(px(10. * depth.min(5) as f32));
            if has_children {
                let key = cat.clone();
                line = line.child(
                    row()
                        .id(format!("r-fold-{i}"))
                        .flex_none()
                        .size(px(20.))
                        .justify_center()
                        .rounded(kit::radius())
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(t.hover)))
                        .child(kit::glyph(
                            if folded {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            },
                            t.muted,
                            12.,
                        ))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            if !s.busy {
                                s.desk.filters_panel.lists.rail[0].reset();
                                if !s.desk.records_panel.folded.remove(&key) {
                                    s.desk.records_panel.folded.insert(key.clone());
                                }
                                cx.notify();
                            }
                        })),
                );
            }
            let item = rail_item(
                cx,
                format!("r-cat-{i}"),
                display,
                Some(*count),
                active,
                if has_children { 0. } else { 4. },
                move |s, _, cx| {
                    let mut q = s.desk.records.query.clone();
                    toggle(&mut q.category, &value);
                    s.record_query(q, cx)
                },
            );
            line = line.child(div().flex_1().min_w_0().child(item));
            if depth > 0 && self.desk.page == Page::Records {
                let owner = cx.weak_entity();
                let key = cat.clone();
                let n = *count;
                let wrapped = kit::row_actions(
                    line,
                    format!("r-cat-more-{i}"),
                    "分类操作",
                    move |menu, _, _| {
                        let owner = owner.clone();
                        let key = key.clone();
                        menu.item(kit::menu_item(
                            "重命名 / 合并分类",
                            move |_, w, cx| {
                                let _ = owner.update(cx, |s, cx| {
                                    if !s.busy {
                                        s.desk.records_panel.rename = Some((true, key.clone(), n));
                                        s.desk.records_panel.set("target", "", w, cx);
                                        cx.notify();
                                    }
                                });
                            },
                        ))
                    },
                );
                nav = nav.child(wrapped);
            } else {
                nav = nav.child(line);
            }
        }
        nav = nav.children(limits[0].tail(cx, "r-path-tail", 40, paths.len(), |s| {
            &mut s.desk.filters_panel.lists.rail[0]
        }));
        for (i, (heading, group)) in [
            ("来源", &v.sources),
            ("条目类型", &v.types),
            ("标签", &v.tags),
        ]
        .into_iter()
        .enumerate()
        {
            let expanded = !p.collapsed_groups[i];
            nav = nav.child(rail_toggle(
                cx,
                format!("r-group-toggle-{i}"),
                format!("{heading} · {}", group.len()),
                expanded,
                move |s, _, cx| {
                    s.desk.records_panel.collapsed_groups[i] =
                        !s.desk.records_panel.collapsed_groups[i];
                    cx.notify();
                },
            ));
            if !expanded {
                continue;
            }
            let filtered = group
                .iter()
                .filter(|(name, _)| {
                    i != 2 || filter.is_empty() || name.to_lowercase().contains(filter)
                })
                .collect::<Vec<_>>();
            let batch = &limits[i + 1];
            for (j, (value, n)) in filtered
                .iter()
                .copied()
                .take(batch.loaded(40, filtered.len()))
                .enumerate()
            {
                let key = value.clone();
                let selected = match i {
                    0 => &query.source,
                    1 => &query.kind,
                    _ => &query.tag,
                } == value;
                let text = if i == 1 {
                    v.config
                        .templates
                        .iter()
                        .find(|t| t.id == *value)
                        .map(|t| {
                            format!("{}{}", t.label, if t.builtin() { "" } else { " · 自定义" })
                        })
                        .unwrap_or_else(|| key.clone())
                } else if i == 2 {
                    format!("#{key}")
                } else {
                    key.clone()
                };
                let item = rail_item(
                    cx,
                    format!("r-group-{i}-{j}"),
                    text,
                    Some(*n),
                    selected,
                    4.,
                    move |s, _, cx| {
                        let mut q = s.desk.records.query.clone();
                        let target = match i {
                            0 => &mut q.source,
                            1 => &mut q.kind,
                            _ => &mut q.tag,
                        };
                        toggle(target, &key);
                        s.record_query(q, cx);
                    },
                );
                if i == 2 && self.desk.page == Page::Records {
                    let owner = cx.weak_entity();
                    let tag = value.clone();
                    let count = *n;
                    let line = row()
                        .id(format!("r-tag-row-{j}"))
                        .flex_none()
                        .w_full()
                        .items_center()
                        .child(div().flex_1().min_w_0().child(item));
                    nav = nav.child(kit::row_actions(
                        line,
                        format!("r-tag-more-{j}"),
                        "标签操作",
                        move |menu, _, _| {
                            let owner = owner.clone();
                            let tag = tag.clone();
                            menu.item(kit::menu_item(
                                "重命名 / 移除标签",
                                move |_, w, cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        if !s.busy {
                                            s.desk.records_panel.rename =
                                                Some((false, tag.clone(), count));
                                            s.desk.records_panel.set("target", "", w, cx);
                                            cx.notify();
                                        }
                                    });
                                },
                            ))
                        },
                    ));
                } else {
                    nav = nav.child(item);
                }
            }
            nav = nav.children(batch.tail(
                cx,
                ["r-sources-tail", "r-kinds-tail", "r-tags-tail"][i],
                40,
                filtered.len(),
                move |s| &mut s.desk.filters_panel.lists.rail[i + 1],
            ));
        }
        nav
    }
    pub(super) fn record_search(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.records_panel;
        let q = &self.desk.records.query;
        let dates_active = p.date_filter || q.from.is_some() || q.until.is_some();
        let mut search = col().gap_2().flex_none().w_full().child(
            row()
                .flex_wrap()
                .w_full()
                .gap_2()
                .child(
                    div()
                        .flex_1()
                        .min_w(px(160.))
                        .child(kit::search(&p.fields["q"])),
                )
                .child(btn(cx, "r-find", "筛选", false, |s, _, cx| {
                    s.record_filter(cx)
                }))
                .child(kit::tool(
                    cx,
                    "r-dates",
                    "clock",
                    "日期",
                    "按起止日期筛选",
                    kit::ActionStyle::toggle(dates_active),
                    |s, _, cx| {
                        s.desk.records_panel.date_filter = !s.desk.records_panel.date_filter;
                        cx.notify()
                    },
                ))
                .child(checkbox(
                    cx,
                    "r-privacy",
                    "排除私密",
                    q.public_only,
                    false,
                    |s, next, _, cx| {
                        let mut q = s.desk.records.query.clone();
                        q.public_only = next;
                        if q.public_only && q.filter == Filter::Private {
                            q.filter = Filter::All;
                        }
                        s.record_query(q, cx)
                    },
                ))
                .child(ghost_tool(
                    cx,
                    "r-reset",
                    "refresh",
                    "重置",
                    "清空全部筛选条件",
                    |s, w, cx| {
                        s.desk.records_panel.date_filter = false;
                        s.desk.records_panel.set("quick", "", w, cx);
                        let mode = if s.desk.page == Page::Timeline {
                            Scope::Timeline
                        } else {
                            Scope::All
                        };
                        s.record_query(
                            Query {
                                mode,
                                ..Default::default()
                            },
                            cx,
                        );
                    },
                )),
        );
        if p.date_filter {
            search = search.child(
                row()
                    .w_full()
                    .flex_wrap()
                    .gap_2()
                    .child(div().flex_1().min_w(px(130.)).child(p.input("start")))
                    .child(hint("至"))
                    .child(div().flex_1().min_w(px(130.)).child(p.input("end")))
                    .children((0..3).map(|idx| {
                        let label = ["近7天", "近30天", "本月"][idx];
                        small(cx, format!("r-date-preset-{idx}"), label, false, move |s, w, cx| {
                            let (from, to) = quick_date_range(idx);
                            s.desk.records_panel.set("start", &from, w, cx);
                            s.desk.records_panel.set("end", &to, w, cx);
                            s.record_filter(cx);
                        })
                    })),
            );
        }
        let mut pills = Vec::new();
        if q.filter != Filter::All {
            let label = match q.filter {
                Filter::Review => "待审核",
                Filter::Draft => "草稿",
                Filter::Published => "已发布",
                Filter::Paused => "已暂停",
                Filter::Private => "私密",
                Filter::Favorite => "我的收藏",
                Filter::Archived => "归档",
                Filter::Trash => "回收站",
                Filter::Search => "检索",
                Filter::All => "全部",
            };
            pills.push(format!("状态：{label}"));
        }
        if !q.category.is_empty() {
            pills.push(format!("分类：{}", q.category));
        }
        if !q.source.is_empty() {
            pills.push(format!(
                "来源：{}",
                localized_filter_value(&self.desk.records.config.templates, &q.source)
            ));
        }
        if !q.kind.is_empty() {
            pills.push(format!(
                "类型：{}",
                localized_filter_value(&self.desk.records.config.templates, &q.kind)
            ));
        }
        if !q.tag.is_empty() {
            pills.push(format!("#{}", q.tag));
        }
        if let Some(start) = q.from {
            pills.push(format!("从 {}", day(start)));
        }
        if let Some(end) = q.until {
            pills.push(format!("至 {}", day(end - 1)));
        }
        if !pills.is_empty() {
            let mut bar = row().flex_wrap().gap_1().w_full();
            for pill in pills {
                bar = bar.child(badge_tone(pill, BadgeTone::Neutral));
            }
            search = search.child(bar);
        }
        search
    }
    pub(super) fn record_rename(&self, cat: bool, from: &str, count: usize, cx: &mut Ctx) -> Div {
        let name = from.to_string();
        filter_panel()
            .child(
                row().justify_between().child(
                    div().font_weight(FontWeight::MEDIUM).child(format!(
                        "整理{}「{}」（{count} 篇，填入已有名称可合并）",
                        if cat { "分类" } else { "标签" },
                        short(from, 40),
                    )),
                ),
            )
            .child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(self.desk.records_panel.input("target")),
                    )
                    .child(btn(cx, "r-rename-confirm", "应用", true, move |s, _, cx| {
                        let value = s.desk.records_panel.val("target", cx);
                        let target = if cat {
                            let root = name.split('/').next().unwrap_or_default();
                            if value.is_empty() {
                                format!("{root} 根目录")
                            } else {
                                format!("{root}/{value}")
                            }
                        } else if value.is_empty() {
                            "移除该标签".to_string()
                        } else {
                            format!("#{value}")
                        };
                        let edit = if cat {
                            Edit::Rename(name.clone(), value)
                        } else {
                            Edit::Retag(name.clone(), value)
                        };
                        let msg = format!("将「{name}」整理为「{target}」？\n\n范围为全部活动资料，涉及约 {count} 篇，包含子分类。创建新修订送审，保留已发布版本。");
                        s.record_confirm(vec![], edit, msg, cx);
                    }))
                    .child(btn(cx, "r-rename-cancel", "取消", false, |s, _, cx| {
                        s.desk.records_panel.rename = None;
                        cx.notify()
                    })),
            )
            .child(hint(if cat {
                "填写空间内的相对路径，如 前端/框架。留空移回空间根目录。"
            } else {
                "填写新标签，留空将从所有活动资料中移除当前标签。"
            }))
    }
}

use gpui::component::scroll::ScrollableElement as _;
