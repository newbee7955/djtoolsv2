use super::*;
use dj_studio::agents::{
    self as api, Ignore, Kind, Mode as Ingest, Op as Command, Ref, State, Task as Session,
};
use std::collections::{BTreeMap, HashSet, VecDeque};
const PAGE: usize = 20;
const STATES: [&str; 10] = [
    "待处理",
    "全部状态",
    "新增",
    "有更新",
    "待重试",
    "待审核",
    "已完成",
    "已忽略",
    "来源异常",
    "已完成但未入库",
];
fn state(t: &Session) -> usize {
    match t.state {
        State::New => 2,
        State::Updated => 3,
        State::Failed => 4,
        State::Review => 5,
        State::Done => 6,
        State::Ignored => 7,
        State::Unavailable => 8,
    }
}
fn selectable(t: &Session, status: usize) -> bool {
    if matches!(status, 6 | 9) {
        t.state == State::Done && t.published == 0
    } else {
        matches!(state(t), 2..=4)
    }
}
fn projects(t: &Session) -> Vec<String> {
    if t.paths.is_empty() {
        vec![if t.project.is_empty() {
            "未归属项目".into()
        } else {
            t.project.clone()
        }]
    } else {
        t.paths.clone()
    }
}
#[derive(Default)]
struct Filters {
    status: usize,
    kind: Option<Kind>,
    archive: usize,
    children: bool,
    project: String,
    search: String,
    from: String,
    to: String,
}
impl Filters {
    fn matches(&self, t: &Session, status: usize, project: bool) -> bool {
        if status != 1 && status != state(t) && !(matches!(status, 0 | 9) && selectable(t, status))
        {
            return false;
        }
        if self.kind.is_some_and(|k| k != t.kind)
            || !self.children && !t.parent.is_empty()
            || (self.archive > 0 && t.archived != (self.archive == 2))
        {
            return false;
        }
        if project && !self.project.is_empty() && !projects(t).contains(&self.project) {
            return false;
        }
        if !self.search.is_empty()
            && !format!("{} {} {} {}", t.title, t.project, t.paths.join(" "), t.uuid)
                .to_lowercase()
                .contains(&self.search)
        {
            return false;
        }
        if !self.from.is_empty() || !self.to.is_empty() {
            let Some(dt) = chrono::DateTime::from_timestamp(t.updated.max(t.started), 0)
                .filter(|d| d.timestamp() > 0)
            else {
                return false;
            };
            let day = dt
                .with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string();
            if day < self.from || (!self.to.is_empty() && day > self.to) {
                return false;
            }
        }
        true
    }
}
pub(crate) struct Panel {
    // Dropping a disabled library's panel also cancels its refresh loop.
    _timer: gpui_kit::Task<()>,
    initialized: bool,
    fields: [Entity<InputState>; 3],
    sources: bool,
    filters: Filters,
    loaded: continuation::Batch,
    rows: Rows,
    selected: HashSet<Ref>,
    approved: HashMap<Ref, HashSet<String>>,
    opened: Option<api::Review>,
    mode: Ingest,
    private: bool,
    docs: bool,
    queue: VecDeque<Command>,
    cancel: bool,
    total: usize,
    done: usize,
    failures: usize,
    started: std::time::Instant,
    cache: Vec<Session>,
    partial: Vec<Session>,
    result: String,
    progress_collapsed: bool,
    batch_options_open: Option<bool>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let timer = cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(2500))
                .await;
            if view
                .update(cx, |s, cx| {
                    let a = &s.desk.agents;
                    if s.busy || s.desk.next.is_some() {
                        if s.desk.page == Page::Agents {
                            cx.notify();
                        }
                        return;
                    }
                    if (!s.desk.agents_panel.initialized
                        || !a.settings.enabled.is_empty() && a.settings.auto)
                        && a.progress.is_none()
                        && s.desk.shelf.kb.enabled
                    {
                        s.agent_send(Command::Tick, cx)
                    }
                })
                .is_err()
            {
                break;
            }
        });
        let fields = [
            "搜索标题、项目、路径或 UUID",
            "起始 YYYY-MM-DD",
            "结束 YYYY-MM-DD",
        ]
        .map(|label| {
            let entry = cx.new(|cx| InputState::new(w, cx).placeholder(label));
            cx.subscribe_in(&entry, w, |s, _, e: &InputEvent, _, cx| {
                if !s.busy && s.desk.page == Page::Agents && matches!(e, InputEvent::PressEnter { .. }) {
                    s.apply_agent_filters(cx);
                }
            })
            .detach();
            entry
        });
        Self {
            _timer: timer,
            initialized: false,
            fields,
            filters: Default::default(),
            loaded: Default::default(),
            rows: Default::default(),
            sources: false,
            selected: HashSet::new(),
            approved: HashMap::new(),
            opened: None,
            mode: Ingest::Auto,
            private: true,
            docs: false,
            queue: VecDeque::new(),
            cancel: false,
            total: 0,
            done: 0,
            failures: 0,
            started: std::time::Instant::now(),
            cache: vec![],
            partial: vec![],
            result: String::new(),
            progress_collapsed: false,
            batch_options_open: None,
        }
    }
    fn filter(&mut self) {
        self.loaded.reset();
        self.rows.reset();
        self.selected.clear();
        self.opened = None;
        self.docs = false;
    }
}
impl Desktop {
    fn apply_agent_filters(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.agents_panel;
        let [search, from, to] = p
            .fields
            .each_ref()
            .map(|e| e.read(cx).value().trim().to_lowercase());
        if [&from, &to].iter().any(|x| {
            !x.is_empty() && chrono::NaiveDate::parse_from_str(x, "%Y-%m-%d").is_err()
        }) || (!to.is_empty() && from > to)
        {
            self.alert("请按 YYYY-MM-DD 输入有效日期范围", cx);
            return;
        }
        p.filters.search = search;
        p.filters.from = from;
        p.filters.to = to;
        p.filter();
        cx.notify();
    }
    fn agent_send(&mut self, op: Command, cx: &mut Ctx) {
        self.dispatch(Op::Agents(Box::new(op)), cx)
    }
    pub(crate) fn agents_failed(&mut self) {
        self.desk.filters_panel.lists.failed();
        let p = &mut self.desk.agents_panel;
        p.partial.clear();
        p.queue.clear();
        p.total = 0;
        p.cancel = false;
        self.desk.agents.progress = None;
    }
    fn agent_batch(&mut self, mut ops: VecDeque<Command>, cx: &mut Ctx) {
        let p = &mut self.desk.agents_panel;
        p.total = ops.len();
        p.done = 0;
        p.failures = 0;
        p.cancel = false;
        p.result.clear();
        p.started = std::time::Instant::now();
        if let Some(first) = ops.pop_front() {
            p.queue = ops;
            self.agent_send(first, cx)
        }
    }
    pub(crate) fn received_agents(&mut self, _w: &mut Window, cx: &mut Ctx) {
        let v = &mut self.desk.agents;
        let p = &mut self.desk.agents_panel;
        p.initialized = true;
        if !v.tail {
            p.partial.clear()
        }
        if let Some(nonce) = v.more {
            p.partial.append(&mut v.tasks);
            self.agent_send(Command::More(nonce), cx);
            return;
        }
        if v.tail {
            p.partial.append(&mut v.tasks);
            v.tasks = std::mem::take(&mut p.partial);
        }
        self.notice = v.notice.clone();
        self.warning = v.failed || !v.warnings.is_empty();
        if let Some(progress) = &v.progress {
            let op = if p.cancel {
                Command::Cancel(progress.nonce)
            } else {
                Command::Next(progress.nonce)
            };
            v.tasks = p.cache.clone();
            self.agent_send(op, cx);
            return;
        }
        if !p
            .cache
            .iter()
            .map(|t| &t.id)
            .eq(v.tasks.iter().map(|t| &t.id))
        {
            p.loaded.reset();
            p.rows.reset();
        }
        p.cache = v.tasks.clone();
        let current = v
            .tasks
            .iter()
            .map(|t| (&t.id, t))
            .collect::<HashMap<_, _>>();
        p.selected.retain(|id| {
            current
                .get(id)
                .is_some_and(|t| selectable(t, p.filters.status))
        });
        p.approved
            .retain(|id, _| current.get(id).is_some_and(|t| t.state == State::Review));
        if let Some(r) = v.review.take() {
            p.opened = Some(r)
        }
        if p.opened.as_ref().is_some_and(|r| {
            current
                .get(&r.item)
                .is_none_or(|t| !matches!(t.state, State::Done | State::Review))
        }) {
            p.opened = None
        }
        if p.total > 0 {
            p.done += 1;
            if v.failed {
                p.failures += 1;
                p.result = v.notice.clone()
            }
            if !p.cancel {
                if let Some(op) = p.queue.pop_front() {
                    self.agent_send(op, cx);
                    return;
                }
            }
            p.result = format!(
                "{} {} / {} 个会话，失败 {} 个   {}",
                if p.cancel { "已停止" } else { "已处理" },
                p.done,
                p.total,
                p.failures,
                p.result
            );
            p.queue.clear();
            p.total = 0;
            p.docs = false;
            p.opened = None;
        }
        p.cancel = false;
    }
    fn agent_parse(&mut self, items: Vec<Session>, mode: Ingest, cx: &mut Ctx) {
        if mode == Ingest::Local {
            self.agent_batch(
                items
                    .into_iter()
                    .map(|t| Command::Parse {
                        item: t.id,
                        mode,
                        consent: None,
                        docs: false,
                    })
                    .collect(),
                cx,
            );
            return;
        }
        let Some((model, token)) = self.desk.agents.model.clone() else {
            self.alert("请开启知识库 AI 处理并配置全局归类总结模型", cx);
            return;
        };
        let docs = self.desk.agents_panel.docs
            && items.len() == 1
            && items[0].paths.len() == 1
            && items[0].kind != Kind::ChatGpt;
        let mode = if items
            .iter()
            .any(|t| t.state == State::Done && t.published > 0)
        {
            Ingest::Manual
        } else {
            mode
        };
        let how = match mode {
            Ingest::Auto => "复核通过的决策、经验和方案自动私密收录，冲突转人工",
            Ingest::Summary => "仅生成摘要",
            _ => "新结论须经人工审核，更正或撤回会暂停旧知识",
        };
        let names = scope(&items);
        let extra = if docs {
            format!("\n另发送助手明确引用的 {}\\docs\\design 下最多 3 份 Markdown 文件，每份最多 1 MiB。长文档会分段调用并计费。",items[0].paths[0])
        } else {
            String::new()
        };
        let text=format!("同意向 {model} 发送这一批脱敏片段？\n\n{names}\n\n{how}。重新分析成功会替换旧候选。\n本地先过滤思考过程、工具记录、日志、SQL 和脚本，每个会话最多 12 条、2,400 字。提炼、合并、复核会分别调用模型。{extra}");
        self.confirm(text, cx, move |s, _, cx| {
            for t in &items {
                s.desk.agents_panel.approved.remove(&t.id);
            }
            s.agent_batch(
                items
                    .into_iter()
                    .map(|t| Command::Parse {
                        item: t.id,
                        mode,
                        consent: Some(token.clone()),
                        docs,
                    })
                    .collect(),
                cx,
            )
        })
    }
    fn distill(&mut self, items: Vec<Session>, space: String, rev: i64, model: bool, cx: &mut Ctx) {
        let token = self.desk.agents.token;
        let (target, consent, mode) = if model {
            let Some((name, token)) = self.desk.agents.model.clone() else {
                return self.alert("请配置可用的归类模型", cx);
            };
            (format!("向 {name} 发送脱敏的用户与助手片段，每个会话最多 12 条、2400 字。提炼、合并和复核会分别调用模型。"),Some(token),Ingest::Manual)
        } else {
            ("仅本机解析，不调用模型。".to_string(), None, Ingest::Local)
        };
        let prompt = format!(
            "会话提炼 · {space}\n{}\n{target}\n将替换旧候选。需人工核实，普通资料仍须审核发布。",
            scope(&items)
        );
        self.confirm(prompt, cx, move |s, _, cx| {
            let queue = items
                .into_iter()
                .map(|t| {
                    s.desk.agents_panel.approved.remove(&t.id);
                    Command::Distill {
                        token,
                        item: t.id,
                        space: space.clone(),
                        rev,
                        mode,
                        consent: consent.clone(),
                    }
                })
                .collect();
            s.agent_batch(queue, cx)
        })
    }
    fn agent_publish(&mut self, items: Vec<Session>, cx: &mut Ctx) {
        let p = &self.desk.agents_panel;
        let private = p.private || items.iter().any(|t| t.private_only);
        let ops = items
            .iter()
            .map(|t| Command::Publish {
                item: t.id.clone(),
                claims: p.approved[&t.id].iter().cloned().collect(),
                private,
            })
            .collect();
        let count: usize = items.iter().map(|t| p.approved[&t.id].len()).sum();
        self.confirm(
            format!(
                "确认收录 {count} 条已核实的结论？会话提炼模板同时保存下方核实的证据片段，普通资料进入待审核。\n{}\n\n{}",
                if private {
                    "私密保存，仅在本机管理"
                } else {
                    "普通发布后可参与检索和 AI 问答"
                },
                scope(&items)
            ),
            cx,
            move |s, _, cx| s.agent_batch(ops, cx),
        )
    }
    fn agent_sources(&self, cx: &Ctx) -> Div {
        let v = &self.desk.agents;
        let sets = &v.settings;
        let auto = sets.auto;
        let mut root = card().flex_none().w_full().gap_3().child(setting_row(
            "自动扫描已启用来源",
            "启用后仅在本机读取会话清单，监听会话目录并每 3 分钟复查；使用模型时另行确认",
            row()
                .gap_2()
                .when(sets.enabled.is_empty(), |r| {
                    r.child(btn(
                        cx,
                        "sessions-enable",
                        "启用并扫描本机来源",
                        true,
                        |s, _, cx| s.agent_send(Command::EnableLocal, cx),
                    ))
                })
                .child(switch(
                    cx,
                    "sessions-auto",
                    auto,
                    false,
                    move |s, next, _, cx| s.agent_send(Command::Auto(next), cx),
                )),
        ));
        for k in Kind::ALL {
            let on = sets.enabled.contains(&k);
            let custom = sets.roots.get(&k);
            let count = v
                .tasks
                .iter()
                .filter(|t| t.kind == k && t.parent.is_empty())
                .count();
            let bad = v
                .tasks
                .iter()
                .filter(|t| t.kind == k && t.state == State::Unavailable)
                .count();
            let display = custom.map(String::as_str).unwrap_or(if k == Kind::ChatGpt {
                "尚未选择导出文件或目录"
            } else {
                "默认本机目录"
            });
            let mut trailing = row().gap_2();
            if k == Kind::ChatGpt {
                trailing = trailing.child(small(
                    cx,
                    "choose-export",
                    "选择导出文件",
                    false,
                    move |s, _, cx| {
                        s.pick(Pick::Open, cx, move |s, p, _, cx| {
                            s.agent_send(Command::Root(k, Some(p)), cx)
                        })
                    },
                ));
            }
            trailing = trailing.child(small(
                cx,
                format!("dir-{k:?}"),
                "选择目录",
                false,
                move |s, _, cx| {
                    s.pick(Pick::Directory, cx, move |s, p, _, cx| {
                        s.agent_send(Command::Root(k, Some(p)), cx)
                    })
                },
            ));
            if custom.is_some() {
                trailing = trailing.child(small(
                    cx,
                    format!("restore-{k:?}"),
                    if k == Kind::ChatGpt {
                        "移除来源"
                    } else {
                        "恢复默认"
                    },
                    false,
                    move |s, _, cx| s.agent_send(Command::Root(k, None), cx),
                ));
            }
            trailing = trailing.child(switch(
                cx,
                format!("src-{k:?}"),
                on,
                false,
                move |s, next, _, cx| s.agent_send(Command::Enable(k, next), cx),
            ));
            root = root.child(card_divider()).child(setting_row(
                k.name(),
                format!("{display} · {count} 主会话 · {bad} 异常"),
                trailing,
            ));
        }
        root
    }
    fn agent_filters(&self, cx: &Ctx) -> Div {
        let p = &self.desk.agents_panel;
        let f = &p.filters;

        let state_labels: Vec<String> = STATES
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let count = self
                    .desk
                    .agents
                    .tasks
                    .iter()
                    .filter(|x| f.matches(x, i, true))
                    .count();
                format!("{t} ({count})")
            })
            .collect();
        let state_current = state_labels
            .get(f.status)
            .cloned()
            .unwrap_or_else(|| "待处理".into());

        let kind_options: Vec<Option<Kind>> =
            std::iter::once(None).chain(Kind::ALL.map(Some)).collect();
        let kind_labels: Vec<&str> = kind_options
            .iter()
            .map(|k| k.map_or("全部来源", Kind::name))
            .collect();
        let kind_idx = kind_options.iter().position(|k| *k == f.kind);
        let kind_current = kind_idx.map(|i| kind_labels[i]).unwrap_or("全部来源");

        const ARCHIVES: [&str; 3] = ["全部归档状态", "未归档", "已归档"];

        let mut counts = BTreeMap::new();
        for t in self
            .desk
            .agents
            .tasks
            .iter()
            .filter(|t| f.matches(t, f.status, false))
        {
            for path in projects(t) {
                *counts.entry(path).or_insert(0usize) += 1;
            }
        }
        let mut proj_keys: Vec<String> = vec![String::new()];
        let mut proj_labels: Vec<String> = vec!["全部项目".into()];
        for (name, n) in counts {
            proj_keys.push(name.clone());
            proj_labels.push(format!("{} ({n})", short(&name, 26)));
        }
        let proj_idx = proj_keys.iter().position(|k| *k == f.project);
        let proj_current = if f.project.is_empty() {
            "全部项目".into()
        } else {
            short(&f.project, 22)
        };

        filter_panel()
            .child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(select(
                        cx,
                        "ses-state-select",
                        state_current,
                        state_labels,
                        Some(f.status),
                        |s, i, _, cx| {
                            let p = &mut s.desk.agents_panel;
                            p.filters.status = i;
                            p.filter();
                            cx.notify()
                        },
                    ))
                    .child(select(
                        cx,
                        "ses-kind-select",
                        kind_current,
                        kind_labels,
                        kind_idx,
                        move |s, i, _, cx| {
                            let p = &mut s.desk.agents_panel;
                            p.filters.kind = kind_options.get(i).copied().flatten();
                            p.filters.project.clear();
                            p.filter();
                            cx.notify()
                        },
                    ))
                    .child(select(
                        cx,
                        "ses-archive-select",
                        ARCHIVES[f.archive.min(2)],
                        ARCHIVES,
                        Some(f.archive.min(2)),
                        |s, i, _, cx| {
                            let p = &mut s.desk.agents_panel;
                            p.filters.archive = i;
                            p.filter();
                            cx.notify()
                        },
                    ))
                    .child(select(
                        cx,
                        "ses-project-select",
                        proj_current,
                        proj_labels,
                        proj_idx,
                        move |s, i, _, cx| {
                            if let Some(key) = proj_keys.get(i) {
                                let p = &mut s.desk.agents_panel;
                                p.filters.project = key.clone();
                                p.filter();
                                cx.notify();
                            }
                        },
                    ))
                    .child(checkbox(
                        cx,
                        "ses-child",
                        "显示子会话",
                        f.children,
                        false,
                        |s, next, _, cx| {
                            let p = &mut s.desk.agents_panel;
                            p.filters.children = next;
                            p.filter();
                            cx.notify()
                        },
                    )),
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
                            .child(kit::search(&p.fields[0])),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(130.))
                            .max_w(px(176.))
                            .child(kit::input(&p.fields[1])),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(130.))
                            .max_w(px(176.))
                            .child(kit::input(&p.fields[2])),
                    )
                    .children((0..3).map(|idx| {
                        let label = ["近7天", "近30天", "本月"][idx];
                        small(
                            cx,
                            format!("ses-date-preset-{idx}"),
                            label,
                            false,
                            move |s, w, cx| {
                                use chrono::Datelike;
                                let today = chrono::Local::now().date_naive();
                                let start = match idx {
                                    0 => today - chrono::Duration::days(6),
                                    1 => today - chrono::Duration::days(29),
                                    _ => chrono::NaiveDate::from_ymd_opt(
                                        today.year(),
                                        today.month(),
                                        1,
                                    )
                                    .unwrap_or(today),
                                };
                                let from = start.format("%Y-%m-%d").to_string();
                                let to = today.format("%Y-%m-%d").to_string();
                                s.desk.agents_panel.fields[1]
                                    .update(cx, |f, cx| f.set_value(from, w, cx));
                                s.desk.agents_panel.fields[2]
                                    .update(cx, |f, cx| f.set_value(to, w, cx));
                                s.apply_agent_filters(cx);
                            },
                        )
                    }))
                    .child(btn(cx, "ses-filter", "筛选", false, |s, _, cx| {
                        s.apply_agent_filters(cx)
                    }))
                    .child(ghost_tool(
                        cx,
                        "ses-reset",
                        "refresh",
                        "重置",
                        "清空所有筛选条件",
                        |s, w, cx| {
                            let p = &mut s.desk.agents_panel;
                            for e in &p.fields {
                                e.update(cx, |f, cx| f.set_value("", w, cx))
                            }
                            p.filters = Default::default();
                            p.filter();
                            cx.notify()
                        },
                    )),
            )
    }

    fn agent_review(&self, r: &api::Review, t: &Session, cx: &Ctx) -> Div {
        let p = &self.desk.agents_panel;
        let mut panel = col()
            .flex_none()
            .gap_2()
            .pl_4()
            .border_l_1()
            .border_color(rgb(kit::tokens().border));
        for warning in &r.warnings {
            panel = panel.child(hint(warning.clone()))
        }
        for previous in &r.previous {
            let id = previous.id;
            panel = panel.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(badge_tone(
                        if previous.suspended {
                            "已暂停"
                        } else {
                            "已保留"
                        },
                        if previous.suspended {
                            BadgeTone::Warning
                        } else {
                            BadgeTone::Success
                        },
                    ))
                    .child(label(format!("{}  {}", when(previous.at), previous.text)).flex_1())
                    .child(small(
                        cx,
                        format!("agent-note-{id}"),
                        "查看资料",
                        false,
                        move |s, _, cx| {
                            s.desk.return_to = Page::Agents;
                            s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx)
                        },
                    )),
            )
        }
        if t.state == State::Review {
            let eligible_ids: Vec<String> = r
                .claims
                .iter()
                .filter(|c| c.eligible())
                .map(|c| c.id.clone())
                .collect();
            if !eligible_ids.is_empty() {
                let all_checked = eligible_ids
                    .iter()
                    .all(|k| p.approved.get(&t.id).is_some_and(|x| x.contains(k)));
                let session_id = t.id.clone();
                let count = eligible_ids.len();
                panel = panel.child(
                    row().flex_wrap().gap_2().child(small(
                        cx,
                        format!("ses-approve-all-{}", t.id.key),
                        if all_checked {
                            format!("取消全选 ({count})")
                        } else {
                            format!("全选可入库结论 ({count})")
                        },
                        all_checked,
                        move |s, _, cx| {
                            let set = s
                                .desk
                                .agents_panel
                                .approved
                                .entry(session_id.clone())
                                .or_default();
                            if all_checked {
                                for k in &eligible_ids {
                                    set.remove(k);
                                }
                            } else {
                                set.extend(eligible_ids.iter().cloned());
                            }
                            cx.notify();
                        },
                    )),
                );
            }
        }
        if r.claims.is_empty() {
            panel = panel.child(label("本版本没有可查看的摘要条目"))
        }
        for (i, c) in r.claims.iter().enumerate() {
            let mut top = row()
                .flex_wrap()
                .gap_2()
                .child(badge_tone(c.label(), BadgeTone::Accent));
            if c.reviewed {
                top = top.child(hint("已由模型复核"))
            }
            if c.automatic {
                top = top.child(badge_tone("已自动私密收录", BadgeTone::Success))
            }
            if !c.implementation.is_empty() {
                top = top.child(hint(c.implementation.clone()))
            }
            if t.state == State::Review && c.eligible() {
                let id = t.id.clone();
                let key = c.id.clone();
                let on = p.approved.get(&id).is_some_and(|x| x.contains(&key));
                top = top.child(checkbox(
                    cx,
                    format!("ses-approve-{i}"),
                    "核实此结论并选中入库",
                    on,
                    false,
                    move |s, next, _, cx| {
                        let set = s.desk.agents_panel.approved.entry(id.clone()).or_default();
                        if next {
                            set.insert(key.clone());
                        } else {
                            set.remove(&key);
                        }
                        cx.notify()
                    },
                ))
            }
            panel = panel.child(top).child(div().child(c.text.clone()));
            for e in &c.evidence {
                let who = match e.role.as_str() {
                    "user" => "用户",
                    "assistant" => "助手",
                    "tool" => "工具结果",
                    _ => "设计文档（修改时间）",
                };
                panel = panel.child(hint(format!("{who}   {}   {}", when(e.at), e.text)))
            }
            for note in &c.notes {
                panel = panel.child(label(note.clone()))
            }
            if !c.blocked.is_empty() {
                panel = panel.child(badge_tone(c.blocked.clone(), BadgeTone::Danger))
            }
        }
        panel
    }
    fn agent_card(&self, t: &Session, cx: &Ctx) -> AnyElement {
        let p = &self.desk.agents_panel;
        let open = p.opened.as_ref().filter(|r| r.item == t.id);
        let picked = p.selected.contains(&t.id);
        let mut heading = row().w_full().flex_wrap().gap_2();
        if selectable(t, p.filters.status) {
            let id = t.id.clone();
            heading = heading.child(checkbox(
                cx,
                format!("ses-pick-{}", id.key),
                "",
                picked,
                false,
                move |s, next, _, cx| {
                    let p = &mut s.desk.agents_panel;
                    if next {
                        p.selected.insert(id.clone());
                    } else {
                        p.selected.remove(&id);
                    }
                    p.docs = false;
                    cx.notify()
                },
            ));
        }
        let tone = match t.state {
            State::Done => BadgeTone::Success,
            State::Review => BadgeTone::Warning,
            State::Failed | State::Unavailable => BadgeTone::Danger,
            State::Ignored => BadgeTone::Neutral,
            State::New | State::Updated => BadgeTone::Accent,
        };
        heading = heading
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .flex_1()
                    .min_w(px(120.))
                    .line_clamp(2)
                    .child(t.title.clone()),
            )
            .child(badge_tone(t.kind.name(), BadgeTone::Neutral))
            .child(badge_tone(
                if t.outcome.is_empty() {
                    STATES[state(t)].into()
                } else {
                    t.outcome.clone()
                },
                tone,
            ));
        if t.archived {
            heading = heading.child(badge_tone("已归档", BadgeTone::Neutral));
        }
        if !t.parent.is_empty() {
            heading = heading.child(badge_tone("子会话", BadgeTone::Neutral));
        }
        if matches!(t.state, State::Review | State::Done) {
            let id = t.id.clone();
            let showing = open.is_some();
            heading = heading.child(small(
                cx,
                format!("ses-view-{}", id.key),
                if showing {
                    "收起"
                } else if t.state == State::Review {
                    "核对结论"
                } else {
                    "查看摘要"
                },
                showing,
                move |s, _, cx| {
                    if showing {
                        s.desk.agents_panel.opened = None;
                        cx.notify()
                    } else {
                        s.agent_send(Command::Review(id.clone()), cx)
                    }
                },
            ));
        }

        let meta_text = format!(
            "{} · 开始 {} · 最后活动 {} · 版本 {} · 已入库 {} 条（自动私密 {}）",
            projects(t).join(" · "),
            when(t.started),
            when(t.updated),
            t.id.revision,
            t.published,
            t.automatic
        );
        let uuid_tip = t.uuid.clone();
        let meta_el = div()
            .id(format!("ses-meta-{}", t.id.key))
            .w_full()
            .min_w_0()
            .when(!uuid_tip.is_empty(), |d| {
                d.tooltip(move |w, cx| {
                    gpui::component::tooltip::Tooltip::new(format!("会话 UUID：{uuid_tip}"))
                        .build(w, cx)
                })
            })
            .child(hint(meta_text));
        let mut body = kb_card_body().child(heading).child(meta_el);
        if !t.reason.is_empty() {
            body = body.child(label(t.reason.clone()));
        }
        if let Some(r) = open {
            body = body
                .child(card_divider())
                .child(self.agent_review(r, t, cx));
        }

        let can_reanalyze = matches!(t.state, State::Review | State::Done)
            && self.desk.agents.model.is_some()
            && !t.private_only;
        let can_undo = t.automatic > 0;
        let is_ignored = t.state == State::Ignored;
        let can_ignore = matches!(state(t), 2..=5);
        let session = t.clone();
        let owner = cx.weak_entity();
        let card_el = surface_card(format!("ses-card-{}", t.id.key), picked).child(body);
        if can_reanalyze || can_undo || is_ignored || can_ignore {
            kit::row_actions(
                card_el,
                format!("ses-more-{}", t.id.key),
                "会话操作",
                move |mut menu, _, _| {
                    if can_reanalyze {
                        let re_owner = owner.clone();
                        let s_clone = session.clone();
                        menu = menu.item(kit::menu_item(
                            if s_clone.published > 0 {
                                "检查知识变更"
                            } else {
                                "用模型重新分析"
                            },
                            move |_, _, cx| {
                                let _ = re_owner.update(cx, |s, cx| {
                                    if !s.busy {
                                        let mode = s.desk.agents_panel.mode;
                                        s.agent_parse(vec![s_clone.clone()], mode, cx)
                                    }
                                });
                            },
                        ));
                    }
                    if can_undo {
                        let undo_owner = owner.clone();
                        let id = session.id.clone();
                        let text = format!(
                            "确认撤销「{}」当前版本的 {} 条自动私密收录？",
                            session.title, session.automatic
                        );
                        menu = menu.item(kit::menu_item("撤销自动入库", move |_, _, cx| {
                            let _ = undo_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    let id = id.clone();
                                    s.confirm(text.clone(), cx, move |s, _, cx| {
                                        s.desk.agents_panel.opened = None;
                                        s.agent_send(Command::Undo(id), cx)
                                    })
                                }
                            });
                        }));
                    }
                    if is_ignored {
                        let res_owner = owner.clone();
                        let id = session.id.clone();
                        menu = menu.item(kit::menu_item("恢复处理", move |_, _, cx| {
                            let _ = res_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.agent_send(Command::Ignore(id.clone(), Ignore::Restore), cx)
                                }
                            });
                        }));
                    } else if can_ignore {
                        for (ignore, name) in [
                            (Ignore::Revision, "本版本不收录"),
                            (Ignore::Always, "始终忽略此会话"),
                        ] {
                            let ig_owner = owner.clone();
                            let id = session.id.clone();
                            menu = menu.item(kit::menu_item(name, move |_, _, cx| {
                                let _ = ig_owner.update(cx, |s, cx| {
                                    if !s.busy {
                                        s.agent_send(Command::Ignore(id.clone(), ignore), cx)
                                    }
                                });
                            }));
                        }
                    }
                    menu
                },
            )
            .into_any_element()
        } else {
            card_el.into_any_element()
        }
    }
    fn agent_header(&self, filtered: &[&Session], shown: &[&Session], cx: &Ctx) -> Div {
        let p = &self.desk.agents_panel;
        let v = &self.desk.agents;
        let f = &p.filters;
        let mut area = col().w_full().gap_3();
        if p.sources || v.settings.enabled.is_empty() {
            area = area.child(self.agent_sources(cx))
        }
        for warning in &v.warnings {
            area = area.child(banner(BadgeTone::Warning, warning.clone()))
        }
        if !p.result.is_empty() {
            area = area.child(banner(BadgeTone::Accent, p.result.clone()))
        }
        area = area.child(self.agent_filters(cx));
        let mut line = row()
            .flex_wrap()
            .w_full()
            .gap_2()
            .child(hint(format!("匹配 {} 个会话", filtered.len())));
        for (all, items) in [(false, shown), (true, filtered)] {
            let ids = items
                .iter()
                .filter(|t| selectable(t, f.status))
                .map(|t| t.id.clone())
                .collect::<Vec<_>>();
            if ids.is_empty() || (all && filtered.len() == shown.len()) {
                continue;
            }
            let checked = ids.iter().all(|id| p.selected.contains(id));
            line = line.child(checkbox(
                cx,
                format!("ses-all-{all}"),
                format!(
                    "{} ({})",
                    if all {
                        "选择全部匹配"
                    } else {
                        "选择已加载"
                    },
                    ids.len()
                ),
                checked,
                false,
                move |s, next, _, cx| {
                    let p = &mut s.desk.agents_panel;
                    if !next {
                        for id in &ids {
                            p.selected.remove(id);
                        }
                    } else {
                        p.selected.extend(ids.clone());
                    }
                    p.docs = false;
                    cx.notify()
                },
            ))
        }
        area = area.child(line);
        if shown.is_empty() {
            area = area.child(kit::empty(
                if v.settings.enabled.is_empty() {
                    "请先在来源设置中启用至少一个来源"
                } else {
                    "当前筛选下没有会话"
                },
                false,
            ));
        }
        area
    }
    pub(crate) fn agents_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.agents_panel;
        let v = &self.desk.agents;
        let f = &p.filters;
        let header = page_header(
            row()
                .gap_2()
                .child(title("AI 会话"))
                .child(hint(format!("上次扫描 · {}", when(v.last_scan)))),
            kit::toolbar()
                .child(kit::tool(
                    cx,
                    "ses-sources",
                    "sliders",
                    format!("来源设置 ({})", v.settings.enabled.len()),
                    "管理本机 AI 会话来源目录与自动扫描",
                    kit::ActionStyle::toggle(p.sources),
                    |s, _, cx| {
                        let p = &mut s.desk.agents_panel;
                        p.sources = !p.sources;
                        cx.notify()
                    },
                ))
                .child(btn(cx, "ses-scan", "重新扫描", false, |s, _, cx| {
                    s.agent_send(Command::Scan, cx)
                })),
        );
        let progress_banner = (p.total > 0 || v.progress.is_some()).then(|| {
            let msg = v
                .progress
                .as_ref()
                .map(|x| {
                    format!(
                        "{} {}/{} · 请求 {} 次 · 已接收 {} 字",
                        x.stage, x.part, x.parts, x.request, x.characters
                    )
                })
                .unwrap_or_default();
            let collapsed = p.progress_collapsed;
            let text = if collapsed {
                format!(
                    "处理中 {}/{}（{} 秒）",
                    p.done,
                    p.total,
                    p.started.elapsed().as_secs()
                )
            } else {
                format!(
                    "第 {} 批 · 累计 {}/{} · {msg} · 已耗时 {} 秒",
                    p.done / 200 + 1,
                    p.done,
                    p.total,
                    p.started.elapsed().as_secs()
                )
            };
            banner(BadgeTone::Accent, text)
                .child(small(
                    cx,
                    "ses-progress-toggle",
                    if collapsed { "展开" } else { "收起" },
                    false,
                    |s, _, cx| {
                        s.desk.agents_panel.progress_collapsed =
                            !s.desk.agents_panel.progress_collapsed;
                        cx.notify();
                    },
                ))
                .child(btn(
                    cx,
                    "ses-stop",
                    if p.cancel {
                        "正在停止…"
                    } else {
                        "停止后续处理"
                    },
                    false,
                    |s, _, cx| {
                        s.desk.agents_panel.cancel = true;
                        s.desk.agents_panel.queue.clear();
                        cx.notify()
                    },
                ))
        });
        let matched = v
            .tasks
            .iter()
            .enumerate()
            .filter(|(_, t)| f.matches(t, f.status, true))
            .map(|(i, _)| i)
            .collect::<Vec<_>>();
        let filtered = matched.iter().map(|&i| &v.tasks[i]).collect::<Vec<_>>();
        let total = matched.len();
        let loaded = p.loaded.loaded(PAGE, total);
        let epoch = p.loaded.epoch;
        let area = p
            .rows
            .render(loaded + 1 + usize::from(total > 0), cx, move |s, i, cx| {
                let v = &s.desk.agents;
                if i == 0 {
                    let filtered = matched
                        .iter()
                        .filter_map(|&i| v.tasks.get(i))
                        .collect::<Vec<_>>();
                    return full_cell(
                        s.agent_header(&filtered, &filtered[..loaded.min(filtered.len())], cx)
                            .mb_1(),
                    )
                    .into_any_element();
                }
                if i > loaded {
                    return full_cell(kit::more(
                        cx,
                        "agents-more",
                        loaded,
                        Some(total),
                        s.busy,
                        false,
                        move |s, _, cx| {
                            if s.desk.page == Page::Agents
                                && s.desk
                                    .agents_panel
                                    .loaded
                                    .advance(epoch, loaded, PAGE, total)
                            {
                                cx.notify()
                            }
                        },
                    ))
                    .into_any_element();
                }
                let Some(t) = v.tasks.get(matched[i - 1]) else {
                    return div().w_full().into_any_element();
                };
                full_cell(s.agent_card(t, cx)).into_any_element()
            });
        let selected = filtered
            .iter()
            .filter(|t| p.selected.contains(&t.id) && selectable(t, f.status))
            .map(|t| (**t).clone())
            .collect::<Vec<_>>();
        let approved = v
            .tasks
            .iter()
            .filter(|t| {
                f.matches(t, 5, true) && p.approved.get(&t.id).is_some_and(|c| !c.is_empty())
            })
            .cloned()
            .collect::<Vec<_>>();
        let show_opts = p
            .batch_options_open
            .unwrap_or(!self.desk.records_panel.short);
        let mut secondary = col().gap_2().flex_none().w_full();
        let mut has_secondary = false;
        let mut bottom = col().gap_2().flex_none().w_full();
        if !selected.is_empty() || matches!(f.status, 5 | 6 | 9 | 1) {
            has_secondary = true;
            let mode_idx = match p.mode {
                Ingest::Auto => 0,
                Ingest::Manual => 1,
                Ingest::Summary => 2,
                Ingest::Local => 0,
            };
            secondary = secondary.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(hint("模型处理方式"))
                    .child(segmented(
                        cx,
                        "ses-mode",
                        ["智能私密自动入库", "人工审核", "仅生成摘要"],
                        mode_idx,
                        |s, i, _, cx| {
                            s.desk.agents_panel.mode = match i {
                                1 => Ingest::Manual,
                                2 => Ingest::Summary,
                                _ => Ingest::Auto,
                            };
                            cx.notify()
                        },
                    ))
                    .child(checkbox(
                        cx,
                        "ses-docs",
                        "单会话附加引用设计文档",
                        p.docs,
                        false,
                        |s, next, _, cx| {
                            s.desk.agents_panel.docs = next;
                            cx.notify()
                        },
                    )),
            );
        }
        if selected.len() == 1 {
            let draft = self.policy_draft();
            let mut candidates = v.policies.clone();
            if let Some((name, p)) = &draft {
                candidates.retain(|(n, _)| n != name);
                candidates.insert(0, (name.clone(), *p));
            }
            candidates
                .retain(|(_, p)| p.recipe == Some(dj_studio::processing::Recipe::Conversation));
            if !candidates.is_empty() {
                has_secondary = true;
                let item = selected[0].id.clone();
                let token = v.token;
                let labels = candidates
                    .iter()
                    .map(|(n, _)| {
                        if draft.as_ref().is_some_and(|(name, _)| name == n) {
                            format!("{n}（未保存）")
                        } else {
                            n.clone()
                        }
                    })
                    .collect::<Vec<_>>();
                secondary = secondary.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(select(
                            cx,
                            "agent-try",
                            "试跑会话",
                            labels,
                            None,
                            move |s, i, _, cx| {
                                let (space, policy) = &candidates[i];
                                s.agent_send(
                                    Command::TryDistill {
                                        token,
                                        item: item.clone(),
                                        space: space.clone(),
                                        policy: *policy,
                                    },
                                    cx,
                                )
                            },
                        ))
                        .child(hint("仅在本机预估，不调用模型、不入库")),
                );
            }
            if v.notice.starts_with("会话试跑") {
                bottom = bottom.child(label(v.notice.clone()))
            }
        }
        if !selected.is_empty() {
            let targets = v
                .policies
                .iter()
                .filter(|(_, p)| p.recipe == Some(dj_studio::processing::Recipe::Conversation))
                .cloned()
                .collect::<Vec<_>>();
            if !targets.is_empty() {
                let mut actions = Vec::new();
                for (name, policy) in targets {
                    if !matches!(f.status, 6 | 9) {
                        actions.push((
                            format!("{name} · 本地提炼"),
                            name.clone(),
                            policy.rev,
                            false,
                        ));
                    }
                    if policy.ask_ai && v.model.is_some() {
                        actions.push((format!("{name} · 询问模型"), name, policy.rev, true));
                    }
                }
                if !actions.is_empty() {
                    has_secondary = true;
                    let items = selected.clone();
                    secondary = secondary.child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(select(
                                cx,
                                "agent-distill",
                                "会话提炼 · 选择空间",
                                actions.iter().map(|a| a.0.clone()).collect::<Vec<_>>(),
                                None,
                                move |s, i, _, cx| {
                                    let (_, space, rev, model) = &actions[i];
                                    s.distill(items.clone(), space.clone(), *rev, *model, cx)
                                },
                            ))
                            .child(hint("仅用户与助手片段，逐条核实后收录")),
                    );
                }
            }
        }
        if has_secondary && show_opts {
            bottom = bottom.child(secondary);
        }
        if !selected.is_empty() {
            let mut batch = row()
                .flex_wrap()
                .gap_2()
                .child(badge_tone(
                    format!("已选 {} 个会话", selected.len()),
                    BadgeTone::Accent,
                ))
                .child(small(cx, "ses-clear", "清空", false, |s, _, cx| {
                    s.desk.agents_panel.selected.clear();
                    cx.notify()
                }));
            if has_secondary {
                batch = batch.child(small(
                    cx,
                    "ses-opts-toggle",
                    if show_opts { "收起处理选项" } else { "更多处理选项" },
                    show_opts,
                    move |s, _, cx| {
                        s.desk.agents_panel.batch_options_open = Some(!show_opts);
                        cx.notify();
                    },
                ));
            }
            if !matches!(f.status, 6 | 9) {
                let items = selected.clone();
                batch = batch.child(btn(
                    cx,
                    "ses-local",
                    "本地解析",
                    true,
                    move |s, _, cx| s.agent_parse(items.clone(), Ingest::Local, cx),
                ))
            }
            if v.model.is_some() {
                batch = batch.child(btn(
                    cx,
                    "ses-model",
                    if matches!(f.status, 6 | 9) {
                        "批量用模型重新处理"
                    } else {
                        "使用配置模型"
                    },
                    false,
                    move |s, _, cx| s.agent_parse(selected.clone(), s.desk.agents_panel.mode, cx),
                ))
            } else {
                batch = batch.child(hint("请在知识库设置中开启 AI 处理并配置全局模型"))
            }
            bottom = bottom.child(batch)
        } else if has_secondary && !show_opts {
            bottom = bottom.child(row().flex_wrap().gap_2().child(small(
                cx,
                "ses-opts-toggle",
                "更多处理选项",
                false,
                move |s, _, cx| {
                    s.desk.agents_panel.batch_options_open = Some(!show_opts);
                    cx.notify();
                },
            )));
        }
        if !approved.is_empty() {
            let count: usize = approved.iter().map(|t| p.approved[&t.id].len()).sum();
            let restricted = approved.iter().any(|t| t.private_only);
            let mut buttons = row()
                .flex_wrap()
                .gap_2()
                .child(badge_tone(format!("已核实 {count} 条"), BadgeTone::Success))
                .child(small(
                    cx,
                    "ses-clear-checked",
                    "清空结论选择",
                    false,
                    |s, _, cx| {
                        s.desk.agents_panel.approved.clear();
                        cx.notify()
                    },
                ));
            if restricted {
                buttons = buttons.child(hint("本批仅允许私密收录"));
            } else {
                buttons = buttons.child(segmented(
                    cx,
                    "ses-private-mode",
                    ["私密", "普通发布"],
                    usize::from(!p.private),
                    |s, i, _, cx| {
                        s.desk.agents_panel.private = i == 0;
                        cx.notify()
                    },
                ));
            }
            bottom = bottom.child(buttons.child(btn(
                cx,
                "ses-publish",
                "批量入库",
                true,
                move |s, _, cx| s.agent_publish(approved.clone(), cx),
            )))
        }
        stack()
            .p_5()
            .gap(kit::space(1.5))
            .child(header)
            .when_some(progress_banner, |el, b| el.child(b))
            .child(area)
            .child(bottom)
    }
}
fn when(stamp: i64) -> String {
    chrono::DateTime::from_timestamp(stamp, 0)
        .filter(|_| stamp > 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "暂无".into())
}
fn scope(items: &[Session]) -> String {
    let counts = Kind::ALL
        .into_iter()
        .filter_map(|k| {
            let n = items.iter().filter(|t| t.kind == k).count();
            (n > 0).then(|| format!("{} {n} 个", k.name()))
        })
        .collect::<Vec<_>>()
        .join(" · ");
    let titles = items
        .iter()
        .take(8)
        .map(|t| short(&t.title, 44))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{counts}\n{titles}{}",
        if items.len() > 8 { "\n…" } else { "" }
    )
}
