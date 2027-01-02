//! Read-only result diagnostics. Page credentials and permission checks live in
//! the controller. Inspecting a hit never submits a second model request.
use super::*;
use dj_studio::{records::Facets, VectorPlan};
use std::{collections::BTreeSet, ops::Range};

#[derive(Default)]
pub(super) struct Panel {
    expanded: BTreeSet<usize>,
    excluded: BTreeSet<(i64, i64)>,
    unavailable: BTreeSet<(i64, i64)>,
    checking: Option<(i64, i64)>,
    chosen_issue: Option<(i64, i64)>,
    pending: Option<Focus>,
    reading: Option<Reading>,
    coverage: Option<VectorPlan>,
}

impl Panel {
    pub(super) fn is_reading(&self) -> bool {
        self.reading.is_some()
    }
    pub(super) fn close_reading(&mut self) {
        self.reading = None;
    }
    pub(super) fn unavailable(&self, key: (i64, i64)) -> bool {
        self.unavailable.contains(&key)
    }

    fn included(&self, key: (i64, i64), ambiguous: bool) -> bool {
        !self.unavailable(key)
            && !self.excluded.contains(&key)
            && (!ambiguous || self.chosen_issue == Some(key))
    }

    fn reject_checked(&mut self) -> Option<(i64, i64)> {
        let key = self.checking.take()?;
        self.unavailable.insert(key);
        self.excluded.remove(&key);
        if self.chosen_issue == Some(key) {
            self.chosen_issue = None;
        }
        Some(key)
    }
}

struct Focus {
    id: i64,
    version: i64,
    excerpt: String,
    pos: Option<(usize, usize)>,
    allow_private: bool,
}

struct Reading {
    card: kb::Card,
    excerpt: String,
    is_private: bool,
    rows: Rows,
    parts: Vec<Range<usize>>,
    focus: Option<(usize, usize)>,
    alternatives: Vec<usize>,
    choice: usize,
    fragment_len: usize,
}

#[cfg(test)]
mod tests {
    use super::{text_ranges, Panel};
    #[test]
    fn invalid_citation_stays_out_until_a_new_search() {
        let mut panel = Panel::default();
        let key = (98, 1);
        panel.chosen_issue = Some(key);
        assert!(panel.included(key, true));
        assert_eq!(panel.reject_checked(), None);
        assert!(panel.included(key, false));
        panel.checking = Some(key);
        panel.excluded.insert((99, 1));
        assert_eq!(panel.reject_checked(), Some(key));
        assert_eq!(panel.chosen_issue, None);
        assert!(!panel.included((99, 1), false));
        panel.excluded.clear();
        assert!(!panel.included(key, false));
        assert!(panel.included((99, 1), false));
        assert!(panel.included((98, 2), false));
        assert!(Panel::default().included(key, false));
    }
    #[test]
    fn anchored_ranges_are_utf8_and_keep_both_ends() {
        let body = format!("{}😀七天{}", "甲".repeat(800), "乙".repeat(800));
        let offset = body.find("七天").unwrap();
        let (ranges, selected) = text_ranges(&body, Some((offset, offset + 6)));
        assert_eq!(
            ranges.iter().map(|r| &body[r.clone()]).collect::<String>(),
            body
        );
        assert_eq!(ranges[selected].start, offset);
        assert!(body[ranges[selected].clone()].starts_with("七天"));
        assert!(ranges.iter().all(|r| !r.is_empty()));
    }
    #[test]
    fn multi_expand_allows_side_by_side_comparison() {
        let mut panel = Panel::default();
        panel.expanded.insert(0);
        panel.expanded.insert(2);
        assert!(panel.expanded.contains(&0));
        assert!(panel.expanded.contains(&2));
        assert!(!panel.expanded.contains(&1));
        panel.expanded.remove(&0);
        assert!(!panel.expanded.contains(&0));
        assert!(panel.expanded.contains(&2));
    }
}

