//! Separate draft filter scopes for Search and Grounded Chat. Reading or
//! changing filters never sends a request; only search / ask submits them.
use super::*;
use chrono::Datelike as _;
use dj_studio::records::{Facets, Mode as Review, Op as R, Query, Template};

pub(super) const SOURCES: &[(&str, &str)] = &[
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
pub(super) const AGENTS: &[(&str, &str)] = &[
    ("", "全部会话来源"),
    ("codex", "Codex"),
    ("chatgpt", "ChatGPT"),
    ("claude-code", "Claude Code"),
    ("zcode", "ZCode"),
    ("antigravity", "Antigravity"),
];
pub(super) const CLAIMS: &[(&str, &str)] = &[
    ("", "全部结论类型"),
    ("decision", "用户决策"),
    ("fact", "观察事实"),
    ("proposal", "设计方案"),
    ("experience", "实践经验"),
];
pub(super) const STATUSES: &[(&str, &str)] = &[
    ("", "全部实施状态"),
    ("planned", "计划实施"),
    ("implemented", "已实施"),
    ("unknown", "实施待核实"),
];

pub(super) fn source_label(key: &str) -> &str {
    SOURCES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
        .unwrap_or(key)
}
pub(super) fn agent_label(key: &str) -> &str {
    AGENTS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
        .unwrap_or(key)
}
pub(super) fn claim_label(key: &str) -> &str {
    CLAIMS
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
        .unwrap_or(key)
}
pub(super) fn status_label(key: &str) -> &str {
    STATUSES
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| *v)
        .unwrap_or(key)
}
pub(super) fn kind_label<'a>(key: &'a str, templates: &'a [Template]) -> &'a str {
    match key {
        "problem" => "问题解决",
        "knowledge" => "知识笔记",
        "reference" => "参考资料",
        "journal" => "日志总结",
        "idea" => "想法待办",
        _ => templates
            .iter()
            .find(|t| t.id == key)
            .map(|t| t.label.as_str())
            .unwrap_or(key),
    }
}

pub(super) fn localized_facet_parts(f: &Facets, templates: &[Template]) -> Vec<String> {
    let mut parts = Vec::new();
    if !f.space.is_empty() {
        parts.push(f.space.clone());
    }
    if !f.category.is_empty() {
        parts.push(f.category.clone());
    }
    if !f.source.is_empty() {
        parts.push(source_label(&f.source).to_owned());
    }
    if !f.kind.is_empty() {
        parts.push(kind_label(&f.kind, templates).to_owned());
    }
    if !f.agent.is_empty() {
        parts.push(agent_label(&f.agent).to_owned());
    }
    if !f.project.is_empty() {
        parts.push(f.project.clone());
    }
    if !f.claim.is_empty() {
        parts.push(claim_label(&f.claim).to_owned());
    }
    if !f.implementation.is_empty() {
        parts.push(status_label(&f.implementation).to_owned());
    }
    parts.extend(f.tags.iter().map(|t| format!("#{t}")));
    if let Some(from) = f.from {
        parts.push(format!("从 {}", date_day(from)));
    }
    if let Some(to) = f.until {
        parts.push(format!("至 {}", date_day(to.saturating_sub(1))));
    }
    parts
}

