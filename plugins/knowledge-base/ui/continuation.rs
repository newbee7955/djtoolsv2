//! One outstanding Studio command per window. Keep each list's scroll state
//! outside the wire view so an append cannot replace filters or selections.
use super::*;
use dj_studio::{
    records::{Facets, Op as RecordOp},
    sources::Op as Sources,
};
use gpui::component::scroll::Scrollbar;
use std::collections::HashSet;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Feed {
    Notes,
    Records,
    History,
    Plan,
    Local,
}
use Feed::*;

#[derive(Default)]
pub(super) struct Batch {
    pub(super) epoch: u64,
    limit: usize,
}
impl Batch {
    pub(super) fn tail(
        &self,
        cx: &Ctx,
        id: &'static str,
        step: usize,
        total: usize,
        select: impl Fn(&mut Desktop) -> &mut Batch + 'static,
    ) -> Option<AnyElement> {
        let epoch = self.epoch;
        let loaded = self.loaded(step, total);
        (total > step).then(|| {
            kit::more(
                cx,
                id,
                loaded,
                Some(total),
                false,
                false,
                move |s, _, cx| {
                    if select(s).advance(epoch, loaded, step, total) {
                        cx.notify();
                    }
                },
            )
            .into_any_element()
        })
    }
    pub(super) fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.limit = 0;
    }
    pub(super) fn loaded(&self, step: usize, total: usize) -> usize {
        self.limit.max(step).min(total)
    }
    pub(super) fn advance(&mut self, epoch: u64, loaded: usize, step: usize, total: usize) -> bool {
        if epoch != self.epoch || loaded != self.loaded(step, total) || loaded >= total {
            return false;
        }
        self.limit = loaded.saturating_add(step);
        true
    }
}
pub(super) struct Rows(ListState);
impl Default for Rows {
    fn default() -> Self {
        Self(ListState::new(0, ListAlignment::Top, px(320.)))
    }
}
impl Rows {
    pub(super) fn reading(count: usize, target: usize) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(240.));
        list.reset_with_uniform_height(count, px(100.));
        list.scroll_to(gpui::ListOffset {
            item_ix: target,
            offset_in_item: px(0.),
        });
        Self(list)
    }
    pub(super) fn remeasure(&self, index: usize) {
        if index < self.0.item_count() {
            self.0.remeasure_items(index..index + 1);
        }
    }
    pub(super) fn reset(&self) {
        self.0.reset(0)
    }
    pub(super) fn render(
        &self,
        count: usize,
        cx: &Ctx,
        draw: impl Fn(&Desktop, usize, &mut Ctx) -> AnyElement + 'static,
    ) -> Div {
        let n = self.0.item_count();
        if n == 0 || n > count {
            self.0.reset_with_uniform_height(count, px(112.))
        } else if n < count {
            self.0.remeasure_items(n - 1..n);
            self.0.splice(n..n, count - n)
        }
        col()
            .flex_1()
            .relative()
            .overflow_hidden()
            .child(
                gpui::list(
                    self.0.clone(),
                    cx.processor(move |s, i, _, cx| draw(s, i, cx)),
                )
                .size_full(),
            )
            .child(Scrollbar::vertical(&self.0))
    }
}

