use super::*;
const ACTIONS: [Delta; 4] = [
    Delta::Create,
    Delta::Update,
    Delta::Unchanged,
    Delta::Missing,
];
impl Panel {
    fn count(&self, plan: &Preview) -> usize {
        let mut total: usize = plan
            .counts
            .iter()
            .enumerate()
            .filter(|(i, _)| self.groups[*i])
            .map(|(_, v)| *v)
            .sum();
        for a in self.exceptions.values() {
            if self.groups[*a as usize] {
                total = total.saturating_sub(1)
            } else {
                total += 1
            }
        }
        total
    }
}
impl Desktop {
    fn confirm_source_plan(&mut self, cx: &mut Ctx) {
        let p = &self.desk.sources_panel;
        let Some(plan) = self.desk.sources.preview.as_ref() else {
            return;
        };
        let count = p.count(plan);
        if count == 0 {
            self.alert("请先选择至少一项", cx);
            return;
        }
        let Some(config) = self.desk.sources.configs.iter().find(|c| c.id == plan.id) else {
            return;
        };
        let ai =
            config.ai && !config.private && !self.desk.options.private_first && plan.counts[1] > 0;
        let mut msg=format!("确认在 {} 同步所选 {count} 项？\n\n新增和更新的资料进入待审核。选中的缺失项将设为私密并停止检索，保留本地副本。",config.name);
        if ai {
            let target = self
                .desk
                .ai
                .chat("classify")
                .map(|p| format!("{} · {}", p.model, p.base_url))
                .unwrap_or_else(|| "尚未配置模型".into());
            msg.push_str(&format!("\n\n此次同时为普通更新项生成摘要，每项最多发送 5000 字给全局归类总结模型。请确认信任此服务。\n{target}"));
        }
        let op = S::Apply {
            nonce: plan.nonce,
            groups: p.groups,
            exceptions: p.exceptions.keys().cloned().collect(),
            ai: if ai {
                self.desk.ai.chat("classify").map(dj_studio::selection)
            } else {
                None
            },
        };
        self.confirm(msg, cx, move |s, _, cx| s.source_send(op, cx));
    }
    pub(super) fn source_preview(&self, plan: &Preview, cx: &mut Ctx) -> Div {
        let p = &self.desk.sources_panel;

        let name = self
            .desk
            .sources
            .configs
            .iter()
            .find(|c| c.id == plan.id)
            .map(|c| c.name.as_str())
            .unwrap_or("");
        let mode = match plan.mode {
            PlanMode::Plan => "同步清单",
            PlanMode::Range => "按范围导入",
            PlanMode::Quick(_) => "单条导入",
            PlanMode::Reconcile => "全量核对",
            PlanMode::Incremental => "增量同步",
        };
        let mut groups = row().flex_wrap();
        for (i, a) in ACTIONS.into_iter().enumerate() {
            if plan.counts[i] == 0 {
                continue;
            }
            let selected = p.groups[i] && !p.exceptions.values().any(|x| *x == a);
            groups = groups.child(small(
                cx,
                format!("group-{i}"),
                format!(
                    "{} {} {}",
                    if selected { "✓" } else { "○" },
                    a.label(),
                    plan.counts[i]
                ),
                selected,
                move |s, _, cx| {
                    let p = &mut s.desk.sources_panel;
                    p.groups[i] = !selected;
                    p.exceptions.retain(|_, group| *group != a);
                    cx.notify();
                },
            ));
        }
        let mut rows=col().flex_none().gap_2()
            .child(row().flex_wrap().child(title(format!("{mode} · {}",short(name,24))))
                .child(div().flex_1()).child(btn(cx,"dismiss-plan","关闭",false,|s,_,cx|s.source_send(S::Refresh,cx)))
                .child(btn(cx,"apply-plan",format!("确认同步（{}）",p.count(plan)),true,|s,_,cx|s.confirm_source_plan(cx))))
            .child(hint(if plan.mode==PlanMode::Reconcile{"仅列出本地已有但远端范围不再包含的资料。请先核对权限和范围，再决定是否停用。"}
                else{"仅拉取了标题和版本。执行时读取正文。缺失项可能因范围或权限变化而不可见，勾选后本地副本设为私密。"}))
            .when(plan.truncated,|r|r.child(label("已达上限或分页不完整。请缩小范围，当前预览不标记缺失或推进游标。")))
            .child(card().flex_none().gap_2().child(groups)
                .child(row().flex_wrap()
                    .child(small(cx,"all-check","全选",false,|s,_,cx|{let p=&mut s.desk.sources_panel;p.groups=[true;4];p.exceptions.clear();cx.notify()}))
                    .child(small(cx,"none-check","全不选",false,|s,_,cx|{let p=&mut s.desk.sources_panel;p.groups=[false;4];p.exceptions.clear();cx.notify()}))
                    .child(small(cx,"new-check","仅选未收录",false,|s,_,cx|{let p=&mut s.desk.sources_panel;p.groups=[true,false,false,false];p.exceptions.clear();cx.notify()}))
                    .child(div().flex_1()).child(hint(format!("共 {} 项",plan.total)))
                ));
        if plan.items.is_empty() {
            rows = rows.child(label("范围内没有需要处理的条目。"))
        }
        rows
    }
    pub(super) fn plan_cell(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let p = &self.desk.sources_panel;
        let Some(plan) = self.desk.sources.preview.as_ref() else {
            return div().into_any_element();
        };
        if i == 0 {
            return self.source_preview(plan, cx).mb_3().into_any_element();
        }
        let Some(item) = plan.items.get(i - 1) else {
            return self.kb_more(Feed::Plan, cx);
        };
        let a = item.action;
        let id = item.id.clone();
        let selected = p.groups[a as usize] ^ p.exceptions.contains_key(&id);
        row()
            .flex_wrap()
            .mb_2()
            .flex_none()
            .py_1()
            .border_b_1()
            .border_color(rgb(kit::tokens().border))
            .child(small(
                cx,
                format!("choose-{id}"),
                if selected { "✓ 已选" } else { "○ 选择" },
                selected,
                move |s, _, cx| {
                    let ex = &mut s.desk.sources_panel.exceptions;
                    if ex.remove(&id).is_none() {
                        ex.insert(id.clone(), a);
                    }
                    cx.notify()
                },
            ))
            .child(badge(a.label()))
            .when(item.entry.is_some() && plan.mode == PlanMode::Range, |r| {
                r.child(hint("已收录"))
            })
            .child(
                col()
                    .flex_1()
                    .child(label(short(&item.title, 65)))
                    .child(hint(format!(
                        "{}   {}   {}",
                        item.id,
                        short(&item.updated, 32),
                        if item.version != item.updated {
                            item.version.as_str()
                        } else {
                            ""
                        }
                    ))),
            )
            .into_any_element()
    }
    fn local_confirm(&mut self, ids: Vec<i64>, forget: bool, cx: &mut Ctx) {
        if ids.is_empty() {
            self.alert("请先勾选原文件", cx);
            return;
        }
        let mut msg = if forget {
            format!(
                "解除 {} 项原文件关联？原文件和已有知识库资料都会保留。",
                ids.len()
            )
        } else {
            format!(
                "重新读取 {} 个原文件？变化的内容作为新版本提交审核，仅在末尾追加的「## 人工补充」小节会保留，其他手工编辑项将跳过。",
                ids.len()
            )
        };
        let approved = if !forget
            && self.desk.sources_panel.refresh_ai
            && !self.desk.options.private_first
        {
            let Some(model) = self.desk.ai.chat("classify") else {
                self.alert("请先在全局 AI 服务中配置归类总结模型，或关闭重跑摘要", cx);
                return;
            };
            msg.push_str(&format!("\n\n本次将发送每篇普通更新资料最多 5000 字给 {} · {}。私密、敏感和手工修改过的资料跳过 AI。",model.model,model.base_url));
            Some(dj_studio::selection(model))
        } else {
            None
        };
        self.confirm(msg, cx, move |s, _, cx| {
            s.source_send(
                if forget {
                    S::Forget(ids)
                } else {
                    S::Resync(ids, approved)
                },
                cx,
            )
        });
    }
    pub(super) fn local_review(&self, cx: &mut Ctx) -> Div {
        let v = &self.desk.sources;
        let p = &self.desk.sources_panel;
        let n = v.remap;
        let filter = v.filter;
        let mut page=col().flex_none().gap_3().child(row().flex_wrap()
            .child(title(if n.is_some(){"修复来源路径"}else{"原始资料"}))
            .child(div().flex_1())
            .child(btn(cx,"origins-back","返回来源列表",false,|s,_,cx|s.source_send(S::Refresh,cx)))
            .child(btn(cx,"origins-folder","导入文件夹",false,|s,_,cx|s.pick(Pick::Directory,cx,|s,path,_,cx|s.start_scan(vec![path],cx))))
            .when(n.is_none(),|r|r.child(btn(cx,"origins-refresh","检查全部来源",false,|s,_,cx|s.source_send(S::Scan(0),cx))))
            .child(btn(cx,"origins-map","查找丢失文件",false,|s,_,cx|{
                s.pick(Pick::Directory,cx,|s,dir,_,cx|{
                    s.confirm(format!("只读扫描该目录，按文件大小和 SHA-256 匹配缺失的文件？\n\n{dir}\n最多检查 50000 项，不跟随链接。"),cx,move|s,_,cx|s.source_send(S::Remap(dir),cx))
                })
            })));
        if n.is_none() && !v.inspected {
            let mut bar = row().flex_wrap();
            for (i, name) in ["全部", "已更新", "缺失或不可读", "未变化", "远程"]
                .into_iter()
                .enumerate()
            {
                bar = bar.child(small(
                    cx,
                    format!("source-state-{i}"),
                    format!("{name} {}", v.counts[i]),
                    filter == i,
                    move |s, _, cx| {
                        let query = s.desk.sources_panel.val("find", cx);
                        s.source_send(S::Find(0, query, i), cx)
                    },
                ));
            }
            page = page.child(
                card()
                    .flex_none()
                    .gap_2()
                    .p_3()
                    .child(
                        row()
                            .child(div().flex_1().child(kit::search(&p.fields["find"])))
                            .child(btn(cx, "find-source", "搜索", false, move |s, _, cx| {
                                let query = s.desk.sources_panel.val("find", cx);
                                s.source_send(S::Find(0, query, filter), cx)
                            })),
                    )
                    .child(bar),
            );
        }
        if n.is_none() && v.local.iter().any(|item| item.connector == 0) {
            page = page.child(
                row()
                    .flex_wrap()
                    .when(!self.desk.options.private_first, |r| {
                        r.child(small(
                            cx,
                            "rerun-local-ai",
                            if p.refresh_ai {
                                "✓ 同步时重跑 AI 摘要"
                            } else {
                                "○ 同步时重跑 AI 摘要"
                            },
                            p.refresh_ai,
                            |s, _, cx| {
                                let p = &mut s.desk.sources_panel;
                                p.refresh_ai = !p.refresh_ai;
                                cx.notify()
                            },
                        ))
                    })
                    .when(!v.updates.is_empty(), |r| {
                        r.child(btn(
                            cx,
                            "sync-deltas",
                            format!("同步全部已更新（{}）", v.updates.len()),
                            true,
                            |s, _, cx| s.local_confirm(s.desk.sources.updates.clone(), false, cx),
                        ))
                    }),
            );
        }
        if v.local_total == 0 && v.counts[0] > 0 {
            return page.child(label("没有符合当前筛选条件的资料。"));
        }
        if v.local_total == 0 {
            return page.child(label(
                "当前没有可显示的本地来源。导入原文件后可在这里检测变化。",
            ));
        }
        let available = v
            .local
            .iter()
            .filter(|i| i.connector == 0 && (n.is_none() || !i.replacement.is_empty()))
            .map(|i| i.id)
            .collect::<Vec<_>>();
        let mut actions = row().flex_wrap().child(hint(format!(
            "共 {} 项，已选 {} 项",
            v.local_total,
            p.selected.len()
        )));
        if !available.is_empty() {
            actions = actions
                .child(small(
                    cx,
                    "local-choose",
                    "选择已加载项",
                    false,
                    move |s, _, cx| {
                        s.desk
                            .sources_panel
                            .selected
                            .extend(available.iter().copied());
                        cx.notify()
                    },
                ))
                .child(small(cx, "local-clear", "清空", false, |s, _, cx| {
                    s.desk.sources_panel.selected.clear();
                    cx.notify()
                }));
        }
        if let Some(n) = n {
            actions = actions
                .child(small(
                    cx,
                    "match-all",
                    "全选可匹配项",
                    false,
                    |s, _, cx| {
                        s.desk.sources_panel.selected =
                            s.desk.sources.matched.iter().copied().collect();
                        cx.notify()
                    },
                ))
                .child(small(
                    cx,
                    "match-cancel",
                    "取消修复",
                    false,
                    |s, _, cx| s.source_send(S::Scan(0), cx),
                ));
            actions = actions.child(btn(
                cx,
                "origin-bind",
                "应用选中映射",
                true,
                move |s, _, cx| {
                    let ids = s
                        .desk
                        .sources_panel
                        .selected
                        .iter()
                        .copied()
                        .collect::<Vec<_>>();
                    if ids.is_empty() {
                        s.alert("请先选择匹配结果", cx);
                        return;
                    }
                    s.confirm(
                        format!("确认更新 {} 项来源路径？将再次校验文件内容。", ids.len()),
                        cx,
                        move |s, _, cx| s.source_send(S::ApplyRemap(n, ids), cx),
                    )
                },
            ));
        } else if v.local.iter().any(|i| i.connector == 0) {
            actions = actions
                .child(btn(cx, "local-sync", "同步所选", true, |s, _, cx| {
                    s.local_confirm(
                        s.desk.sources_panel.selected.iter().copied().collect(),
                        false,
                        cx,
                    )
                }))
                .child(small(
                    cx,
                    "local-forget",
                    "解除关联",
                    false,
                    |s, _, cx| {
                        s.local_confirm(
                            s.desk.sources_panel.selected.iter().copied().collect(),
                            true,
                            cx,
                        )
                    },
                ));
        }
        page.child(actions)
    }
    pub(super) fn local_cell(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let v = &self.desk.sources;
        let p = &self.desk.sources_panel;
        let n = v.remap;
        if i == 0 {
            return self.local_review(cx).mb_3().into_any_element();
        }
        let Some(item) = v.local.get(i - 1) else {
            return self.kb_more(Feed::Local, cx);
        };
        let id = item.id;
        let cid = item.connector;
        let reference = item.reference.clone();
        let selected = p.selected.contains(&id);
        let mut line = row()
            .flex_wrap()
            .when(
                cid == 0 && (n.is_none() || !item.replacement.is_empty()),
                |r| {
                    r.child(small(
                        cx,
                        format!("orig-{id}"),
                        if selected { "✓ 已选" } else { "○ 选择" },
                        selected,
                        move |s, _, cx| {
                            let selected = &mut s.desk.sources_panel.selected;
                            if !selected.remove(&id) {
                                selected.insert(id);
                            }
                            cx.notify()
                        },
                    ))
                },
            )
            .child(label(short(&item.title, 40)))
            .child(badge(item.status.clone()))
            .when(item.private, |r| r.child(badge("私密")))
            .when(cid == 0, |r| {
                r.child(hint(if item.archived {
                    "归档副本"
                } else {
                    "引用原文件"
                }))
            })
            .child(div().flex_1());
        if n.is_none() {
            line = line.child(small(
                cx,
                format!("source-note-{id}"),
                "查看资料",
                false,
                move |s, _, cx| s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx),
            ));
            let path = item.path.clone();
            line = line.child(small(
                cx,
                format!("original-{id}"),
                if cid == 0 {
                    "打开原文件"
                } else {
                    "访问来源"
                },
                false,
                move |s, _, cx| {
                    s.confirm(
                        format!("使用系统默认程序打开此来源？\n\n{path}"),
                        cx,
                        move |s, _, cx| s.source_send(S::Open(id, false), cx),
                    )
                },
            ));
            if cid == 0 {
                line = line
                    .child(small(
                        cx,
                        format!("reveal-{id}"),
                        "定位",
                        false,
                        move |s, _, cx| s.source_send(S::Open(id, true), cx),
                    ))
                    .child(small(
                        cx,
                        format!("resync-{id}"),
                        "同步",
                        false,
                        move |s, _, cx| s.local_confirm(vec![id], false, cx),
                    ));
            } else {
                line = line.child(small(
                    cx,
                    format!("resync-{id}"),
                    "同步",
                    false,
                    move |s, _, cx| s.source_start(cid, PlanMode::Quick(reference.clone()), cx),
                ));
            }
        }
        card()
            .mb_3()
            .flex_none()
            .gap_1()
            .p_3()
            .child(line)
            .child(hint(item.path.clone()))
            .when(!item.replacement.is_empty(), |r| {
                r.child(label(format!("新位置  {}", item.replacement)))
            })
            .when(n.is_some() && item.replacement.is_empty(), |r| {
                r.child(hint("未找到匹配文件"))
            })
            .into_any_element()
    }
}
