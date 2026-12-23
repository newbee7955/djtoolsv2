//! Owner-only native records workspace. Inputs, selections and previews belong
//! to the open window. A network call always requires a new confirmation.
use super::*;
use dj_studio::records::{
    Edit, Mode as Scope, Op as R, Query, Relation, Revision, Row as NoteRow, Template,
};
use std::collections::HashSet;
mod actions;
mod filters;
mod items;
mod taxonomy;

#[derive(Default, PartialEq, Eq, Clone, Copy)]
enum Section {
    #[default]
    List,
    Manage,
    Organize,
    Compare,
    Config,
}

// A floating card can commit while a list is open. Only its own successful
// reply may request a fresh first page. A normal browse still resets the form.
#[derive(Default)]
enum CaptureRefresh {
    #[default]
    Idle,
    Confirming,
    Reloading(String),
}

impl CaptureRefresh {
    fn begin(&mut self, applied: &Query, notice: &str) -> Option<Query> {
        if !matches!(self, Self::Confirming) {
            return None;
        }
        *self = Self::Reloading(notice.to_owned());
        // The insertion can shift every subsequent page.
        Some(Query {
            offset: 0,
            ..applied.clone()
        })
    }

    fn finish(
        &mut self,
        chosen: &mut Vec<(Revision, String)>,
        visible: impl Iterator<Item = Revision>,
    ) -> Option<String> {
        let Self::Reloading(notice) = std::mem::take(self) else {
            return None;
        };
        // Never transfer approval of a selected revision to its replacement.
        // Versions outside the visible page are still checked on submission.
        let versions: HashMap<_, _> = visible.collect();
        chosen.retain(|((id, version), _)| versions.get(id).is_none_or(|v| v == version));
        Some(notice)
    }
}

#[cfg(test)]
mod capture_tests {
    use super::{CaptureRefresh, Query};

    #[test]
    fn card_reload_keeps_applied_filter_and_only_drops_replaced_revisions() {
        let query = Query {
            text: "住宿".into(),
            offset: 40,
            ..Default::default()
        };
        let mut state = CaptureRefresh::Confirming;
        let request = state.begin(&query, "引用待审").unwrap();
        assert_eq!((request.text.as_str(), request.offset), ("住宿", 0));
        assert_eq!(query.offset, 40);
        let mut chosen = vec![
            ((1, 3), "已改".into()),
            ((2, 4), "保留".into()),
            ((3, 5), "另一批".into()),
        ];
        let message = state.finish(&mut chosen, [(1, 4), (2, 4)].into_iter());
        assert_eq!(message.as_deref(), Some("引用待审"));
        assert_eq!(
            chosen.iter().map(|x| x.0).collect::<Vec<_>>(),
            [(2, 4), (3, 5)]
        );
        assert!(state.begin(&query, "").is_none());
    }
}

