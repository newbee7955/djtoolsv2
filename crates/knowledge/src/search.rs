//! FTS5 candidate retrieval followed by local IDF-weighted L2 cosine re-ranking.
//! Only published revisions are indexed. The index is never an authority for access.
use super::*;
use rusqlite::params;
use std::collections::{BTreeSet, HashMap};

const MAX_TOKEN_BYTES: usize = 96;
const MAX_QUERY_TERMS: usize = 48;

fn cjk(c: char) -> bool {
    matches!(c,'\u{3400}'..='\u{9fff}'|'\u{f900}'..='\u{faff}'|'\u{20000}'..='\u{323af}')
}

fn is_stopword(s: &str) -> bool {
    matches!(
        s,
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
            | "如何"
            | "怎么"
            | "什么"
            | "多少"
            | "哪些"
            | "请问"
            | "是否"
            | "可以"
            | "什么时候"
            | "为什么"
            | "请告诉我"
            | "的"
            | "呢"
            | "吗"
            | "后"
            | "要"
            | "了"
    )
}

fn push_bounded(out: &mut Vec<String>, token: &str) {
    if token.is_empty() {
        return;
    }
    if token.len() <= MAX_TOKEN_BYTES {
        out.push(token.to_owned());
        return;
    }
    // Split long tokens at UTF-8 char boundaries instead of dropping the suffix.
    let mut start = 0;
    while start < token.len() {
        let mut end = start;
        for (rel, ch) in token[start..].char_indices() {
            let next = rel + ch.len_utf8();
            if next > MAX_TOKEN_BYTES && rel > 0 {
                break;
            }
            end = start + next;
        }
        if end == start {
            break;
        }
        out.push(token[start..end].to_owned());
        start = end;
    }
}

fn is_composite_sep(c: char) -> bool {
    matches!(c, '_' | '/' | '.' | '-')
}

fn push_ascii_token(out: &mut Vec<String>, raw: &str, query: bool) {
    let trimmed = raw.trim_matches(|c: char| matches!(c, '_' | '/' | '-') || c == '.');
    // Preserve leading dot for `.net` style tech tokens.
    let tech_dot = raw.starts_with(".net") && (raw.len() == 4 || !raw.as_bytes()[4].is_ascii_alphanumeric());
    if tech_dot {
        out.push(".net".to_owned());
        out.push("net".to_owned());
        return;
    }
    if trimmed.is_empty() {
        return;
    }
    // Handle `c++`, `c#`, `f#` style short tech tokens explicitly.
    let lower = trimmed.to_ascii_lowercase();
    if matches!(lower.as_str(), "c++" | "c#" | "f#" | "g++" | "a/b") {
        out.push(lower.clone());
        if let Some(first) = lower.split(|c: char| !c.is_alphanumeric()).next() {
            if !first.is_empty() && query {
                out.push(first.to_owned());
            } else if !first.is_empty() {
                out.push(first.to_owned());
            }
        }
        return;
    }
    // Keep composite identifiers (foo_bar, api/v2/users, 192.168.1.1, 3.14, error-500)
    // alongside their split subtokens so both exact and fragment queries match.
    let has_sep = trimmed.chars().any(is_composite_sep);
    if has_sep {
        let subtokens: Vec<&str> = trimmed
            .split(|c: char| !c.is_alphanumeric())
            .filter(|p| !p.is_empty())
            .collect();
        if subtokens.len() >= 2 {
            push_bounded(out, trimmed);
            for part in subtokens {
                push_bounded(out, part);
            }
            return;
        }
    }
    for part in trimmed
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
    {
        push_bounded(out, part);
    }
}

