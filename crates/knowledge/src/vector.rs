//! Explicit, profile-local semantic indexing. An index is never proof of access.
use super::*;
use rusqlite::{params, OptionalExtension};
use search::Hit;
use sha2::{Digest, Sha256};
use std::collections::{BTreeSet, HashMap};

// Keep each passage small enough for both a 512-token encoder and a citation.
const PASSAGE: usize = 300;
pub(crate) const STRIDE: usize = 240;
const BATCH: usize = 8;
const MAX_DIMS: usize = 32_768;
const MAX_SEMANTIC_HITS: usize = 64;
const MIN_COVERAGE_RATIO: f64 = 0.20;
const FULL_COVERAGE_RATIO: f64 = 0.80;

/// Calibrated default cosine similarity threshold per embedding model family.
pub fn model_cosine_threshold(key: &str) -> f64 {
    let k = key.to_ascii_lowercase();
    if k.contains("qwen3") || k.contains("qwen") {
        0.42
    } else if k.contains("bge-m3") {
        0.45
    } else if k.contains("bge-base-zh") || k.contains("bge-large-zh") || k.contains("bge-small-zh")
    {
        0.50
    } else if k.contains("bge-") {
        0.48
    } else if k.contains("nomic")
        || k.contains("e5")
        || k.contains("gte")
        || k.contains("text-embedding")
        || k.contains("openai")
        || k.contains("m3e")
    {
        0.40
    } else {
        0.50
    }
}

fn fingerprint(key: &str) -> Result<[u8; 32]> {
    ensure!(!key.trim().is_empty(), "缺少向量模型标识");
    Ok(Sha256::digest(key.as_bytes()).into())
}

fn normalize(values: &[f32]) -> Result<Vec<f32>> {
    ensure!((1..=MAX_DIMS).contains(&values.len()), "向量维度无效");
    let norm = values
        .iter()
        .map(|&v| f64::from(v).powi(2))
        .sum::<f64>()
        .sqrt();
    ensure!(norm.is_finite() && norm > 0., "模型返回无效向量");
    Ok(values
        .iter()
        .map(|&v| (f64::from(v) / norm) as f32)
        .collect())
}

#[derive(Debug, Default, Clone)]
pub struct VectorCoverage {
    pub expected: usize,
    pub valid: usize,
    pub missing: usize,
    pub dimensions: Option<usize>,
    pub reason: String,
    pub stamp: [u8; 32],
}

impl VectorCoverage {
    /// Fraction of expected passages that currently hold a valid vector (0.0..=1.0).
    pub fn ratio(&self) -> f64 {
        if self.expected == 0 {
            0.0
        } else {
            (self.valid as f64 / self.expected as f64).clamp(0.0, 1.0)
        }
    }

    /// Whether the scope is only partially covered by valid vectors.
    pub fn is_partial(&self) -> bool {
        self.valid > 0 && self.missing > 0
    }

    /// Coverage-aware semantic RRF multiplier (0.0 when coverage is too low to
    /// avoid giving a tiny indexed subset a 2× RRF boost over unindexed docs).
    pub fn semantic_weight(&self) -> f64 {
        if self.valid == 0 || !self.reason.is_empty() {
            return 0.0;
        }
        coverage_semantic_weight(self.ratio())
    }
}

/// Smoothly gate semantic RRF fusion by scope coverage ratio.
pub fn coverage_semantic_weight(ratio: f64) -> f64 {
    if !ratio.is_finite() || ratio < MIN_COVERAGE_RATIO {
        0.0
    } else if ratio >= FULL_COVERAGE_RATIO {
        1.0
    } else {
        (ratio - MIN_COVERAGE_RATIO) / (FULL_COVERAGE_RATIO - MIN_COVERAGE_RATIO)
    }
}