fn text_ranges(text: &str, focus: Option<(usize, usize)>) -> (Vec<Range<usize>>, usize) {
    let mut start = 0;
    let mut parts = Vec::new();
    let mut target = 0;
    let mut n = 0;
    let mut in_fence = false;
    let mut prev = '\0';
    for (at, c) in text.char_indices() {
        let hit = focus.is_some_and(|p| p.0 == at);
        let at_line_start = at == 0 || prev == '\n';
        if at_line_start && text[at..].starts_with("```") {
            in_fence = !in_fence;
        }
        let section_break = !in_fence
            && at > start
            && at_line_start
            && (c == '\n' || c == '#' || n >= 1200);
        if at > start && (hit || section_break || n >= 1600) {
            parts.push(start..at);
            start = at;
            n = 0;
        }
        if hit {
            target = parts.len();
        }
        n += 1;
        prev = c;
    }
    if start < text.len() {
        parts.push(start..text.len());
    }
    (parts, target)
}

impl Reading {
    fn choose(&mut self, choice: usize) {
        let lo = self.alternatives[choice];
        self.choice = choice;
        self.focus = Some((lo, lo + self.fragment_len));
        let (parts, target) = text_ranges(&self.card.body, self.focus);
        self.rows = Rows::reading(parts.len(), target);
        self.parts = parts;
    }
}

fn describe(f: &Facets, templates: &[dj_studio::records::Template]) -> String {
    let parts = filters::localized_facet_parts(f, templates);
    if parts.is_empty() {
        "全部已发布资料".into()
    } else {
        parts.join(" / ")
    }
}

impl Desktop {
    pub(crate) fn evidence_failed(&mut self) {
        self.desk.filters_panel.evidence.pending = None;
        self.desk.filters_panel.evidence.coverage = None;
        if let Some(key) = self.desk.filters_panel.evidence.reject_checked() {
            self.desk.digest = None;
            if let Some(i) = self
                .desk
                .lib
                .cards
                .iter()
                .position(|c| (c.id, c.version) == key)
            {
                let panel = &mut self.desk.filters_panel.evidence;
                if panel.expanded.remove(&i) {
                    self.kb_rows(Feed::Notes).remeasure(i);
                }
            }
        }
    }

    pub(crate) fn evidence_dispatch(&mut self, op: &Op) {
        let d = &self.desk;
        let checking = match op {
            Op::Knowledge(K::Citation { id, version })
                if d.page == Page::Library
                    && d.filter == Filter::Search
                    && d.lib.page_nonce != 0
                    && d.lib
                        .cards
                        .iter()
                        .any(|c| c.id == *id && c.version == *version) =>
            {
                Some((*id, *version))
            }
            _ => None,
        };
        let e = &mut self.desk.filters_panel.evidence;
        e.checking = checking;
        if !matches!(op, Op::Knowledge(K::Citation { .. } | K::Version { .. })) {
            e.pending = None;
        }
        if !matches!(op, Op::FillVectors { .. }) {
            e.coverage = None;
        }
        e.reading = None;
    }

    pub(crate) fn receive_coverage(&mut self, plan: VectorPlan) {
        self.desk.filters_panel.evidence.coverage = Some(plan);
    }