pub(crate) struct Panel {
    capture_refresh: CaptureRefresh,
    fields: HashMap<&'static str, Entity<InputState>>,
    section: Section,
    // Ordered selection determines the direction of merge and supersession.
    chosen: Vec<(Revision, String)>,
    folded: HashSet<String>,
    editor: Option<String>,
    template: Entity<TextareaState>,
    tag_filter: String,
    configuring: bool,
    keep: bool,
    date_filter: bool,
    hide_rail: bool,
    pub(super) compact: bool,
    pub(super) short: bool,
    pub(super) show_chats: bool,
    compact_rail: bool,
    private: bool,
    show_maintenance: bool,
    collapsed_groups: [bool; 3],
    rename: Option<(bool, String, usize)>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let mut fields = HashMap::new();
        for (id, hint) in [
            ("q", "筛选标题、摘要、来源、分类和标签"),
            ("quick", "快速筛选目录、标签"),
            ("start", "起始日 YYYY-MM-DD"),
            ("end", "截止日 YYYY-MM-DD"),
            ("value", "空间/分类、标签或类型标识"),
            ("target", "目标名称，留空移回空间根目录或删除标签"),
            ("space", "新空间名称"),
            ("id", "英文标识，如 meeting"),
            ("name", "类型名称，如会议纪要"),
            ("desc", "说明，供 AI 选择模板时参考"),
        ] {
            let field = cx.new(|cx| InputState::new(w, cx).placeholder(hint));
            if matches!(id, "q" | "quick" | "start" | "end") {
                cx.subscribe_in(&field, w, move |s, f, e: &InputEvent, _, cx| {
                    if s.busy || !matches!(s.desk.page, Page::Records | Page::Timeline) {
                        return;
                    }
                    if id == "quick" {
                        if matches!(e, InputEvent::Change) {
                            let rail = &mut s.desk.filters_panel.lists.rail;
                            rail[0].reset();
                            rail[3].reset();
                            s.desk.records_panel.tag_filter =
                                f.read(cx).value().trim().to_lowercase();
                            cx.notify()
                        }
                    } else if matches!(e, InputEvent::PressEnter { .. }) {
                        s.record_filter(cx)
                    }
                })
                .detach()
            }
            fields.insert(id, field);
        }
        Self {
            capture_refresh: CaptureRefresh::Idle,
            fields,
            template: cx.new(|cx| {
                TextareaState::new(w, cx).placeholder("topic 议题 text\nactions 行动清单 list")
            }),
            section: Section::List,
            chosen: vec![],
            folded: HashSet::new(),
            editor: None,
            tag_filter: String::new(),
            configuring: false,
            keep: false,
            date_filter: false,
            hide_rail: false,
            compact: false,
            short: false,
            show_chats: false,
            compact_rail: false,
            private: false,
            show_maintenance: false,
            collapsed_groups: [false; 3],
            rename: None,
        }
    }
    fn rail_hidden(&self) -> bool {
        if self.compact {
            !self.compact_rail
        } else {
            self.hide_rail
        }
    }
    fn val(&self, id: &str, cx: &App) -> String {
        self.fields[id].read(cx).value().trim().to_string()
    }
    fn input(&self, id: &str) -> Input {
        kit::input(&self.fields[id]).cleanable(true)
    }
    fn set(&self, id: &str, value: &str, w: &mut Window, cx: &mut Ctx) {
        self.fields[id].update(cx, |f, cx| f.set_value(value.to_owned(), w, cx))
    }
    fn keys(&self) -> Vec<Revision> {
        self.chosen.iter().map(|x| x.0).collect()
    }
}

fn send(s: &mut Desktop, op: R, cx: &mut Ctx) {
    s.request(Op::Records(Box::new(op)), None, cx)
}
fn day(seconds: i64) -> String {
    chrono::DateTime::from_timestamp(seconds, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
        .unwrap_or_default()
}
pub(super) fn start_of_day(text: &str, end: bool) -> Result<Option<i64>, String> {
    use chrono::TimeZone;
    if text.is_empty() {
        return Ok(None);
    }
    let mut date = chrono::NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| "日期格式请使用 YYYY-MM-DD".to_string())?;
    if end {
        date = date.succ_opt().ok_or("无效截止日期")?
    }
    let ts = chrono::Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
        .earliest()
        .ok_or("本地日期无效")?
        .timestamp();
    Ok(Some(ts))
}

