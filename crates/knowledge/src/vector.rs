//! Explicit, profile-local semantic indexing. An index is never proof of access.
use super::*;
use rusqlite::{params, OptionalExtension};
use search::Hit;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

// Keep each passage small enough for both a 512-token encoder and a citation.
const PASSAGE: usize = 300;
pub(crate) const STRIDE: usize = 240;
const BATCH: usize = 8;
const MAX_DIMS: usize = 32_768;
const MIN_COSINE: f64 = 0.5;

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

#[derive(Clone, Copy)]
struct Window {
    id: i64,
    version: i64,
    start: usize,
    lo: usize,
    hi: usize,
}

struct Plan {
    coverage: VectorCoverage,
    pending: Vec<Window>,
    dims: Option<usize>,
}

// Warm coverage reads only window coordinates for immutable revisions.
// Keep this cache connection-local and out of the authority path. A write
// request always enumerates the original input again before any dispatch.
fn windows(db: &Connection, id: i64, version: i64) -> Result<Vec<(usize, usize, usize)>> {
    let c = store::eligible_card(db, id, version, true)?;
    let Some(raw) = evidence::raw_start(db, &c)? else {
        return Ok(vec![]);
    };
    let prefix = c.body[..raw].chars().count();
    Ok(segments::windows(&c.body[raw..], PASSAGE, STRIDE)
        .into_iter()
        .enumerate()
        .filter_map(|(n, range)| {
            let (lo, hi) = (raw + range.start, raw + range.end);
            (!c.body[lo..hi].trim().is_empty()).then_some((prefix + n * STRIDE, lo, hi))
        })
        .collect())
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
        "SELECT spans FROM temp.kb_windows WHERE id=? AND version=? AND kind=? AND raw=?",
    )?;
    let mut save = db.prepare("INSERT OR REPLACE INTO temp.kb_windows VALUES(?,?,?,?,?)")?;
    let mut rows = read.query([])?;
    let mut old=db.prepare("SELECT start,length(embedding) FROM vectors WHERE model=? AND id=? AND version=? ORDER BY start")?;
    let mut pending = vec![];
    let mut coverage = VectorCoverage::default();
    let mut dims = None;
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
        let spans = if let Some(bytes) = previous {
            serde_json::from_slice(&bytes)?
        } else {
            let spans = windows(db, id, version)?;
            if kind.is_some() {
                save.execute(params![id, version, kind, raw, serde_json::to_vec(&spans)?])?;
            }
            spans
        };
        let mut indexed = old
            .query_map(params![model, id, version], |r| {
                Ok((r.get::<_, usize>(0)?, r.get::<_, usize>(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        for (start, lo, hi) in spans {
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
                Some(_) => coverage.reason = "向量维度不一致，请重建语义索引".into(),
                None if preview => (),
                None => pending.push(Window {
                    id,
                    version,
                    start,
                    lo,
                    hi,
                }),
            }
        }
        if !indexed.is_empty() {
            coverage.reason = "原文范围已变化，请重建语义索引".into()
        }
    }
    scope::clear(db, filtered)?;
    coverage.missing = coverage.expected - coverage.valid;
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

fn insert_batch(
    db: &Connection,
    model: [u8; 32],
    spans: &[Window],
    scope: &Facets,
    dims: &mut Option<usize>,
    embed: &mut impl FnMut(&[String]) -> Result<Vec<Vec<f32>>>,
    check: &mut impl FnMut() -> Result<()>,
) -> Result<usize> {
    let mut texts = vec![];
    let mut current: Option<Card> = None;
    for span in spans {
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
        let passage = card
            .body
            .get(span.lo..span.hi)
            .ok_or_else(|| anyhow::anyhow!("原文已变化"))?;
        texts.push(format!("{}\n{passage}", short(&card.title, 64)));
    }
    check()?;
    let vectors = embed(&texts)?;
    ensure!(vectors.len() == texts.len(), "模型返回的向量数量不匹配");
    let mut insert =
        db.prepare("INSERT INTO vectors(model,id,version,start,embedding) VALUES(?,?,?,?,?)")?;
    for (span, values) in spans.iter().zip(vectors) {
        ensure!(
            *dims.get_or_insert(values.len()) == values.len(),
            "向量维度不一致"
        );
        let bytes: Vec<u8> = normalize(&values)?
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        insert.execute(params![model, span.id, span.version, span.start, bytes])?;
    }
    check()?;
    Ok(spans.len())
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
        let tx = self.db.unchecked_transaction()?;
        let mut job = plan(&tx, model, scope, false)?;
        tx.commit()?;
        ensure!(job.coverage.stamp == stamp, "原文或索引已变化，请重新确认");
        ensure!(job.coverage.reason.is_empty(), "{}", job.coverage.reason);
        let mut count = 0;
        for spans in job.pending.chunks(BATCH) {
            let tx = self
                .db
                .transaction_with_behavior(TransactionBehavior::Immediate)?;
            check()?;
            ensure!(
                !tx.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
                    r.get::<_, bool>(0)
                })?,
                "全文索引已暂停"
            );
            let dims: Option<usize> = tx
                .query_row(
                    "SELECT length(embedding)/4 FROM vectors WHERE model=? LIMIT 1",
                    [model],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(n) = dims {
                ensure!(*job.dims.get_or_insert(n) == n, "向量维度不一致，请重建")
            }
            let mut active = vec![];
            for span in spans {
                let len:Option<usize>=tx.query_row("SELECT length(embedding) FROM vectors WHERE model=? AND id=? AND version=? AND start=?",params![model,span.id,span.version,span.start],|r|r.get(0)).optional()?;
                if let Some(n) = len {
                    ensure!(Some(n) == job.dims.map(|d| d * 4), "向量维度不一致，请重建")
                } else {
                    active.push(*span)
                }
            }
            if !active.is_empty() {
                count += insert_batch(
                    &tx,
                    model,
                    &active,
                    scope,
                    &mut job.dims,
                    &mut embed,
                    &mut check,
                )?
            }
            tx.commit()?;
        }
        Ok(count)
    }

    /// A full rebuild is atomic across all batches.
    pub fn rebuild_vectors(
        &mut self,
        key: &str,
        mut embed: impl FnMut(&[String]) -> Result<Vec<Vec<f32>>>,
    ) -> Result<usize> {
        let model = fingerprint(key)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute("DELETE FROM vectors WHERE model=?", [model])?;
        let scope = Facets::default();
        let mut job = plan(&tx, model, &scope, false)?;
        let mut count = 0;
        for spans in job.pending.chunks(BATCH) {
            count += insert_batch(
                &tx,
                model,
                spans,
                &scope,
                &mut job.dims,
                &mut embed,
                &mut || Ok(()),
            )?;
        }
        tx.commit()?;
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
    let join = scope::join(filtered);
    let mut stmt = db.prepare(&format!(
        "SELECT v.id,v.version,v.start,v.embedding FROM vectors v
        JOIN eligible e ON e.id=v.id AND e.published=v.version {join}
        WHERE v.model=? ORDER BY v.id,v.start"
    ))?;
    let mut rows = stmt.query([fingerprint(key)?])?;
    let mut best = HashMap::<i64, (i64, Vec<(f64, usize)>)>::new();
    while let Some(row) = rows.next()? {
        let (id, version, start) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let data = row.get_ref(3)?.as_blob()?;
        ensure!(
            data.len() == query.len() * 4,
            "向量维度已变化，请重建语义索引"
        );
        let score = data
            .as_chunks::<4>()
            .0
            .iter()
            .zip(&query)
            .map(|(&b, &v)| f64::from(f32::from_le_bytes(b)) * f64::from(v))
            .sum::<f64>();
        if score.is_finite() && score >= MIN_COSINE {
            let list = &mut best.entry(id).or_insert_with(|| (version, vec![])).1;
            let at = list.partition_point(|(s, _)| *s >= score);
            if at < 3 {
                list.insert(at, (score, start));
                list.truncate(3)
            }
        }
    }
    let mut hits = vec![];
    for (id, (version, mut list)) in best {
        let card = store::eligible_card(db, id, version, true)?;
        let Some(raw) = evidence::raw_start(db, &card)? else {
            continue;
        };
        let offset = card.body[..raw].chars().count();
        let end = offset + card.body[raw..].chars().count();
        list.retain(|(_, start)| {
            *start >= offset && *start < end && (*start - offset) % STRIDE == 0
        });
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

pub(super) fn hybrid_hits(
    db: &Connection,
    key: &str,
    query: &str,
    embedding: &[f32],
    filtered: bool,
) -> Result<Vec<Hit>> {
    let mut combined = HashMap::new();
    for (rank, mut h) in search::rank(db, query, filtered)?.into_iter().enumerate() {
        h.score = 1.0 / (61 + rank) as f64;
        combined.insert(h.id, h);
    }
    for (rank, h) in nearest(db, key, embedding, filtered)?
        .into_iter()
        .enumerate()
    {
        let entry = combined.entry(h.id).or_insert_with(|| Hit {
            id: h.id,
            version: h.version,
            ..Default::default()
        });
        entry.score += 1.0 / (61 + rank) as f64;
        entry.semantic = Some(rank + 1);
        entry.starts = h.starts;
    }
    let mut hits = combined.into_values().collect::<Vec<_>>();
    search::order(&mut hits);
    Ok(hits)
}
