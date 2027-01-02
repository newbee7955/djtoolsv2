//! Resolve filters against the eligible revision, then remove path metadata from results.
use super::*;
pub fn join(filtered: bool) -> &'static str {
    if filtered {
        "JOIN temp.kb_scope s ON s.id=e.id AND s.version=e.published"
    } else {
        ""
    }
}
pub fn prepare_scope(db: &Connection, f: &Facets) -> Result<bool> {
    ensure!(!f.invalid_dates, "日期无效");
    if f.empty() {
        return Ok(false);
    }
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS kb_scope(id INTEGER NOT NULL,version INTEGER NOT NULL,PRIMARY KEY(id,version)) WITHOUT ROWID; DELETE FROM temp.kb_scope;")?;
    // Facets needs neither text nor a preview. Scan metadata once, including
    // the unredacted source and reference needed for source-specific filters.
    let mut scan = db.prepare(
        "SELECT e.id,r.version,e.published,r.title,'','',r.category,r.tags,
        e.source,e.reference,0,e.private,e.favorite,e.paused,e.archived,e.trashed,e.updated_at
        FROM eligible e JOIN revisions r ON e.id=r.id AND r.version=e.published",
    )?;
    let mut add = db.prepare("INSERT INTO temp.kb_scope VALUES(?,?)")?;
    for row in scan.query_map([], store::card)? {
        let card = row?;
        if f.accepts(&card) {
            add.execute([card.id, card.version])?;
        }
    }
    Ok(true)
}
pub fn clear(db: &Connection, filtered: bool) -> Result<()> {
    if filtered {
        db.execute("DELETE FROM temp.kb_scope", [])?;
    }
    Ok(())
}
pub(super) fn find(
    db: &Connection,
    query: &str,
    offset: usize,
    limit: usize,
    vector: Option<(&str, &[f32])>,
    scope: &Facets,
) -> Result<View> {
    find_mode(db, query, offset, limit, vector, scope, true)
}
/// Extract term-weighted passages inside an exact-matched Jira ticket so fields/comments
/// past char 300 are visible to both the LLM and citations.
fn exact_ticket_hit(
    db: &Connection,
    id: i64,
    version: i64,
    query: &str,
) -> Result<search::Hit> {
    let mut hit = search::Hit {
        id,
        version,
        ..Default::default()
    };
    let card = store::eligible_card(db, id, version, true)?;
    let Some(raw) = evidence::raw_start(db, &card)? else {
        return Ok(hit);
    };
    let terms = search::query_terms(query);
    if terms.is_empty() {
        return Ok(hit);
    }
    let query_lower = query.to_lowercase();
    let non_key_terms: Vec<String> = terms
        .iter()
        .filter(|t| {
            // Skip tokens that only match the ticket key itself (e.g. "kbdm", "471", "kbdm471").
            !query_lower
                .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')))
                .filter(|w| issue::valid(w))
                .any(|w| {
                    let wl = w.to_ascii_lowercase();
                    let (p, n) = wl.split_once('-').unwrap_or((&wl, ""));
                    t.as_str() == p || t.as_str() == n || t.as_str() == wl
                })
        })
        .cloned()
        .collect();
    if non_key_terms.is_empty() {
        return Ok(hit);
    }
    let mut segs = search::stored_segments(db, &card)?;
    if segs.is_empty() {
        segs = segments::legacy(&card.body);
    }
    let mut scored = Vec::new();
    for seg in segs {
        let lo = seg.range.start.max(raw);
        let hi = seg.range.end.min(card.body.len());
        if lo >= hi {
            continue;
        }
        let Some(slice) = card.body.get(lo..hi) else {
            continue;
        };
        let text = slice.trim();
        if text.is_empty() {
            continue;
        }
        let start = lo + slice.len() - slice.trim_start().len();
        let end = start + text.len();
        let lower = text.to_lowercase();
        let label_lower = seg.label.to_lowercase();
        let mut score = 0.0f64;
        for t in &non_key_terms {
            if lower.contains(t.as_str()) {
                score += 1.0;
            }
            if label_lower.contains(t.as_str()) {
                score += 1.5;
            }
        }
        if score > 0.0 {
            scored.push(search::Passage {
                score,
                text: text.to_owned(),
                pos: Some((start, end)),
                label: if seg.label.is_empty() {
                    "工单原文".into()
                } else {
                    seg.label
                },
            });
        }
    }
    scored.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pos.cmp(&b.pos)));
    scored.truncate(3);
    if let Some(first) = scored.first() {
        hit.score = first.score;
    }
    hit.passages = scored;
    Ok(hit)
}