    pub(super) fn index_coverage(&self, cx: &mut Ctx) -> Div {
        let scope = self.facets_for(false, cx);
        let templates = &self.desk.records.config.templates;
        let scope_label = describe(&scope, templates);
        let key = self.desk.ai.embedding_id();
        let state = self
            .desk
            .filters_panel
            .evidence
            .coverage
            .as_ref()
            .filter(|v| v.key == key && v.facets == scope);
        let mut text = format!("范围跟随检索筛选 · {scope_label}");
        let mut extra_badges = row().flex_wrap().gap_1();
        let mut buttons =
            kb_btn_bar().child(btn(cx, "kb-coverage", "检查覆盖", false, |s, _, cx| {
                let key = s.desk.ai.embedding_id();
                if key.is_empty() {
                    return s.alert("请先在应用设置中选择向量模型", cx);
                }
                let facets = s.facets_for(false, cx);
                s.request(
                    Op::CheckCoverage {
                        key,
                        facets: Box::new(facets),
                    },
                    None,
                    cx,
                );
            }));
        if let Some(p) = state {
            if p.expected == 0 {
                text.push_str("\n无可索引原文");
            } else {
                let ratio_pct = (p.coverage_ratio.clamp(0.0, 1.0) * 100.0).round() as usize;
                text.push_str(&format!(
                    "\n已覆盖 {}/{} 段 · 缺失 {} 段 · 覆盖率 {ratio_pct}%",
                    p.valid, p.expected, p.missing
                ));
                if p.is_partial {
                    extra_badges = extra_badges.child(badge_tone("部分覆盖", BadgeTone::Warning));
                    if p.semantic_weight <= 0.0 {
                        extra_badges = extra_badges.child(badge_tone(
                            "覆盖过低 · 仅用全文检索",
                            BadgeTone::Warning,
                        ));
                    } else {
                        let w_pct = (p.semantic_weight.clamp(0.0, 1.0) * 100.0).round() as usize;
                        extra_badges = extra_badges.child(badge_tone(
                            format!("语义权重 {w_pct}%"),
                            BadgeTone::Neutral,
                        ));
                    }
                } else {
                    extra_badges = extra_badges.child(badge_tone("完整覆盖", BadgeTone::Success));
                }
            }
            if !p.reason.is_empty() {
                text.push_str(&format!(" · {}", p.reason));
            }
            if p.missing > 0 && p.reason.is_empty() {
                let nonce = p.nonce;
                let total = p.missing;
                let target = self.vector_label();
                let mode = if self.vector_remote() {
                    "分批发送标题和原文片段至"
                } else {
                    "仅在本机处理，使用"
                };
                let note = format!("补建 {scope_label} 的 {total} 个缺失片段？\n\n{mode} {target}。只处理当前可用的发布版，保留有效向量和全文索引。");
                buttons =
                    buttons.child(btn(cx, "kb-fill", "补建缺失", true, move |s, _, cx| {
                        let key = key.clone();
                        s.confirm(note.clone(), cx, move |s, _, cx| {
                            s.request(Op::FillVectors { key, nonce }, None, cx)
                        });
                    }));
            }
        }
        col()
            .gap_1()
            .child(setting_row("语义覆盖", text, buttons))
            .when(state.is_some_and(|p| p.expected > 0), |c| {
                c.child(extra_badges)
            })
    }

    pub(super) fn show_evidence(
        &mut self,
        id: i64,
        version: i64,
        excerpt: String,
        pos: Option<(usize, usize)>,
        cx: &mut Ctx,
    ) {
        if self.busy {
            return;
        }
        self.desk.filters_panel.evidence.pending = Some(Focus {
            id,
            version,
            excerpt,
            pos,
            allow_private: false,
        });
        self.request(Op::Knowledge(K::Citation { id, version }), None, cx);
    }

    pub(super) fn show_private_evidence(
        &mut self,
        id: i64,
        version: i64,
        excerpt: String,
        pos: Option<(usize, usize)>,
        cx: &mut Ctx,
    ) {
        if self.busy {
            return;
        }
        self.desk.filters_panel.evidence.pending = Some(Focus {
            id,
            version,
            excerpt,
            pos,
            allow_private: true,
        });
        self.request(Op::Knowledge(K::Version { id, version }), None, cx);
    }

    pub(crate) fn receive_citation(&mut self, update: &mut Update) -> bool {
        // Keep the previous result's exclusions until a replacement page actually arrives.
        if matches!(&*update, Update::Knowledge(v) if v.page_nonce != 0 && v.page_nonce != self.desk.lib.page_nonce)
        {
            self.desk.filters_panel.evidence = Panel::default();
        }
        let e = &mut self.desk.filters_panel.evidence;
        let Some(request) = e.pending.take() else {
            e.checking = None;
            return false;
        };
        self.desk.next = None;
        let Update::Knowledge(v) = update else {
            e.checking = None;
            return false;
        };
        let Some(card) = v.selected.take().filter(|c| {
            c.id == request.id
                && c.version == request.version
                && (request.allow_private
                    || (c.published == Some(c.version)
                        && !c.private
                        && !c.paused
                        && !c.archived
                        && !c.trashed))
        }) else {
            self.evidence_failed();
            self.set_error("引用已失效，请重新检索");
            return true;
        };
        let focus = kb::locate(&card.body, request.pos, &request.excerpt);
        let alternatives: Vec<_> =
            if focus.is_none() && request.pos.is_none() && !request.excerpt.is_empty() {
                card.body
                    .match_indices(&request.excerpt)
                    .take(101)
                    .map(|(at, _)| at)
                    .collect()
            } else {
                Vec::new()
            };
        if focus.is_none() && !request.excerpt.is_empty() && alternatives.len() < 2 {
            self.evidence_failed();
            self.set_error("无法核对这条引用的原文位置，请重新检索");
            return true;
        }
        e.checking = None;
        let (parts, target) = text_ranges(&card.body, focus);
        let rows = Rows::reading(parts.len(), target);
        e.reading = Some(Reading {
            is_private: request.allow_private && card.private,
            excerpt: request.excerpt.clone(),
            card,
            rows,
            parts,
            focus,
            alternatives,
            choice: 0,
            fragment_len: request.excerpt.len(),
        });
        true
    }

