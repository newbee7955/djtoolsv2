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
pub(crate) struct Panel {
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
    private: bool,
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
            private: false,
            rename: None,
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
    pub(crate) fn received_records(&mut self, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.records_panel;
        let v = &self.desk.records;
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
        let mut header = row().flex_wrap().flex_none().child(title(if timeline {
            "时间线"
        } else {
            "资料管理"
        }));
        let hidden = self.desk.records_panel.hide_rail;
        header = header.child(small(
            cx,
            "r-rail-toggle",
            if hidden {
                "显示目录"
            } else {
                "收起目录"
            },
            false,
            |s, _, cx| {
                s.desk.records_panel.hide_rail = !s.desk.records_panel.hide_rail;
                cx.notify();
            },
        ));
        if !timeline {
            header = header
                .child(btn(cx, "r-new", "新建资料", true, |s, w, cx| {
                    s.desk.return_to = Page::Records;
                    s.compose(false, w, cx);
                    let cat = &s.desk.records.query.category;
                    if !cat.is_empty() {
                        s.set("category", cat, w, cx);
                    }
                }))
                .child(small(cx, "r-capture", "快速收录", false, |s, w, cx| {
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
        } else {
            header = header.child(small(
                cx,
                "r-time",
                "全局动态",
                v.query.mode == Scope::Timeline,
                |s, _, cx| s.record_mode(Scope::Timeline, cx),
            ));
        }
        header
            .child(div().flex_1())
            .child(small(cx, "r-refresh", "刷新", false, |s, _, cx| {
                send(s, R::Browse(s.desk.records.query.clone()), cx)
            }))
    }
    fn record_cell(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let p = &self.desk.records_panel;
        let v = &self.desk.records;
        let q = &v.query;
        if i > 0 {
            let index = i - 1;
            if index >= v.rows.len() + v.events.len() {
                return if v.total == 0 {
                    div().into_any_element()
                } else {
                    self.kb_more(Feed::Records, cx)
                };
            }
            let cell = if q.mode == Scope::Timeline {
                self.record_activity(index, cx)
            } else {
                self.record_item(&v.rows[index], cx)
            };
            return cell.mb_2().into_any_element();
        }
        let mut body = col().gap_2();
        if q.mode != Scope::Timeline && !p.chosen.is_empty() {
            body = body.child(self.record_tools(cx))
        }
        if let Some((anchor, title)) = &v.anchor {
            let id = anchor.0;
            let message = if matches!(q.mode, Scope::Topic(_)) {
                format!(
                    "主题演变 · {}    {} 个节点，按收录时间正序",
                    short(title, 24),
                    v.total
                )
            } else {
                format!(
                    "与《{}》相似的同空间资料，按本地向量和文本相似度排列",
                    short(title, 26)
                )
            };
            body = body.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .child(badge(message))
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
        if v.total == 0 {
            body = body.child(
                col()
                    .py_6()
                    .gap_2()
                    .items_center()
                    .child(title("暂无匹配记录"))
                    .child(hint("可重置筛选条件，或从快速收录添加资料。")),
            )
        }
        body.into_any_element()
    }
    pub(crate) fn records_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.records_panel;
        let v = &self.desk.records;
        let q = &v.query;
        if p.section == Section::Config {
            return self.record_config(cx).into_any_element();
        }
        let mut tools = col()
            .id("records-tools")
            .flex_none()
            .gap_2()
            .max_h(px(212.))
            .overflow_y_scrollbar()
            .child(self.record_header(cx))
            .child(self.record_search(cx));
        if let Some((is_cat, from, n)) = &p.rename {
            tools = tools.child(self.record_rename(*is_cat, from, *n, cx))
        }
        if q.mode != Scope::Timeline {
            tools = tools.child(self.record_selection(cx));
        }
        let loaded = v.rows.len() + v.events.len();
        let body = self
            .kb_rows(Feed::Records)
            .render(loaded + 2, cx, Self::record_cell);
        let content = stack()
            .min_w_0()
            .min_h_0()
            .p_4()
            .child(tools)
            .child(body)
            .child(hint(format!("已加载 {loaded} 项，共 {} 项", v.total)));
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(!p.hide_rail, |el| el.child(self.record_rail(cx)))
            .child(content)
            .into_any_element()
    }
}

use gpui::component::scroll::ScrollableElement as _;
