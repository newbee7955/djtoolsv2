//! Explicit, profile-local semantic indexing. An index is never proof of access.
use super::*;
use rusqlite::params;
use search::Hit;
use sha2::{Digest, Sha256};
use std::collections::HashMap;

// Keep each passage small enough for both a 512-token encoder and a citation.
const PASSAGE: usize = 300;
const STRIDE: usize = 240;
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

impl Knowledge {
    /// The host must authorize the destination before calling this. The immediate
    /// transaction keeps approval stable through each callback and rolls the entire
    /// rebuild back on failures, including mismatched dimensions across batches.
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
        let mut count = 0;
        {
            let mut read = tx.prepare(
                "SELECT e.id,r.version,r.title,r.body FROM eligible e
                 JOIN revisions r ON r.id=e.id AND r.version=e.published ORDER BY e.id",
            )?;
            let mut insert = tx.prepare(
                "INSERT INTO vectors(model,id,version,start,embedding) VALUES(?,?,?,?,?)",
            )?;
            let mut dims = None;
            let mut flush =
                |texts: &mut Vec<String>, spans: &mut Vec<(i64, i64, usize)>| -> Result<()> {
                    if texts.is_empty() {
                        return Ok(());
                    }
                    let vectors = embed(texts)?;
                    ensure!(vectors.len() == texts.len(), "模型返回的向量数量不匹配");
                    for ((id, version, start), values) in spans.drain(..).zip(vectors) {
                        ensure!(
                            *dims.get_or_insert(values.len()) == values.len(),
                            "向量维度不一致"
                        );
                        let bytes: Vec<u8> = normalize(&values)?
                            .into_iter()
                            .flat_map(f32::to_le_bytes)
                            .collect();
                        insert.execute(params![model, id, version, start, bytes])?;
                        count += 1;
                    }
                    texts.clear();
                    Ok(())
                };
            let mut spans = Vec::with_capacity(BATCH);
            let mut texts = Vec::with_capacity(BATCH);
            let mut rows = read.query([])?;
            while let Some(row) = rows.next()? {
                let id = row.get(0)?;
                let version = row.get(1)?;
                let title = short(row.get_ref(2)?.as_str()?, 64);
                let body: Vec<char> = row.get_ref(3)?.as_str()?.chars().collect();
                for start in (0..body.len()).step_by(STRIDE) {
                    let end = (start + PASSAGE).min(body.len());
                    let passage: String = body[start..end].iter().collect();
                    if !passage.trim().is_empty() {
                        texts.push(format!("{title}\n{passage}"));
                        spans.push((id, version, start));
                        if texts.len() == BATCH {
                            flush(&mut texts, &mut spans)?;
                        }
                    }
                    if end == body.len() {
                        break;
                    }
                }
            }
            flush(&mut texts, &mut spans)?;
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
        let view = hybrid(&tx, key, query.trim(), embedding, PAGE_SIZE)?;
        checked(&view)?;
        tx.commit()?;
        Ok(view)
    }
}

struct Nearest {
    id: i64,
    version: i64,
    start: usize,
    score: f64,
}

fn nearest(db: &Connection, key: &str, embedding: &[f32]) -> Result<Vec<Nearest>> {
    let query = normalize(embedding)?;
    let mut stmt = db.prepare(
        "SELECT v.id,v.version,v.start,v.embedding FROM vectors v
         JOIN eligible e ON e.id=v.id AND e.published=v.version WHERE v.model=?",
    )?;
    let mut rows = stmt.query([fingerprint(key)?])?;
    let mut best = HashMap::<i64, Nearest>::new();
    while let Some(row) = rows.next()? {
        let id = row.get(0)?;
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
            .map(|(&bytes, &v)| f64::from(f32::from_le_bytes(bytes)) * f64::from(v))
            .sum::<f64>();
        if !score.is_finite()
            || score < MIN_COSINE
            || best.get(&id).is_some_and(|b| b.score >= score)
        {
            continue;
        }
        best.insert(
            id,
            Nearest {
                id,
                version: row.get(1)?,
                start: row.get(2)?,
                score,
            },
        );
    }
    let mut hits: Vec<_> = best.into_values().collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    Ok(hits)
}

/// Reciprocal rank fusion keeps BM25 and cosine on comparable scales. Load
/// excerpts for semantic-only hits from the current public revision after ranking.
pub(super) fn hybrid(
    db: &Connection,
    key: &str,
    query: &str,
    embedding: &[f32],
    limit: usize,
) -> Result<View> {
    let hits = hybrid_hits(db, key, query, embedding, limit)?;
    search::render(db, hits, 0, limit)
}
pub(super) fn hybrid_hits(
    db: &Connection,
    key: &str,
    query: &str,
    embedding: &[f32],
    limit: usize,
) -> Result<Vec<Hit>> {
    let mut combined = HashMap::<i64, Hit>::new();
    for (rank, mut hit) in search::rank(db, query)?.into_iter().enumerate() {
        hit.score = 1.0 / (61 + rank) as f64;
        combined.insert(hit.id, hit);
    }
    let mut starts = HashMap::new();
    for (rank, hit) in nearest(db, key, embedding)?.into_iter().enumerate() {
        let score = 1.0 / (61 + rank) as f64;
        if let Some(found) = combined.get_mut(&hit.id) {
            found.score += score;
        } else {
            starts.insert(hit.id, hit.start);
            combined.insert(
                hit.id,
                Hit {
                    id: hit.id,
                    version: hit.version,
                    score,
                    excerpt: String::new(),
                },
            );
        }
    }
    let mut hits: Vec<_> = combined.into_values().collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    let mut excerpt=db.prepare(
        "SELECT substr(r.body,?3+1,?4) FROM eligible e JOIN revisions r ON r.id=e.id AND r.version=e.published
         WHERE e.id=?1 AND e.published=?2"
    )?;
    for hit in hits.iter_mut().take(limit) {
        if let Some(start) = starts.get(&hit.id) {
            hit.excerpt =
                excerpt.query_row(params![hit.id, hit.version, start, PASSAGE], |r| r.get(0))?;
        }
    }
    Ok(hits)
}