impl Desktop {
    pub(super) fn expect_card_result(&mut self) {
        self.desk.records_panel.capture_refresh = CaptureRefresh::Confirming;
    }
    pub(crate) fn cancel_card_refresh(&mut self) {
        self.desk.records_panel.capture_refresh = CaptureRefresh::Idle;
    }
    pub(super) fn refresh_after_card(&mut self, cx: &mut Ctx) {
        let d = &mut self.desk;
        let p = &mut d.records_panel;
        if d.capture.preview.is_some()
            || d.next.is_some()
            || !matches!(d.page, Page::Records | Page::Timeline)
            || p.section != Section::List
            || d.records.assessment.is_some()
            || d.records.suggestion.is_some()
        {
            p.capture_refresh = CaptureRefresh::Idle;
            return;
        }
        if let Some(query) = p.capture_refresh.begin(&d.records.query, &d.capture.notice) {
            send(self, R::Browse(query), cx);
        }
    }
    pub(crate) fn received_records(&mut self, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.records_panel;
        let v = &self.desk.records;
        if let Some(message) = p.capture_refresh.finish(
            &mut p.chosen,
            v.rows.iter().map(|r| (r.card.id, r.card.version)),
        ) {
            // Do not overwrite the text or dates that are still being edited.
            self.notice = message;
            cx.notify();
            return;
        }
        self.notice = v.notice.clone();
        let nav = self.desk.next.is_some();
        if nav {
            p.section = if p.configuring {
                Section::Config
            } else {
                Section::List
            };
            p.configuring = false;
        }
        if (nav || !p.keep) && v.selection.is_empty() {
            p.chosen.clear();
            if p.section != Section::Config {
                p.section = Section::List;
            }
            if matches!(v.query.mode, Scope::Similar(_)) {
                if let Some(anchor) = v.anchor.clone() {
                    p.chosen.push(anchor);
                }
            }
        }
        p.keep = false;
        if let Some(a) = &v.anchor {
            if matches!(v.query.mode, Scope::Similar(_)) && p.chosen.is_empty() {
                p.chosen.push(a.clone())
            }
        }
        if !v.selection.is_empty() && p.chosen.is_empty() {
            for &rev in &v.selection {
                if let Some(row) = v.rows.iter().find(|r| r.card.id == rev.0) {
                    p.chosen.push((rev, row.card.title.clone()));
                }
            }
        }
        p.set("q", &v.query.text, w, cx);
        p.set("start", &v.query.from.map(day).unwrap_or_default(), w, cx);
        p.set(
            "end",
            &v.query
                .until
                .map(|n| day(n.saturating_sub(1)))
                .unwrap_or_default(),
            w,
            cx,
        );
        if nav {
            p.tag_filter.clear();
            p.set("quick", "", w, cx);
            p.rename = None;
            p.date_filter = false;
        }
        if !v.notice.is_empty() && v.selection.is_empty() {
            p.rename = None;
            p.set("target", "", w, cx);
            if p.section == Section::Config {
                p.editor = None;
                p.set("space", "", w, cx);
                p.set("id", "", w, cx);
                p.set("name", "", w, cx);
                p.set("desc", "", w, cx);
                p.template
                    .update(cx, |field, cx| field.set_value(String::new(), w, cx));
            }
        }
        if let Some(pause) = v.pause.clone() {
            let selected = v.selection.clone();
            self.record_confirm(selected, pause.edit, pause.message, cx);
        }
        cx.notify()
    }
    pub(crate) fn open_taxonomy(&mut self, _w: &mut Window, cx: &mut Ctx) {
        self.desk.records_panel.configuring = true;
        self.request(Op::Records(Box::new(R::Refresh)), Some(Page::Records), cx);
    }
    pub(crate) fn restore_record_version(&mut self, id: i64, version: i64, cx: &mut Ctx) {
        self.confirm(
            format!("将历史版本 v{version} 另存为新修订并送审？既有发布版和历史记录会保留。"),
            cx,
            move |s, _, cx| {
                s.request(
                    Op::Records(Box::new(R::Restore { id, version })),
                    Some(Page::Article),
                    cx,
                )
            },
        );
    }
    fn record_open(&mut self, id: i64, version: Option<i64>, cx: &mut Ctx) {
        self.desk.return_to = self.desk.page;
        let op = if let Some(version) = version {
            K::Version { id, version }
        } else {
            K::Open { id }
        };
        self.request(Op::Knowledge(op), Some(Page::Article), cx)
    }
    fn record_query(&mut self, mut q: Query, cx: &mut Ctx) {
        q.offset = 0;
        self.desk.records_panel.keep = false;
        self.desk.records_panel.rename = None;
        send(self, R::Browse(q), cx)
    }
    fn record_mode(&mut self, mode: Scope, cx: &mut Ctx) {
        self.record_query(
            Query {
                mode,
                public_only: self.desk.records.query.public_only,
                ..Default::default()
            },
            cx,
        )
    }
    fn record_filter(&mut self, cx: &mut Ctx) {
        let panel = &self.desk.records_panel;
        let mut q = self.desk.records.query.clone();
        q.text = panel.val("q", cx);
        q.from = match start_of_day(&panel.val("start", cx), false) {
            Ok(t) => t,
            Err(e) => return self.alert(e, cx),
        };
        q.until = match start_of_day(&panel.val("end", cx), true) {
            Ok(t) => t,
            Err(e) => return self.alert(e, cx),
        };
        self.record_query(q, cx);
    }
    fn record_pick(&mut self, key: Revision, title: String, cx: &mut Ctx) {
        let p = &mut self.desk.records_panel;
        if let Some(index) = p.chosen.iter().position(|c| c.0 .0 == key.0) {
            p.chosen.remove(index);
        } else if p.chosen.len() < kb::MAX_ITEMS {
            p.chosen.push((key, title));
        } else {
            return self.alert("一次最多选择 200 篇资料", cx);
        }
        self.desk.records.suggestion = None;
        self.desk.records.assessment = None;
        if p.chosen.is_empty() {
            p.section = Section::List;
        }
        cx.notify()
    }
    fn record_header(&self, cx: &mut Ctx) -> Div {
        let v = &self.desk.records;
        let timeline = self.desk.page == Page::Timeline;
        let hidden = self.desk.records_panel.rail_hidden();
        let loaded = v.rows.len() + v.events.len();
        let count_text = if loaded < v.total {
            format!("已加载 {loaded} / {} 项", v.total)
        } else {
            format!("共 {} 项", v.total)
        };
        let left = row()
            .gap_2()
            .child(ghost_tool(
                cx,
                "r-rail-toggle",
                if hidden { "expand" } else { "collapse" },
                "",
                if hidden {
                    "显示目录"
                } else {
                    "收起目录"
                },
                |s, _, cx| {
                    let panel = &mut s.desk.records_panel;
                    if panel.compact {
                        panel.compact_rail = !panel.compact_rail;
                    } else {
                        panel.hide_rail = !panel.hide_rail;
                    }

                    cx.notify();
                },
            ))
            .child(title(if timeline {
                "时间线"
            } else {
                "资料管理"
            }))
            .child(badge_tone(count_text, BadgeTone::Neutral));

        let mut right = kit::toolbar();
        if !timeline {
            right = right
                .child(kit::tool(
                    cx,
                    "r-new",
                    "add",
                    "新建资料",
                    "新建一条知识库资料",
                    kit::ActionStyle::Primary,
                    |s, w, cx| {
                        s.desk.return_to = Page::Records;
                        s.compose(false, w, cx);
                        let cat = &s.desk.records.query.category;
                        if !cat.is_empty() {
                            s.set("category", cat, w, cx);
                        }
                    },
                ))
                .child(btn(cx, "r-capture", "快速收录", false, |s, w, cx| {
                    s.go(Page::Capture, w, cx)
                }))
                .child({
                    let owner = cx.weak_entity();
                    kit::dropdown("records-manage", "管理", move |menu, _, _| {
                        let sources = owner.clone();
                        let taxonomy = owner.clone();
                        menu.item(kit::menu_item("源文件与同步", move |_, w, cx| {
                            let _ = sources.update(cx, |s, cx| {
                                if !s.busy {
                                    s.go(Page::Connections, w, cx)
                                }
                            });
                        }))
                        .item(kit::menu_item(
                            "空间与模板",
                            move |_, w, cx| {
                                let _ = taxonomy.update(cx, |s, cx| {
                                    if !s.busy {
                                        s.open_taxonomy(w, cx)
                                    }
                                });
                            },
                        ))
                    })
                });
        } else if v.query.mode != Scope::Timeline {
            right = right.child(btn(
                cx,
                "r-time",
                "返回全局动态",
                false,
                |s, _, cx| s.record_mode(Scope::Timeline, cx),
            ));
        }
        right = right.child(ghost_tool(
            cx,
            "r-refresh",
            "refresh",
            "",
            "刷新列表",
            |s, _, cx| send(s, R::Browse(s.desk.records.query.clone()), cx),
        ));
        page_header(left, right)
    }
    fn record_cell(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let v = &self.desk.records;
        let q = &v.query;
        let loaded = v.rows.len() + v.events.len();
        if i >= loaded {
            return full_cell(self.kb_more(Feed::Records, cx)).into_any_element();
        }
        let cell = if q.mode == Scope::Timeline {
            self.record_activity(i, cx).into_any_element()
        } else {
            self.record_item(&v.rows[i], cx)
        };
        full_cell(cell).into_any_element()
    }
    pub(crate) fn records_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.records_panel;
        let v = &self.desk.records;
        let q = &v.query;
        if p.section == Section::Config {
            return self.record_config(cx).into_any_element();
        }
        let mut tools = col()
            .flex_none()
            .w_full()
            .gap(kit::space(if p.compact { 0.65 } else { 1.25 }))
            .child(self.record_header(cx))
            .when(
                !p.compact || p.section == Section::List || p.chosen.is_empty(),
                |el| el.child(self.record_search(cx)),
            );
        if let Some((is_cat, from, n)) = &p.rename {
            tools = tools.child(self.record_rename(*is_cat, from, *n, cx))
        }
        if q.mode != Scope::Timeline {
            tools = tools.child(self.record_selection(cx));
        }
        if let Some((anchor, anchor_title)) = &v.anchor {
            let id = anchor.0;
            let message = if matches!(q.mode, Scope::Topic(_)) {
                format!(
                    "主题演变 · {}（{} 个节点，按收录时间正序）",
                    short(anchor_title, 28),
                    v.total
                )
            } else {
                format!(
                    "与《{}》相似的同空间资料，按本地向量和文本相似度排列",
                    short(anchor_title, 28)
                )
            };
            tools = tools.child(
                banner(BadgeTone::Accent, message)
                    .child(small(
                        cx,
                        "r-open-anchor",
                        "打开锚点",
                        false,
                        move |s, _, cx| s.record_open(id, None, cx),
                    ))
                    .child(small(
                        cx,
                        "r-all-again",
                        "返回列表",
                        false,
                        |s, _, cx| {
                            s.record_mode(
                                if s.desk.page == Page::Timeline {
                                    Scope::Timeline
                                } else {
                                    Scope::All
                                },
                                cx,
                            )
                        },
                    )),
            );
        }
        if q.mode != Scope::Timeline
            && !p.chosen.is_empty()
            && (p.section != Section::List || v.suggestion.is_some() || v.assessment.is_some())
        {
            tools = tools.child(self.record_tools(cx));
        }
        let loaded = v.rows.len() + v.events.len();
        let has_filters = !q.text.is_empty()
            || !q.category.is_empty()
            || !q.source.is_empty()
            || !q.kind.is_empty()
            || !q.tag.is_empty()
            || q.from.is_some()
            || q.until.is_some()
            || q.filter != Filter::All
            || q.public_only;
        let body = if v.total == 0 {
            col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap_3()
                .child(kb_empty(
                    if has_filters {
                        "暂无符合当前筛选条件的记录"
                    } else {
                        "还没有资料，可新建或从快速收录添加"
                    },
                    self.busy,
                ))
                .child(if has_filters {
                    btn(cx, "r-empty-reset", "重置筛选", false, |s, w, cx| {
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
                    })
                    .into_any_element()
                } else {
                    btn(cx, "r-empty-capture", "快速收录", true, |s, w, cx| {
                        s.go(Page::Capture, w, cx)
                    })
                    .into_any_element()
                })
        } else {
            self.kb_rows(Feed::Records)
                .render(loaded + 1, cx, Self::record_cell)
        };
        // A scroll container reserves its full maximum height even with only one row.
        // The review toolbar has at most two lines of names and a short action
        // row. Keep it at natural height in both wide and compact views.
        let long_panel = p.date_filter
            || p.rename.is_some()
            || v.anchor.is_some()
            || v.suggestion.is_some()
            || v.assessment.is_some()
            || (p.compact && !p.rail_hidden())
            || !matches!(p.section, Section::List | Section::Manage);
        let tools = if long_panel {
            col()
                .id("records-tools-scroll")
                .w_full()
                .flex_none()
                .min_h_0()
                .max_h(relative(if p.section == Section::List {
                    0.61
                } else {
                    0.72
                }))
                .overflow_y_scrollbar()
                .child(tools)
                .into_any_element()
        } else {
            tools.into_any_element()
        };
        let content = stack()
            .min_w_0()
            .min_h_0()
            .p(if p.compact { kit::space(1.) } else { px(20.) })
            .gap(kit::space(if p.compact { 0.75 } else { 1.5 }))
            .child(tools)
            .child(body);
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .when(!p.rail_hidden(), |el| el.child(self.record_rail(cx)))
            .child(content)
            .into_any_element()
    }
}