#[derive(Default)]
struct Stream {
    epoch: u64,
    rows: Rows,
    failed: bool,
}
impl Stream {
    fn reset(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.failed = false;
        self.rows.reset()
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct Ticket {
    feed: Feed,
    epoch: u64,
    start: usize,
}
type Hybrid = (Option<String>, Box<Facets>, bool);
struct FirstPage {
    filter: Filter,
    query: String,
    hybrid: Option<Hybrid>,
}
#[derive(Default)]
pub(super) struct Lists {
    streams: [Stream; 5],
    pub(super) rail: [Batch; 4],
    pub(super) facets: [Batch; 2],
    pending: Option<Ticket>,
    search: Option<Hybrid>,
    first: Option<FirstPage>,
}
impl Lists {
    pub(super) fn begin(&mut self, filter: Filter, query: String, op: &Op) {
        let hybrid = match op {
            Op::Hybrid { key, facets, .. } => Some((key.clone(), facets.clone(), false)),
            Op::RelatedText { facets, .. } => Some((None, facets.clone(), true)),
            _ => None,
        };
        self.first = Some(FirstPage {
            filter,
            query,
            hybrid,
        });
    }
    pub(super) fn failed(&mut self) {
        self.first = None;
        if let Some(t) = self.pending.take() {
            self.streams[t.feed as usize].failed = true;
        }
    }
    pub(super) fn scope(&self) -> Facets {
        self.search
            .as_ref()
            .map(|(_, f, _)| (**f).clone())
            .unwrap_or_default()
    }
    pub(super) fn related(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.2)
    }
    pub(super) fn rows(&self, feed: Feed) -> &Rows {
        &self.streams[feed as usize].rows
    }
    pub(super) fn latest(&self) {
        self.rows(History).0.scroll_to_end()
    }
}
fn append<T, K: std::hash::Hash + Eq>(
    items: &mut Vec<T>,
    next: &mut Vec<T>,
    key: impl Fn(&T) -> K,
) -> bool {
    let mut seen: HashSet<_> = items.iter().map(&key).collect();
    if next.is_empty() || next.iter().any(|item| !seen.insert(key(item))) {
        return false;
    }
    items.append(next);
    true
}

impl Desktop {
    pub(super) fn kb_rows(&self, feed: Feed) -> &Rows {
        self.desk.filters_panel.lists.rows(feed)
    }
    fn continuation_range(&self, feed: Feed) -> (usize, usize) {
        let d = &self.desk;
        match feed {
            Notes => (d.lib.cards.len(), d.lib.total),
            Records => (
                d.records.rows.len() + d.records.events.len(),
                d.records.total,
            ),
            History => d.lib.chat.as_ref().map_or((0, 0), |chat| {
                (
                    chat.turns.len(),
                    chat.turns.len() + usize::from(chat.id > 0 && !chat.summary.is_empty()),
                )
            }),
            Plan => d
                .sources
                .preview
                .as_ref()
                .map_or((0, 0), |plan| (plan.items.len(), plan.total)),
            Local => (d.sources.local.len(), d.sources.local_total),
        }
    }
    pub(super) fn kb_more(&self, feed: Feed, cx: &Ctx) -> AnyElement {
        let (start, total) = self.continuation_range(feed);
        if feed == History && start >= total {
            return hint("已到最早的消息").into_any_element();
        }
        let lists = &self.desk.filters_panel.lists;
        let flow = &lists.streams[feed as usize];
        let ticket = Ticket {
            feed,
            start,
            epoch: flow.epoch,
        };
        let id = match feed {
            Notes => "notes-tail",
            Records => "records-tail",
            History => "older-turns",
            Plan => "source-plan-tail",
            Local => "source-local-tail",
        };
        kit::more(
            cx,
            id,
            start,
            (feed != History).then_some(total),
            self.busy || lists.pending.is_some(),
            flow.failed,
            move |s, _, cx| s.load_more(ticket, cx),
        )
        .into_any_element()
    }
    fn matches_ticket(&self, t: Ticket) -> bool {
        let d = &self.desk;
        let active = match t.feed {
            Notes => d.page == Page::Library,
            Records => matches!(d.page, Page::Records | Page::Timeline),
            History => d.page == Page::Ask,
            Plan | Local => d.page == Page::Connections,
        };
        let (start, end) = self.continuation_range(t.feed);
        active
            && t.epoch == d.filters_panel.lists.streams[t.feed as usize].epoch
            && start == t.start
            && start < end
    }
    fn load_more(&mut self, t: Ticket, cx: &mut Ctx) {
        if self.busy
            || self.pending.is_some()
            || self.desk.filters_panel.lists.pending.is_some()
            || !self.matches_ticket(t)
        {
            return;
        }
        let d = &self.desk;
        let offset = t.start;
        let op = match t.feed {
            Notes => {
                if d.filter == Filter::Search && d.query != self.val("query", cx) {
                    return;
                }
                if let (Filter::Search, Some((key, facets, related))) =
                    (d.filter, &d.filters_panel.lists.search)
                {
                    if *related {
                        Op::RelatedText {
                            facets: facets.clone(),
                            query: d.query.clone(),
                            offset,
                        }
                    } else {
                        Op::Hybrid {
                            key: key.clone(),
                            query: d.query.clone(),
                            offset,
                            facets: facets.clone(),
                        }
                    }
                } else {
                    Op::Knowledge(K::List {
                        query: d.query.clone(),
                        filter: d.filter,
                        offset,
                    })
                }
            }
            Records => {
                let mut q = d.records.query.clone();
                q.offset = offset;
                Op::Records(Box::new(RecordOp::Browse(q)))
            }
            History => {
                let Some(c) = &d.lib.chat else {
                    return;
                };
                Op::ChatPage(c.id, offset)
            }
            Plan => {
                let Some(plan) = &d.sources.preview else {
                    return;
                };
                Op::Sources(Box::new(Sources::Show(plan.nonce, offset)))
            }
            Local => {
                let v = &d.sources;
                Op::Sources(Box::new(if let Some(n) = v.remap {
                    Sources::RemapPage(n, offset)
                } else {
                    Sources::Find(offset, v.search.clone(), v.filter)
                }))
            }
        };
        let lists = &mut self.desk.filters_panel.lists;
        lists.pending = Some(t);
        lists.streams[t.feed as usize].failed = false;
        self.request(op, None, cx);
    }
    pub(crate) fn knowledge_append(&mut self, v: &mut Update, cx: &mut Ctx) -> bool {
        let lists = &mut self.desk.filters_panel.lists;
        let Some(t) = lists.pending.take() else {
            match v {
                Update::Knowledge(k) => {
                    let reset_notes = lists.first.is_some()
                        || k.sync.is_some()
                        || !k.cards.is_empty()
                        || k.page_nonce != 0;
                    if let Some(first) = lists.first.take() {
                        self.desk.query = first.query;
                        self.desk.filter = first.filter;
                        lists.search = first.hybrid;
                    }
                    if k.sync.is_some() {
                        lists.search = None;
                        self.desk.query.clear();
                    }
                    if reset_notes {
                        lists.streams[Notes as usize].reset();
                    }
                    if k.sync.is_some() || k.chat.is_some() {
                        lists.streams[History as usize].reset();
                    }
                    if let Some(chat) = &k.chat {
                        lists.streams[History as usize].rows = Rows(ListState::new(
                            chat.turns.len() + 1,
                            ListAlignment::Bottom,
                            px(280.),
                        ));
                    }
                }
                Update::Records(_) => {
                    lists.streams[Records as usize].reset();
                    for page in lists.rail.iter_mut().chain(lists.facets.iter_mut()) {
                        page.reset();
                    }
                }
                Update::Sources(_) => {
                    lists.streams[Plan as usize].reset();
                    lists.streams[Local as usize].reset();
                }
                _ => {}
            }
            return false;
        };
        if !self.matches_ticket(t)
            || (t.feed == Notes
                && self.desk.filter == Filter::Search
                && self.desk.query != self.val("query", cx))
        {
            return true;
        }
        let d = &mut self.desk;
        let ok = match (t.feed, v) {
            (Notes, Update::Knowledge(k))
                if k.offset == t.start
                    && k.total == d.lib.total
                    && k.page_nonce == d.lib.page_nonce =>
            {
                let appended = append(&mut d.lib.cards, &mut k.cards, |item| item.id);
                if appended {
                    d.lib.hits.append(&mut k.hits);
                }
                appended
            }
            (History, Update::Knowledge(k)) if k.offset == t.start => {
                if let (Some(chat), Some(older)) = (&mut d.lib.chat, &mut k.chat) {
                    if older.id != chat.id || older.turns.is_empty() {
                        false
                    } else {
                        let n = older.turns.len();
                        d.lib.positions.resize_with(chat.turns.len(), Vec::new);
                        k.positions.resize_with(n, Vec::new);
                        k.positions.append(&mut d.lib.positions);
                        d.lib.positions = std::mem::take(&mut k.positions);
                        older.turns.append(&mut chat.turns);
                        std::mem::swap(chat, older);
                        d.filters_panel.lists.rows(History).0.splice(0..0, n);
                        true
                    }
                } else {
                    false
                }
            }
            (Records, Update::Records(r))
                if r.query.offset == t.start
                    && r.query.mode == d.records.query.mode
                    && r.total == d.records.total =>
            {
                let old = &mut d.records;
                if !r.events.is_empty() {
                    old.events.append(&mut r.events);
                    true
                } else if append(&mut old.rows, &mut r.rows, |r| (r.card.id, r.card.version)) {
                    append_edges(&mut old.edges, &mut r.edges);
                    true
                } else {
                    false
                }
            }
            (Plan, Update::Sources(s)) => {
                if let (Some(plan), Some(next)) = (&mut d.sources.preview, &mut s.preview) {
                    plan.nonce == next.nonce
                        && plan.total == next.total
                        && next.offset == t.start
                        && append(&mut plan.items, &mut next.items, |i| i.id.clone())
                } else {
                    false
                }
            }
            (Local, Update::Sources(s))
                if s.local_offset == t.start
                    && s.remap == d.sources.remap
                    && s.local_total == d.sources.local_total
                    && s.filter == d.sources.filter
                    && s.search == d.sources.search =>
            {
                append(&mut d.sources.local, &mut s.local, |i| i.id)
            }
            _ => false,
        };
        if !ok {
            d.filters_panel.lists.streams[t.feed as usize].failed = true;
            self.alert("列表已变化或没有返回新内容，请重试或刷新当前筛选", cx);
        }
        true
    }
}
fn append_edges(
    all: &mut Vec<dj_studio::records::Edge>,
    batch: &mut Vec<dj_studio::records::Edge>,
) {
    let key = |edge: &dj_studio::records::Edge| (edge.source, edge.target, edge.relation as u8);
    let mut seen: HashSet<_> = all.iter().map(key).collect();
    all.extend(batch.drain(..).filter(|edge| seen.insert(key(edge))));
}

#[cfg(test)]
mod tests {
    use super::{append, append_edges, Batch, Feed, Lists, Ticket};
    use dj_studio::records::{Edge, Relation};

