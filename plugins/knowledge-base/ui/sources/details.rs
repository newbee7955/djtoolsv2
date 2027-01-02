use super::*;
use dj_studio::sources::RunItem;

fn detail_status_tone(item: &RunItem) -> BadgeTone {
    if item.is_failure() {
        BadgeTone::Danger
    } else if item.status.contains("跳过") {
        BadgeTone::Warning
    } else if item.status.contains("成功")
        || item.status.contains("完成")
        || item.status.contains("已入库")
        || item.status.contains("已同步")
        || item.status.contains("未变化")
        || item.status == "待审核"
        || item.status == "已保护"
    {
        BadgeTone::Success
    } else {
        BadgeTone::Neutral
    }
}

fn matches_detail_status(item: &RunItem, status_filter: &str) -> bool {
    match status_filter {
        "" => true,
        "失败" => item.is_failure(),
        "跳过" => item.status.contains("跳过"),
        "成功" => {
            !item.is_failure()
                && !item.status.contains("跳过")
                && (item.status.contains("成功")
                    || item.status.contains("完成")
                    || item.status.contains("已入库")
                    || item.status.contains("已同步")
                    || item.status.contains("未变化")
                    || item.status == "待审核"
                    || item.status == "已保护")
        }
        other => item.status == other,
    }
}

fn detail_request(run: i64, step: String, status: String, offset: usize) -> S {
    if status.is_empty() {
        S::Details(run, step, offset)
    } else {
        S::DetailsByStatus {
            run,
            step,
            status,
            offset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{detail_status_tone, matches_detail_status, BadgeTone, RunItem};

    fn item(status: &str) -> RunItem {
        RunItem {
            status: status.into(),
            ..Default::default()
        }
    }

    #[test]
    fn detail_status_filter_and_tone_match_semantics() {
        let failed = item("失败");
        let skipped = item("跳过");
        let ok = item("已入库");
        assert!(matches_detail_status(&failed, ""));
        assert!(matches_detail_status(&failed, "失败"));
        assert!(!matches_detail_status(&ok, "失败"));
        assert!(matches_detail_status(&skipped, "跳过"));
        assert!(matches_detail_status(&ok, "成功"));
        assert!(!matches_detail_status(&skipped, "成功"));
        assert!(detail_status_tone(&failed) == BadgeTone::Danger);
        assert!(detail_status_tone(&skipped) == BadgeTone::Warning);
        assert!(detail_status_tone(&ok) == BadgeTone::Success);
    }
}

impl Desktop {
    pub(super) fn detail_cell(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let p = &self.desk.sources_panel;
        let Some(list) = p.details.as_ref() else {
            return div().into_any_element();
        };
        let run = list.run;
        let status_filter = p.detail_status.as_str();
        // Client-side fallback matches the backend semantics (RunItem::is_failure(), etc.).
        let visible: Vec<&RunItem> = list
            .items
            .iter()
            .filter(|item| matches_detail_status(item, status_filter))
            .collect();
        if i == 0 {
            let mut bar = kb_btn_bar().child(btn(
                cx,
                "src-run-back",
                "返回来源",
                false,
                |s, _, cx| s.source_send(S::Refresh, cx),
            ));
            let active_status = status_filter.to_string();
            for (idx, step) in ["", "清单", "获取", "入库", "整理", "核对"]
                .into_iter()
                .enumerate()
            {
                let status_for_step = active_status.clone();
                bar = bar.child(small(
                    cx,
                    format!("src-run-filter-{idx}"),
                    if step.is_empty() { "全部阶段" } else { step },
                    list.filter == step,
                    move |s, _, cx| {
                        s.source_send(
                            detail_request(run, step.into(), status_for_step.clone(), 0),
                            cx,
                        )
                    },
                ));
            }
            let status_options = [
                ("", "全部状态"),
                ("失败", "失败"),
                ("跳过", "跳过"),
                ("成功", "成功"),
            ];
            let status_idx = status_options
                .iter()
                .position(|(k, _)| *k == status_filter)
                .unwrap_or(0);
            let current_step = list.filter.clone();
            bar = bar.child(segmented(
                cx,
                "src-run-status-filter",
                status_options.map(|(_, label)| label),
                status_idx,
                move |s, idx, _, cx| {
                    let next_status = status_options[idx].0.to_string();
                    s.desk.sources_panel.detail_status = next_status.clone();
                    s.desk.sources_panel.detail_rows.reset();
                    s.source_send(
                        detail_request(run, current_step.clone(), next_status, 0),
                        cx,
                    );
                },
            ));
            if list.failures > 0 {
                let n = list.failures;
                let name = self
                    .desk
                    .sources
                    .configs
                    .iter()
                    .find(|c| c.id == list.connector)
                    .map(|c| format!("{}（{}）{}", c.name, c.base, http_warning(c)))
                    .unwrap_or_default();
                bar=bar.child(btn(cx,"src-run-retry","重试失败项",true,move|s,_,cx|{
                    s.confirm(format!("使用已保存的凭据重新获取 {name} 本批次全部 {n} 个失败项？成功项不会重发。新内容送审，保留游标，不调用模型。"),cx,move|s,_,cx|s.source_send(S::Retry(run),cx))
                }));
            }
            let summary = if status_filter.is_empty() {
                format!(
                    "最近一次运行 · 筛选后 {} 项 · 全部失败 {} 项",
                    list.total, list.failures
                )
            } else {
                format!(
                    "最近一次运行 · 已加载项中匹配 {} / {}（状态：{status_filter}，全部 {} 项，失败 {} 项）",
                    visible.len(),
                    list.items.len(),
                    list.total,
                    list.failures
                )
            };
            return full_cell(col().gap_2().child(section_title(summary)).child(bar))
                .into_any_element();
        }
        if let Some(item) = visible.get(i - 1) {
            let entry = item
                .entry
                .map(|(id, v)| format!("资料 #{id} · v{v}"))
                .unwrap_or_default();
            return full_cell(
                card()
                    .gap_1()
                    .child(
                        row()
                            .flex_wrap()
                            .gap_2()
                            .child(label(format!(
                                "{} · 来源编号 {} · {}",
                                item.number, item.external, item.step
                            )))
                            .child(badge_tone(
                                item.status.clone(),
                                detail_status_tone(item),
                            )),
                    )
                    .child(hint(meta_join([entry, item.reason.clone()]))),
            )
            .into_any_element();
        }
        let start = list.items.len();
        if start >= list.total {
            return full_cell(hint(if visible.is_empty() {
                if status_filter.is_empty() {
                    "本阶段没有条目"
                } else {
                    "当前筛选状态下没有条目"
                }
            } else {
                "已到底"
            }))
            .into_any_element();
        }
        let filter = list.filter.clone();
        let active_status = status_filter.to_string();
        full_cell(kit::more(
            cx,
            "src-run-tail",
            start,
            Some(list.total),
            self.busy,
            p.detail_pending && !self.busy,
            move |s, _, cx| {
                if !s.busy
                    && s.desk.sources_panel.details.as_ref().is_some_and(|l| {
                        l.run == run && l.filter == filter && l.items.len() == start
                    })
                {
                    s.desk.sources_panel.detail_pending = true;
                    s.source_send(
                        detail_request(run, filter.clone(), active_status.clone(), start),
                        cx,
                    );
                }
            },
        ))
        .into_any_element()
    }
}