fn find_mode(
    db: &Connection,
    query: &str,
    offset: usize,
    limit: usize,
    vector: Option<(&str, &[f32])>,
    scope: &Facets,
    auto: bool,
) -> Result<View> {
    ensure!(
        !scope.invalid_dates && query.len() <= 4096,
        "日期或检索词无效"
    );
    let query = query.trim();
    if query.is_empty() {
        let mut view = View {
            offset,
            ..Default::default()
        };
        let mut stmt =
            db.prepare("SELECT id,published FROM eligible ORDER BY updated_at DESC,id DESC")?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let mut item = store::eligible_card(db, r.get(0)?, r.get(1)?, false)?;
            if !scope.accepts(&item) {
                continue;
            }
            if view.total >= offset && view.cards.len() < limit {
                let public = store::eligible_card(db, item.id, item.version, true)?;
                if let Some(hit) = evidence::preview(db, &public)? {
                    view.hits.push(hit);
                }
                item.source.clear();
                item.reference.clear();
                view.cards.push(item)
            }
            view.total += 1
        }
        return Ok(view);
    }

    let filtered = prepare_scope(db, scope)?;
    let exact = if auto {
        issue::exact(db, query, scope, filtered)?
    } else {
        None
    };
    let is_exact = exact.is_some();
    let hits = if let Some(matches) = exact {
        matches
            .into_iter()
            .map(|(id, version)| exact_ticket_hit(db, id, version, query))
            .collect::<Result<Vec<_>>>()?
    } else if let Some((key, embedding)) = vector {
        vector::hybrid_hits(db, key, query, embedding, filtered)?
    } else {
        search::rank(db, query, filtered)?
    };
    clear(db, filtered)?;
    search::render(db, hits, offset, limit, query, is_exact)
}
pub(super) fn history_allowed(db: &Connection, id: i64, scope: &Facets) -> Result<bool> {
    let mut q=db.prepare("WITH recent AS(SELECT seq FROM active_turns WHERE chat=?1 AND EXISTS(SELECT 1 FROM citations WHERE turn=seq) ORDER BY seq DESC LIMIT 15)
    SELECT id,version FROM citations WHERE turn IN recent UNION SELECT id,version FROM context_sources WHERE turn IN recent")?;
    let mut rows = q.query([id])?;
    while let Some(row) = rows.next()? {
        if !scope.accepts(&store::eligible_card(db, row.get(0)?, row.get(1)?, false)?) {
            return Ok(false);
        }
    }
    Ok(true)
}
impl Knowledge {
    pub fn scoped_search(
        &self,
        query: &str,
        offset: usize,
        vector: Option<(&str, &[f32])>,
        scope: &Facets,
    ) -> Result<View> {
        let tx = self.db.unchecked_transaction()?;
        let v = find(&tx, query, offset, PAGE_SIZE, vector, scope)?;
        checked(&v)?;
        tx.commit()?;
        Ok(v)
    }
    pub fn scoped_search_fulltext(
        &self,
        query: &str,
        offset: usize,
        vector: Option<(&str, &[f32])>,
        scope: &Facets,
    ) -> Result<View> {
        let tx = self.db.unchecked_transaction()?;
        let v = find_mode(&tx, query, offset, PAGE_SIZE, vector, scope, false)?;
        checked(&v)?;
        tx.commit()?;
        Ok(v)
    }
    pub fn chat_page(&self, id: i64, offset: usize) -> Result<View> {
        ensure!(offset < 1000000, "无效的页码");
        let tx = self.db.unchecked_transaction()?;
        let v = chat::page(&tx, id, offset, true)?;
        checked(&v)?;
        tx.commit()?;
        Ok(v)
    }
    pub fn summarize(
        &mut self,
        query: &str,
        items: &[(i64, i64)],
        model: impl FnOnce(&str) -> Result<String>,
    ) -> Result<Turn> {
        let scope = Facets::default();
        let mut hits = vec![];
        if !query.trim().is_empty() {
            ensure!((1..=PAGE_SIZE).contains(&items.len()), "请重新选择");
            let page = self.scoped_search(query, 0, None, &scope)?;
            ensure!(!page.exact || page.total <= 1, "请先选择工单来源");
            hits = page.hits;
            if !page.exact
                && items
                    .iter()
                    .any(|key| !hits.iter().any(|h| (h.id, h.version) == *key))
            {
                let tx = self.db.unchecked_transaction()?;
                let matches = search::rank(&tx, query.trim(), false)?
                    .into_iter()
                    .filter(|h| items.contains(&(h.id, h.version)))
                    .collect();
                hits = search::render(&tx, matches, 0, PAGE_SIZE, query, false)?.hits;
                tx.commit()?;
            }
        }
        Ok(self.summarize_hits(query, items, &scope, &hits, model)?.0)
    }
    pub fn summarize_hits(
        &mut self,
        query: &str,
        items: &[(i64, i64)],
        scope: &Facets,
        hits: &[EvidenceHit],
        model: impl FnOnce(&str) -> Result<String>,
    ) -> Result<(Turn, Vec<(usize, usize)>)> {
        ensure!(
            !sensitive(query)
                && query.len() <= 3500
                && (1..=PAGE_SIZE).contains(&items.len())
                && items
                    .iter()
                    .collect::<std::collections::BTreeSet<_>>()
                    .len()
                    == items.len(),
            "请选择本页结果，检索词须不含敏感信息"
        );
        // Phase 1: short read snapshot (no write lock held during model HTTP call).
        let (citations, positions, digests, excerpts) = {
            let tx = self.db.unchecked_transaction()?;
            let ((citations, positions), _) = evidence::excerpts_with_options(
                &tx,
                items,
                hits,
                scope,
                query.trim().is_empty(),
                PAGE_SIZE * 2,
                true,
                evidence::EXACT_TICKET_EXCERPT_CHARS,
                evidence::DEFAULT_EXCERPT_BUDGET,
            )?;
            let mut digests = Vec::with_capacity(citations.len());
            let mut excerpts = Vec::with_capacity(citations.len());
            for (i, c) in citations.iter().enumerate() {
                ensure!(
                    !sensitive(&c.excerpt) && !sensitive(&c.title),
                    "检测到敏感资料"
                );
                let digest: Vec<u8> = tx.query_row(
                    "SELECT digest FROM revisions WHERE id=?1 AND version=?2",
                    rusqlite::params![c.id, c.version],
                    |r| r.get(0),
                )?;
                digests.push(digest);
                excerpts.push(chat::evidence_metadata(&tx, i + 1, c)?);
            }
            tx.commit()?;
            (citations, positions, digests, excerpts)
        };
        let question = format!("归纳检索结果「{query}」");
        // Phase 2: invoke model outside any SQLite transaction.
        let prompt = chat::build_qa_prompt(query, &excerpts, None, true);
        let answer = model(&prompt)?;
        ensure!(
            !answer.trim().is_empty() && answer.len() <= 65536,
            "模型未返回有效内容或回答过长"
        );
        // Phase 3: short verification snapshot ensuring eligibility and digests did not change.
        {
            let tx = self.db.unchecked_transaction()?;
            for (i, (c, pos)) in citations.iter().zip(&positions).enumerate() {
                evidence::verify(&tx, c, Some(*pos), scope)?;
                let actual: Vec<u8> = tx.query_row(
                    "SELECT digest FROM revisions WHERE id=?1 AND version=?2",
                    rusqlite::params![c.id, c.version],
                    |r| r.get(0),
                )?;
                ensure!(actual == digests[i], "资料在归纳期间已更新，请重新检索");
            }
            tx.commit()?;
        }

        let mut t = Turn {
            retired: false,
            question,
            answer,
            citations,
            created_at: 0,
        };
        chat::validate_numbers(&mut t);
        Ok((t, positions))
    }
    pub fn promote(&mut self, t: &Turn) -> Result<View> {
        self.promote_impl(t, None)
    }
    pub fn promote_at(&mut self, t: &Turn, positions: &[(usize, usize)]) -> Result<View> {
        ensure!(positions.len() == t.citations.len(), "请重新检索");
        self.promote_impl(t, Some(positions))
    }
    fn promote_impl(&mut self, t: &Turn, pos: Option<&[(usize, usize)]>) -> Result<View> {
        ensure!(!t.retired && !t.citations.is_empty(), "请重新检索");
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut positions = vec![];
        for (i, c) in t.citations.iter().enumerate() {
            positions.push(evidence::verify(
                &tx,
                c,
                pos.map(|p| p[i]),
                &Facets::default(),
            )?);
        }
        let v = chat::save(
            &tx,
            None,
            &t.question,
            &t.answer,
            t.citations.clone(),
            positions,
        )?;
        checked(&v)?;
        tx.commit()?;
        Ok(v)
    }
}

#[test]
fn scope_scan_matches_metadata_for_ten_thousand_rows() -> Result<()> {
    let mut db = Connection::open_in_memory()?;
    db.execute_batch(include_str!("schema.sql"))?;
    db.execute_batch(
        "WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<10000)
        INSERT INTO entries(id,source,reference,private,published)
        SELECT i,'手动收录','',0,1 FROM n;
        INSERT INTO revisions(id,version,title,category,tags,body,digest,sensitive)
        SELECT id,1,'资料',CASE WHEN id%2=0 THEN '工作/财务' ELSE '其他' END,
        CASE WHEN id%3=0 THEN '已确认' ELSE '' END, '正文', X'01',0 FROM entries;",
    )?;
    let tx = db.transaction()?;
    let f = Facets {
        space: "工作".into(),
        category: "财务".into(),
        tags: vec!["已确认".into()],
        ..Default::default()
    };
    let start = std::time::Instant::now();
    let filtered = prepare_scope(&tx, &f)?;
    let elapsed = start.elapsed();
    let mut stmt = tx.prepare("SELECT id FROM temp.kb_scope ORDER BY id")?;
    let ids = stmt
        .query_map([], |r| r.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(ids, (6..=10000).step_by(6).collect::<Vec<_>>());
    eprintln!(
        "scope scan 10000 eligible rows / {} retained / {:?}",
        ids.len(),
        elapsed
    );
    clear(&tx, filtered)?;
    assert!(!stmt.exists([])?);
    Ok(())
}