fn tokens(s: &str, query: bool) -> Vec<String> {
    let mut out = Vec::new();
    let lower = s.to_lowercase();
    let chars: Vec<char> = lower.chars().collect();
    let mut word = String::new();
    let mut prev: Option<char> = None;
    let mut single = false;
    let mut i = 0;
    while i <= chars.len() {
        let c = chars.get(i).copied().unwrap_or(' ');
        if cjk(c) {
            if !word.is_empty() {
                push_ascii_token(&mut out, &word, query);
                word.clear();
            }
            if !query {
                out.push(c.to_string());
            }
            if let Some(p) = prev {
                out.push(format!("{p}{c}"));
            }
            single = prev.is_none();
            prev = Some(c);
            i += 1;
        } else {
            if let Some(p) = prev.take() {
                if query && single {
                    out.push(p.to_string());
                }
            }
            let next = chars.get(i + 1).copied();
            let keep_char = c.is_alphanumeric()
                || (is_composite_sep(c) && !word.is_empty() && next.is_some_and(char::is_alphanumeric))
                || (c == '.' && word.is_empty() && chars.get(i + 1..i + 4).is_some_and(|s| s == ['n', 'e', 't']))
                || (matches!(c, '+' | '#') && !word.is_empty());
            if keep_char {
                word.push(c);
            } else if !word.is_empty() {
                push_ascii_token(&mut out, &word, query);
                word.clear();
            }
            i += 1;
        }
    }
    out
}

fn extract_quoted_phrases(q: &str) -> (Vec<String>, String) {
    let mut phrases = Vec::new();
    let mut rest = String::with_capacity(q.len());
    let mut chars = q.chars().peekable();
    while let Some(c) = chars.next() {
        let close = match c {
            '"' => Some('"'),
            '“' => Some('”'),
            _ => None,
        };
        if let Some(end_ch) = close {
            let mut inner = String::new();
            let mut closed = false;
            for ch in chars.by_ref() {
                if ch == end_ch {
                    closed = true;
                    break;
                }
                inner.push(ch);
            }
            if closed {
                let norm = inner.trim().to_lowercase();
                if norm.chars().any(char::is_alphanumeric) && norm.len() <= 128 {
                    phrases.push(norm.clone());
                    rest.push(' ');
                    rest.push_str(&norm);
                    rest.push(' ');
                    continue;
                }
            }
            // Unclosed or empty quotes: keep inner text so unbalanced quotes never break queries.
            rest.push(' ');
            rest.push_str(&inner);
            rest.push(' ');
        } else {
            rest.push(c);
        }
    }
    (phrases, rest)
}

fn strip_edge_noise(q: &str) -> String {
    let mut s = q
        .trim()
        .trim_end_matches(['?', '？', '。', '!', '！', '，', ','])
        .trim();
    for prefix in ["请告诉我", "请问", "帮我查一下", "帮我查", "帮我"] {
        if let Some(after) = s.strip_prefix(prefix) {
            let after = after.trim();
            if !after.is_empty() {
                s = after;
                break;
            }
        }
    }
    for suffix in ["什么时候", "为什么", "怎么样", "是多少", "是什么", "有哪些", "如何", "呢", "吗", "吧", "啊", "嘛"] {
        if let Some(before) = s.strip_suffix(suffix) {
            let before = before.trim();
            if !before.is_empty() {
                s = before;
                break;
            }
        }
    }
    s.to_owned()
}

pub(super) fn query_has_exact_intent(q: &str) -> bool {
    let (phrases, _) = extract_quoted_phrases(q);
    if !phrases.is_empty() {
        return true;
    }
    q.split(|c: char| c.is_whitespace() || matches!(c, '，' | '。' | '？' | '?' | '!' | '！' | ',' | ';'))
        .any(|w| {
            let w = w.trim_matches(|c: char| !c.is_alphanumeric() && !is_composite_sep(c));
            let has_ascii = w.bytes().any(|b| b.is_ascii_alphanumeric());
            let has_digit = w.bytes().any(|b| b.is_ascii_digit());
            let has_sep = w.chars().any(|c| is_composite_sep(c) || matches!(c, '+' | '#'));
            has_ascii && (has_sep || has_digit && w.len() >= 3)
        })
}