/// Compute dynamic `(lexical, semantic)` RRF weights for a query and coverage ratio.
pub fn rrf_weights(query: &str, coverage_ratio: f64) -> (f64, f64) {
    let cov = coverage_semantic_weight(coverage_ratio);
    if cov <= 0.0 {
        return (1.0, 0.0);
    }
    if search::query_has_exact_intent(query) {
        (1.5, 0.7 * cov)
    } else {
        (1.0, cov)
    }
}

#[derive(Clone)]
struct Window {
    id: i64,
    version: i64,
    start: usize,
    lo: usize,
    hi: usize,
    label: String,
}

struct Plan {
    coverage: VectorCoverage,
    pending: Vec<Window>,
    dims: Option<usize>,
}

// Warm coverage reads only window coordinates for immutable revisions.
// Keep this cache connection-local and out of the authority path. A write
// request always enumerates the original input again before any dispatch.
fn windows(db: &Connection, id: i64, version: i64) -> Result<Vec<(usize, usize, usize, String)>> {
    let c = store::eligible_card(db, id, version, true)?;
    let Some(raw) = evidence::raw_start(db, &c)? else {
        return Ok(vec![]);
    };
    let mut segs = search::stored_segments(db, &c)?;
    if segs.is_empty() {
        segs = segments::document(&c.body[raw..])
            .into_iter()
            .map(|mut s| {
                s.range = (raw + s.range.start)..(raw + s.range.end);
                s
            })
            .collect();
    }
    let mut out = Vec::new();
    let mut seen_starts = BTreeSet::new();
    for seg in segs {
        let seg_lo = seg.range.start.max(raw);
        let seg_hi = seg.range.end.min(c.body.len());
        if seg_lo >= seg_hi {
            continue;
        }
        let Some(slice) = c.body.get(seg_lo..seg_hi) else {
            continue;
        };
        if slice.trim().is_empty() {
            continue;
        }
        let base_chars = c.body[..seg_lo].chars().count();
        for range in segments::windows(slice, PASSAGE, STRIDE) {
            let (lo, hi) = (seg_lo + range.start, seg_lo + range.end);
            if c.body[lo..hi].trim().is_empty() {
                continue;
            }
            let char_start = base_chars + slice[..range.start].chars().count();
            if seen_starts.insert(char_start) {
                out.push((char_start, lo, hi, seg.label.clone()));
            }
        }
    }
    Ok(out)
}

fn format_passage_text(card: &Card, lo: usize, hi: usize, label: &str) -> Result<String> {
    let passage = card
        .body
        .get(lo..hi)
        .ok_or_else(|| anyhow::anyhow!("原文已变化"))?;
    if label.is_empty() {
        Ok(format!("{}\n{passage}", short(&card.title, 64)))
    } else {
        Ok(format!(
            "{} / {}\n{passage}",
            short(&card.title, 64),
            short(label, 64)
        ))
    }
}

