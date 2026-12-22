//! Search and grounded chat share this scope. Reading or changing filters
//! never sends a request. Only search / ask submits the selected values.
use super::*;
use dj_studio::records::{Facets, Mode as Review, Op as R, Query};

pub(crate) struct Panel {
    fields: HashMap<&'static str, Entity<InputState>>,
    pub(super) lists: continuation::Lists,
    pub(super) folded: bool,
    pub(super) focal: Option<(i64, i64, String)>,
    pub(super) sequence: u64,
    pub(super) renaming_chat: Option<i64>,
    pub(super) expanded: bool,
    directory: bool,
    source: &'static str,
    agent: &'static str,
    claim: &'static str,
    implementation: &'static str,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let mut fields = HashMap::new();
        for (id, text) in [
            ("space", "空间"),
            ("category", "分类前缀，如 前端/React"),
            ("type", "类型标识，支持自定义"),
            ("tags", "标签，逗号分隔，需全部匹配"),
            ("project", "会话项目名，精确匹配"),
            ("from", "起始日 YYYY-MM-DD"),
            ("to", "截止日 YYYY-MM-DD"),
        ] {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder(text));
            cx.subscribe(&input, move |s, _, e: &InputEvent, cx| {
                if matches!(id, "space" | "category") && matches!(e, InputEvent::Change) {
                    s.desk.filters_panel.lists.facets[0].reset()
                }
                cx.notify()
            })
            .detach();
            fields.insert(id, input);
        }
        Self {
            fields,
            lists: Default::default(),
            folded: false,
            focal: None,
            sequence: 0,
            renaming_chat: None,
            expanded: false,
            directory: false,
            source: "",
            agent: "",
            claim: "",
            implementation: "",
        }
    }
    fn val(&self, id: &str, cx: &App) -> String {
        self.fields[id].read(cx).value().trim().to_string()
    }
    fn input(&self, id: &str) -> Div {
        div()
            .min_w(px(120.))
            .flex_1()
            .child(kit::input(&self.fields[id]).cleanable(true))
    }
    fn set(&self, id: &str, text: String, w: &mut Window, cx: &mut Ctx) {
        self.fields[id].update(cx, |f, cx| f.set_value(text, w, cx))
    }
    fn set_group(&mut self, group: &str, key: &'static str, w: &mut Window, cx: &mut Ctx) {
        if group == "type" || group == "space" {
            self.fields[group].update(cx, |f, cx| f.set_value(key.to_owned(), w, cx));
        } else {
            let field = match group {
                "source" => &mut self.source,
                "agent" => &mut self.agent,
                "claim" => &mut self.claim,
                _ => &mut self.implementation,
            };
            *field = key;
            if self.source != "agent" {
                self.agent = "";
                self.claim = "";
                self.implementation = "";
                self.fields["project"].update(cx, |f, cx| f.set_value(String::new(), w, cx));
            }
        }
        cx.notify()
    }
}

