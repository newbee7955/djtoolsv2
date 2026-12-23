//! FTS5 candidate retrieval followed by local term-frequency cosine re-ranking.
//! Only published revisions are indexed. The index is never an authority for access.
use super::*;
use rusqlite::params;
use std::collections::{BTreeSet, HashMap};

fn cjk(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}

fn tokens(s: &str, query: bool) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut prev: Option<char> = None;
    let mut single = false;
    for c in s.to_lowercase().chars().chain([' ']) {
        if cjk(c) {
            if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
            if !query {
                out.push(c.to_string())
            }
            if let Some(p) = prev {
                out.push(format!("{p}{c}"));
            }
            single = prev.is_none();
            prev = Some(c);
        } else {
            if let Some(p) = prev.take() {
                if query && single {
                    out.push(p.to_string())
                }
            }
            if c.is_alphanumeric() {
                if word.len() < 96 {
                    word.push(c)
                }
            } else if !word.is_empty() {
                out.push(std::mem::take(&mut word));
            }
        }
    }
    out
}

pub(super) fn query_terms(q: &str) -> BTreeSet<String> {
    let mut clean = q.to_lowercase();
    for noise in [
        "如何",
        "怎么",
        "什么",
        "多少",
        "哪些",
        "请问",
        "是否",
        "可以",
        "什么时候",
        "为什么",
        "请告诉我",
        "的",
        "呢",
        "吗",
    ] {
        clean = clean.replace(noise, " ");
    }
    let mut terms: BTreeSet<String> = tokens(&clean, true)
        .into_iter()
        .filter(|s| {
            !matches!(
                s.as_str(),
                "or" | "and"
                    | "the"
                    | "a"
                    | "is"
                    | "how"
                    | "what"
                    | "to"
                    | "do"
                    | "are"
                    | "for"
                    | "when"
                    | "where"
                    | "why"
                    | "of"
                    | "后"
                    | "要"
                    | "了"
            )
        })
        .take(48)
        .collect();
    if terms.iter().any(|s| s.chars().count() > 1) {
        terms.retain(|s| s.chars().count() > 1);
    }
    terms
}

pub fn index(db: &Connection, c: &Card) -> Result<()> {
    if db.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(());
    }
    db.execute("DELETE FROM chunks WHERE entry=?", [c.id])?;
    let title = tokens(&c.title, false).join(" ");
    let labels = tokens(&format!("{} {}", c.category, c.tags.join(" ")), false).join(" ");
    db.execute("DELETE FROM kb_chunks WHERE id=?", [c.id])?;
    let mut segments = stored_segments(db, c)?;
    if segments.is_empty() {
        segments = segments::legacy(&c.body)
    }
    let mut insert = db.prepare(
        "INSERT INTO chunks(title,labels,terms,passage,entry,version) VALUES(?,?,?,?,?,?)",
    )?;
    let mut map =
        db.prepare("INSERT OR REPLACE INTO kb_chunks(chunk,id,version,lo,hi,label) VALUES(?,?,?,?,?,?)")?;
    for seg in segments {
        let raw = c
            .body
            .get(seg.range.clone())
            .ok_or_else(|| anyhow::anyhow!("分段位置无效"))?;
        let passage = raw.trim();
        if passage.is_empty() {
            continue;
        }
        let start = seg.range.start + raw.len() - raw.trim_start().len();
        let terms = tokens(passage, false).join(" ");
        insert.execute(params![title, labels, terms, passage, c.id, c.version])?;
        map.execute(params![
            db.last_insert_rowid(),
            c.id,
            c.version,
            start,
            start + passage.len(),
            seg.label
        ])?;
    }
    Ok(())
}