fn term_priority(term: &str, last_pos: usize, total: usize, freq: usize, quoted: &BTreeSet<String>) -> i64 {
    let mut score: i64 = 0;
    if quoted.contains(term) {
        score += 1000;
    }
    if term.chars().any(|c| is_composite_sep(c) || matches!(c, '+' | '#')) {
        score += 500;
    }
    if term.bytes().any(|b| b.is_ascii_digit()) {
        score += 300;
    }
    if term.chars().any(cjk) {
        score += 120;
    }
    // Prefer tokens near the end of verbose questions / pasted logs.
    if total > 0 && last_pos * 4 >= total * 3 {
        score += 200;
    }
    // Slightly prefer rarer tokens inside the query itself and longer tokens.
    score += (term.chars().count().min(16) as i64) * 5;
    score -= (freq.min(20) as i64) * 10;
    score
}

pub(super) fn query_terms(q: &str) -> BTreeSet<String> {
    let (phrases, unquoted) = extract_quoted_phrases(q);
    let clean = strip_edge_noise(&unquoted);
    let raw_tokens = tokens(&clean, true);
    let total = raw_tokens.len();

    let mut stats = HashMap::<String, (usize, usize)>::new(); // (freq, last_pos)
    let mut quoted_set = BTreeSet::new();
    for p in &phrases {
        quoted_set.insert(p.clone());
    }
    for (idx, tok) in raw_tokens.into_iter().enumerate() {
        if is_stopword(&tok) {
            continue;
        }
        let entry = stats.entry(tok).or_insert((0, idx));
        entry.0 += 1;
        entry.1 = idx;
    }

    // Drop single-char ASCII letters only when multi-char terms exist and the
    // char is not a digit or part of a tech token (`c++`/`c#` already keep `c++`/`c#`).
    let has_multi = stats.keys().any(|s| s.chars().count() > 1);
    let has_cpp_or_cs = stats.contains_key("c++") || stats.contains_key("c#");
    let has_fsharp = stats.contains_key("f#");
    if has_multi {
        stats.retain(|s, _| {
            let len = s.chars().count();
            if len > 1 {
                return true;
            }
            let ch = s.chars().next().unwrap_or(' ');
            // Keep ALL non-stopword single-char CJK nouns/modifiers (e.g. "锁", "表")
            // and keep tech base letter only when paired with c++/c#/f#.
            cjk(ch)
                || ch.is_ascii_digit()
                || (ch == 'c' && has_cpp_or_cs)
                || (ch == 'f' && has_fsharp)
        });
    }

    // Add quoted phrases as high-priority terms if they fit cleanly.
    for p in phrases {
        if p.chars().count() > 1 {
            stats.entry(p).or_insert((1, total));
        }
    }

    if stats.len() <= MAX_QUERY_TERMS {
        return stats.into_keys().collect();
    }
    let mut ranked: Vec<(i64, usize, String)> = stats
        .into_iter()
        .map(|(tok, (freq, last_pos))| {
            (term_priority(&tok, last_pos, total, freq, &quoted_set), last_pos, tok)
        })
        .collect();
    ranked.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
    ranked
        .into_iter()
        .take(MAX_QUERY_TERMS)
        .map(|(_, _, tok)| tok)
        .collect()
}

