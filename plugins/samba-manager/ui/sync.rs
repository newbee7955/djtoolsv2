use super::*;
use crate::dialog::Pick;
use dj_studio::samba::{
    ConflictResolution, SyncActionKind, SyncDirection, SyncRuleDraft, SyncRuleView, SyncTaskState,
};
use gpui::component::scroll::ScrollableElement as _;

#[derive(Clone, Copy)]
enum SyncRuleAction {
    RunNow,
    DryRun,
    Edit,
    Toggle,
    OpenLocal,
    Delete,
}

fn format_ts(sec: i64) -> String {
    chrono::DateTime::from_timestamp(sec, 0)
        .map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "-".into())
}

fn format_ts_ms(ms: i64) -> String {
    if ms <= 0 {
        return "-".into();
    }
    format_ts(ms / 1000)
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 * 1024 {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    } else if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn format_interval(mins: u32) -> String {
    if mins == 60 {
        "每 1 小时".into()
    } else if mins > 60 && mins % 60 == 0 {
        format!("每 {} 小时", mins / 60)
    } else {
        format!("每 {mins} 分钟")
    }
}

fn format_remaining(target_sec: i64) -> String {
    let now = chrono::Utc::now().timestamp();
    let diff = (target_sec - now).max(0);
    if diff == 0 {
        "即将执行".into()
    } else if diff >= 3600 {
        format!("{}小时{}分", diff / 3600, (diff % 3600) / 60)
    } else if diff >= 60 {
        format!("{}分{}秒", diff / 60, diff % 60)
    } else {
        format!("{diff}秒")
    }
}

fn rule_status_badge(rule: &SyncRuleView) -> (&'static str, kit::BadgeTone, u32) {
    let t = kit::tokens();
    match rule.state {
        SyncTaskState::Syncing => ("同步中", kit::BadgeTone::Accent, t.accent),
        SyncTaskState::Paused => ("已暂停", kit::BadgeTone::Neutral, t.muted),
        SyncTaskState::OfflineBackoff => ("远端离线", kit::BadgeTone::Warning, t.warning),
        SyncTaskState::Error => ("有异常", kit::BadgeTone::Danger, t.danger),
        SyncTaskState::Idle => {
            if rule.conflict_count > 0 {
                ("有冲突", kit::BadgeTone::Warning, t.warning)
            } else {
                ("已就绪", kit::BadgeTone::Success, t.success)
            }
        }
    }
}

fn action_meta(action: SyncActionKind) -> (&'static str, kit::BadgeTone) {
    match action {
        SyncActionKind::Upload => ("↑ 上传", kit::BadgeTone::Accent),
        SyncActionKind::Download => ("↓ 下载", kit::BadgeTone::Success),
        SyncActionKind::IgnoredDelete => ("⊘ 忽略删除", kit::BadgeTone::Neutral),
        SyncActionKind::ConflictCopy => ("⚠ 冲突副本", kit::BadgeTone::Warning),
        SyncActionKind::Skipped => ("跳过", kit::BadgeTone::Neutral),
        SyncActionKind::Error => ("失败", kit::BadgeTone::Danger),
    }
}

impl Desktop {
    pub(super) fn smb_open_new_sync_rule(
        &mut self,
        profile_id: Option<String>,
        remote_path: Option<String>,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        if self.desk.smb.profiles.is_empty() {
            self.alert("请先在左侧新增一个 Samba 连接档案", cx);
            return;
        }
        let chosen_prof = profile_id
            .filter(|id| self.desk.smb.profiles.iter().any(|p| &p.id == id))
            .or_else(|| self.desk.smb.active_profile_id.clone())
            .unwrap_or_else(|| self.desk.smb.profiles[0].id.clone());
        let remote_clean = remote_path
            .unwrap_or_default()
            .trim()
            .trim_matches(['/', '\\'])
            .to_string();
        let remote_display = if remote_clean.is_empty() {
            "/".into()
        } else {
            format!("/{remote_clean}")
        };
        let suggested_name = remote_clean
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| format!("{s} 同步"))
            .unwrap_or_default();

        let p = &mut self.desk.smb_panel;
        p.sync_editing_id = None;
        p.sync_profile_id = chosen_prof;
        p.sync_direction = SyncDirection::Bidirectional;
        p.sync_interval_preset = 15;
        p.sync_interval_custom = 15;
        p.sync_ignore_expanded = false;
        p.sync_dry_from_form = false;
        p.sync_name_input
            .update(cx, |f, cx| f.set_value(suggested_name, w, cx));
        p.sync_remote_input
            .update(cx, |f, cx| f.set_value(remote_display, w, cx));
        p.sync_local_input
            .update(cx, |f, cx| f.set_value(String::new(), w, cx));
        p.sync_ignore_input
            .update(cx, |f, cx| f.set_value(String::new(), w, cx));
        p.modal = ModalKind::SyncRule;
        cx.notify();
    }

    pub(super) fn smb_open_edit_sync_rule(
        &mut self,
        rule: SyncRuleView,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let p = &mut self.desk.smb_panel;
        p.sync_editing_id = Some(rule.id);
        p.sync_profile_id = rule.profile_id;
        p.sync_direction = rule.direction;
        p.sync_interval_preset = if matches!(rule.interval_mins, 5 | 15 | 30 | 60) {
            rule.interval_mins
        } else {
            0
        };
        p.sync_interval_custom = rule.interval_mins.max(1);
        p.sync_ignore_expanded = !rule.custom_ignore.trim().is_empty();
        p.sync_dry_from_form = false;
        p.sync_name_input
            .update(cx, |f, cx| f.set_value(rule.name, w, cx));
        p.sync_remote_input
            .update(cx, |f, cx| f.set_value(rule.remote_path, w, cx));
        p.sync_local_input
            .update(cx, |f, cx| f.set_value(rule.local_path, w, cx));
        p.sync_ignore_input
            .update(cx, |f, cx| f.set_value(rule.custom_ignore, w, cx));
        p.modal = ModalKind::SyncRule;
        cx.notify();
    }

    fn read_sync_draft(&self, cx: &App, enabled: bool) -> Result<SyncRuleDraft, String> {
        let p = &self.desk.smb_panel;
        let name = p.sync_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            return Err("请输入同步任务名称".into());
        }
        if p.sync_profile_id.is_empty() {
            return Err("请选择 Samba 连接档案".into());
        }
        let local_path = p.sync_local_input.read(cx).value().trim().to_string();
        if local_path.is_empty() {
            return Err("请选择本机同步目录".into());
        }
        let remote_path = p.sync_remote_input.read(cx).value().trim().to_string();
        let interval_mins = if p.sync_interval_preset == 0 {
            p.sync_interval_custom.clamp(1, 1440)
        } else {
            p.sync_interval_preset
        };
        let custom_ignore = p.sync_ignore_input.read(cx).value().to_string();
        Ok(SyncRuleDraft {
            id: p.sync_editing_id.clone(),
            name,
            profile_id: p.sync_profile_id.clone(),
            remote_path,
            local_path,
            direction: p.sync_direction,
            interval_mins,
            custom_ignore,
            enabled,
        })
    }

    fn smb_run_sync_action(
        &mut self,
        rule_id: &str,
        action: SyncRuleAction,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        if self.busy {
            return;
        }
        let Some(rule) = self
            .desk
            .smb
            .sync
            .rules
            .iter()
            .find(|r| r.id == rule_id)
            .cloned()
        else {
            return;
        };
        match action {
            SyncRuleAction::RunNow => {
                self.desk.smb_panel.selected_sync_rule = Some(rule.id.clone());
                self.smb_dispatch(SmbOp::SyncRunNow { rule_id: rule.id }, cx);
            }
            SyncRuleAction::DryRun => {
                self.desk.smb_panel.sync_dry_from_form = false;
                let draft = SyncRuleDraft {
                    id: Some(rule.id),
                    name: rule.name,
                    profile_id: rule.profile_id,
                    remote_path: rule.remote_path,
                    local_path: rule.local_path,
                    direction: rule.direction,
                    interval_mins: rule.interval_mins,
                    custom_ignore: rule.custom_ignore,
                    enabled: rule.enabled,
                };
                self.smb_dispatch(SmbOp::SyncDryRun { draft }, cx);
            }
            SyncRuleAction::Edit => self.smb_open_edit_sync_rule(rule, w, cx),
            SyncRuleAction::Toggle => {
                self.smb_dispatch(
                    SmbOp::SyncToggleRule {
                        rule_id: rule.id,
                        enabled: !rule.enabled,
                    },
                    cx,
                );
            }
            SyncRuleAction::OpenLocal => {
                self.smb_dispatch(SmbOp::SyncOpenLocalDir { rule_id: rule.id }, cx);
            }
            SyncRuleAction::Delete => {
                let id = rule.id;
                let enabled_count = self
                    .desk
                    .smb
                    .sync
                    .rules
                    .iter()
                    .filter(|r| r.enabled)
                    .count();
                let mut text =
                    "仅移除同步规则与本地快照记录，本机目录和 Samba 共享中的文件都会完整保留。"
                        .to_string();
                if rule.enabled && enabled_count == 1 {
                    text.push_str("\n\n这是当前最后一条启用的任务；删除后关闭 Samba 标签将自动退出后台控制器以释放内存。");
                }
                self.confirm_danger(
                    format!("删除同步任务「{}」？", rule.name),
                    text,
                    "删除任务",
                    cx,
                    move |s, _, cx| {
                        s.smb_dispatch(
                            SmbOp::SyncDeleteRule {
                                rule_id: id.clone(),
                            },
                            cx,
                        );
                    },
                );
            }
        }
    }

    pub(super) fn smb_sync_sidebar(&self, mode_switcher: Div, bg_card: Div, cx: &mut Ctx) -> Div {
        let smb = &self.desk.smb;
        let p = &self.desk.smb_panel;
        let t = kit::tokens();
        let selected_id = p.selected_sync_rule.as_deref();

        let mut list = col()
            .id("smb-sync-rule-list")
            .flex_1()
            .overflow_y_scrollbar()
            .gap_2();
        if smb.sync.rules.is_empty() {
            list = list.child(hint("还没有同步任务，点击上方「新建」开始配置。").p_2());
        }
        for rule in &smb.sync.rules {
            let rid = rule.id.clone();
            let active = selected_id == Some(rid.as_str());
            let (status_label, status_tone, dot_color) = rule_status_badge(rule);
            let click_id = rid.clone();
            let sub = format!("{} {}", rule.profile_name, rule.remote_path);
            let sched = if rule.enabled {
                format_interval(rule.interval_mins)
            } else {
                "已暂停".into()
            };
            let main = row()
                .id(SharedString::from(format!("smb-sync-item-{rid}")))
                .flex_1()
                .min_w_0()
                .gap_2()
                .py_1()
                .cursor_pointer()
                .tab_index(0)
                .focus_visible(|d| d.border_2().border_color(gpui::rgb(t.focus)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    s.desk.smb_panel.selected_sync_rule = Some(click_id.clone());
                    s.desk.smb_panel.sync_detail_tab = SyncDetailTab::Overview;
                    s.desk.smb_panel.ignore_filter = IgnoreFilter::All;
                    s.desk.smb_panel.sync_runs_limit = 20;
                    s.smb_dispatch(
                        SmbOp::SyncRefresh {
                            selected_rule_id: Some(click_id.clone()),
                            runs_limit: 20,
                        },
                        cx,
                    );
                }))
                .child(
                    div()
                        .flex_none()
                        .size(px(8.))
                        .rounded_full()
                        .bg(gpui::rgb(dot_color)),
                )
                .child(
                    col()
                        .flex_1()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(rule.name.clone()),
                        )
                        .child(hint(sub).truncate())
                        .child(
                            row()
                                .justify_between()
                                .gap_1()
                                .child(hint(sched))
                                .child(badge_tone(status_label, status_tone)),
                        ),
                );
            let card = row()
                .id(SharedString::from(format!("smb-sync-card-{rid}")))
                .w_full()
                .flex_none()
                .gap_1()
                .pl_3()
                .pr_1()
                .py_2()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(if active { t.accent } else { t.border }))
                .bg(gpui::rgb(if active { t.selected } else { t.panel }))
                .hover(|d| d.border_color(gpui::rgb(t.accent)))
                .child(main);
            let owner = cx.weak_entity();
            let toggle_label = if rule.enabled {
                "暂停自动同步"
            } else {
                "启用自动同步"
            };
            list = list.child(kit::row_actions(
                card,
                SharedString::from(format!("smb-sync-more-{rid}")),
                "管理同步任务",
                move |menu, _, cx| {
                    let Some(view) = owner.upgrade() else {
                        return menu;
                    };
                    let busy = view.read(cx).busy;
                    let item = |label: &'static str, action: SyncRuleAction| {
                        let owner = owner.clone();
                        let rid = rid.clone();
                        kit::menu_item(label, move |_, w, cx| {
                            let _ = owner
                                .update(cx, |s, cx| s.smb_run_sync_action(&rid, action, w, cx));
                        })
                        .disabled(busy)
                    };
                    menu.item(item("立即同步", SyncRuleAction::RunNow))
                        .item(item("试跑预览", SyncRuleAction::DryRun))
                        .item(item("编辑规则…", SyncRuleAction::Edit))
                        .item(item(toggle_label, SyncRuleAction::Toggle))
                        .item(item("打开本机目录", SyncRuleAction::OpenLocal))
                        .separator()
                        .item(item("删除任务…", SyncRuleAction::Delete))
                },
            ));
        }

        col()
            .w(px(248.))
            .h_full()
            .flex_none()
            .bg(gpui::rgb(t.sidebar))
            .border_r_1()
            .border_color(gpui::rgb(t.border))
            .p_3()
            .gap_3()
            .child(
                row()
                    .justify_between()
                    .child(div().font_weight(FontWeight::BOLD).child("同步任务"))
                    .child(btn(cx, "smb-sync-add", "+ 新建", true, |s, w, cx| {
                        s.smb_open_new_sync_rule(None, None, w, cx);
                    })),
            )
            .child(list)
            .child(
                col()
                    .pt_2()
                    .border_t_1()
                    .border_color(gpui::rgb(t.border))
                    .gap_2()
                    .child(mode_switcher)
                    .child(bg_card),
            )
    }

    pub(super) fn smb_sync_workspace(&self, cx: &mut Ctx) -> Div {
        let smb = &self.desk.smb;
        let p = &self.desk.smb_panel;
        let t = kit::tokens();

        let rule_opt = p
            .selected_sync_rule
            .as_deref()
            .and_then(|id| smb.sync.rules.iter().find(|r| r.id == id))
            .or_else(|| smb.sync.rules.first());

        let Some(rule) = rule_opt.cloned() else {
            return col()
                .flex_1()
                .min_h_0()
                .items_center()
                .justify_center()
                .gap_3()
                .p_6()
                .child(kit::empty(
                    "还没有配置目录同步任务。创建后支持双向/单向定时增量同步、删除忽略与冲突副本保护。",
                    false,
                ))
                .child(btn(
                    cx,
                    "smb-sync-empty-add",
                    "新建同步任务",
                    true,
                    |s, w, cx| {
                        s.smb_open_new_sync_rule(None, None, w, cx);
                    },
                ));
        };

        let (status_label, status_tone, _) = rule_status_badge(&rule);
        let active_prog = smb
            .sync
            .active_progress
            .as_ref()
            .filter(|pr| pr.rule_id == rule.id)
            .cloned();
        let is_running = active_prog.is_some();

        let path_flow = match rule.direction {
            SyncDirection::LocalToRemote => row()
                .flex_wrap()
                .gap_1p5()
                .child(hint("源（本机）"))
                .child(badge_tone(rule.local_path.clone(), kit::BadgeTone::Neutral))
                .child(kit::glyph("arrow-right", t.accent, 14.))
                .child(hint("目标（远端）"))
                .child(badge_tone(
                    format!("{} {}", rule.profile_name, rule.remote_path),
                    kit::BadgeTone::Neutral,
                )),
            SyncDirection::RemoteToLocal => row()
                .flex_wrap()
                .gap_1p5()
                .child(hint("源（远端）"))
                .child(badge_tone(
                    format!("{} {}", rule.profile_name, rule.remote_path),
                    kit::BadgeTone::Neutral,
                ))
                .child(kit::glyph("arrow-right", t.accent, 14.))
                .child(hint("目标（本机）"))
                .child(badge_tone(rule.local_path.clone(), kit::BadgeTone::Neutral)),
            SyncDirection::Bidirectional => row()
                .flex_wrap()
                .gap_1p5()
                .child(badge_tone(rule.local_path.clone(), kit::BadgeTone::Neutral))
                .child(hint("⇄"))
                .child(badge_tone(
                    format!("{} {}", rule.profile_name, rule.remote_path),
                    kit::BadgeTone::Neutral,
                )),
        };

        let run_id_btn = rule.id.clone();
        let dry_rule = rule.clone();
        let toggle_id = rule.id.clone();
        let owner = cx.weak_entity();
        let menu_rid = rule.id.clone();
        let menu_toggle_label = if rule.enabled {
            "暂停自动同步"
        } else {
            "启用自动同步"
        };

        let header = col()
            .flex_none()
            .p_4()
            .gap_2p5()
            .bg(gpui::rgb(t.panel))
            .border_b_1()
            .border_color(gpui::rgb(t.border))
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .gap_3()
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(220.))
                            .gap_1p5()
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(section_title(rule.name.clone()))
                                    .child(switch(
                                        cx,
                                        "smb-sync-header-switch",
                                        rule.enabled,
                                        self.busy,
                                        move |s, next, _, cx| {
                                            s.smb_dispatch(
                                                SmbOp::SyncToggleRule {
                                                    rule_id: toggle_id.clone(),
                                                    enabled: next,
                                                },
                                                cx,
                                            );
                                        },
                                    ))
                                    .child(badge_tone(status_label, status_tone)),
                            )
                            .child(path_flow),
                    )
                    .child(
                        row()
                            .flex_none()
                            .gap_2()
                            .child(kit::tool(
                                cx,
                                "smb-sync-run-now",
                                "refresh",
                                "立即同步",
                                "立即执行一次增量同步",
                                if is_running {
                                    kit::ActionStyle::Disabled
                                } else {
                                    kit::ActionStyle::Primary
                                },
                                move |s, _, cx| {
                                    s.smb_dispatch(
                                        SmbOp::SyncRunNow {
                                            rule_id: run_id_btn.clone(),
                                        },
                                        cx,
                                    );
                                },
                            ))
                            .child(kit::tool(
                                cx,
                                "smb-sync-dry-open",
                                "eye",
                                "试跑预览",
                                "只扫描比对，不改写任何文件",
                                kit::ActionStyle::Normal,
                                move |s, _, cx| {
                                    s.desk.smb_panel.sync_dry_from_form = false;
                                    let draft = SyncRuleDraft {
                                        id: Some(dry_rule.id.clone()),
                                        name: dry_rule.name.clone(),
                                        profile_id: dry_rule.profile_id.clone(),
                                        remote_path: dry_rule.remote_path.clone(),
                                        local_path: dry_rule.local_path.clone(),
                                        direction: dry_rule.direction,
                                        interval_mins: dry_rule.interval_mins,
                                        custom_ignore: dry_rule.custom_ignore.clone(),
                                        enabled: dry_rule.enabled,
                                    };
                                    s.smb_dispatch(SmbOp::SyncDryRun { draft }, cx);
                                },
                            ))
                            .child(kit::row_actions(
                                row().id("smb-sync-header-more-wrap").flex_none(),
                                "smb-sync-header-more",
                                "更多操作",
                                move |menu, _, cx| {
                                    let Some(view) = owner.upgrade() else {
                                        return menu;
                                    };
                                    let busy = view.read(cx).busy;
                                    let item = |label: &'static str, action: SyncRuleAction| {
                                        let owner = owner.clone();
                                        let rid = menu_rid.clone();
                                        kit::menu_item(label, move |_, w, cx| {
                                            let _ = owner.update(cx, |s, cx| {
                                                s.smb_run_sync_action(&rid, action, w, cx)
                                            });
                                        })
                                        .disabled(busy)
                                    };
                                    menu.item(item("编辑规则…", SyncRuleAction::Edit))
                                        .item(item(menu_toggle_label, SyncRuleAction::Toggle))
                                        .item(item("打开本机目录", SyncRuleAction::OpenLocal))
                                        .separator()
                                        .item(item("删除任务…", SyncRuleAction::Delete))
                                },
                            )),
                    ),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_1p5()
                    .child(badge_tone(rule.direction.label(), kit::BadgeTone::Neutral))
                    .child(badge_tone("删除忽略", kit::BadgeTone::Neutral))
                    .child(badge_tone("冲突保留副本", kit::BadgeTone::Neutral))
                    .child(badge_tone(
                        format_interval(rule.interval_mins),
                        kit::BadgeTone::Neutral,
                    ))
                    .when(rule.direction != SyncDirection::Bidirectional, |d| {
                        d.child(hint(rule.direction.delete_ignore_hint()))
                    }),
            );

        let progress_banner = if let Some(pr) = active_prog {
            let cancel_id = rule.id.clone();
            Some(
                col()
                    .flex_none()
                    .p_3()
                    .gap_2()
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(gpui::rgb(dj_visual::mix(t.border, t.accent, 45)))
                    .bg(gpui::rgb(t.selected))
                    .child(
                        row()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::rgb(t.on_selected))
                                    .child(if pr.total_bytes > 0 {
                                        format!(
                                            "{} · {} · {} / {}",
                                            pr.stage,
                                            pr.speed,
                                            format_bytes(pr.transferred_bytes),
                                            format_bytes(pr.total_bytes)
                                        )
                                    } else {
                                        format!("{} · {}", pr.stage, pr.speed)
                                    }),
                            )
                            .child(
                                row()
                                    .gap_2()
                                    .child(badge(format!("{}%", pr.percent)))
                                    .child(kit::tool(
                                        cx,
                                        "smb-sync-stop",
                                        "stop",
                                        "停止",
                                        "中止本次同步并清理临时文件",
                                        kit::ActionStyle::Danger,
                                        move |s, _, cx| {
                                            s.smb_dispatch(
                                                SmbOp::SyncCancel {
                                                    rule_id: cancel_id.clone(),
                                                },
                                                cx,
                                            );
                                        },
                                    )),
                            ),
                    )
                    .child(kit::progress_bar(Some(pr.percent)))
                    .child(hint(pr.current_file).truncate()),
            )
        } else if rule.state == SyncTaskState::OfflineBackoff {
            let retry_id = rule.id.clone();
            let msg = if let Some(until) = rule.backoff_until {
                let remain = format_remaining(until);
                if rule.status_message.is_empty() {
                    format!(
                        "远端不可达，已静默进入指数退避（第 {} 次），{remain} 后自动重试",
                        rule.backoff_step.max(1)
                    )
                } else {
                    format!(
                        "{}（第 {} 次退避，{remain} 后自动重试）",
                        rule.status_message,
                        rule.backoff_step.max(1)
                    )
                }
            } else {
                rule.status_message.clone()
            };
            Some(
                row()
                    .flex_none()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(banner(BadgeTone::Warning, msg)),
                    )
                    .child(btn(
                        cx,
                        "smb-sync-retry",
                        "立即重试",
                        false,
                        move |s, _, cx| {
                            s.smb_dispatch(
                                SmbOp::SyncRunNow {
                                    rule_id: retry_id.clone(),
                                },
                                cx,
                            );
                        },
                    )),
            )
        } else if rule.state == SyncTaskState::Error && !rule.status_message.is_empty() {
            Some(banner(BadgeTone::Danger, rule.status_message.clone()))
        } else {
            None
        };

        let detail = smb
            .sync
            .detail
            .as_ref()
            .filter(|d| d.rule_id == rule.id)
            .cloned()
            .unwrap_or_default();

        let tab_idx = match p.sync_detail_tab {
            SyncDetailTab::Overview => 0,
            SyncDetailTab::Conflicts => 1,
            SyncDetailTab::Runs => 2,
        };
        let detail_tabs = segmented(
            cx,
            "smb-sync-detail-tabs",
            [
                format!("总览与忽略删除 ({})", detail.ignored.len()),
                format!("冲突处理 ({})", detail.conflicts.len()),
                format!("运行记录 ({})", detail.runs_total),
            ],
            tab_idx,
            |s, i, _, cx| {
                s.desk.smb_panel.sync_detail_tab = match i {
                    0 => SyncDetailTab::Overview,
                    1 => SyncDetailTab::Conflicts,
                    _ => SyncDetailTab::Runs,
                };
                cx.notify();
            },
        );

        let body = match p.sync_detail_tab {
            SyncDetailTab::Overview => self.smb_sync_overview_tab(&rule, &detail, cx),
            SyncDetailTab::Conflicts => self.smb_sync_conflicts_tab(&rule, &detail, cx),
            SyncDetailTab::Runs => self.smb_sync_runs_tab(&rule, &detail, cx),
        };

        col().flex_1().min_h_0().child(header).child(
            col()
                .id("smb-sync-detail-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_4()
                .gap_3()
                .when_some(progress_banner, |d, b| d.child(b))
                .child(detail_tabs)
                .child(body),
        )
    }

    fn smb_sync_overview_tab(
        &self,
        rule: &SyncRuleView,
        detail: &dj_studio::samba::SyncDetailView,
        cx: &mut Ctx,
    ) -> Div {
        let t = kit::tokens();
        let p = &self.desk.smb_panel;
        let stat_card = |label_txt: &'static str, val: String| {
            col()
                .flex_1()
                .min_w(px(130.))
                .p_3()
                .gap_1()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(t.border))
                .bg(gpui::rgb(t.panel))
                .child(hint(label_txt))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_size(kit::font(1.))
                        .child(val),
                )
        };
        let last_txt = rule
            .last_sync_at
            .map(format_ts)
            .unwrap_or_else(|| "尚未执行".into());
        let next_txt = if !rule.enabled {
            "已暂停".into()
        } else if let Some(b) = rule.backoff_until {
            format!("{}后重试", format_remaining(b))
        } else if let Some(n) = rule.next_sync_at {
            format_remaining(n)
        } else {
            format_interval(rule.interval_mins)
        };

        let stats = row()
            .flex_wrap()
            .gap_2()
            .child(stat_card("上次同步", last_txt))
            .child(stat_card("下次定时", next_txt))
            .child(stat_card("已追踪文件", rule.tracked_files.to_string()))
            .child(stat_card("已忽略删除", detail.ignored.len().to_string()));

        let local_cnt = detail.ignored.iter().filter(|x| x.side == "local").count();
        let remote_cnt = detail.ignored.iter().filter(|x| x.side == "remote").count();
        let filtered: Vec<_> = detail
            .ignored
            .iter()
            .filter(|it| match p.ignore_filter {
                IgnoreFilter::All => true,
                IgnoreFilter::Local => it.side == "local",
                IgnoreFilter::Remote => it.side == "remote",
            })
            .cloned()
            .collect();

        let filter_bar = if rule.direction == SyncDirection::Bidirectional {
            row()
                .flex_wrap()
                .gap_1p5()
                .child(small(
                    cx,
                    "smb-ign-all",
                    format!("全部 ({})", detail.ignored.len()),
                    p.ignore_filter == IgnoreFilter::All,
                    |s, _, cx| {
                        s.desk.smb_panel.ignore_filter = IgnoreFilter::All;
                        cx.notify();
                    },
                ))
                .child(small(
                    cx,
                    "smb-ign-local",
                    format!("本机已删·远端保留 ({local_cnt})"),
                    p.ignore_filter == IgnoreFilter::Local,
                    |s, _, cx| {
                        s.desk.smb_panel.ignore_filter = IgnoreFilter::Local;
                        cx.notify();
                    },
                ))
                .child(small(
                    cx,
                    "smb-ign-remote",
                    format!("远端已删·本机保留 ({remote_cnt})"),
                    p.ignore_filter == IgnoreFilter::Remote,
                    |s, _, cx| {
                        s.desk.smb_panel.ignore_filter = IgnoreFilter::Remote;
                        cx.notify();
                    },
                ))
        } else {
            row().child(badge_tone(
                format!("源目录已删·目标保留 ({})", detail.ignored.len()),
                kit::BadgeTone::Accent,
            ))
        };

        let mut ign_list = col().w_full();
        if filtered.is_empty() {
            ign_list = ign_list.child(div().p_4().child(hint("当前筛选下没有已忽略的删除记录。")));
        } else {
            for (i, item) in filtered.into_iter().enumerate() {
                let side_label = if rule.direction == SyncDirection::Bidirectional {
                    if item.side == "local" {
                        "本机已删 · 远端保留"
                    } else {
                        "远端已删 · 本机保留"
                    }
                } else {
                    "源目录已删 · 目标保留"
                };
                let recover_label = if item.side == "local" {
                    "重新拉回本地"
                } else {
                    "重新上传到远端"
                };
                let rid = rule.id.clone();
                let rel = item.rel_path.clone();
                let clear_rid = rule.id.clone();
                let clear_rel = item.rel_path.clone();
                let owner = cx.weak_entity();
                let row_el = row()
                    .id(SharedString::from(format!("smb-ign-row-{i}")))
                    .w_full()
                    .flex_none()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(gpui::rgb(t.border_subtle()))
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(200.))
                            .gap_1()
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(badge_tone(side_label, kit::BadgeTone::Neutral))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .truncate()
                                            .child(item.rel_path.clone()),
                                    )
                                    .child(hint(format_bytes(item.size))),
                            )
                            .child(hint(format!(
                                "{} · {}",
                                item.reason,
                                format_ts(item.detected_at)
                            ))),
                    )
                    .child(btn(
                        cx,
                        format!("smb-ign-recover-{i}"),
                        recover_label,
                        false,
                        move |s, _, cx| {
                            s.smb_dispatch(
                                SmbOp::SyncRecoverIgnored {
                                    rule_id: rid.clone(),
                                    rel_path: rel.clone(),
                                },
                                cx,
                            );
                        },
                    ));
                ign_list = ign_list.child(kit::row_actions(
                    row_el,
                    SharedString::from(format!("smb-ign-more-{i}")),
                    "更多操作",
                    move |menu, _, cx| {
                        let Some(view) = owner.upgrade() else {
                            return menu;
                        };
                        let busy = view.read(cx).busy;
                        let owner = owner.clone();
                        let clear_rid = clear_rid.clone();
                        let clear_rel = clear_rel.clone();
                        menu.item(
                            kit::menu_item(
                                "清除忽略标记（下轮重算）",
                                move |_, _, cx| {
                                    let _ = owner.update(cx, |s, cx| {
                                        s.smb_dispatch(
                                            SmbOp::SyncClearIgnored {
                                                rule_id: clear_rid.clone(),
                                                rel_path: clear_rel.clone(),
                                            },
                                            cx,
                                        );
                                    });
                                },
                            )
                            .disabled(busy),
                        )
                    },
                ));
            }
        }

        let ign_card = card()
            .p_0()
            .gap_0()
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .p_3()
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(180.))
                            .gap_0p5()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("删除忽略记录"),
                            )
                            .child(hint(rule.direction.delete_ignore_hint())),
                    )
                    .child(filter_bar),
            )
            .child(ign_list);

        let rules_summary = card()
            .p_3()
            .gap_2()
            .child(
                row()
                    .id("smb-sync-rules-summary-toggle")
                    .justify_between()
                    .cursor_pointer()
                    .on_click(cx.listener(|s, _, _, cx| {
                        s.desk.smb_panel.rules_summary_expanded =
                            !s.desk.smb_panel.rules_summary_expanded;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("规则与排除摘要（内置安全排除 + 自定义规则）"),
                    )
                    .child(kit::glyph(
                        if p.rules_summary_expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        t.muted,
                        16.,
                    )),
            )
            .when(p.rules_summary_expanded, |d| {
                d.child(card_divider())
                    .child(hint(
                        "内置默认忽略：~$*、*.tmp、*.swp、.dj-sync-*.part、Thumbs.db、desktop.ini、.DS_Store、*.sync-conflict-* 及符号链接 / Junction",
                    ))
                    .child(hint(if rule.custom_ignore.trim().is_empty() {
                        "自定义忽略规则：未配置".into()
                    } else {
                        format!("自定义忽略规则：\n{}", rule.custom_ignore.trim())
                    }))
            });

        col()
            .gap_3()
            .child(stats)
            .child(ign_card)
            .child(rules_summary)
    }

    fn smb_sync_conflicts_tab(
        &self,
        rule: &SyncRuleView,
        detail: &dj_studio::samba::SyncDetailView,
        cx: &mut Ctx,
    ) -> Div {
        let t = kit::tokens();
        let intro = if rule.direction == SyncDirection::Bidirectional {
            "当本机与远端均修改了同一文件时，保留本机原文件并将远端版本另存为 *.sync-conflict-* 副本，不覆盖数据也不阻断其他文件同步。"
        } else {
            "目标目录文件若被单独修改且与源目录不一致，将生成 *.sync-conflict-* 副本保留双方，不静默覆盖。"
        };
        let mut out = col().gap_3().child(banner(BadgeTone::Warning, intro));
        if detail.conflicts.is_empty() {
            return out.child(card().child(kit::empty("当前没有待处理的冲突", false)));
        }
        for c in &detail.conflicts {
            let rid_both = rule.id.clone();
            let cid_both = c.id;
            let rid_del = rule.id.clone();
            let cid_del = c.id;
            let rid_rep = rule.id.clone();
            let cid_rep = c.id;
            let rid_open = rule.id.clone();
            let owner = cx.weak_entity();
            out = out.child(
                card()
                    .gap_2p5()
                    .child(
                        row()
                            .justify_between()
                            .gap_2()
                            .child(
                                col()
                                    .flex_1()
                                    .gap_0p5()
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .truncate()
                                            .child(c.rel_path.clone()),
                                    )
                                    .child(hint(format!("发现于 {}", format_ts(c.created_at)))),
                            )
                            .child(badge_tone("待确认", kit::BadgeTone::Warning)),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(
                                col()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .p_2p5()
                                    .gap_1()
                                    .rounded(kit::radius())
                                    .border_1()
                                    .border_color(gpui::rgb(t.border))
                                    .bg(gpui::rgb(t.surface_subtle()))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(kit::font(-1.))
                                            .child("本机版本（当前保留）"),
                                    )
                                    .child(hint(c.rel_path.clone()).truncate())
                                    .child(hint(format!(
                                        "{} · {}",
                                        format_bytes(c.local_size),
                                        format_ts_ms(c.local_mtime_ms)
                                    ))),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .min_w(px(180.))
                                    .p_2p5()
                                    .gap_1()
                                    .rounded(kit::radius())
                                    .border_1()
                                    .border_color(gpui::rgb(dj_visual::mix(
                                        t.border, t.warning, 35,
                                    )))
                                    .bg(gpui::rgb(t.warning_bg()))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_size(kit::font(-1.))
                                            .text_color(gpui::rgb(t.on_warning_bg()))
                                            .child("远端冲突副本（已另存）"),
                                    )
                                    .child(hint(c.conflict_copy_path.clone()).truncate())
                                    .child(hint(format!(
                                        "{} · {}",
                                        format_bytes(c.remote_size),
                                        format_ts_ms(c.remote_mtime_ms)
                                    ))),
                            ),
                    )
                    .child(
                        row()
                            .justify_end()
                            .flex_wrap()
                            .gap_2()
                            .child(btn(
                                cx,
                                format!("smb-cnf-both-{}", c.id),
                                "保留双方（标为已处理）",
                                true,
                                move |s, _, cx| {
                                    s.smb_dispatch(
                                        SmbOp::SyncResolveConflict {
                                            rule_id: rid_both.clone(),
                                            conflict_id: cid_both,
                                            resolution: ConflictResolution::KeepBoth,
                                        },
                                        cx,
                                    );
                                },
                            ))
                            .child(btn(
                                cx,
                                format!("smb-cnf-local-{}", c.id),
                                "保留本机（删副本）",
                                false,
                                move |s, _, cx| {
                                    s.smb_dispatch(
                                        SmbOp::SyncResolveConflict {
                                            rule_id: rid_del.clone(),
                                            conflict_id: cid_del,
                                            resolution: ConflictResolution::KeepLocalDeleteCopy,
                                        },
                                        cx,
                                    );
                                },
                            ))
                            .child(kit::row_actions(
                                row()
                                    .id(SharedString::from(format!("smb-cnf-wrap-{}", c.id)))
                                    .flex_none(),
                                SharedString::from(format!("smb-cnf-more-{}", c.id)),
                                "更多处理方式",
                                move |menu, _, cx| {
                                    let Some(view) = owner.upgrade() else {
                                        return menu;
                                    };
                                    let busy = view.read(cx).busy;
                                    let owner1 = owner.clone();
                                    let owner2 = owner.clone();
                                    let rid_rep = rid_rep.clone();
                                    let rid_open = rid_open.clone();
                                    menu.item(
                                        kit::menu_item(
                                            "用副本替换本机原文件",
                                            move |_, _, cx| {
                                                let _ = owner1.update(cx, |s, cx| {
                                                    s.smb_dispatch(
                                                    SmbOp::SyncResolveConflict {
                                                        rule_id: rid_rep.clone(),
                                                        conflict_id: cid_rep,
                                                        resolution:
                                                            ConflictResolution::UseCopyReplaceLocal,
                                                    },
                                                    cx,
                                                );
                                                });
                                            },
                                        )
                                        .disabled(busy),
                                    )
                                    .item(
                                        kit::menu_item("打开本机目录", move |_, _, cx| {
                                            let _ = owner2.update(cx, |s, cx| {
                                                s.smb_dispatch(
                                                    SmbOp::SyncOpenLocalDir {
                                                        rule_id: rid_open.clone(),
                                                    },
                                                    cx,
                                                );
                                            });
                                        })
                                        .disabled(busy),
                                    )
                                },
                            )),
                    ),
            );
        }
        out
    }

    fn smb_sync_runs_tab(
        &self,
        rule: &SyncRuleView,
        detail: &dj_studio::samba::SyncDetailView,
        cx: &mut Ctx,
    ) -> Div {
        let p = &self.desk.smb_panel;
        let t = kit::tokens();
        let mut out = col().gap_2();
        if detail.runs.is_empty() {
            return out.child(card().child(kit::empty("暂无运行记录", false)));
        }
        for run in &detail.runs {
            let expanded = p.expanded_run_id == Some(run.id);
            let (st_label, st_tone) = match run.status.as_str() {
                "ok" => ("完成", kit::BadgeTone::Success),
                "partial" => ("完成（有冲突）", kit::BadgeTone::Warning),
                "offline" => ("远端离线", kit::BadgeTone::Warning),
                "cancelled" => ("已取消", kit::BadgeTone::Neutral),
                _ => ("有错误", kit::BadgeTone::Danger),
            };
            let run_id = run.id;
            let items: Vec<_> = run
                .items
                .iter()
                .filter(|it| match p.log_item_filter {
                    LogItemFilter::All => true,
                    LogItemFilter::Upload => it.action == SyncActionKind::Upload,
                    LogItemFilter::Download => it.action == SyncActionKind::Download,
                    LogItemFilter::Ignored => it.action == SyncActionKind::IgnoredDelete,
                    LogItemFilter::Conflict => it.action == SyncActionKind::ConflictCopy,
                    LogItemFilter::Skipped => {
                        matches!(it.action, SyncActionKind::Skipped | SyncActionKind::Error)
                    }
                })
                .cloned()
                .collect();

            out = out.child(
                card()
                    .p_0()
                    .gap_0()
                    .child(
                        row()
                            .id(SharedString::from(format!("smb-run-hdr-{run_id}")))
                            .flex_wrap()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2p5()
                            .cursor_pointer()
                            .on_click(cx.listener(move |s, _, _, cx| {
                                let p = &mut s.desk.smb_panel;
                                p.expanded_run_id = if p.expanded_run_id == Some(run_id) {
                                    None
                                } else {
                                    Some(run_id)
                                };
                                cx.notify();
                            }))
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_2()
                                    .child(kit::glyph(
                                        if expanded {
                                            "chevron-down"
                                        } else {
                                            "chevron-right"
                                        },
                                        t.muted,
                                        15.,
                                    ))
                                    .child(badge_tone(run.trigger.clone(), kit::BadgeTone::Neutral))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::MEDIUM)
                                            .child(format_ts(run.started_at)),
                                    )
                                    .child(hint(format!(
                                        "{:.1}s",
                                        run.duration_ms as f64 / 1000.0
                                    ))),
                            )
                            .child(
                                row()
                                    .gap_2()
                                    .child(hint(format!(
                                        "↑{} ↓{} ⊘{} ⚠{}",
                                        run.uploaded, run.downloaded, run.ignored, run.conflicts
                                    )))
                                    .child(badge_tone(st_label, st_tone)),
                            ),
                    )
                    .when(expanded, |d| {
                        let mut detail_box = col()
                            .p_3()
                            .gap_2()
                            .border_t_1()
                            .border_color(gpui::rgb(t.border))
                            .bg(gpui::rgb(t.surface_subtle()))
                            .child(
                                row()
                                    .flex_wrap()
                                    .gap_1()
                                    .child(small(
                                        cx,
                                        format!("smb-rf-all-{run_id}"),
                                        "全部",
                                        p.log_item_filter == LogItemFilter::All,
                                        |s, _, cx| {
                                            s.desk.smb_panel.log_item_filter = LogItemFilter::All;
                                            cx.notify();
                                        },
                                    ))
                                    .child(small(
                                        cx,
                                        format!("smb-rf-up-{run_id}"),
                                        "上传",
                                        p.log_item_filter == LogItemFilter::Upload,
                                        |s, _, cx| {
                                            s.desk.smb_panel.log_item_filter =
                                                LogItemFilter::Upload;
                                            cx.notify();
                                        },
                                    ))
                                    .child(small(
                                        cx,
                                        format!("smb-rf-dn-{run_id}"),
                                        "下载",
                                        p.log_item_filter == LogItemFilter::Download,
                                        |s, _, cx| {
                                            s.desk.smb_panel.log_item_filter =
                                                LogItemFilter::Download;
                                            cx.notify();
                                        },
                                    ))
                                    .child(small(
                                        cx,
                                        format!("smb-rf-ig-{run_id}"),
                                        "忽略删除",
                                        p.log_item_filter == LogItemFilter::Ignored,
                                        |s, _, cx| {
                                            s.desk.smb_panel.log_item_filter =
                                                LogItemFilter::Ignored;
                                            cx.notify();
                                        },
                                    ))
                                    .child(small(
                                        cx,
                                        format!("smb-rf-cf-{run_id}"),
                                        "冲突副本",
                                        p.log_item_filter == LogItemFilter::Conflict,
                                        |s, _, cx| {
                                            s.desk.smb_panel.log_item_filter =
                                                LogItemFilter::Conflict;
                                            cx.notify();
                                        },
                                    ))
                                    .child(small(
                                        cx,
                                        format!("smb-rf-sk-{run_id}"),
                                        "跳过/失败",
                                        p.log_item_filter == LogItemFilter::Skipped,
                                        |s, _, cx| {
                                            s.desk.smb_panel.log_item_filter =
                                                LogItemFilter::Skipped;
                                            cx.notify();
                                        },
                                    )),
                            );
                        if items.is_empty() {
                            detail_box = detail_box.child(hint("该筛选下无明细记录"));
                        } else {
                            for it in items {
                                let (lbl, tone) = action_meta(it.action);
                                detail_box = detail_box.child(
                                    row()
                                        .flex_wrap()
                                        .gap_2()
                                        .px_2()
                                        .py_1()
                                        .rounded(kit::radius())
                                        .bg(gpui::rgb(t.panel))
                                        .child(badge_tone(lbl, tone))
                                        .child(
                                            col()
                                                .flex_1()
                                                .min_w(px(160.))
                                                .child(
                                                    div()
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .truncate()
                                                        .child(it.rel_path),
                                                )
                                                .child(hint(it.detail)),
                                        ),
                                );
                            }
                        }
                        d.child(detail_box)
                    }),
            );
        }

        let load_rid = rule.id.clone();
        let next_limit = (p.sync_runs_limit + 20).min(100);
        out.child(kit::more(
            cx,
            "smb-sync-runs-more",
            detail.runs.len(),
            Some(detail.runs_total),
            p.sync_runs_loading,
            p.sync_runs_failed,
            move |s, _, cx| {
                let p = &mut s.desk.smb_panel;
                if p.sync_runs_loading {
                    return;
                }
                p.sync_runs_loading = true;
                p.sync_runs_failed = false;
                p.sync_runs_limit = next_limit;
                s.smb_dispatch(
                    SmbOp::SyncLoadMoreRuns {
                        rule_id: load_rid.clone(),
                        limit: next_limit,
                    },
                    cx,
                );
            },
        ))
    }

    pub(super) fn smb_sync_rule_modal(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.smb_panel;
        let t = kit::tokens();
        let profiles = &self.desk.smb.profiles;
        let prof_labels: Vec<String> = profiles
            .iter()
            .map(|pr| format!("{} ({}/{})", pr.name, pr.config.host, pr.config.share))
            .collect();
        let active_prof_idx = profiles.iter().position(|pr| pr.id == p.sync_profile_id);
        let active_prof_label = active_prof_idx
            .and_then(|i| prof_labels.get(i).cloned())
            .unwrap_or_else(|| "请选择连接".into());
        let prof_ids: Vec<String> = profiles.iter().map(|pr| pr.id.clone()).collect();

        let dir_idx = match p.sync_direction {
            SyncDirection::Bidirectional => 0,
            SyncDirection::LocalToRemote => 1,
            SyncDirection::RemoteToLocal => 2,
        };
        let preset_idx = match p.sync_interval_preset {
            5 => 0,
            15 => 1,
            30 => 2,
            60 => 3,
            _ => 4,
        };

        let delete_policy_text = if p.sync_direction == SyncDirection::Bidirectional {
            "双向同步时，任一端删除文件均不同步删除另一端，也不会被重新拉回。需要找回时可在「总览与忽略删除」手动恢复。"
        } else {
            "单向同步时，源目录删除文件不同步到目标目录。目标目录中已同步的旧文件会继续保留，不会因源目录删除而被移除。"
        };
        let conflict_policy_title = if p.sync_direction == SyncDirection::Bidirectional {
            "冲突生成副本"
        } else {
            "目标变更保护（生成副本）"
        };
        let conflict_policy_text = if p.sync_direction == SyncDirection::Bidirectional {
            "双端均修改同一文件时，保留本机原文件，远端版本另存为 原名.sync-conflict-时间-remote.扩展名，绝不静默覆盖。"
        } else {
            "目标目录文件若被单独修改且与源目录不一致，将生成 *.sync-conflict-* 副本保留双方，不静默覆盖。"
        };

        card()
            .w(px(620.))
            .max_w_full()
            .gap_3()
            .child(title(if p.sync_editing_id.is_some() {
                "编辑同步任务"
            } else {
                "新建同步任务"
            }))
            .child(hint(
                "基于 SQLite 基准快照执行增量同步，关闭标签页后仍按计划运行",
            ))
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(180.))
                            .gap_1()
                            .child(hint("任务名称 *"))
                            .child(kit::input(&p.sync_name_input)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(200.))
                            .gap_1()
                            .child(hint("Samba 连接档案 *"))
                            .child(select(
                                cx,
                                "smb-sr-profile",
                                active_prof_label,
                                prof_labels,
                                active_prof_idx,
                                move |s, i, _, cx| {
                                    if let Some(id) = prof_ids.get(i) {
                                        s.desk.smb_panel.sync_profile_id = id.clone();
                                        cx.notify();
                                    }
                                },
                            )),
                    ),
            )
            .child(
                col()
                    .gap_1()
                    .child(hint("远端共享相对路径"))
                    .child(kit::input(&p.sync_remote_input)),
            )
            .child(
                col()
                    .gap_1()
                    .child(hint("本机同步目录 *"))
                    .child(
                        row()
                            .gap_2()
                            .child(div().flex_1().child(kit::input(&p.sync_local_input)))
                            .child(btn(cx, "smb-sr-pick", "浏览…", false, |s, _, cx| {
                                s.pick(Pick::Directory, cx, |s, dir, w, cx| {
                                    s.desk.smb_panel.sync_local_input.update(cx, |f, cx| {
                                        f.set_value(dir, w, cx);
                                    });
                                    cx.notify();
                                });
                            })),
                    ),
            )
            .child(
                col()
                    .gap_1()
                    .child(hint("同步方向"))
                    .child(segmented(
                        cx,
                        "smb-sr-dir",
                        ["双向同步", "本机 → 远端", "远端 → 本机"],
                        dir_idx,
                        |s, i, _, cx| {
                            s.desk.smb_panel.sync_direction = match i {
                                0 => SyncDirection::Bidirectional,
                                1 => SyncDirection::LocalToRemote,
                                _ => SyncDirection::RemoteToLocal,
                            };
                            cx.notify();
                        },
                    )),
            )
            .child(
                col()
                    .gap_1()
                    .child(hint("定时同步周期"))
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(segmented(
                                cx,
                                "smb-sr-interval",
                                ["5分", "15分", "30分", "1小时", "自定义"],
                                preset_idx,
                                |s, i, _, cx| {
                                    let p = &mut s.desk.smb_panel;
                                    p.sync_interval_preset = match i {
                                        0 => 5,
                                        1 => 15,
                                        2 => 30,
                                        3 => 60,
                                        _ => 0,
                                    };
                                    if p.sync_interval_preset != 0 {
                                        p.sync_interval_custom = p.sync_interval_preset;
                                    }
                                    cx.notify();
                                },
                            ))
                            .when(p.sync_interval_preset == 0, |d| {
                                d.child(stepper(
                                    cx,
                                    "smb-sr-step",
                                    format!("{} 分钟", p.sync_interval_custom),
                                    p.sync_interval_custom > 1,
                                    p.sync_interval_custom < 1440,
                                    |s, delta, _, cx| {
                                        let p = &mut s.desk.smb_panel;
                                        if delta < 0 {
                                            p.sync_interval_custom =
                                                p.sync_interval_custom.saturating_sub(5).max(1);
                                        } else {
                                            p.sync_interval_custom =
                                                (p.sync_interval_custom + 5).min(1440);
                                        }
                                        cx.notify();
                                    },
                                ))
                            }),
                    ),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(210.))
                            .p_2p5()
                            .gap_1()
                            .rounded(kit::radius())
                            .border_1()
                            .border_color(gpui::rgb(t.border))
                            .bg(gpui::rgb(t.surface_subtle()))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(kit::font(-1.))
                                    .child("删除忽略"),
                            )
                            .child(hint(delete_policy_text)),
                    )
                    .child(
                        col()
                            .flex_1()
                            .min_w(px(210.))
                            .p_2p5()
                            .gap_1()
                            .rounded(kit::radius())
                            .border_1()
                            .border_color(gpui::rgb(t.border))
                            .bg(gpui::rgb(t.surface_subtle()))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_size(kit::font(-1.))
                                    .child(conflict_policy_title),
                            )
                            .child(hint(conflict_policy_text)),
                    ),
            )
            .child(
                col()
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(gpui::rgb(t.border))
                    .p_2p5()
                    .gap_2()
                    .child(
                        row()
                            .id("smb-sr-ignore-toggle")
                            .justify_between()
                            .cursor_pointer()
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.desk.smb_panel.sync_ignore_expanded =
                                    !s.desk.smb_panel.sync_ignore_expanded;
                                cx.notify();
                            }))
                            .child(hint("自定义忽略规则（可选，每行一条）"))
                            .child(kit::glyph(
                                if p.sync_ignore_expanded {
                                    "chevron-down"
                                } else {
                                    "chevron-right"
                                },
                                t.muted,
                                15.,
                            )),
                    )
                    .when(p.sync_ignore_expanded, |d| {
                        d.child(kit::textarea(&p.sync_ignore_input).h(px(76.))).child(hint(
                            "内置已忽略 ~$*、*.tmp、.dj-sync-*.part、Thumbs.db、desktop.ini、.DS_Store、*.sync-conflict-* 及符号链接",
                        ))
                    }),
            )
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .gap_2()
                    .child(btn(cx, "smb-sr-cancel", "取消", false, |s, _, cx| {
                        s.desk.smb_panel.modal = ModalKind::None;
                        cx.notify();
                    }))
                    .child(
                        row()
                            .gap_2()
                            .child(btn(cx, "smb-sr-dryrun", "先试跑预览", false, |s, _, cx| {
                                match s.read_sync_draft(cx, true) {
                                    Ok(draft) => {
                                        s.desk.smb_panel.sync_dry_from_form = true;
                                        s.smb_dispatch(SmbOp::SyncDryRun { draft }, cx);
                                    }
                                    Err(msg) => s.alert(msg, cx),
                                }
                            }))
                            .child(btn(cx, "smb-sr-save", "保存并启用", true, |s, _, cx| {
                                match s.read_sync_draft(cx, true) {
                                    Ok(draft) => {
                                        s.desk.smb_panel.view_tab = SyncViewMode::Sync;
                                        s.smb_dispatch(SmbOp::SyncSaveRule(draft), cx);
                                    }
                                    Err(msg) => s.alert(msg, cx),
                                }
                            })),
                    ),
            )
    }

    pub(super) fn smb_sync_dry_run_modal(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.smb_panel;
        let t = kit::tokens();
        let Some(res) = self.desk.smb.sync.dry_run.clone() else {
            return card()
                .w(px(460.))
                .child(title("试跑预览"))
                .child(hint("暂无预览结果"))
                .child(btn(
                    cx,
                    "smb-dry-close-empty",
                    "关闭",
                    false,
                    |s, _, cx| {
                        s.desk.smb_panel.modal = ModalKind::None;
                        cx.notify();
                    },
                ));
        };
        let filtered: Vec<_> = res
            .items
            .iter()
            .filter(|it| match p.dry_run_filter {
                LogItemFilter::All => true,
                LogItemFilter::Upload => it.action == SyncActionKind::Upload,
                LogItemFilter::Download => it.action == SyncActionKind::Download,
                LogItemFilter::Ignored => it.action == SyncActionKind::IgnoredDelete,
                LogItemFilter::Conflict => it.action == SyncActionKind::ConflictCopy,
                LogItemFilter::Skipped => {
                    matches!(it.action, SyncActionKind::Skipped | SyncActionKind::Error)
                }
            })
            .cloned()
            .collect();

        let stat_pill = |lbl: &'static str, n: u32, tone: kit::BadgeTone| {
            col()
                .flex_1()
                .min_w(px(96.))
                .p_2()
                .gap_0p5()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(t.border))
                .bg(gpui::rgb(t.surface_subtle()))
                .child(badge_tone(lbl, tone))
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_size(kit::font(2.))
                        .child(n.to_string()),
                )
        };

        let mut list = col()
            .id("smb-dry-list")
            .max_h(px(280.))
            .overflow_y_scrollbar()
            .gap_1p5();
        if filtered.is_empty() {
            list = list.child(hint("该筛选下没有预计变动项"));
        } else {
            for it in filtered {
                let (lbl, tone) = action_meta(it.action);
                list = list.child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .p_2()
                        .rounded(kit::radius())
                        .border_1()
                        .border_color(gpui::rgb(t.border_subtle()))
                        .child(badge_tone(lbl, tone))
                        .child(
                            col()
                                .flex_1()
                                .min_w(px(180.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .truncate()
                                        .child(it.rel_path),
                                )
                                .child(hint(it.detail)),
                        ),
                );
            }
        }

        let from_form = p.sync_dry_from_form;
        let existing_rule_id = res.rule_id.clone();

        card()
            .w(px(680.))
            .max_w_full()
            .gap_3()
            .child(title(format!("试跑预览（Dry-Run）· {}", res.name)))
            .child(hint(format!(
                "仅扫描比对，不会修改任何文件 · {} · {} {} {}",
                res.direction.label(),
                res.local_path,
                if res.direction == SyncDirection::Bidirectional {
                    "⇄"
                } else if res.direction == SyncDirection::LocalToRemote {
                    "→"
                } else {
                    "←"
                },
                res.remote_path
            )))
            .child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(stat_pill("待上传", res.uploaded, kit::BadgeTone::Accent))
                    .child(stat_pill("待下载", res.downloaded, kit::BadgeTone::Success))
                    .child(stat_pill("忽略删除", res.ignored, kit::BadgeTone::Neutral))
                    .child(stat_pill(
                        "冲突副本",
                        res.conflicts,
                        kit::BadgeTone::Warning,
                    ))
                    .child(stat_pill("预计跳过", res.skipped, kit::BadgeTone::Neutral)),
            )
            .child(
                row()
                    .flex_wrap()
                    .gap_1()
                    .child(small(
                        cx,
                        "smb-dry-all",
                        "全部",
                        p.dry_run_filter == LogItemFilter::All,
                        |s, _, cx| {
                            s.desk.smb_panel.dry_run_filter = LogItemFilter::All;
                            cx.notify();
                        },
                    ))
                    .child(small(
                        cx,
                        "smb-dry-up",
                        "待上传",
                        p.dry_run_filter == LogItemFilter::Upload,
                        |s, _, cx| {
                            s.desk.smb_panel.dry_run_filter = LogItemFilter::Upload;
                            cx.notify();
                        },
                    ))
                    .child(small(
                        cx,
                        "smb-dry-dn",
                        "待下载",
                        p.dry_run_filter == LogItemFilter::Download,
                        |s, _, cx| {
                            s.desk.smb_panel.dry_run_filter = LogItemFilter::Download;
                            cx.notify();
                        },
                    ))
                    .child(small(
                        cx,
                        "smb-dry-ig",
                        "忽略删除",
                        p.dry_run_filter == LogItemFilter::Ignored,
                        |s, _, cx| {
                            s.desk.smb_panel.dry_run_filter = LogItemFilter::Ignored;
                            cx.notify();
                        },
                    ))
                    .child(small(
                        cx,
                        "smb-dry-cf",
                        "冲突副本",
                        p.dry_run_filter == LogItemFilter::Conflict,
                        |s, _, cx| {
                            s.desk.smb_panel.dry_run_filter = LogItemFilter::Conflict;
                            cx.notify();
                        },
                    ))
                    .child(small(
                        cx,
                        "smb-dry-sk",
                        "跳过",
                        p.dry_run_filter == LogItemFilter::Skipped,
                        |s, _, cx| {
                            s.desk.smb_panel.dry_run_filter = LogItemFilter::Skipped;
                            cx.notify();
                        },
                    )),
            )
            .child(list)
            .when(res.truncated, |d| {
                d.child(hint("预计变动项较多，仅展示前 300 条明细。"))
            })
            .child(
                row()
                    .justify_between()
                    .gap_2()
                    .child(btn(
                        cx,
                        "smb-dry-back",
                        if from_form { "返回调整" } else { "关闭" },
                        false,
                        move |s, _, cx| {
                            s.desk.smb.sync.dry_run = None;
                            s.desk.smb_panel.modal = if from_form {
                                ModalKind::SyncRule
                            } else {
                                ModalKind::None
                            };
                            cx.notify();
                        },
                    ))
                    .child(btn(
                        cx,
                        "smb-dry-confirm",
                        if from_form {
                            "保存并启用"
                        } else {
                            "确认立即同步"
                        },
                        true,
                        move |s, _, cx| {
                            s.desk.smb.sync.dry_run = None;
                            if from_form {
                                match s.read_sync_draft(cx, true) {
                                    Ok(draft) => {
                                        s.desk.smb_panel.view_tab = SyncViewMode::Sync;
                                        s.smb_dispatch(SmbOp::SyncSaveRule(draft), cx);
                                    }
                                    Err(msg) => s.alert(msg, cx),
                                }
                            } else {
                                s.desk.smb_panel.modal = ModalKind::None;
                                if let Some(rid) = existing_rule_id.clone() {
                                    s.smb_dispatch(SmbOp::SyncRunNow { rule_id: rid }, cx);
                                } else {
                                    cx.notify();
                                }
                            }
                        },
                    )),
            )
    }
}
