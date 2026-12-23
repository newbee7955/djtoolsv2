use super::*;

impl Desktop {
    pub(super) fn detail_cell(&self, i: usize, cx: &mut Ctx) -> AnyElement {
        let p = &self.desk.sources_panel;
        let Some(list) = p.details.as_ref() else {
            return div().into_any_element();
        };
        let run = list.run;
        if i == 0 {
            let mut bar = kb_btn_bar().child(btn(
                cx,
                "src-run-back",
                "返回来源",
                false,
                |s, _, cx| s.source_send(S::Refresh, cx),
            ));
            for (idx, step) in ["", "清单", "获取", "入库", "整理", "核对"]
                .into_iter()
                .enumerate()
            {
                bar = bar.child(small(
                    cx,
                    format!("src-run-filter-{idx}"),
                    if step.is_empty() { "全部" } else { step },
                    list.filter == step,
                    move |s, _, cx| s.source_send(S::Details(run, step.into(), 0), cx),
                ));
            }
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
            return full_cell(
                col()
                    .gap_2()
                    .child(section_title(format!(
                        "最近一次运行 · 筛选后 {} 项 · 全部失败 {} 项",
                        list.total, list.failures
                    )))
                    .child(bar),
            )
            .into_any_element();
        }
        if let Some(item) = list.items.get(i - 1) {
            let entry = item
                .entry
                .map(|(id, v)| format!("资料 #{id} · v{v}"))
                .unwrap_or_default();
            return full_cell(
                card()
                    .gap_1()
                    .child(label(format!(
                        "{} · 来源编号 {} · {} · {}",
                        item.number, item.external, item.step, item.status
                    )))
                    .child(hint(meta_join([entry, item.reason.clone()]))),
            )
            .into_any_element();
        }
        let start = list.items.len();
        if start >= list.total {
            return full_cell(hint(if list.total == 0 {
                "本阶段没有条目"
            } else {
                "已到底"
            }))
            .into_any_element();
        }
        let filter = list.filter.clone();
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
                    s.source_send(S::Details(run, filter.clone(), start), cx);
                }
            },
        ))
        .into_any_element()
    }
}