fn fts_clause(term: &str) -> Option<String> {
    let parts: Vec<&str> = term
        .split(|c: char| !c.is_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect();
    if parts.is_empty() {
        return None;
    }
    let joined = parts.join(" ");
    // Wrap in quotes for FTS5 phrase matching; single-char CJK is indexed as unigram.
    Some(format!("\"{joined}\""))
}

pub fn index(db: &Connection, c: &Card) -> Result<()> {
    if db.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(());
    }
    db.execute("DELETE FROM chunks WHERE entry=?", [c.id])?;
    db.execute("DELETE FROM kb_chunks WHERE id=?", [c.id])?;
    // Never index AI-only/unverifiable revisions or sensitive metadata/content.
    if c.private
        || sensitive(&c.title)
        || sensitive(&c.category)
        || sensitive(&c.tags.join("\n"))
        || sensitive(&c.body)
    {
        return Ok(());
    }
    let Some(raw_offset) = evidence::raw_start(db, c)? else {
        return Ok(());
    };
    let title = tokens(&c.title, false).join(" ");
    let labels = tokens(&format!("{} {}", c.category, c.tags.join(" ")), false).join(" ");
    let mut segments = stored_segments(db, c)?;
    if segments.is_empty() {
        segments = segments::legacy(&c.body[raw_offset..])
            .into_iter()
            .map(|mut seg| {
                seg.range = (raw_offset + seg.range.start)..(raw_offset + seg.range.end);
                seg
            })
            .collect();
    }
    let mut insert = db.prepare(
        "INSERT INTO chunks(title,labels,terms,passage,entry,version) VALUES(?,?,?,?,?,?)",
    )?;
    let mut map =
        db.prepare("INSERT OR REPLACE INTO kb_chunks(chunk,id,version,lo,hi,label) VALUES(?,?,?,?,?,?)")?;
    for seg in segments {
        // Index only verified original content at or after raw_start (never AI summary prefix).
        let lo = seg.range.start.max(raw_offset);
        let hi = seg.range.end;
        if lo >= hi {
            continue;
        }
        let raw = c
            .body
            .get(lo..hi)
            .ok_or_else(|| anyhow::anyhow!("分段位置无效"))?;
        let passage = raw.trim();
        if passage.is_empty() {
            continue;
        }
        let start = lo + raw.len() - raw.trim_start().len();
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

/// Center the 300-char excerpt around the densest cluster of distinct matching
/// query terms rather than the very first occurrence.
pub(super) fn excerpt(passage: &str, query: &BTreeSet<String>) -> String {
    const WINDOW: usize = 300;
    let total_chars = passage.chars().count();
    if total_chars <= WINDOW {
        return passage.trim().to_owned();
    }
    let lower = passage.to_lowercase();
    let byte_to_char: Vec<(usize, usize)> = lower
        .char_indices()
        .enumerate()
        .map(|(ci, (bi, _))| (bi, ci))
        .collect();
    let to_char = |byte_pos: usize| -> usize {
        byte_to_char
            .binary_search_by_key(&byte_pos, |(b, _)| *b)
            .map(|i| byte_to_char[i].1)
            .unwrap_or_else(|i| i)
    };
    let terms: Vec<&str> = query.iter().map(String::as_str).filter(|s| !s.is_empty()).collect();
    let mut hits: Vec<(usize, usize, f64)> = Vec::new(); // (char_pos, term_idx, rarity_weight)
    for (ti, term) in terms.iter().enumerate() {
        let weight = 1.0
            + (term.chars().count().min(12) as f64) * 0.15
            + if term.bytes().any(|b| b.is_ascii_digit() || is_composite_sep(b as char)) {
                0.8
            } else {
                0.0
            };
        let mut from = 0;
        let mut count = 0;
        while let Some(rel) = lower[from..].find(term) {
            let pos = from + rel;
            hits.push((to_char(pos), ti, weight));
            from = pos + term.len().max(1);
            count += 1;
            if count >= 16 || hits.len() >= 256 {
                break;
            }
        }
    }
    if hits.is_empty() {
        return passage.chars().take(WINDOW).collect::<String>().trim().to_owned();
    }
    hits.sort_by_key(|h| h.0);
    let mut best_score = -1.0f64;
    let mut best_start = 0usize;
    let mut right = 0usize;
    let mut term_counts = vec![0usize; terms.len()];
    let mut score_sum = 0.0f64;
    for left in 0..hits.len() {
        while right < hits.len() && hits[right].0 <= hits[left].0 + WINDOW.saturating_sub(20) {
            let (_, ti, w) = hits[right];
            term_counts[ti] += 1;
            score_sum += if term_counts[ti] == 1 { 10.0 * w } else { 1.0 };
            right += 1;
        }
        let cluster_start = hits[left].0;
        let cluster_end = hits[right - 1].0;
        let mid = (cluster_start + cluster_end) / 2;
        if score_sum > best_score {
            best_score = score_sum;
            best_start = mid.saturating_sub(WINDOW / 2).min(total_chars.saturating_sub(WINDOW));
        }
        let (_, ti, w) = hits[left];
        if term_counts[ti] == 1 {
            score_sum -= 10.0 * w;
        } else {
            score_sum -= 1.0;
        }
        term_counts[ti] -= 1;
    }
    passage
        .chars()
        .skip(best_start)
        .take(WINDOW)
        .collect::<String>()
        .trim()
        .to_owned()
}

fn is_generic_cjk_bigram(s: &str) -> bool {
    matches!(
        s,
        "规则" | "制度" | "说明" | "标准" | "规定" | "规范" | "指南" | "流程"
            | "方案" | "手册" | "记录" | "方法" | "问题" | "内容" | "信息" | "详情"
            | "版本" | "管理" | "系统" | "数据" | "使用" | "要求" | "事项" | "通知"
            | "文档" | "资料" | "介绍" | "操作" | "设置" | "配置" | "模式" | "功能"
            | "支持" | "处理" | "查看" | "查询" | "相关" | "方式"
    )
}

struct ScoredRow {
    score: f64,
    strict: bool,
    relaxed_ok: bool,
    matched: BTreeSet<String>,
}

fn score(
    terms: &BTreeSet<String>,
    quoted: &[String],
    idf: &HashMap<String, f64>,
    fields: [&str; 3],
    passage: &str,
    bm25: f64,
) -> Option<ScoredRow> {
    let mut tf_map = HashMap::<&str, f64>::new();
    let mut title_count = 0usize;
    for (i, field) in fields.iter().enumerate() {
        let w = [4.0, 2.0, 1.0][i];
        for token in field.split_whitespace() {
            if i == 0 && terms.contains(token) {
                title_count += 1;
            }
            *tf_map.entry(token).or_default() += w;
        }
    }
    let lower_passage = passage.to_lowercase();
    let mut dot = 0.0f64;
    let mut doc_sq = 0.0f64;
    let mut query_sq = 0.0f64;
    let mut matched = BTreeSet::new();
    let mut phrase_bonus = 0.0f64;
    let mut exact_hit = false;

    for (tok, &tf) in &tf_map {
        let tw = idf.get(*tok).copied().unwrap_or(1.0);
        let dw = tf.sqrt() * tw;
        doc_sq += dw * dw;
    }
    for s in terms {
        let qw = idf.get(s).copied().unwrap_or(1.0);
        query_sq += qw * qw;
        let has_special = s.chars().any(|c| is_composite_sep(c) || matches!(c, '+' | '#' | ' '));
        let tf = tf_map.get(s.as_str()).copied().unwrap_or_else(|| {
            if has_special && lower_passage.contains(s.as_str()) {
                1.5
            } else {
                0.0
            }
        });
        if tf > 0.0 {
            matched.insert(s.clone());
            let dw = tf.sqrt() * qw;
            dot += qw * dw;
            if has_special && lower_passage.contains(s.as_str()) {
                phrase_bonus += 0.6;
                exact_hit = true;
            }
        }
    }
    for p in quoted {
        if lower_passage.contains(p.as_str()) {
            phrase_bonus += 1.2;
            exact_hit = true;
            matched.insert(p.clone());
        }
    }
    if matched.is_empty() {
        return None;
    }
    let matches = matched.len();
    let strict = matches >= 2 || title_count > 0 || terms.len() < 3 || exact_hit;
    // Allow relaxed single-term fallback only when the matched term is not a
    // generic doc-type noun (e.g. "报销" matches "报销规定", whereas "规则" alone
    // must not match "数量规则" against "存货规则").
    let relaxed_ok = matched.iter().any(|t| !is_generic_cjk_bigram(t.as_str()));
    let cosine = dot / (doc_sq.sqrt() * query_sq.sqrt()).max(1e-6);
    let weighted_cov: f64 = matched
        .iter()
        .map(|s| idf.get(s).copied().unwrap_or(1.0))
        .sum::<f64>()
        / terms
            .iter()
            .map(|s| idf.get(s).copied().unwrap_or(1.0))
            .sum::<f64>()
            .max(1e-6);
    let val = weighted_cov * 4.0
        + cosine
        + phrase_bonus
        + 0.15 * title_count.min(3) as f64
        + 0.1 * bm25.abs().ln_1p();
    Some(ScoredRow {
        score: val,
        strict,
        relaxed_ok,
        matched,
    })
}

fn spans_overlap(a: Option<(usize, usize)>, b: Option<(usize, usize)>) -> bool {
    let (Some((alo, ahi)), Some((blo, bhi))) = (a, b) else {
        return false;
    };
    let shared = ahi.min(bhi).saturating_sub(alo.max(blo));
    let min_len = (ahi - alo).min(bhi - blo);
    min_len > 0 && shared * 2 >= min_len
}

pub(super) fn rank(db: &Connection, q: &str, filtered: bool) -> Result<Vec<Hit>> {
    let (quoted, _) = extract_quoted_phrases(q);
    let terms = query_terms(q);
    if terms.is_empty() && quoted.is_empty() {
        return Ok(Vec::new());
    }
    let mut clauses = BTreeSet::new();
    for s in &terms {
        if let Some(c) = fts_clause(s) {
            clauses.insert(c);
        }
    }
    for p in &quoted {
        if let Some(c) = fts_clause(p) {
            clauses.insert(c);
        }
    }
    if clauses.is_empty() {
        return Ok(Vec::new());
    }
    let expression = clauses.into_iter().collect::<Vec<_>>().join(" OR ");
    let join = scope::join(filtered);

    struct Candidate {
        id: i64,
        version: i64,
        title: String,
        labels: String,
        terms: String,
        passage: String,
        bm25: f64,
        pos: Option<(usize, usize)>,
        label: String,
    }
    let mut stmt = db.prepare(&format!(
        "SELECT c.entry,c.version,c.title,c.labels,c.terms,c.passage,bm25(chunks,4,2,1),p.lo,p.hi,p.label
        FROM chunks c JOIN eligible e ON e.id=c.entry AND e.published=c.version {join}
        LEFT JOIN kb_chunks p ON p.chunk=c.rowid AND p.id=c.entry AND p.version=c.version
        WHERE chunks MATCH ? ORDER BY 7,c.entry,c.rowid LIMIT 4096"
    ))?;
    let mut rows = stmt.query([expression])?;
    let mut candidates = Vec::new();
    let mut df = HashMap::<String, BTreeSet<i64>>::new();
    while let Some(r) = rows.next()? {
        let id: i64 = r.get(0)?;
        let title: String = r.get(2)?;
        let labels: String = r.get(3)?;
        let field_terms: String = r.get(4)?;
        let passage: String = r.get(5)?;
        let lower_passage = passage.to_lowercase();
        for t in &terms {
            let hit = title.split_whitespace().any(|w| w == t.as_str())
                || labels.split_whitespace().any(|w| w == t.as_str())
                || field_terms.split_whitespace().any(|w| w == t.as_str())
                || (t.chars().any(|c| is_composite_sep(c) || matches!(c, '+' | '#' | ' '))
                    && lower_passage.contains(t.as_str()));
            if hit {
                df.entry(t.clone()).or_default().insert(id);
            }
        }
        candidates.push(Candidate {
            id,
            version: r.get(1)?,
            title,
            labels,
            terms: field_terms,
            passage,
            bm25: r.get(6)?,
            pos: r.get::<_, Option<usize>>(7)?.zip(r.get(8)?),
            label: r.get::<_, Option<String>>(9)?.unwrap_or_default(),
        });
    }
    if candidates.is_empty() {
        return Ok(Vec::new());
    }
    let total_docs: f64 = db
        .query_row("SELECT count(*) FROM eligible", [], |r| r.get::<_, i64>(0))
        .unwrap_or(1)
        .max(1) as f64;
    let idf: HashMap<String, f64> = terms
        .iter()
        .map(|t| {
            let n = df.get(t).map_or(0, BTreeSet::len) as f64;
            let val = (((total_docs - n + 0.5) / (n + 0.5)) + 1.0).ln().max(0.2);
            (t.clone(), val)
        })
        .collect();
    let total_idf: f64 = terms
        .iter()
        .map(|t| idf.get(t).copied().unwrap_or(1.0))
        .sum::<f64>()
        .max(1e-6);

    let mut strict_best = HashMap::<i64, (Hit, BTreeSet<String>)>::new();
    let mut relaxed_best = HashMap::<i64, (Hit, BTreeSet<String>)>::new();
    let mut has_strict = false;
    for c in candidates {
        let fields = [c.title.as_str(), c.labels.as_str(), c.terms.as_str()];
        let Some(scored) = score(&terms, &quoted, &idf, fields, &c.passage, c.bm25) else {
            continue;
        };
        if scored.strict {
            has_strict = true;
        } else if !scored.relaxed_ok {
            continue;
        }
        let bucket = if scored.strict {
            &mut strict_best
        } else {
            &mut relaxed_best
        };
        let (hit, entry_terms) = bucket
            .entry(c.id)
            .or_insert_with(|| (Hit { id: c.id, version: c.version, ..Default::default() }, BTreeSet::new()));
        entry_terms.extend(scored.matched);
        let list = &mut hit.passages;
        if list.iter().any(|p| p.text == c.passage || spans_overlap(p.pos, c.pos)) {
            continue;
        }
        let at = list.partition_point(|p| {
            p.score > scored.score || (p.score == scored.score && p.pos <= c.pos)
        });
        if at >= 3 {
            continue;
        }
        list.insert(
            at,
            Passage {
                score: scored.score,
                pos: c.pos,
                text: c.passage,
                label: c.label,
            },
        );
        list.truncate(3);
        hit.score = list[0].score;
    }

    // Prefer strict matches when any exist; fall back to relaxed single-bigram
    // hits so partial/synonym CJK 4-char queries (e.g. "报销标准" -> "报销规定") work.
    let chosen = if has_strict { strict_best } else { relaxed_best };
    let mut hits: Vec<_> = chosen
        .into_values()
        .map(|(mut h, entry_terms)| {
            let entry_cov: f64 = entry_terms
                .iter()
                .map(|t| idf.get(t).copied().unwrap_or(1.0))
                .sum::<f64>()
                / total_idf;
            h.score += entry_cov * 1.5;
            h
        })
        .collect();
    order(&mut hits);
    for (i, h) in hits.iter_mut().enumerate() {
        h.lexical = Some(i + 1);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excerpt_centers_on_densest_match_cluster() {
        let passage = format!(
            "报销开头提及。{}此处集中给出差旅报销标准与发票贴票期限答案。",
            "无关占位说明。".repeat(75)
        );
        let terms = query_terms("报销 标准 发票 期限");
        let snippet = excerpt(&passage, &terms);
        assert!(
            snippet.contains("发票贴票期限答案"),
            "expected dense cluster in excerpt, got: {snippet}"
        );
    }

    #[test]
    fn query_terms_preserves_negation_and_unsegmented_cjk() {
        let neg = query_terms("不可以退款");
        assert!(neg.contains("不可"), "{neg:?}");
        assert!(neg.contains("退款"), "{neg:?}");
        let port = query_terms("目的港费用");
        assert!(port.contains("目的"), "{port:?}");
        assert!(port.contains("的港"), "{port:?}");
        assert!(port.contains("费用"), "{port:?}");
    }
}
