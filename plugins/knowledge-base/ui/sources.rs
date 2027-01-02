//! Native connector management and source review. Only the draft contains
//! an unsaved credential. The trusted core owns all paths and requests.
use super::*;
use dj_studio::{
    sources::{
        Action as Delta, Config, Draft, Mode as PlanMode, Op as S, Preview, Status as SourceStatus,
    },
    Provider,
};
use std::collections::HashSet;
mod details;
mod editor;
mod review;
use dj_studio::processing::{choose, Policy, Recipe};

fn provider_label(provider: Provider) -> &'static str {
    match provider {
        Provider::Jira => "Jira",
        Provider::Confluence => "Confluence",
    }
}

#[derive(Default)]
pub(crate) struct Panel {
    fields: HashMap<&'static str, Entity<InputState>>,
    edit: Option<Config>,
    edit_baseline: Option<Config>,
    num_error: String,
    choices: Vec<(String, String)>,
    choice_query: String,
    scope: continuation::Batch,
    choice_rows: Rows,
    quick: u64,
    local: bool,
    selected: HashSet<i64>,
    spaces: Vec<(String, bool)>,
    policies: Vec<(String, Policy)>,
    detail_rows: Rows,
    detail_pending: bool,
    detail_status: String,
    details: Option<dj_studio::sources::Details>,
    types: Vec<(String, String)>,
    refresh_ai: bool,
    groups: [bool; 4],
    exceptions: HashMap<String, Delta>,
    nonce: u64,
    polling: bool,
    focus: Option<u64>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let mut fields = HashMap::new();
        for (id, prompt) in [
            ("name", "连接器名称"),
            ("base", "https://example.org/wiki"),
            ("account", "用户名 / 邮箱"),
            ("token", "编辑时留空保留凭据"),
            ("keys", "ERP, DOCS"),
            ("choice_filter", "筛选空间/项目 Key 或名称"),
            ("pages", "123456, 789012"),
            ("labels", "可选，以逗号分隔"),
            ("extra", "与所选范围按 AND 组合"),
            ("space", "工作"),
            ("category", "留空按来源自动分类"),
            ("kind", "reference"),
            ("minutes", "5–1440"),
            ("limit", "1–50000"),
            ("delay", "0–5000"),
            ("quick", "页面链接、页面 ID、问题 Key 或数字 ID"),
            ("find", "搜索标题、路径或分类"),
        ] {
            let input = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(prompt)
                    .masked(id == "token")
            });
            if id == "choice_filter" {
                cx.subscribe_in(&input, w, |s, f, e: &InputEvent, _, cx| {
                    if matches!(e, InputEvent::Change) {
                        let p = &mut s.desk.sources_panel;
                        p.choice_query = f.read(cx).value().trim().to_lowercase();
                        p.scope.reset();
                        p.choice_rows.reset();
                        cx.notify();
                    }
                })
                .detach();
            }
            fields.insert(id, input);
        }
        Self {
            fields,
            ..Default::default()
        }
    }
    fn is_edit_dirty(&self, cx: &App) -> bool {
        let (Some(edit), Some(base)) = (&self.edit, &self.edit_baseline) else {
            return false;
        };
        if !self.val("token", cx).is_empty() {
            return true;
        }
        let split_csv = |s: String| -> Vec<String> {
            s.split([',', '，', '、', ';', '；', '\n'])
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(str::to_string)
                .collect()
        };
        edit.provider != base.provider
            || edit.cloud != base.cloud
            || edit.basic != base.basic
            || edit.direct != base.direct
            || edit.allow_http != base.allow_http
            || edit.private != base.private
            || edit.mirror != base.mirror
            || edit.comments != base.comments
            || edit.enabled != base.enabled
            || edit.ai != base.ai
            || edit.recipe != base.recipe
            || self.val("name", cx) != base.name
            || self.val("base", cx) != base.base
            || self.val("account", cx) != base.account
            || split_csv(self.val("keys", cx)) != base.keys
            || split_csv(self.val("pages", cx)) != base.pages
            || split_csv(self.val("labels", cx)) != base.labels
            || self.val("extra", cx) != base.extra
            || self.val("space", cx) != base.space
            || self.val("category", cx) != base.category
            || self.val("kind", cx) != base.kind
            || self.val("minutes", cx) != base.minutes.to_string()
            || self.val("limit", cx) != base.limit.to_string()
            || self.val("delay", cx) != base.delay.to_string()
    }
    fn val(&self, id: &str, cx: &App) -> String {
        self.fields[id].read(cx).value().trim().to_string()
    }
    fn set(&self, id: &str, v: &str, w: &mut Window, cx: &mut Ctx) {
        self.fields[id].update(cx, |f, cx| f.set_value(v.to_owned(), w, cx));
    }
    fn field(&self, id: &str, text: impl Into<SharedString>) -> Div {
        col()
            .flex_1()
            .min_w(px(140.))
            .gap_1()
            .child(hint(text))
            .child(kit::input(&self.fields[id]))
    }
    fn clear_token(&mut self, w: &mut Window, cx: &mut Ctx) {
        self.fields.insert(
            "token",
            cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("编辑时留空保留凭据")
                    .masked(true)
            }),
        );
    }
}
impl Desktop {
    pub(crate) fn received_sources(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &self.desk.sources;
        let p = &mut self.desk.sources_panel;
        self.notice = v.notice.clone();
        if v.reset {
            p.spaces = v.spaces.clone();
            p.policies = v.policies.clone();
            p.types = v.types.clone();
            p.refresh_ai = false;
            p.set("find", "", w, cx);
        }
        p.detail_pending = false;
        if let Some(details) = &v.details {
            if details.offset == 0 {
                p.detail_rows.reset();
                if p.details.as_ref().is_some_and(|old| old.run != details.run) {
                    p.detail_status.clear();
                }
                p.details = Some(details.clone());
            } else if let Some(list) = p.details.as_mut().filter(|l| {
                l.run == details.run
                    && l.filter == details.filter
                    && l.items.len() == details.offset
            }) {
                list.items.extend_from_slice(&details.items);
            }
            return;
        }
        p.details = None;
        if let Some(n) = v.remap {
            if p.nonce != n {
                p.nonce = n;
                p.selected = v.matched.iter().copied().collect();
            }
        }
        if v.reset || v.inspected {
            p.selected.clear();
            p.focus = None;
            p.local = false;
            p.exceptions.clear();
        }
        if v.saved || v.reset || v.inspected {
            p.edit = None;
            p.edit_baseline = None;
            p.num_error.clear();
            p.choices.clear();
            p.choice_query.clear();
            p.set("choice_filter", "", w, cx);
            p.clear_token(w, cx);
        }
        if let Some(choices) = &v.choices {
            p.choices = choices.clone();
            p.choice_query.clear();
            p.set("choice_filter", "", w, cx);
            p.scope.reset();
            p.choice_rows.reset();
        }
        if v.inspected || v.remap.is_some() || v.local_total > 0 {
            p.local = true;
            p.edit = None;
            p.edit_baseline = None;
        }
        if let Some(plan) = &v.preview {
            if p.edit.is_some() {
                self.notice = "后台同步预览已就绪，请先保存或取消当前连接器编辑。".into();
            } else {
                p.local = false;
                p.focus = None;
                if p.nonce != plan.nonce {
                    p.nonce = plan.nonce;
                    p.exceptions.clear();
                    p.groups = match plan.mode {
                        PlanMode::Range => [true, false, false, false],
                        PlanMode::Quick(_) => [true, true, true, false],
                        _ => [true, true, false, true],
                    };
                }
            }
        }
        if !v.configs.iter().any(|c| c.id == p.quick) {
            p.quick = v.configs.first().map(|c| c.id).unwrap_or_default();
        }
        if v.changed {
            self.desk.count = 0;
        }
        if p.polling || v.preview.is_some() {
            return;
        }
        let next = p
            .focus
            .filter(|id| v.states.iter().any(|s| s.id == *id && s.running))
            .or_else(|| v.states.iter().find(|s| s.running).map(|s| s.id));
        if let Some(id) = next {
            p.polling = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(750))
                    .await;
                let _ = this.update(cx, |s, cx| {
                    let p = &mut s.desk.sources_panel;
                    p.polling = false;
                    if s.desk.page == Page::Connections
                        && !s.busy
                        && p.details.is_none()
                        && s.desk.sources.preview.is_none()
                    {
                        s.source_send(S::Poll(id), cx)
                    }
                });
            })
            .detach();
        }
    }
    fn source_send(&mut self, op: S, cx: &mut Ctx) {
        let p = &mut self.desk.sources_panel;
        match &op {
            S::Refresh => {
                p.local = false;
                p.edit = None;
                p.edit_baseline = None;
                p.num_error.clear();
                p.focus = None;
                p.selected.clear();
            }
            S::Start(id, _) => {
                p.focus = Some(*id);
                p.local = false;
            }
            S::Scan(_) => {
                if !p.local || self.desk.sources.remap.is_some() || self.desk.sources.inspected {
                    p.selected.clear();
                }
                p.local = true;
            }
            S::Remap(_) | S::ApplyRemap(..) | S::Resync(..) | S::Forget(_) => {
                p.local = true;
                p.selected.clear();
            }
            S::Apply { .. } => {
                self.desk.count = 0;
            }
            _ => {}
        }
        self.request(Op::Sources(Box::new(op)), None, cx)
    }
    fn source_start(&mut self, id: u64, mode: PlanMode, cx: &mut Ctx) {
        let Some(c) = self.desk.sources.configs.iter().find(|c| c.id == id) else {
            self.alert("请先创建连接器", cx);
            return;
        };
        if !c.has_secret {
            self.alert("该连接器尚未配置凭据，请先编辑", cx);
            return;
        }
        let scope = match &mode {
            PlanMode::Quick(raw) => {
                if raw.trim().is_empty() {
                    self.alert("请填写链接或编号", cx);
                    return;
                }
                format!("指定资料 {}", short(raw, 120))
            }
            _ => format!("{} {} {}", c.keys.join("、"), c.pages.join("、"), c.extra),
        };
        let msg = format!(
            "使用保存的凭据只读查询 {}？\n\n{}\n范围  {}\n\n读取后先预览，不会自动发布。{}",
            c.name,
            c.base,
            scope,
            http_warning(c)
        );
        self.confirm(msg, cx, move |s, _, cx| {
            s.source_send(S::Start(id, mode), cx)
        });
    }
    fn source_card(&self, c: &Config, state: Option<&SourceStatus>, cx: &mut Ctx) -> AnyElement {
        let id = c.id;
        let edit = c.clone();
        let state_label = state.map_or("尚未同步", |s| s.state.as_str()).to_owned();
        let state_tone = if state_label.contains("失败") || state_label.contains("错误") {
            BadgeTone::Danger
        } else if state_label.contains("完成") || state_label.contains("正常") {
            BadgeTone::Success
        } else if state_label.contains("运行") || state_label.contains("同步中") {
            BadgeTone::Accent
        } else {
            BadgeTone::Neutral
        };
        let mut body = kb_card_body()
            .child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(badge_tone(provider_label(c.provider), BadgeTone::Accent))
                    .child(section_title(short(&c.name, 30)))
                    .child(badge_tone(
                        if c.private || self.desk.options.private_first {
                            "私密"
                        } else {
                            "普通 · 待审核"
                        },
                        if c.private || self.desk.options.private_first {
                            BadgeTone::Accent
                        } else {
                            BadgeTone::Neutral
                        },
                    ))
                    .child(badge_tone(
                        if c.has_secret {
                            "已保存凭据"
                        } else {
                            "待配置凭据"
                        },
                        if c.has_secret {
                            BadgeTone::Success
                        } else {
                            BadgeTone::Warning
                        },
                    ))
                    .child(div().flex_1())
                    .child(badge_tone(state_label, state_tone)),
            )
            .child(label(short(&c.base, 105)))
            .child(hint(meta_join([
                format!("目标空间：{}", c.space),
                if c.enabled {
                    format!("每 {} 分钟同步", c.minutes)
                } else {
                    "手动同步".into()
                },
                if c.keys.is_empty() && c.pages.is_empty() {
                    "限单条导入".into()
                } else {
                    format!(
                        "范围：{}",
                        short(&format!("{} {}", c.keys.join("、"), c.pages.join("、")), 60)
                    )
                },
            ])));
        if let Some(s) = state {
            body = body.child(hint(if s.project {
                "项目资料 · 按来源结构分段 · 人工审核"
            } else {
                "原方式 · 人工审核"
            }));
            if !s.last.is_empty() {
                body = body.child(hint(format!(
                    "上次同步 {} · 增量游标 {} · 全量核对 {}",
                    s.last,
                    or_dash(&s.cursor),
                    or_dash(&s.full)
                )));
            }
            if !s.result.is_empty() {
                body = body.child(label(s.result.clone()));
            }
            if s.running {
                let row_card = surface_card(format!("src-card-{id}"), false).child(
                    body.child(
                        row()
                            .w_full()
                            .gap_2()
                            .child(label(s.progress.clone()).flex_1())
                            .child(btn(
                                cx,
                                format!("stop-{id}"),
                                "取消同步",
                                false,
                                move |s, _, cx| s.source_send(S::Cancel(id), cx),
                            )),
                    ),
                );
                return row_card.into_any_element();
            }
            if let Some(run) = s.run {
                body = body.child(kb_btn_bar().child(small(
                    cx,
                    format!("src-details-{id}"),
                    "查看明细",
                    false,
                    move |s, _, cx| s.source_send(S::Details(run, String::new(), 0), cx),
                )));
            }
        }
        let owner = cx.weak_entity();
        let owner_mode = owner.clone();
        body = body.child(
            kb_btn_bar()
                .child(btn(
                    cx,
                    format!("run-0-{id}"),
                    "同步预览",
                    false,
                    move |s, _, cx| s.source_start(id, PlanMode::Plan, cx),
                ))
                .child(kit::dropdown(
                    format!("src-sync-more-{id}"),
                    "更多同步",
                    move |mut menu, _, _| {
                        for (text, mode) in [
                            ("增量同步", PlanMode::Incremental),
                            ("按范围导入", PlanMode::Range),
                            ("全量核对", PlanMode::Reconcile),
                        ] {
                            let o = owner_mode.clone();
                            menu = menu.item(kit::menu_item(text, move |_, _, cx| {
                                let _ = o.update(cx, |s, cx| {
                                    if !s.busy {
                                        s.source_start(id, mode.clone(), cx)
                                    }
                                });
                            }));
                        }
                        menu
                    },
                )),
        );
        kit::row_actions(
            surface_card(format!("src-card-{id}"), false).child(body),
            format!("src-more-{id}"),
            "连接器操作",
            move |menu, _, _| {
                let edit_owner = owner.clone();
                let edit_cfg = edit.clone();
                let del_owner = owner.clone();
                menu.item(kit::menu_item("编辑连接器", move |_, w, cx| {
                    let _ = edit_owner.update(cx, |s, cx| {
                        if !s.busy {
                            s.source_edit(edit_cfg.clone(), w, cx)
                        }
                    });
                }))
                .item(kit::menu_item("删除连接器", move |_, _, cx| {
                    let _ = del_owner.update(cx, |s, cx| {
                        if !s.busy {
                            s.confirm(
                                "删除本机保存的连接器、凭据及同步状态？已收录的本地资料会保留，原站点无变化。",
                                cx,
                                move |s, _, cx| s.source_send(S::Delete(id), cx),
                            )
                        }
                    });
                }))
            },
        )
        .into_any_element()
    }
    fn source_home(&self, cx: &mut Ctx) -> Div {
        let v = &self.desk.sources;
        let p = &self.desk.sources_panel;
        let mut page = page_container(1040.)
            .child(page_header(
                title("数据来源"),
                kit::toolbar()
                    .child(btn(cx, "src-add-c", "接入 Confluence", true, |s, w, cx| {
                        s.source_edit(Config::new(Provider::Confluence), w, cx)
                    }))
                    .child(btn(cx, "src-add-j", "接入 Jira", false, |s, w, cx| {
                        s.source_edit(Config::new(Provider::Jira), w, cx)
                    }))
                    .child(ghost_tool(
                        cx,
                        "src-refresh",
                        "refresh",
                        "",
                        "刷新连接器状态",
                        |s, _, cx| s.source_send(S::Refresh, cx),
                    )),
            ))
            .child(hint(
                "使用只读请求同步资料。新连接器默认私密，定时任务默认关闭，请使用仅具查看权限的账号。",
            ));
        for c in &v.configs {
            page = page.child(self.source_card(c, v.states.iter().find(|s| s.id == c.id), cx));
        }
        if !v.configs.is_empty() {
            let picker = if v.configs.len() <= 4 {
                let ids: Vec<u64> = v.configs.iter().map(|c| c.id).collect();
                let active = ids.iter().position(|id| *id == p.quick).unwrap_or(0);
                div().child(segmented(
                    cx,
                    "src-quick-seg",
                    v.configs.iter().map(|c| short(&c.name, 16)),
                    active,
                    move |s, i, _, cx| {
                        if let Some(&id) = ids.get(i) {
                            s.desk.sources_panel.quick = id;
                            cx.notify()
                        }
                    },
                ))
            } else {
                let ids: Vec<u64> = v.configs.iter().map(|c| c.id).collect();
                let names: Vec<String> = v.configs.iter().map(|c| short(&c.name, 22)).collect();
                let active = ids.iter().position(|id| *id == p.quick);
                let current = active
                    .map(|i| names[i].clone())
                    .unwrap_or_else(|| "选择连接器".into());
                div().child(select(
                    cx,
                    "src-quick-select",
                    current,
                    names,
                    active,
                    move |s, i, _, cx| {
                        if let Some(&id) = ids.get(i) {
                            s.desk.sources_panel.quick = id;
                            cx.notify()
                        }
                    },
                ))
            };
            page = page.child(
                card()
                    .flex_none()
                    .w_full()
                    .gap_3()
                    .child(section_title("单页快速导入"))
                    .when(v.configs.len() > 1, |c| c.child(picker))
                    .child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .gap_2()
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(160.))
                                    .child(kit::input(&p.fields["quick"])),
                            )
                            .child(btn(
                                cx,
                                "quick-fetch",
                                "读取并预览",
                                false,
                                |s, _, cx| {
                                    let p = &s.desk.sources_panel;
                                    s.source_start(p.quick, PlanMode::Quick(p.val("quick", cx)), cx)
                                },
                            )),
                    ),
            );
        }
        page.child(
            card()
                .flex_none()
                .w_full()
                .gap_3()
                .child(section_title("原文件与本地资料"))
                .child(hint(
                    "检查已收录文件是否发生变化，按需重新提取；文件移动后可按内容匹配新位置。",
                ))
                .child(
                    kb_btn_bar()
                        .child(btn(
                            cx,
                            "src-local",
                            "检查本地来源",
                            false,
                            |s, _, cx| s.source_send(S::Scan(0), cx),
                        ))
                        .child(btn(cx, "src-file", "选择文件", false, |s, _, cx| {
                            s.pick(Pick::Open, cx, |s, path, _, cx| {
                                s.start_scan(vec![path], cx)
                            })
                        }))
                        .child(btn(cx, "src-dir", "文件工作区", false, |s, w, cx| {
                            s.go(Page::Files, w, cx)
                        })),
                ),
        )
    }
    pub(crate) fn sources_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.sources_panel;
        let v = &self.desk.sources;
        let content = if let Some(details) = &p.details {
            p.detail_rows
                .render(details.items.len() + 2, cx, Self::detail_cell)
                .into_any_element()
        } else if p.edit.is_none() && v.preview.is_some() {
            let count = v.preview.as_ref().map_or(0, |plan| plan.items.len());
            self.kb_rows(Feed::Plan)
                .render(count + 1 + usize::from(count > 0), cx, Self::plan_cell)
                .into_any_element()
        } else if p.edit.is_none() && (p.local || v.inspected) {
            let count = v.local.len();
            self.kb_rows(Feed::Local)
                .render(count + 1 + usize::from(count > 0), cx, Self::local_cell)
                .into_any_element()
        } else {
            let (id, body) = if let Some(c) = &p.edit {
                (
                    "source-edit",
                    page_container(1040.).child(self.source_editor(c, cx)),
                )
            } else {
                ("source-home", self.source_home(cx))
            };
            col()
                .id(id)
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scrollbar()
                .child(body)
                .into_any_element()
        };
        col()
            .min_h_0()
            .w_full()
            .p_5()
            .gap_3()
            .flex_1()
            .when(!v.notice.is_empty(), |r| {
                r.child(banner(BadgeTone::Accent, v.notice.clone()))
            })
            .child(content)
    }
}
fn or_dash(s: &str) -> &str {
    if s.is_empty() {
        "—"
    } else {
        s
    }
}
fn http_warning(c: &Config) -> &'static str {
    if c.base.to_ascii_lowercase().starts_with("http://") {
        "\n警告：HTTP 会以明文传输账号及凭据。"
    } else {
        ""
    }
}

use gpui::component::scroll::ScrollableElement as _;