fn plan(db: &Connection, model: [u8; 32], scope: &Facets, preview: bool) -> Result<Plan> {
    let filtered = scope::prepare_scope(db, scope)?;
    let join = scope::join(filtered);
    db.execute_batch("CREATE TEMP TABLE IF NOT EXISTS kb_windows(id INTEGER PRIMARY KEY,version INTEGER NOT NULL,kind TEXT,raw INTEGER,spans BLOB NOT NULL)")?;
    let mut read = db.prepare(&format!(
        "SELECT e.id,e.published,i.source_kind,i.raw_start FROM eligible e {join}
        LEFT JOIN kb_revision_info i ON i.id=e.id AND i.version=e.published ORDER BY e.id"
    ))?;
    let mut cached = db.prepare(
        "SELECT spans FROM temp.kb_windows WHERE id=? AND version=? AND kind IS ? AND raw IS ?",
    )?;
    let mut save = db.prepare("INSERT OR REPLACE INTO temp.kb_windows VALUES(?,?,?,?,?)")?;
    let mut rows = read.query([])?;
    let mut old = db.prepare("SELECT start,length(embedding) FROM vectors WHERE model=? AND id=? AND version=? ORDER BY start")?;
    let mut pending = vec![];
    let mut coverage = VectorCoverage::default();
    let mut dims = None;
    let mut dim_mismatch = false;
    let mut stale_offsets = 0usize;
    let mut stamp = Sha256::new();
    stamp.update(model);
    while let Some(row) = rows.next()? {
        let (id, version): (i64, i64) = (row.get(0)?, row.get(1)?);
        let kind: Option<String> = row.get(2)?;
        let raw: Option<usize> = row.get(3)?;
        let previous: Option<Vec<u8>> = if preview {
            cached
                .query_row(params![id, version, kind, raw], |r| r.get(0))
                .optional()?
        } else {
            None
        };
        let spans: Vec<(usize, usize, usize, String)> = if let Some(bytes) = previous {
            serde_json::from_slice::<Vec<(usize, usize, usize, String)>>(&bytes)
                .or_else(|_| {
                    serde_json::from_slice::<Vec<(usize, usize, usize)>>(&bytes).map(|v| {
                        v.into_iter()
                            .map(|(s, lo, hi)| (s, lo, hi, String::new()))
                            .collect()
                    })
                })?
        } else {
            let spans = windows(db, id, version)?;
            save.execute(params![id, version, kind, raw, serde_json::to_vec(&spans)?])?;
            spans
        };
        let mut indexed = old
            .query_map(params![model, id, version], |r| {
                Ok((r.get::<_, usize>(0)?, r.get::<_, usize>(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        for (start, lo, hi, label) in spans {
            let len = indexed.remove(&start);
            coverage.expected += 1;
            stamp.update(id.to_le_bytes());
            stamp.update(version.to_le_bytes());
            stamp.update(start.to_le_bytes());
            stamp.update(len.unwrap_or(0).to_le_bytes());
            match len {
                Some(n)
                    if n > 0
                        && n % 4 == 0
                        && n <= MAX_DIMS * 4
                        && *dims.get_or_insert(n / 4) == n / 4 =>
                {
                    coverage.valid += 1
                }
                Some(_) => dim_mismatch = true,
                None if preview => (),
                None => pending.push(Window {
                    id,
                    version,
                    start,
                    lo,
                    hi,
                    label,
                }),
            }
        }
        if !indexed.is_empty() {
            stale_offsets += 1;
        }
    }
    scope::clear(db, filtered)?;
    coverage.missing = coverage.expected - coverage.valid;
    if dim_mismatch {
        coverage.reason = "向量维度不一致，请重建语义索引".into();
    } else if stale_offsets > 0 && coverage.valid == 0 {
        // Isolate stale rows when other documents remain valid; only mark the
        // whole scope unusable if no valid vectors remain.
        coverage.reason = "原文范围已变化，请重建语义索引".into();
    }
    if db.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
        r.get::<_, bool>(0)
    })? {
        coverage.reason = "全文索引已暂停，请先恢复全文索引".into()
    }
    coverage.stamp = stamp.finalize().into();
    coverage.dimensions = dims;
    Ok(Plan {
        coverage,
        pending,
        dims,
    })
}

fn prepare_batch_texts(
    db: &Connection,
    model: [u8; 32],
    spans: &[Window],
    scope: &Facets,
    dims: &mut Option<usize>,
    skip_existing: bool,
) -> Result<(Vec<Window>, Vec<String>)> {
    let mut active = Vec::new();
    let mut texts = Vec::new();
    let mut current: Option<Card> = None;
    for span in spans {
        if skip_existing {
            let len: Option<usize> = db
                .query_row(
                    "SELECT length(embedding) FROM vectors WHERE model=? AND id=? AND version=? AND start=?",
                    params![model, span.id, span.version, span.start],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(n) = len {
                ensure!(Some(n) == dims.map(|d| d * 4), "向量维度不一致，请重建");
                continue;
            }
        }
        if current.as_ref().is_none_or(|c| c.id != span.id) {
            let card = store::eligible_card(db, span.id, span.version, true)?;
            ensure!(
                scope.accepts(&card)
                    && evidence::raw_start(db, &card)?.is_some_and(|lo| lo <= span.lo),
                "原文权限已变化"
            );
            current = Some(card);
        }
        let card = current.as_ref().unwrap();
        texts.push(format_passage_text(card, span.lo, span.hi, &span.label)?);
        active.push(span.clone());
    }
    Ok((active, texts))
}

fn encode_batch(
    texts: &[String],
    dims: &mut Option<usize>,
    embed: &mut impl FnMut(&[String]) -> Result<Vec<Vec<f32>>>,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<Vec<Vec<u8>>> {
    check()?;
    let vectors = embed(texts)?;
    ensure!(vectors.len() == texts.len(), "模型返回的向量数量不匹配");
    let mut encoded = Vec::with_capacity(vectors.len());
    for values in vectors {
        ensure!(
            *dims.get_or_insert(values.len()) == values.len(),
            "向量维度不一致"
        );
        let bytes: Vec<u8> = normalize(&values)?
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        encoded.push(bytes);
    }
    check()?;
    Ok(encoded)
}

impl Knowledge {
    pub fn vector_coverage(&self, key: &str, scope: &Facets) -> Result<VectorCoverage> {
        let tx = self.db.unchecked_transaction()?;
        let result = plan(&tx, fingerprint(key)?, scope, true)?.coverage;
        tx.commit()?;
        Ok(result)
    }

    pub fn fill_vectors(
        &mut self,
        key: &str,
        scope: &Facets,
        embed: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>>,
    ) -> Result<usize> {
        let stamp = self.vector_coverage(key, scope)?.stamp;
        self.fill_vectors_checked(key, scope, stamp, embed, || Ok(()))
    }

    /// Computes embeddings strictly outside SQLite write transactions, then
    /// commits each batch inside a brief IMMEDIATE transaction after re-checking
    /// eligibility, scope, pause state, and vector dimensions.
    pub fn fill_vectors_checked(
        &mut self,
        key: &str,
        scope: &Facets,
        stamp: [u8; 32],
        mut embed: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>>,
        mut check: impl FnMut() -> Result<()>,
    ) -> Result<usize> {
        let model = fingerprint(key)?;
        check()?;
        // Security invariant: preview == false always re-enumerates original input.
        let tx = self.db.unchecked_transaction()?;
        let mut job = plan(&tx, model, scope, false)?;
        tx.commit()?;
        ensure!(job.coverage.stamp == stamp, "原文或索引已变化，请重新确认");
        ensure!(job.coverage.reason.is_empty(), "{}", job.coverage.reason);
        let mut count = 0;
        for spans in job.pending.chunks(BATCH) {
            // 1. Snapshot read (no write lock held)
            let (active, texts) = {
                let rtx = self.db.unchecked_transaction()?;
                check()?;
                ensure!(
                    !rtx.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
                        r.get::<_, bool>(0)
                    })?,
                    "全文索引已暂停"
                );
                let dims: Option<usize> = rtx
                    .query_row(
                        "SELECT length(embedding)/4 FROM vectors WHERE model=? LIMIT 1",
                        [model],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(n) = dims {
                    ensure!(*job.dims.get_or_insert(n) == n, "向量维度不一致，请重建");
                }
                let prepared = prepare_batch_texts(&rtx, model, spans, scope, &mut job.dims, true)?;
                rtx.commit()?;
                prepared
            };
            if active.is_empty() {
                continue;
            }
            // 2. Embed strictly OUTSIDE any SQLite transaction
            let blobs = encode_batch(&texts, &mut job.dims, &mut embed, &mut check)?;
            // 3. Brief IMMEDIATE write tx with eligibility/state/dims re-check
            let wtx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            check()?;
            ensure!(
                !wtx.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
                    r.get::<_, bool>(0)
                })?,
                "全文索引已暂停"
            );
            let existing_dims: Option<usize> = wtx
                .query_row(
                    "SELECT length(embedding)/4 FROM vectors WHERE model=? LIMIT 1",
                    [model],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(n) = existing_dims {
                ensure!(*job.dims.get_or_insert(n) == n, "向量维度不一致，请重建");
            }
            let mut insert = wtx.prepare(
                "INSERT INTO vectors(model,id,version,start,embedding) VALUES(?,?,?,?,?)",
            )?;
            let mut verified_card: Option<Card> = None;
            for (span, bytes) in active.iter().zip(blobs) {
                let exists: Option<usize> = wtx
                    .query_row(
                        "SELECT length(embedding) FROM vectors WHERE model=? AND id=? AND version=? AND start=?",
                        params![model, span.id, span.version, span.start],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(n) = exists {
                    ensure!(n == bytes.len(), "向量维度不一致，请重建");
                    continue;
                }
                if verified_card.as_ref().is_none_or(|c| c.id != span.id) {
                    let card = store::eligible_card(&wtx, span.id, span.version, true)?;
                    ensure!(
                        scope.accepts(&card)
                            && evidence::raw_start(&wtx, &card)?.is_some_and(|lo| lo <= span.lo),
                        "原文权限已变化"
                    );
                    verified_card = Some(card);
                }
                insert.execute(params![model, span.id, span.version, span.start, bytes])?;
                count += 1;
            }
            drop(insert);
            check()?;
            wtx.commit()?;
        }
        Ok(count)
    }

    /// A full rebuild computes all embeddings outside any write transaction and
    /// swaps the model's vectors atomically in a brief IMMEDIATE transaction.
    pub fn rebuild_vectors(
        &mut self,
        key: &str,
        mut embed: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>>,
    ) -> Result<usize> {
        let model = fingerprint(key)?;
        let scope = Facets::default();
        // 1. Read snapshot of all eligible windows (preview == false re-enumerates original input).
        let pending = {
            let rtx = self.db.unchecked_transaction()?;
            ensure!(
                !rtx.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
                    r.get::<_, bool>(0)
                })?,
                "全文索引已暂停"
            );
            let mut stmt = rtx.prepare("SELECT e.id,e.published FROM eligible e ORDER BY e.id")?;
            let entries = stmt
                .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            let mut all = Vec::new();
            for (id, version) in entries {
                for (start, lo, hi, label) in windows(&rtx, id, version)? {
                    all.push(Window {
                        id,
                        version,
                        start,
                        lo,
                        hi,
                        label,
                    });
                }
            }
            rtx.commit()?;
            all
        };

        // 2. Embed every batch strictly outside write transactions into memory staging.
        let mut dims: Option<usize> = None;
        let mut staged: Vec<(Window, Vec<u8>)> = Vec::with_capacity(pending.len());
        for spans in pending.chunks(BATCH) {
            let (active, texts) = {
                let rtx = self.db.unchecked_transaction()?;
                let prepared =
                    prepare_batch_texts(&rtx, model, spans, &scope, &mut dims, false)?;
                rtx.commit()?;
                prepared
            };
            if active.is_empty() {
                continue;
            }
            let blobs = encode_batch(&texts, &mut dims, &mut embed, &mut || Ok(()))?;
            for (span, bytes) in active.into_iter().zip(blobs) {
                staged.push((span, bytes));
            }
        }

        // 3. Atomic swap inside one brief IMMEDIATE write transaction.
        let wtx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            !wtx.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
                r.get::<_, bool>(0)
            })?,
            "全文索引已暂停"
        );
        wtx.execute("DELETE FROM vectors WHERE model=?", [model])?;
        let mut insert = wtx.prepare(
            "INSERT INTO vectors(model,id,version,start,embedding) VALUES(?,?,?,?,?)",
        )?;
        let mut count = 0;
        let mut verified: Option<(i64, i64, usize)> = None;
        for (span, bytes) in staged {
            if verified.is_none_or(|(id, ver, _)| id != span.id || ver != span.version) {
                match store::eligible_card(&wtx, span.id, span.version, true)
                    .ok()
                    .and_then(|c| evidence::raw_start(&wtx, &c).ok().flatten())
                {
                    Some(raw) => verified = Some((span.id, span.version, raw)),
                    None => {
                        verified = None;
                        continue;
                    }
                }
            }
            if let Some((_, _, raw)) = verified {
                if span.lo < raw {
                    continue;
                }
                insert.execute(params![model, span.id, span.version, span.start, bytes])?;
                count += 1;
            }
        }
        drop(insert);
        wtx.commit()?;
        Ok(count)
    }

    pub fn vector_count(&self, key: &str) -> Result<usize> {
        Ok(self.db.query_row(
            "SELECT count(*) FROM vectors v JOIN eligible e ON e.id=v.id AND e.published=v.version WHERE v.model=?",
            [fingerprint(key)?], |row|row.get(0),
        )?)
    }

    pub fn vector_search(&self, key: &str, query: &str, embedding: &[f32]) -> Result<View> {
        ensure!(
            !query.trim().is_empty() && query.len() <= 4096,
            "请输入 4096 字节以内的查询"
        );
        let tx = self.db.unchecked_transaction()?;
        let view = scope::find(
            &tx,
            query.trim(),
            0,
            PAGE_SIZE,
            Some((key, embedding)),
            &Facets::default(),
        )?;
        checked(&view)?;
        tx.commit()?;
        Ok(view)
    }
}