impl Desktop {
    fn scope_directory(&self, q: &Facets, cx: &mut Ctx) -> Div {
        let catalog = &self.desk.records;
        let open = self.desk.filters_panel.directory && catalog.query.mode == Review::Directory;
        let mut line = col().gap_1().flex_none().child(
            row()
                .flex_wrap()
                .gap_1()
                .child(small(
                    cx,
                    "scope-show-labels",
                    if open {
                        "收起目录与标签"
                    } else {
                        "选择目录与标签"
                    },
                    open,
                    move |s, _, cx| {
                        s.desk.filters_panel.directory = !open;
                        if !open {
                            let query = Query {
                                mode: Review::Directory,
                                ..Default::default()
                            };
                            s.request(Op::Records(Box::new(R::Browse(query))), None, cx)
                        } else {
                            cx.notify()
                        }
                    },
                ))
                .child(hint("仅列出可用发布版的分类和标签")),
        );
        if !q.space.is_empty() || !q.category.is_empty() {
            let mut crumbs = row().gap_1().flex_wrap().child(small(
                cx,
                "scope-root",
                "全部目录",
                false,
                |s, w, cx| {
                    let p = &s.desk.filters_panel;
                    p.set("space", String::new(), w, cx);
                    p.set("category", String::new(), w, cx);
                },
            ));
            let mut prefix = String::new();
            for (i, name) in std::iter::once(q.space.as_str())
                .chain(q.category.split('/'))
                .enumerate()
            {
                if name.is_empty() {
                    continue;
                }
                if i > 0 {
                    if !prefix.is_empty() {
                        prefix.push('/')
                    }
                    prefix.push_str(name);
                }
                let path = prefix.clone();
                crumbs = crumbs.child(hint("›")).child(small(
                    cx,
                    format!("scope-crumb-{i}"),
                    name.to_owned(),
                    q.category == path,
                    move |s, w, cx| s.desk.filters_panel.set("category", path.clone(), w, cx),
                ));
            }
            line = line.child(crumbs);
        }
        if !open {
            return line;
        }
        if catalog.categories.is_empty() {
            return line.child(hint("暂无可用发布版"));
        }
        let mut dirs = row().gap_1().flex_wrap().flex_none();
        let limits = &self.desk.filters_panel.lists.facets;
        let paths = catalog
            .categories
            .iter()
            .filter(|(path, _)| {
                let (root, cat) = path.split_once('/').unwrap_or((path.as_str(), ""));
                cat.is_empty()
                    || ((q.space.is_empty() || q.space == root)
                        && cat.contains(q.category.trim_matches('/')))
            })
            .collect::<Vec<_>>();
        for (index, (path, n)) in paths
            .iter()
            .copied()
            .take(limits[0].loaded(48, paths.len()))
            .enumerate()
        {
            let (root, cat) = path.split_once('/').unwrap_or((path.as_str(), ""));
            let (space, category) = (root.to_string(), cat.to_string());
            let active = q.space == space && q.category == category;
            dirs = dirs.child(small(
                cx,
                format!("scope-path-{index}"),
                format!("{}  {n}", short(path, 22)),
                active,
                move |s, w, cx| {
                    let p = &s.desk.filters_panel;
                    p.set(
                        "space",
                        if active { String::new() } else { space.clone() },
                        w,
                        cx,
                    );
                    p.set(
                        "category",
                        if active {
                            String::new()
                        } else {
                            category.clone()
                        },
                        w,
                        cx,
                    );
                },
            ))
        }
        line = line.child(dirs).children(limits[0].tail(
            cx,
            "scope-path-tail",
            48,
            paths.len(),
            |s| &mut s.desk.filters_panel.lists.facets[0],
        ));
        let mut tags = row().flex_none().flex_wrap().gap_1();
        for (i, (name, count)) in catalog
            .tags
            .iter()
            .take(limits[1].loaded(42, catalog.tags.len()))
            .enumerate()
        {
            let key = name.clone();
            let project = q.source == "agent" && key.starts_with("项目:");
            let active = if project {
                q.project == key.trim_start_matches("项目:")
            } else {
                q.tags.contains(&key.to_lowercase())
            };
            let label = if project {
                short(name, 24)
            } else {
                format!("#{} {count}", short(name, 16))
            };
            tags = tags.child(small(
                cx,
                format!("scope-tag-{i}"),
                label,
                active,
                move |s, w, cx| {
                    if project {
                        let value = if active {
                            String::new()
                        } else {
                            key.trim_start_matches("项目:").to_owned()
                        };
                        s.desk.filters_panel.set("project", value, w, cx);
                    } else {
                        let mut values = s.facets(cx).tags;
                        if active {
                            values.retain(|t| *t != key.to_lowercase())
                        } else {
                            values.push(key.clone())
                        }
                        s.desk.filters_panel.set("tags", values.join(", "), w, cx);
                    }
                },
            ))
        }
        for (i, t) in catalog
            .config
            .templates
            .iter()
            .filter(|t| !t.builtin())
            .enumerate()
        {
            let key = t.id.clone();
            let active = q.kind == key;
            tags = tags.child(small(
                cx,
                format!("scope-kind-{i}"),
                t.label.clone(),
                active,
                move |s, w, cx| {
                    s.desk.filters_panel.set(
                        "type",
                        if active { String::new() } else { key.clone() },
                        w,
                        cx,
                    )
                },
            ))
        }
        line.child(tags).children(limits[1].tail(
            cx,
            "scope-tag-tail",
            42,
            catalog.tags.len(),
            |s| &mut s.desk.filters_panel.lists.facets[1],
        ))
    }
    pub(crate) fn facets(&self, cx: &mut Ctx) -> Facets {
        let p = &self.desk.filters_panel;
        let from = super::records::start_of_day(&p.val("from", cx), false);
        let until = super::records::start_of_day(&p.val("to", cx), true);
        let invalid = from.is_err() || until.is_err();
        let from = from.unwrap_or_default();
        let until = until.unwrap_or_default();
        let mut tags = Vec::new();
        for s in p
            .val("tags", cx)
            .split([',', '，', '、'])
            .map(|t| t.trim().trim_start_matches('#').to_lowercase())
        {
            if !s.is_empty() && !tags.contains(&s) {
                tags.push(s)
            }
        }
        Facets {
            space: p.val("space", cx),
            category: p.val("category", cx),
            kind: p.val("type", cx).to_lowercase(),
            tags,
            from,
            until,
            invalid_dates: invalid || from.zip(until).is_some_and(|(a, b)| a >= b),
            source: p.source.into(),
            agent: p.agent.into(),
            claim: p.claim.into(),
            implementation: p.implementation.into(),
            project: if p.source == "agent" {
                p.val("project", cx)
            } else {
                String::new()
            },
        }
    }
    pub(crate) fn filters_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.filters_panel;
        let q = self.facets(cx);
        let active = !q.empty();
        let mut head = row()
            .gap_2()
            .flex_wrap()
            .flex_none()
            .w_full()
            .child(kit::tool(
                cx,
                "scope-expand",
                if p.expanded { "chevron-down" } else { "filter" },
                if p.expanded {
                    "收起筛选"
                } else if active {
                    "筛选范围（已设）"
                } else {
                    "筛选范围"
                },
                "展开或收起检索范围筛选",
                kit::ActionStyle::toggle(active || p.expanded),
                |s, _, cx| {
                    s.desk.filters_panel.expanded = !s.desk.filters_panel.expanded;
                    cx.notify()
                },
            ))
            .child(hint(if q.invalid_dates {
                "日期无效，请按 YYYY-MM-DD 填写起止日"
            } else {
                "仅使用可用发布版，检索或提问时生效"
            }));
        if active {
            head = head.child(ghost_tool(
                cx,
                "scope-reset",
                "refresh",
                "清空条件",
                "重置所有范围筛选",
                |s, w, cx| {
                    // Clearing a draft filter must not change the committed query
                    // used by continuation requests until the user submits it.
                    let mut fresh = Panel::new(w, cx);
                    let previous = &mut s.desk.filters_panel;
                    fresh.expanded = previous.expanded;
                    fresh.renaming_chat = previous.renaming_chat;
                    fresh.sequence = previous.sequence.wrapping_add(1);
                    fresh.lists = std::mem::take(&mut previous.lists);
                    for batch in &mut fresh.lists.facets {
                        batch.reset();
                    }
                    *previous = fresh;
                    cx.notify()
                },
            ))
        }
        let mut out = col().flex_none().w_full().gap(kit::space(0.75)).child(head);
        if !p.expanded {
            return out;
        }
        let types: Vec<(String, String)> = vec![
            ("".into(), "全部类型".into()),
            ("problem".into(), "问题解决".into()),
            ("knowledge".into(), "知识笔记".into()),
            ("reference".into(), "参考资料".into()),
            ("journal".into(), "日志总结".into()),
            ("idea".into(), "想法待办".into()),
        ]
        .into_iter()
        .chain(
            self.desk
                .records
                .config
                .templates
                .iter()
                .filter(|t| !t.builtin())
                .map(|t| (t.id.clone(), t.label.clone())),
        )
        .collect();
        let current_type = p.val("type", cx);
        let type_idx = types.iter().position(|(k, _)| *k == current_type);
        let type_label = type_idx
            .map(|i| types[i].1.clone())
            .unwrap_or_else(|| format!("类型：{current_type}"));
        let type_keys: Vec<String> = types.iter().map(|(k, _)| k.clone()).collect();
        let type_names: Vec<String> = types.into_iter().map(|(_, v)| v).collect();