pub fn stored_segments(db: &Connection, c: &Card) -> Result<Vec<segments::Segment>> {
    let mut stmt=db.prepare("SELECT lo,hi,label FROM kb_segments WHERE id=? AND version=? AND rule_rev=1 ORDER BY ordinal")?;
    let rows = stmt.query_map([c.id, c.version], |r| {
        Ok(segments::Segment {
            range: r.get(0)?..r.get(1)?,
            label: r.get(2)?,
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) struct Passage {
    pub score: f64,
    pub text: String,
    pub pos: Option<(usize, usize)>,
    pub label: String,
}

#[derive(Default)]
pub(super) struct Hit {
    pub id: i64,
    pub version: i64,
    pub score: f64,
    pub passages: Vec<Passage>,
    pub starts: Vec<usize>,
    pub lexical: Option<usize>,
    pub semantic: Option<usize>,
}
pub(super) fn excerpt(passage: &str, query: &BTreeSet<String>) -> String {
    let lower = passage.to_lowercase();
    let center = query
        .iter()
        .filter_map(|s| lower.find(s))
        .min()
        .map(|pos| lower[..pos].chars().count())
        .unwrap_or(0);
    passage
        .chars()
        .skip(center.saturating_sub(90))
        .take(300)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn score(terms: &BTreeSet<String>, fields: [&str; 3], bm25: f64) -> Option<f64> {
    let mut vector = HashMap::<&str, f64>::new();
    let mut title_count = 0;
    for (i, field) in fields.iter().enumerate() {
        for token in field.split_whitespace() {
            if i == 0 && terms.contains(token) {
                title_count += 1
            }
            *vector.entry(token).or_default() += [4.0, 2.0, 1.0][i];
        }
    }
    let mut dot = 0.0;
    let mut matches = 0;
    for s in terms {
        if let Some(freq) = vector.get(s.as_str()) {
            matches += 1;
            dot += freq.sqrt();
        }
    }
    // Very weak overlap on common bigrams is typically an unrelated answer.
    if matches == 0 || (terms.len() >= 3 && matches < 2 && title_count == 0) {
        return None;
    }
    let norm = (vector.values().sum::<f64>() * terms.len() as f64).sqrt();
    let cosine = dot / norm.max(1.0);
    let coverage = matches as f64 / terms.len() as f64;
    Some(coverage * 4.0 + cosine + 0.15 * title_count.min(3) as f64 + 0.1 * bm25.abs().ln_1p())
}

pub(super) fn rank(db: &Connection, q: &str, filtered: bool) -> Result<Vec<Hit>> {
    let terms = query_terms(q);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let expression = terms
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(" OR ");

    let join = scope::join(filtered);
    let mut stmt=db.prepare(&format!("SELECT c.entry,c.version,c.title,c.labels,c.terms,c.passage,bm25(chunks,4,2,1),p.lo,p.hi,p.label
        FROM chunks c JOIN eligible e ON e.id=c.entry AND e.published=c.version {join}
        LEFT JOIN kb_chunks p ON p.chunk=c.rowid AND p.id=c.entry AND p.version=c.version
        WHERE chunks MATCH ? ORDER BY 7,c.entry,c.rowid LIMIT 4096"))?;
    let mut rows = stmt.query([expression])?;
    let mut best = HashMap::<i64, Hit>::new();
    while let Some(r) = rows.next()? {
        let (id, version) = (r.get(0)?, r.get(1)?);
        let fields = [
            r.get_ref(2)?.as_str()?,
            r.get_ref(3)?.as_str()?,
            r.get_ref(4)?.as_str()?,
        ];
        if let Some(value) = score(&terms, fields, r.get(6)?) {
            let hit = best.entry(id).or_insert_with(|| Hit {
                id,
                version,
                ..Default::default()
            });
            let list = &mut hit.passages;
            let pos = r.get::<_, Option<usize>>(7)?.zip(r.get(8)?);
            let text = r.get_ref(5)?.as_str()?;
            if list.iter().any(|p| p.text == text) {
                continue;
            }
            let at =
                list.partition_point(|p| p.score > value || (p.score == value && p.pos <= pos));
            if at >= 3 {
                continue;
            }
            list.insert(
                at,
                Passage {
                    score: value,
                    pos,
                    text: text.into(),
                    label: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
                },
            );
            list.truncate(3);
            hit.score = list[0].score;
        }
    }
    let mut hits: Vec<_> = best.into_values().collect();
    order(&mut hits);
    for (i, h) in hits.iter_mut().enumerate() {
        h.lexical = Some(i + 1)
    }
    Ok(hits)
}

pub fn order(hits: &mut [Hit]) {
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.id.cmp(&b.id)));
}

pub(super) fn render(
    db: &Connection,
    hits: Vec<Hit>,
    offset: usize,
    limit: usize,
    q: &str,
    exact: bool,
) -> Result<View> {
    let mut view = View {
        total: hits.len(),
        offset,
        exact,
        ..Default::default()
    };
    let terms = query_terms(q);
    for h in hits.into_iter().skip(offset).take(limit) {
        let mut c = store::eligible_card(db, h.id, h.version, true)?;
        let selected = evidence::select(db, &c, h, &terms, exact)?;
        c.summary = selected[0].excerpt.clone();
        c.source.clear();
        c.reference.clear();
        c.body = String::new();
        view.hits.extend(selected);
        view.cards.push(c);
    }
    if exact {
        view.notice = match view.total {
            0 => "按工单号 · 当前范围没有匹配的已发布工单",
            1 => "按工单号",
            _ => "按工单号 · 多个来源有同号工单，请缩小范围后再归纳",
        }
        .into()
    }
    Ok(view)
}