fn nearest(db: &Connection, key: &str, embedding: &[f32], filtered: bool) -> Result<Vec<Hit>> {
    let query = normalize(embedding)?;
    let threshold = model_cosine_threshold(key);
    let join = scope::join(filtered);
    let mut stmt = db.prepare(&format!(
        "SELECT v.id,v.version,v.start,v.embedding FROM vectors v
        JOIN eligible e ON e.id=v.id AND e.published=v.version {join}
        WHERE v.model=? ORDER BY v.id,v.start"
    ))?;
    let mut rows = stmt.query([fingerprint(key)?])?;
    let mut best = HashMap::<i64, (i64, Vec<(f64, usize)>)>::new();
    let mut saw_any = false;
    let mut matched_dim = false;
    while let Some(row) = rows.next()? {
        saw_any = true;
        let (id, version, start) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let data = row.get_ref(3)?.as_blob()?;
        if data.len() != query.len() * 4 {
            // Isolate individual stale/mismatched doc rows rather than killing the scope.
            continue;
        }
        matched_dim = true;
        let score = data
            .as_chunks::<4>()
            .0
            .iter()
            .zip(&query)
            .map(|(&b, &v)| f64::from(f32::from_le_bytes(b)) * f64::from(v))
            .sum::<f64>();
        if score.is_finite() && score >= threshold {
            let list = &mut best.entry(id).or_insert_with(|| (version, vec![])).1;
            let at = list.partition_point(|(s, _)| *s >= score);
            if at < 3 {
                list.insert(at, (score, start));
                list.truncate(3);
            }
        }
    }
    ensure!(
        !saw_any || matched_dim,
        "向量维度已变化，请重建语义索引"
    );
    let mut ranked: Vec<(i64, i64, Vec<(f64, usize)>)> = best
        .into_iter()
        .map(|(id, (version, list))| (id, version, list))
        .collect();
    ranked.sort_by(|a, b| b.2[0].0.total_cmp(&a.2[0].0).then(a.0.cmp(&b.0)));
    ranked.truncate(MAX_SEMANTIC_HITS);

    let mut hits = vec![];
    for (id, version, mut list) in ranked {
        let Ok(valid_spans) = windows(db, id, version) else {
            continue;
        };
        let valid_starts: BTreeSet<usize> = valid_spans.into_iter().map(|(s, _, _, _)| s).collect();
        // Match against actual stored/segment-derived offsets instead of `% STRIDE == 0`.
        list.retain(|(_, start)| valid_starts.contains(start));
        if list.is_empty() {
            continue;
        }
        hits.push(Hit {
            id,
            version,
            score: list[0].0,
            starts: list.into_iter().map(|(_, start)| start).collect(),
            ..Default::default()
        });
    }
    search::order(&mut hits);
    Ok(hits)
}