        const SOURCES: &[(&str, &str)] = &[
            ("", "全部来源"),
            ("manual", "手动"),
            ("clipboard", "剪贴板"),
            ("screenshot", "截图"),
            ("file", "文件"),
            ("workspace", "工作区"),
            ("mcp", "MCP"),
            ("jira", "Jira"),
            ("confluence", "Confluence"),
            ("agent", "AI 会话"),
        ];
        let src_idx = SOURCES.iter().position(|(k, _)| *k == p.source);
        let src_label = src_idx.map(|i| SOURCES[i].1).unwrap_or("全部来源");

        let mut area = filter_panel()
            .child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(p.input("space"))
                    .child(p.input("category"))
                    .child(select(
                        cx,
                        "scope-type-select",
                        type_label,
                        type_names,
                        type_idx,
                        move |s, i, w, cx| {
                            if let Some(key) = type_keys.get(i) {
                                s.desk.filters_panel.set("type", key.clone(), w, cx);
                                cx.notify();
                            }
                        },
                    ))
                    .child(select(
                        cx,
                        "scope-source-select",
                        src_label,
                        SOURCES.iter().map(|(_, v)| *v),
                        src_idx,
                        |s, i, w, cx| {
                            if let Some(&(key, _)) = SOURCES.get(i) {
                                s.desk.filters_panel.set_group("source", key, w, cx);
                            }
                        },
                    )),
            )
            .child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(p.input("tags"))
                    .child(p.input("from"))
                    .child(p.input("to")),
            );
        if p.source == "agent" {
            const AGENTS: &[(&str, &str)] = &[
                ("", "全部会话来源"),
                ("codex", "Codex"),
                ("chatgpt", "ChatGPT"),
                ("claude-code", "Claude Code"),
                ("zcode", "ZCode"),
                ("antigravity", "Antigravity"),
            ];
            const CLAIMS: &[(&str, &str)] = &[
                ("", "全部结论类型"),
                ("decision", "用户决策"),
                ("fact", "观察事实"),
                ("proposal", "设计方案"),
                ("experience", "实践经验"),
            ];
            const STATUSES: &[(&str, &str)] = &[
                ("", "全部实施状态"),
                ("planned", "计划实施"),
                ("implemented", "已实施"),
                ("unknown", "实施待核实"),
            ];
            let a_idx = AGENTS.iter().position(|(k, _)| *k == p.agent);
            let c_idx = CLAIMS.iter().position(|(k, _)| *k == p.claim);
            let s_idx = STATUSES.iter().position(|(k, _)| *k == p.implementation);
            area = area.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(select(
                        cx,
                        "scope-agent-select",
                        a_idx.map(|i| AGENTS[i].1).unwrap_or("全部会话来源"),
                        AGENTS.iter().map(|(_, v)| *v),
                        a_idx,
                        |s, i, w, cx| {
                            if let Some(&(key, _)) = AGENTS.get(i) {
                                s.desk.filters_panel.set_group("agent", key, w, cx);
                            }
                        },
                    ))
                    .child(p.input("project"))
                    .child(select(
                        cx,
                        "scope-claim-select",
                        c_idx.map(|i| CLAIMS[i].1).unwrap_or("全部结论类型"),
                        CLAIMS.iter().map(|(_, v)| *v),
                        c_idx,
                        |s, i, w, cx| {
                            if let Some(&(key, _)) = CLAIMS.get(i) {
                                s.desk.filters_panel.set_group("claim", key, w, cx);
                            }
                        },
                    ))
                    .child(select(
                        cx,
                        "scope-status-select",
                        s_idx.map(|i| STATUSES[i].1).unwrap_or("全部实施状态"),
                        STATUSES.iter().map(|(_, v)| *v),
                        s_idx,
                        |s, i, w, cx| {
                            if let Some(&(key, _)) = STATUSES.get(i) {
                                s.desk.filters_panel.set_group("status", key, w, cx);
                            }
                        },
                    )),
            );
        }
        area = area
            .child(self.scope_directory(&q, cx))
            .child(card_divider())
            .child(
                row()
                    .gap_2()
                    .flex_none()
                    .flex_wrap()
                    .w_full()
                    .justify_between()
                    .child(hint(
                        "会话按证据发生日期筛选，其他资料按更新日期，包含首尾两天。",
                    ))
                    .child(
                        row()
                            .flex_wrap()
                            .gap_1()
                            .child(hint("本地复核："))
                            .child(small(
                                cx,
                                "scope-private",
                                "私密资料",
                                false,
                                |s, _, cx| s.scope_owner(Review::All, cx),
                            ))
                            .child(small(
                                cx,
                                "scope-history",
                                "历史版本",
                                false,
                                |s, _, cx| s.scope_owner(Review::History, cx),
                            ))
                            .child(small(
                                cx,
                                "scope-missing",
                                "远程缺失",
                                false,
                                |s, _, cx| s.scope_owner(Review::Missing, cx),
                            ))
                            .child(small(
                                cx,
                                "scope-invalid",
                                "元数据异常",
                                false,
                                |s, _, cx| s.scope_owner(Review::Invalid, cx),
                            )),
                    ),
            );
        out = out.child(area);
        out
    }
    fn scope_owner(&mut self, mode: Review, cx: &mut Ctx) {
        let op = R::Browse(Query {
            mode,
            filter: if mode == Review::All {
                Filter::Private
            } else {
                Filter::All
            },
            ..Default::default()
        });
        self.request(Op::Records(Box::new(op)), Some(Page::Records), cx)
    }
}

use gpui::component::scroll::ScrollableElement as _;
