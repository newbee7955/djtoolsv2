use super::*;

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
        let mut nav = rail()
            .id("r-rail")
            .overflow_y_scrollbar()
            .w(px(218.))
            .px_3()
            .gap_1();
        if self.desk.page == Page::Records {
            for (i, (mode, name)) in [
                (Scope::All, "全部资料"),
                (Scope::Pending, "待 AI 归类"),
                (Scope::Recent, "最近收录 · 100 篇"),
                (Scope::Duplicates, "同名或相同正文"),
                (Scope::Conflicts, "待处理冲突"),
                (Scope::History, "历史与被取代资料"),
                (Scope::Missing, "远程来源缺失"),
                (Scope::Invalid, "元数据异常"),
            ]
            .into_iter()
            .enumerate()
            {
                nav = nav.child(side(
                    cx,
                    format!("r-mode-{i}"),
                    name,
                    query.mode == mode,
                    move |s, _, cx| s.record_mode(mode, cx),
                ))
            }
            nav = nav.child(hint("状态").mt_2());
            let mut status = row().gap_1().flex_wrap().flex_none();
            for (i, (f, name)) in [
                (Filter::All, "全部"),
                (Filter::Review, "待审"),
                (Filter::Draft, "草稿"),
                (Filter::Published, "发布"),
                (Filter::Paused, "暂停"),
                (Filter::Private, "私密"),
                (Filter::Favorite, "收藏"),
                (Filter::Archived, "归档"),
                (Filter::Trash, "回收站"),
            ]
            .into_iter()
            .enumerate()
            {
                status = status.child(small(
                    cx,
                    format!("r-status-{i}"),
                    name,
                    query.filter == f,
                    move |s, _, cx| {
                        let mut q = s.desk.records.query.clone();
                        q.filter = if q.filter == f { Filter::All } else { f };
                        if q.filter == Filter::Private {
                            q.public_only = false;
                        }
                        if matches!(q.mode, Scope::Topic(_) | Scope::Similar(_)) {
                            q.mode = Scope::All;
                        }
                        s.record_query(q, cx)
                    },
                ));
            }
            nav = nav.child(status);
        }
        let filter = &p.tag_filter;
        nav = nav
            .child(hint("空间与分类").mt_2())
            .child(div().flex_none().child(p.input("quick")));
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
            let mut line = row().flex_none().gap_0().pl(px(7. * depth.min(6) as f32));
            let private = v.config.spaces.get(cat) == Some(&true);
            let has_children = v
                .categories
                .get(i + 1)
                .is_some_and(|(k, _)| k.strip_prefix(cat).is_some_and(|s| s.starts_with('/')));
            if has_children {
                let key = cat.clone();
                line = line.child(small(
                    cx,
                    format!("r-fold-{i}"),
                    if folded { "▸" } else { "▾" },
                    false,
                    move |s, _, cx| {
                        s.desk.filters_panel.lists.rail[0].reset();
                        if !s.desk.records_panel.folded.remove(&key) {
                            s.desk.records_panel.folded.insert(key.clone());
                        }
                        cx.notify()
                    },
                ));
            }
            let display = format!(
                "{}{}  {count}",
                if private { "私 · " } else { "" },
                short(name, if depth > 1 || has_children { 5 } else { 7 })
            );
            let value = cat.clone();
            line = line.child(small(
                cx,
                format!("r-cat-{i}"),
                display,
                query.category == *cat,
                move |s, _, cx| {
                    let mut q = s.desk.records.query.clone();
                    toggle(&mut q.category, &value);
                    s.record_query(q, cx)
                },
            ));
            if depth > 0 && self.desk.page == Page::Records {
                let key = cat.clone();
                let n = *count;
                line = line.child(small(
                    cx,
                    format!("r-rename-cat-{i}"),
                    "改",
                    false,
                    move |s, w, cx| {
                        s.desk.records_panel.rename = Some((true, key.clone(), n));
                        s.desk.records_panel.set("target", "", w, cx);
                        cx.notify()
                    },
                ));
            }
            nav = nav.child(line);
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
            nav = nav.child(hint(format!("{heading} · {}", group.len())).mt_2());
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
                } else {
                    key.clone()
                };
                let mut line = row().gap_1().flex_none().child(small(
                    cx,
                    format!("r-group-{i}-{j}"),
                    format!(
                        "{}{}  {n}",
                        if i == 2 { "#" } else { "" },
                        short(&text, if i == 2 { 7 } else { 10 })
                    ),
                    selected,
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
                ));
                if i == 2 && self.desk.page == Page::Records {
                    let tag = value.clone();
                    let count = *n;
                    line = line.child(small(
                        cx,
                        format!("r-tag-edit-{j}"),
                        "改",
                        false,
                        move |s, w, cx| {
                            s.desk.records_panel.rename = Some((false, tag.clone(), count));
                            s.desk.records_panel.set("target", "", w, cx);
                            cx.notify()
                        },
                    ))
                }
                nav = nav.child(line)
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
        let mut search = col().gap_2().flex_none().child(
            row()
                .flex_wrap()
                .child(div().flex_1().min_w(px(150.)).child(p.input("q")))
                .child(btn(cx, "r-find", "筛选", true, |s, _, cx| {
                    s.record_filter(cx)
                }))
                .child(small(
                    cx,
                    "r-dates",
                    "日期",
                    p.date_filter || q.from.is_some() || q.until.is_some(),
                    |s, _, cx| {
                        s.desk.records_panel.date_filter = !s.desk.records_panel.date_filter;
                        cx.notify()
                    },
                ))
                .child(small(
                    cx,
                    "r-privacy",
                    "排除私密",
                    q.public_only,
                    |s, _, cx| {
                        let mut q = s.desk.records.query.clone();
                        q.public_only = !q.public_only;
                        if q.public_only && q.filter == Filter::Private {
                            q.filter = Filter::All;
                        }
                        s.record_query(q, cx)
                    },
                ))
                .child(small(cx, "r-reset", "重置", false, |s, w, cx| {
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
                })),
        );
        if p.date_filter {
            search = search.child(
                row()
                    .child(div().flex_1().child(p.input("start")))
                    .child(hint("至"))
                    .child(div().flex_1().child(p.input("end")))
                    .child(small(
                        cx,
                        "r-date-go",
                        "按日期筛选",
                        true,
                        |s, _, cx| s.record_filter(cx),
                    )),
            )
        }
        let mut list = vec![];
        if !q.category.is_empty() {
            list.push(q.category.clone())
        }
        if !q.source.is_empty() {
            list.push(q.source.clone())
        }
        if !q.kind.is_empty() {
            list.push(q.kind.clone())
        }
        if !q.tag.is_empty() {
            list.push(format!("#{}", q.tag))
        }
        if let Some(start) = q.from {
            list.push(format!("从 {}", day(start)))
        }
        if let Some(end) = q.until {
            list.push(format!("至 {}", day(end - 1)))
        }
        if !list.is_empty() {
            search = search.child(hint(short(&list.join("   /   "), 76)).line_clamp(1))
        }
        search
    }
    pub(super) fn record_rename(&self, cat: bool, from: &str, count: usize, cx: &mut Ctx) -> Div {
        let name = from.to_string();
        col().gap_2().flex_none().p_3().rounded(kit::radius()).bg(rgb(kit::tokens().selected))
            .child(label(format!("整理{}「{}」 · {} 篇    填入已有名称可合并",if cat{"分类"}else{"标签"},short(from,40),count)))
            .child(row().child(div().flex_1().child(self.desk.records_panel.input("target")))
                .child(btn(cx,"r-rename-confirm","应用",true,move|s,_,cx|{
                    let value=s.desk.records_panel.val("target",cx);
                    let target=if cat{
                        let root=name.split('/').next().unwrap_or_default();
                        if value.is_empty(){format!("{root} 根目录")}else{format!("{root}/{value}")}
                    }else if value.is_empty(){"移除该标签".to_string()}else{format!("#{value}")};
                    let edit=if cat{Edit::Rename(name.clone(),value)}else{Edit::Retag(name.clone(),value)};
                    let msg=format!("将「{name}」整理为「{target}」？\n\n范围为全部活动资料，涉及约 {count} 篇，包含子分类。创建新修订送审，保留已发布版本。");
                    s.record_confirm(vec![],edit,msg,cx);
                }))
                .child(small(cx,"r-rename-cancel","取消",false,|s,_,cx|{s.desk.records_panel.rename=None;cx.notify()})))
            .child(hint(if cat{"填写空间内的相对路径，如 前端/框架。留空移回空间根目录。"}else{"填写新标签，留空将从所有活动资料中移除当前标签。"}))
    }
}

use gpui::component::scroll::ScrollableElement as _;