    fn original_row(&self, index: usize, _: &mut Ctx) -> AnyElement {
        let Some(r) = &self.desk.filters_panel.evidence.reading else {
            return div().into_any_element();
        };
        let Some(range) = r.parts.get(index) else {
            return div().into_any_element();
        };
        let slice = &r.card.body[range.clone()];
        let has_hit = r
            .focus
            .is_some_and(|(lo, hi)| range.start.max(lo) < range.end.min(hi));
        if !has_hit {
            return div()
                .w_full()
                .max_w(px(860.))
                .mx_auto()
                .px_4()
                .py_1()
                .child(md(slice))
                .into_any_element();
        }
        let t = kit::tokens();
        let (lo, hi) = r.focus.unwrap();
        let a = range.start.max(lo);
        let b = range.end.min(hi);
        let line = StyledText::new(slice.to_owned()).with_highlights([(
            a - range.start..b - range.start,
            HighlightStyle {
                color: Some(rgb(t.on_selected).into()),
                background_color: Some(rgb(t.selected).into()),
                ..Default::default()
            },
        )]);
        div()
            .w_full()
            .max_w(px(860.))
            .mx_auto()
            .px_4()
            .py_2()
            .rounded(kit::radius())
            .bg(rgb(t.surface_subtle()))
            .border_l_2()
            .border_color(rgb(t.accent))
            .child(line)
            .into_any_element()
    }
    pub(super) fn readonly_evidence(&self, cx: &mut Ctx) -> Option<AnyElement> {
        let r = self.desk.filters_panel.evidence.reading.as_ref()?;
        let parent_label = match self.desk.page {
            Page::Ask => "AI 问答",
            _ => "知识检索",
        };
        let mut page = stack()
            .p(if self.desk.records_panel.compact {
                kit::space(1.25)
            } else {
                px(20.)
            })
            .min_h_0()
            .child(page_header(
                col()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        row()
                            .flex_wrap()
                            .gap_1()
                            .child(hint(parent_label))
                            .child(hint("/"))
                            .child(badge_tone(
                                if r.is_private {
                                    "私密原文核对"
                                } else {
                                    "只读原文核对"
                                },
                                if r.is_private {
                                    BadgeTone::Warning
                                } else {
                                    BadgeTone::Neutral
                                },
                            )),
                    )
                    .child(section_title(short(&r.card.title, 70)))
                    .child(hint(format!(
                        "{} · 第 {} 版 · 只读",
                        if r.is_private {
                            "私密资料"
                        } else {
                            "已发布原文"
                        },
                        r.card.version
                    ))),
                kb_btn_bar()
                    .child(btn(
                        cx,
                        "open-evidence-article",
                        "打开完整资料",
                        false,
                        {
                            let id = r.card.id;
                            let version = r.card.version;
                            let is_private = r.is_private;
                            let return_to = self.desk.page;
                            move |s, _, cx| {
                                s.desk.filters_panel.evidence.reading = None;
                                s.desk.return_to = return_to;
                                let op = if is_private {
                                    K::Version { id, version }
                                } else {
                                    K::Citation { id, version }
                                };
                                s.request(Op::Knowledge(op), Some(Page::Article), cx)
                            }
                        },
                    ))
                    .child(btn(
                        cx,
                        "back-to-citations",
                        "返回 (Esc)",
                        false,
                        |s, _, cx| {
                            s.desk.filters_panel.evidence.reading = None;
                            cx.notify();
                        },
                    )),
            ));
        if !r.excerpt.trim().is_empty() {
            page = page.child(
                soft_box()
                    .flex_none()
                    .child(
                        col()
                            .gap(px(2.))
                            .child(
                                row()
                                    .gap_2()
                                    .child(badge_tone("引用摘录", BadgeTone::Accent))
                                    .child(hint("已固定于顶部，方便对照正文核对")),
                            )
                            .child(
                                div()
                                    .text_size(kit::font(-1.))
                                    .line_clamp(3)
                                    .child(r.excerpt.trim().to_owned()),
                            ),
                    ),
            );
        }
        if !r.alternatives.is_empty() {
            let label = if r.focus.is_none() {
                "旧引用匹配多处，请选择位置".to_owned()
            } else {
                format!("第 {} 处 · 仅供核对", r.choice + 1)
            };
            let next = if r.focus.is_none() {
                0
            } else {
                (r.choice + 1) % r.alternatives.len()
            };
            let prev = (r.choice + r.alternatives.len() - 1) % r.alternatives.len();
            page = page.child(
                kb_btn_bar()
                    .child(hint(label))
                    .child(small(
                        cx,
                        "previous-match",
                        "上一处",
                        false,
                        move |s, _, cx| s.select_match(prev, cx),
                    ))
                    .child(small(
                        cx,
                        "next-match",
                        "下一处",
                        false,
                        move |s, _, cx| s.select_match(next, cx),
                    )),
            );
        }
        Some(
            page.child(card_divider())
                .child(r.rows.render(r.parts.len(), cx, Self::original_row))
                .into_any_element(),
        )
    }

    fn select_match(&mut self, i: usize, cx: &mut Ctx) {
        if let Some(r) = self
            .desk
            .filters_panel
            .evidence
            .reading
            .as_mut()
            .filter(|r| i < r.alternatives.len())
        {
            r.choose(i);
            cx.notify();
        }
    }

    pub(super) fn hits_for<'a>(&'a self, c: &kb::Card) -> Vec<&'a kb::EvidenceHit> {
        self.desk
            .lib
            .hits
            .iter()
            .filter(|h| h.id == c.id && h.version == c.version)
            .collect()
    }

    pub(super) fn digest_selection(&self) -> (Vec<(i64, i64)>, usize) {
        let d = &self.desk;
        let mut segments = 0;
        let mut items = Vec::new();
        for c in d.lib.cards.iter().take(kb::PAGE_SIZE) {
            if !d
                .filters_panel
                .evidence
                .included((c.id, c.version), d.lib.exact && d.lib.total > 1)
            {
                continue;
            }
            let count = self.hits_for(c).into_iter().filter(|h| h.lo < h.hi).count();
            if count > 0 {
                items.push((c.id, c.version));
                segments += count.max(1);
            }
        }
        (items, segments)
    }

    pub(super) fn search_info(&self, cx: &mut Ctx) -> Div {
        let d = &self.desk;
        let mut line = row().flex_wrap().gap_2().w_full();
        if d.lib.exact {
            if d.lib.total > 1 {
                line = line.child(hint("不同来源存在同号工单，请核对原文并只选一篇生成摘要"));
            }
            line = line
                .child(badge_tone("按工单号", BadgeTone::Accent))
                .child(small(
                    cx,
                    "related-documents",
                    "查找全文相关资料",
                    false,
                    |s, _, cx| {
                        let query = s.desk.query.clone();
                        let facets = Box::new(s.desk.filters_panel.lists.scope());
                        let op = Op::RelatedText {
                            facets,
                            query: query.clone(),
                            offset: 0,
                        };
                        s.run_list(Filter::Search, query, op, cx);
                    },
                ));
        } else if d.filters_panel.lists.related() {
            line = line
                .child(badge_tone("全文相关资料", BadgeTone::Neutral))
                .child(small(
                    cx,
                    "issue-again",
                    "返回工单检索",
                    false,
                    |s, _, cx| s.list_notes(Filter::Search, 0, cx),
                ));
        }
        if !d.lib.cards.is_empty()
            && (!d.filters_panel.evidence.excluded.is_empty() || d.lib.total > kb::PAGE_SIZE)
        {
            let (items, _) = self.digest_selection();
            line = line.child(hint(format!(
                "摘要范围 · 前 {} 篇中选中 {} 篇",
                d.lib.cards.len().min(kb::PAGE_SIZE),
                items.len()
            )));
            if !d.filters_panel.evidence.excluded.is_empty() {
                line = line.child(small(
                    cx,
                    "kb-include-all",
                    "重置选择",
                    false,
                    |s, _, cx| {
                        s.desk.filters_panel.evidence.excluded.clear();
                        s.desk.digest = None;
                        cx.notify();
                    },
                ));
            }
        }
        line
    }

    pub(super) fn hit_details(&self, i: usize, c: &kb::Card, cx: &mut Ctx) -> Div {
        let d = &self.desk;
        let evidence = &d.filters_panel.evidence;
        if evidence.unavailable((c.id, c.version)) {
            return col().px_3().child(hint("未纳入摘要，请重新检索"));
        }
        let hits = self.hits_for(c);
        let (id, version) = (c.id, c.version);
        let open = evidence.expanded.contains(&i);
        let count = hits.len();
        let caption = if open {
            "收起详情".to_owned()
        } else if d.query.trim().is_empty() {
            "开头预览".into()
        } else {
            format!("命中 {count} 处 · 详情")
        };
        let mut bar = row().w_full().gap_2().flex_wrap();
        if !hits.is_empty() {
            bar = bar.child(small(
                cx,
                format!("hit-details-{id}"),
                caption,
                open,
                move |s, _, cx| {
                    let panel = &mut s.desk.filters_panel.evidence;
                    if !panel.expanded.insert(i) {
                        panel.expanded.remove(&i);
                    }
                    s.kb_rows(Feed::Notes).remeasure(i);
                    cx.notify();
                },
            ));
        }
        if i < kb::PAGE_SIZE {
            if hits.iter().any(|h| h.lo < h.hi) {
                let ambiguous = d.lib.exact && d.lib.total > 1;
                let included = evidence.included((id, version), ambiguous);
                bar = bar.child(checkbox(
                    cx,
                    format!("include-{id}"),
                    "纳入摘要",
                    included,
                    false,
                    move |s, checked, _, cx| {
                        if ambiguous {
                            s.desk.filters_panel.evidence.chosen_issue =
                                checked.then_some((id, version));
                            s.desk.digest = None;
                            cx.notify();
                            return;
                        }
                        let excluded = &mut s.desk.filters_panel.evidence.excluded;
                        if checked {
                            excluded.remove(&(id, version));
                        } else {
                            excluded.insert((id, version));
                        }
                        s.desk.digest = None;
                        cx.notify();
                    },
                ));
            } else {
                bar = bar.child(hint("无可核对原文 · 未纳入摘要"));
            }
        }
        let mut block = col().px_3().pb_2().gap_1().child(bar);
        if open {
            block = block.child(card_divider()).child(hint(format!(
                "检索范围 · {}",
                describe(
                    &d.filters_panel.lists.scope(),
                    &d.records.config.templates
                )
            )));
            if !d.lib.notice.is_empty() {
                block = block.child(hint(d.lib.notice.clone()));
            }
            for (n, h) in hits.into_iter().enumerate() {
                let mut meta = vec![h.label.clone()];
                if let Some(r) = h.lexical {
                    meta.push(format!("全文第 {r} 名"));
                }
                if let Some(r) = h.semantic {
                    meta.push(format!("语义第 {r} 名"));
                }
                if !h.terms.is_empty() {
                    meta.push(format!("命中词 {}", h.terms.join("、")));
                }
                let mut title = row().flex_wrap().gap_2().child(hint(meta_join(meta)));
                if h.lo < h.hi {
                    let excerpt = h.excerpt.clone();
                    let pos = (h.lo, h.hi);
                    title = title.child(small(
                        cx,
                        format!("source-{id}-{n}"),
                        "定位原文",
                        false,
                        move |s, _, cx| {
                            s.show_evidence(id, version, excerpt.clone(), Some(pos), cx);
                        },
                    ));
                } else {
                    title = title.child(hint("仅供核对，不用作依据"));
                }
                block = block.child(title).child(
                    div()
                        .text_size(kit::font(-1.))
                        .child(highlighted(&h.excerpt, &h.terms.join(" "))),
                );
            }
        }
        block
    }
}