    #[test]
    fn failure_only_marks_the_requested_stream_until_reset() {
        let mut lists = Lists::default();
        lists.pending = Some(Ticket {
            feed: Feed::Records,
            start: 40,
            epoch: 0,
        });
        lists.failed();
        assert!(lists.pending.is_none());
        assert!(!lists.streams[Feed::Notes as usize].failed);
        let stream = &mut lists.streams[Feed::Records as usize];
        assert!(stream.failed);
        stream.reset();
        assert!(!stream.failed);
        assert_eq!(stream.epoch, 1);
    }

    #[test]
    fn relation_visible_on_both_pages_is_rendered_once() {
        let edge = Edge {
            source: (3, 1),
            target: (5, 1),
            relation: Relation::Related,
            first: "A".into(),
            second: "B".into(),
        };
        let mut edges = vec![edge.clone()];
        let mut next = vec![
            edge.clone(),
            Edge {
                relation: Relation::Conflict,
                ..edge
            },
        ];
        append_edges(&mut edges, &mut next);
        assert_eq!(edges.len(), 2);
        assert_eq!(edges[1].relation, Relation::Conflict);
    }

    #[test]
    fn repeated_or_stale_visibility_callbacks_cannot_skip_rows() {
        let mut page = Batch::default();
        let epoch = page.epoch;
        assert_eq!(page.loaded(15, 0), 0);
        assert_eq!(page.loaded(15, 4), 4);
        assert!(page.advance(epoch, 15, 15, 34));
        assert!(!page.advance(epoch, 15, 15, 34));
        assert_eq!(page.loaded(15, 34), 30);
        assert!(page.advance(epoch, 30, 15, 34));
        assert_eq!(page.loaded(15, 34), 34);
        assert!(!page.advance(epoch, 34, 15, 34));
        page.reset();
        assert!(!page.advance(epoch, 15, 15, 34));
        assert_eq!(page.loaded(15, 34), 15);
    }

    #[test]
    fn overlapping_or_empty_response_keeps_original_rows_for_retry() {
        let mut rows = vec![1, 2];
        for mut rejected in [vec![], vec![3, 2], vec![3, 3]] {
            assert!(!append(&mut rows, &mut rejected, |i| *i));
            assert_eq!(rows, [1, 2]);
        }
        assert!(append(&mut rows, &mut vec![3, 4], |i| *i));
        assert_eq!(rows, [1, 2, 3, 4]);
    }
}