fn date_day(n: i64) -> String {
    chrono::DateTime::from_timestamp(n, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}

#[derive(Clone, Copy)]
enum DatePreset {
    Last7Days,
    Last30Days,
    ThisMonth,
}

impl DatePreset {
    fn range(self) -> (String, String) {
        let today = chrono::Local::now().date_naive();
        let start = match self {
            Self::Last7Days => today - chrono::Duration::days(6),
            Self::Last30Days => today - chrono::Duration::days(29),
            Self::ThisMonth => chrono::NaiveDate::from_ymd_opt(today.year(), today.month(), 1)
                .unwrap_or(today),
        };
        (
            start.format("%Y-%m-%d").to_string(),
            today.format("%Y-%m-%d").to_string(),
        )
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct QaTrust {
    pub(super) selection: Option<String>,
    pub(super) chat_endpoint: Option<String>,
    pub(super) vectors: Option<String>,
    pub(super) vector_endpoint: Option<String>,
    pub(super) private: bool,
}

pub(super) struct ScopeDraft {
    fields: HashMap<&'static str, Entity<InputState>>,
    pub(super) expanded: bool,
    directory: bool,
    source: &'static str,
    agent: &'static str,
    claim: &'static str,
    implementation: &'static str,
}

impl ScopeDraft {
    fn new(is_qa: bool, w: &mut Window, cx: &mut Ctx) -> Self {
        let mut fields = HashMap::new();
        for (id, text) in [
            ("space", "空间"),
            ("category", "分类前缀"),
            ("type", "类型标识，支持自定义"),
            ("tags", "标签全匹配，逗号分隔"),
            ("project", "会话项目名，精确匹配"),
            ("from", "起始日 YYYY-MM-DD"),
            ("to", "截止日 YYYY-MM-DD"),
        ] {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder(text));
            cx.subscribe_in(&input, w, move |s, _, e: &InputEvent, _, cx| {
                if matches!(id, "space" | "category") && matches!(e, InputEvent::Change) {
                    s.desk.filters_panel.lists.facets[0].reset()
                }
                if !is_qa
                    && !s.busy
                    && s.desk.page == Page::Library
                    && matches!(e, InputEvent::PressEnter { .. })
                {
                    s.list_notes(Filter::Search, 0, cx);
                    return;
                }
                cx.notify()
            })
            .detach();
            fields.insert(id, input);
        }
        Self {
            fields,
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
    fn clear_values(&mut self, w: &mut Window, cx: &mut Ctx) {
        for field in self.fields.values() {
            field.update(cx, |f, cx| f.set_value(String::new(), w, cx));
        }
        self.source = "";
        self.agent = "";
        self.claim = "";
        self.implementation = "";
    }
    fn facets(&self, cx: &App) -> Facets {
        let from = super::records::start_of_day(&self.val("from", cx), false);
        let until = super::records::start_of_day(&self.val("to", cx), true);
        let invalid = from.is_err() || until.is_err();
        let from = from.unwrap_or_default();
        let until = until.unwrap_or_default();
        let mut tags = Vec::new();
        for s in self
            .val("tags", cx)
            .split([',', '，', '、'])
            .map(|t| t.trim().trim_start_matches('#').to_lowercase())
        {
            if !s.is_empty() && !tags.contains(&s) {
                tags.push(s)
            }
        }
        Facets {
            space: self.val("space", cx),
            category: self.val("category", cx),
            kind: self.val("type", cx).to_lowercase(),
            tags,
            from,
            until,
            invalid_dates: invalid || from.zip(until).is_some_and(|(a, b)| a >= b),
            source: self.source.into(),
            agent: self.agent.into(),
            claim: self.claim.into(),
            implementation: self.implementation.into(),
            project: if self.source == "agent" {
                self.val("project", cx)
            } else {
                String::new()
            },
        }
    }
}

pub(crate) struct Panel {
    search_scope: ScopeDraft,
    qa_scope: ScopeDraft,
    pub(super) lists: continuation::Lists,
    pub(super) folded: bool,
    pub(super) evidence: evidence::Panel,
    pub(super) sequence: u64,
    pub(super) renaming_chat: Option<i64>,
    pub(super) last_search_query: String,
    pub(crate) compose_dirty: bool,
    pub(super) show_article_history: bool,
    pub(super) show_collection_menu: bool,
    pub(super) trusted_qa: Option<QaTrust>,
    pub(super) committed_qa: Option<Facets>,
    ask_drafts: HashMap<i64, String>,
    clear_ask_next: bool,
}

impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            search_scope: ScopeDraft::new(false, w, cx),
            qa_scope: ScopeDraft::new(true, w, cx),
            lists: Default::default(),
            folded: false,
            evidence: Default::default(),
            sequence: 0,
            renaming_chat: None,
            last_search_query: String::new(),
            compose_dirty: false,
            show_article_history: false,
            show_collection_menu: false,
            trusted_qa: None,
            committed_qa: None,
            ask_drafts: HashMap::new(),
            clear_ask_next: false,
        }
    }
    pub(super) fn scope(&self, is_qa: bool) -> &ScopeDraft {
        if is_qa {
            &self.qa_scope
        } else {
            &self.search_scope
        }
    }
    pub(super) fn scope_mut(&mut self, is_qa: bool) -> &mut ScopeDraft {
        if is_qa {
            &mut self.qa_scope
        } else {
            &mut self.search_scope
        }
    }
    pub(super) fn is_expanded(&self, is_qa: bool) -> bool {
        self.scope(is_qa).expanded
    }
    pub(super) fn set_expanded(&mut self, is_qa: bool, expanded: bool) {
        self.scope_mut(is_qa).expanded = expanded;
    }
    pub(super) fn copy_search_to_qa(&mut self, w: &mut Window, cx: &mut Ctx) {
        let vals: Vec<(&'static str, String)> = [
            "space",
            "category",
            "type",
            "tags",
            "project",
            "from",
            "to",
        ]
        .into_iter()
        .map(|k| (k, self.search_scope.val(k, cx)))
        .collect();
        for (k, v) in vals {
            self.qa_scope.set(k, v, w, cx);
        }
        self.qa_scope.source = self.search_scope.source;
        self.qa_scope.agent = self.search_scope.agent;
        self.qa_scope.claim = self.search_scope.claim;
        self.qa_scope.implementation = self.search_scope.implementation;
    }
    pub(super) fn clear_scope(&mut self, is_qa: bool, w: &mut Window, cx: &mut Ctx) {
        self.scope_mut(is_qa).clear_values(w, cx);
        self.sequence = self.sequence.wrapping_add(1);
        for batch in &mut self.lists.facets {
            batch.reset();
        }
    }
    pub(crate) fn mark_ask_sent(&mut self) {
        self.clear_ask_next = true;
    }
    pub(crate) fn take_clear_ask(&mut self) -> bool {
        std::mem::take(&mut self.clear_ask_next)
    }
    pub(crate) fn save_ask_draft(&mut self, id: i64, text: String) {
        if text.trim().is_empty() {
            self.ask_drafts.remove(&id);
        } else {
            self.ask_drafts.insert(id, text);
        }
    }
    pub(crate) fn ask_draft(&self, id: i64) -> String {
        self.ask_drafts.get(&id).cloned().unwrap_or_default()
    }
    pub(crate) fn clear_ask_draft(&mut self, id: i64) {
        self.ask_drafts.remove(&id);
    }
    pub(crate) fn check_trust_ai(
        &mut self,
        old: &dj_studio::ai::View,
        new: &dj_studio::ai::View,
    ) {
        let Some(trust) = &self.trusted_qa else {
            return;
        };
        let old_chat = old.chat("ask");
        let new_chat = new.chat("ask");
        let chat_changed = old_chat.map(dj_studio::selection) != new_chat.map(dj_studio::selection)
            || old_chat.map(|p| &p.base_url) != new_chat.map(|p| &p.base_url);
        let vec_changed = old.embedding_id() != new.embedding_id()
            || old.roles.ollama_url != new.roles.ollama_url
            || old.roles.mode != new.roles.mode
            || old.roles.remote != new.roles.remote
            || trust
                .vector_endpoint
                .as_deref()
                .is_some_and(|ep| {
                    let next_ep = match new.roles.mode {
                        dj_studio::ai::EmbeddingMode::Local => String::new(),
                        dj_studio::ai::EmbeddingMode::Ollama => new.roles.ollama_url.clone(),
                        dj_studio::ai::EmbeddingMode::Remote => new
                            .provider(&new.roles.remote)
                            .map(|p| p.base_url.clone())
                            .unwrap_or_default(),
                    };
                    ep != next_ep
                });
        if chat_changed || vec_changed {
            self.trusted_qa = None;
        }
    }
}

impl Desktop {
    fn scope_directory(&self, is_qa: bool, q: &Facets, cx: &mut Ctx) -> Div {
        let catalog = &self.desk.records;
        let open =
            self.desk.filters_panel.scope(is_qa).directory && catalog.query.mode == Review::Directory;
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
                        s.desk.filters_panel.scope_mut(is_qa).directory = !open;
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
                move |s, w, cx| {
                    let p = s.desk.filters_panel.scope(is_qa);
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
                    move |s, w, cx| {
                        s.desk
                            .filters_panel
                            .scope(is_qa)
                            .set("category", path.clone(), w, cx)
                    },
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
                    let p = s.desk.filters_panel.scope(is_qa);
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
                        s.desk
                            .filters_panel
                            .scope(is_qa)
                            .set("project", value, w, cx);
                    } else {
                        let mut values = s.facets_for(is_qa, cx).tags;
                        if active {
                            values.retain(|t| *t != key.to_lowercase())
                        } else {
                            values.push(key.clone())
                        }
                        s.desk
                            .filters_panel
                            .scope(is_qa)
                            .set("tags", values.join(", "), w, cx);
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
                    s.desk.filters_panel.scope(is_qa).set(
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
    pub(super) fn facets_for(&self, is_qa: bool, cx: &mut Ctx) -> Facets {
        self.desk.filters_panel.scope(is_qa).facets(cx)
    }
    pub(crate) fn facets(&self, cx: &mut Ctx) -> Facets {
        self.facets_for(self.desk.page == Page::Ask, cx)
    }
    pub(crate) fn filters_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let is_qa = self.desk.page == Page::Ask;
        let p = self.desk.filters_panel.scope(is_qa);
        let q = p.facets(cx);
        let active = !q.empty();
        let pills = localized_facet_parts(&q, &self.desk.records.config.templates);
        let dirty = if is_qa {
            match &self.desk.filters_panel.committed_qa {
                Some(committed) => q != *committed,
                None => false,
            }
        } else {
            let committed = self.desk.filters_panel.lists.scope();
            self.desk.filter == Filter::Search
                && q != committed
                && (!q.empty() || !committed.empty())
        };
        let expand_caption = if p.expanded {
            if is_qa {
                "收起问答筛选"
            } else {
                "收起检索筛选"
            }
            .to_owned()
        } else if active {
            format!(
                "{}（已设 {} 项）",
                if is_qa { "问答范围" } else { "筛选范围" },
                pills.len().max(1)
            )
        } else if is_qa {
            "问答范围".into()
        } else {
            "筛选范围".into()
        };
        let mut head = row()
            .gap_2()
            .flex_wrap()
            .flex_none()
            .w_full()
            .child(kit::tool(
                cx,
                "scope-expand",
                if p.expanded { "chevron-down" } else { "filter" },
                expand_caption,
                "展开或收起当前页面的范围筛选（检索与问答独立）",
                kit::ActionStyle::toggle(active || p.expanded),
                move |s, _, cx| {
                    let next = !s.desk.filters_panel.is_expanded(is_qa);
                    s.desk.filters_panel.set_expanded(is_qa, next);
                    cx.notify()
                },
            ));
        if !p.expanded && !pills.is_empty() {
            for pill in pills.iter().take(6) {
                head = head.child(badge_tone(pill.clone(), BadgeTone::Neutral));
            }
            if pills.len() > 6 {
                head = head.child(badge_tone(
                    format!("+{} 项", pills.len() - 6),
                    BadgeTone::Neutral,
                ));
            }
        }
        if dirty {
            head = head.child(badge_tone(
                if is_qa {
                    "条件已改，下次提问生效"
                } else {
                    "条件已改，重新检索生效"
                },
                BadgeTone::Warning,
            ));
            if !is_qa {
                head = head.child(btn(
                    cx,
                    "scope-apply-search",
                    "立即检索",
                    true,
                    |s, _, cx| s.list_notes(Filter::Search, 0, cx),
                ));
            }
        } else {
            head = head.child(hint(if q.invalid_dates {
                "日期无效，请按 YYYY-MM-DD 填写起止日"
            } else if is_qa {
                "问答筛选独立于检索，下次提问时生效"
            } else if !active {
                "仅使用可用发布版，检索时生效"
            } else {
                ""
            }));
        }
        if active {
            head = head.child(ghost_tool(
                cx,
                "scope-reset",
                "refresh",
                "清空条件",
                "重置当前页面的范围筛选",
                move |s, w, cx| {
                    s.desk.filters_panel.clear_scope(is_qa, w, cx);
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
                                s.desk.filters_panel.scope(is_qa).set("type", key.clone(), w, cx);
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
                        move |s, i, w, cx| {
                            if let Some(&(key, _)) = SOURCES.get(i) {
                                s.desk
                                    .filters_panel
                                    .scope_mut(is_qa)
                                    .set_group("source", key, w, cx);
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
                    .child(p.input("to"))
                    .child(
                        row()
                            .flex_none()
                            .gap_1()
                            .child(small(
                                cx,
                                "scope-date-7d",
                                "近7天",
                                false,
                                move |s, w, cx| {
                                    let (from, to) = DatePreset::Last7Days.range();
                                    let sc = s.desk.filters_panel.scope(is_qa);
                                    sc.set("from", from, w, cx);
                                    sc.set("to", to, w, cx);
                                    cx.notify();
                                },
                            ))
                            .child(small(
                                cx,
                                "scope-date-30d",
                                "近30天",
                                false,
                                move |s, w, cx| {
                                    let (from, to) = DatePreset::Last30Days.range();
                                    let sc = s.desk.filters_panel.scope(is_qa);
                                    sc.set("from", from, w, cx);
                                    sc.set("to", to, w, cx);
                                    cx.notify();
                                },
                            ))
                            .child(small(
                                cx,
                                "scope-date-month",
                                "本月",
                                false,
                                move |s, w, cx| {
                                    let (from, to) = DatePreset::ThisMonth.range();
                                    let sc = s.desk.filters_panel.scope(is_qa);
                                    sc.set("from", from, w, cx);
                                    sc.set("to", to, w, cx);
                                    cx.notify();
                                },
                            )),
                    ),
            );
        if p.source == "agent" {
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
                        move |s, i, w, cx| {
                            if let Some(&(key, _)) = AGENTS.get(i) {
                                s.desk
                                    .filters_panel
                                    .scope_mut(is_qa)
                                    .set_group("agent", key, w, cx);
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
                        move |s, i, w, cx| {
                            if let Some(&(key, _)) = CLAIMS.get(i) {
                                s.desk
                                    .filters_panel
                                    .scope_mut(is_qa)
                                    .set_group("claim", key, w, cx);
                            }
                        },
                    ))
                    .child(select(
                        cx,
                        "scope-status-select",
                        s_idx.map(|i| STATUSES[i].1).unwrap_or("全部实施状态"),
                        STATUSES.iter().map(|(_, v)| *v),
                        s_idx,
                        move |s, i, w, cx| {
                            if let Some(&(key, _)) = STATUSES.get(i) {
                                s.desk
                                    .filters_panel
                                    .scope_mut(is_qa)
                                    .set_group("status", key, w, cx);
                            }
                        },
                    )),
            );
        }
        area = area
            .child(self.scope_directory(is_qa, &q, cx))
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
                            .when(!is_qa, |r| {
                                r.child(btn(
                                    cx,
                                    "scope-apply-panel",
                                    "立即检索",
                                    true,
                                    |s, _, cx| s.list_notes(Filter::Search, 0, cx),
                                ))
                            })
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

#[cfg(test)]
mod tests {
    use super::{localized_facet_parts, DatePreset, Facets};
    #[test]
    fn localized_facet_parts_maps_internal_keys_and_date_presets() {
        let f = Facets {
            kind: "problem".into(),
            source: "agent".into(),
            agent: "claude-code".into(),
            claim: "decision".into(),
            implementation: "implemented".into(),
            ..Default::default()
        };
        let parts = localized_facet_parts(&f, &[]);
        assert!(parts.contains(&"问题解决".to_string()));
        assert!(parts.contains(&"AI 会话".to_string()));
        assert!(parts.contains(&"Claude Code".to_string()));
        assert!(parts.contains(&"用户决策".to_string()));
        assert!(parts.contains(&"已实施".to_string()));
        for preset in [
            DatePreset::Last7Days,
            DatePreset::Last30Days,
            DatePreset::ThisMonth,
        ] {
            let (from, to) = preset.range();
            assert_eq!(from.len(), 10);
            assert_eq!(to.len(), 10);
            assert!(from <= to);
        }
    }
}
