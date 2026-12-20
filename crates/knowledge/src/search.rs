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
    let text: Vec<char> = c.body.chars().collect();
    let mut insert = db.prepare(
        "INSERT INTO chunks(title,labels,terms,passage,entry,version) VALUES(?,?,?,?,?,?)",
    )?;
    for start in (0..text.len()).step_by(480) {
        let end = (start + 600).min(text.len());
        let passage: String = text[start..end].iter().collect();
        let terms = tokens(&passage, false).join(" ");
        insert.execute(params![title, labels, terms, passage, c.id, c.version])?;
        if end == text.len() {
            break;
        }
    }
    Ok(())
}

pub(super) struct Hit {
    pub id: i64,
    pub version: i64,
    pub score: f64,
    pub excerpt: String,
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

pub(super) fn rank(db: &Connection, q: &str) -> Result<Vec<Hit>> {
    let terms = query_terms(q);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let expression = terms
        .iter()
        .map(|s| format!("\"{s}\""))
        .collect::<Vec<_>>()
        .join(" OR ");
    let mut stmt = db.prepare(
        "SELECT c.entry,c.version,c.title,c.labels,c.terms,c.passage,bm25(chunks,4,2,1)
        FROM chunks c JOIN eligible e ON e.id=c.entry AND e.published=c.version
        WHERE chunks MATCH ? ORDER BY 7 LIMIT 4096",
    )?;
    let mut rows = stmt.query([expression])?;
    let mut best = HashMap::<i64, Hit>::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let title = r.get_ref(2)?.as_str()?;
        let labels = r.get_ref(3)?.as_str()?;
        let content = r.get_ref(4)?.as_str()?;
        if let Some(value) = score(&terms, [title, labels, content], r.get(6)?) {
            if best.get(&id).is_some_and(|h| h.score >= value) {
                continue;
            }
            best.insert(
                id,
                Hit {
                    id,
                    version: r.get(1)?,
                    score: value,
                    excerpt: excerpt(r.get_ref(5)?.as_str()?, &terms),
                },
            );
        }
    }
    let mut hits: Vec<_> = best.into_values().collect();
    hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    Ok(hits)
}

pub fn retrieve(db: &Connection, q: &str, offset: usize, limit: usize) -> Result<View> {
    render(db, rank(db, q)?, offset, limit)
}

pub(super) fn render(db: &Connection, hits: Vec<Hit>, offset: usize, limit: usize) -> Result<View> {
    let mut view = View {
        total: hits.len(),
        offset,
        ..Default::default()
    };
    for h in hits.into_iter().skip(offset).take(limit) {
        let mut c = store::public(db, h.id, h.version, false)?;
        c.summary = h.excerpt;
        view.cards.push(c);
    }
    Ok(view)
}