fn scope_coverage_ratio(db: &Connection, key: &str, filtered: bool) -> Result<f64> {
    let model = fingerprint(key)?;
    let join = scope::join(filtered);
    let total_docs: usize = db.query_row(
        &format!("SELECT count(*) FROM eligible e {join}"),
        [],
        |r| r.get(0),
    )?;
    if total_docs == 0 {
        return Ok(0.0);
    }
    let covered_docs: usize = db.query_row(
        &format!(
            "SELECT count(DISTINCT v.id) FROM vectors v
            JOIN eligible e ON e.id=v.id AND e.published=v.version {join}
            WHERE v.model=?"
        ),
        [model],
        |r| r.get(0),
    )?;
    Ok((covered_docs as f64 / total_docs as f64).clamp(0.0, 1.0))
}

pub(super) fn hybrid_hits(
    db: &Connection,
    key: &str,
    query: &str,
    embedding: &[f32],
    filtered: bool,
) -> Result<Vec<Hit>> {
    let ratio = scope_coverage_ratio(db, key, filtered)?;
    hybrid_hits_weighted(db, key, query, embedding, filtered, ratio)
}

pub(super) fn hybrid_hits_weighted(
    db: &Connection,
    key: &str,
    query: &str,
    embedding: &[f32],
    filtered: bool,
    coverage_ratio: f64,
) -> Result<Vec<Hit>> {
    let (lex_w, sem_w) = rrf_weights(query, coverage_ratio);
    let mut combined = HashMap::new();
    for (rank, mut h) in search::rank(db, query, filtered)?.into_iter().enumerate() {
        h.score = lex_w / (61 + rank) as f64;
        combined.insert(h.id, h);
    }
    if sem_w > 0.0 {
        for (rank, h) in nearest(db, key, embedding, filtered)?
            .into_iter()
            .enumerate()
        {
            let entry = combined.entry(h.id).or_insert_with(|| Hit {
                id: h.id,
                version: h.version,
                ..Default::default()
            });
            entry.score += sem_w / (61 + rank) as f64;
            entry.semantic = Some(rank + 1);
            entry.starts = h.starts;
        }
    }
    let mut hits = combined.into_values().collect::<Vec<_>>();
    search::order(&mut hits);
    Ok(hits)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_thresholds_and_rrf_weights_behave_as_expected() {
        assert!(model_cosine_threshold("qwen3-embedding-0.6b") < 0.45);
        assert!((model_cosine_threshold("bge-m3") - 0.45).abs() < 1e-6);
        assert!((model_cosine_threshold("bge-base-zh-v1.5") - 0.50).abs() < 1e-6);
        assert!((model_cosine_threshold("nomic-embed-text") - 0.40).abs() < 1e-6);

        let (lex_exact, sem_exact) = rrf_weights("api/v2/users", 1.0);
        let (lex_quoted, sem_quoted) = rrf_weights("\"exact phrase\"", 1.0);
        let (lex_nl, sem_nl) = rrf_weights("差旅报销流程", 1.0);
        assert!(lex_exact > lex_nl && sem_exact < sem_nl);
        assert!(lex_quoted > lex_nl && sem_quoted < sem_nl);
        assert_eq!(rrf_weights("差旅报销流程", 0.05).1, 0.0);
        assert!(coverage_semantic_weight(0.5) > 0.0 && coverage_semantic_weight(0.5) < 1.0);
        assert_eq!(coverage_semantic_weight(0.9), 1.0);
    }
}
