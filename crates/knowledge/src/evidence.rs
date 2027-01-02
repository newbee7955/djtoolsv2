//! Bind every excerpt to one eligible revision, in UTF-8 bytes.
use super::*;
use rusqlite::OptionalExtension;
use std::collections::BTreeSet;

pub fn raw_start(db: &Connection, c: &Card) -> Result<Option<usize>> {
    let info: Option<(String, usize)> = db
        .query_row(
            "SELECT source_kind,raw_start FROM kb_revision_info WHERE id=? AND version=?",
            [c.id, c.version],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let start = match info {
        Some((kind, n)) => match kind.as_str() {
            "original" if n == 0 => 0,
            "mixed" if n > 0 => n,
            _ => return Ok(None),
        },
        None => {
            let old = if db
                .prepare_cached(
                    "SELECT 1 FROM sqlite_master WHERE type='table' AND name='record_generated'",
                )?
                .exists([])?
            {
                db.query_row(
                    "SELECT prefix FROM record_generated WHERE id=? AND version=?",
                    [c.id, c.version],
                    |r| r.get::<_, usize>(0),
                )
                .optional()?
            } else {
                None
            };
            // A legacy classification offset can itself lead to an older
            // generated prefix or image caption. Markers can disqualify a
            // revision, never establish a trusted boundary by themselves.
            let n = old.unwrap_or(0);
            let Some(raw) = c.body.get(n..) else {
                return Ok(None);
            };
            if old == Some(0)
                || c.source == "本地引用"
                || (c.source == "本地文件"
                    && raw
                        .lines()
                        .any(|line| line.trim() == "## 图片说明（AI 生成，请复核）"))
                || ((c.source == "本地文件"
                    || issue::jira(&c.source)
                    || c.source.starts_with("Confluence-")
                    || c.source.starts_with("工作区-"))
                    && raw.trim_start().starts_with("## AI 摘要"))
            {
                return Ok(None);
            }
            n
        }
    };
    Ok(c.body
        .get(start..)
        .filter(|s| !s.trim().is_empty())
        .map(|_| start))
}

fn byte_at(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(i, _)| i)
}

pub(super) fn preview(db: &Connection, c: &Card) -> Result<Option<EvidenceHit>> {
    let Some(start) = raw_start(db, c)? else {
        return Ok(None);
    };
    let text = c.body[start..].trim_start();
    let lo = c.body.len() - text.len();
    let hi = lo + byte_at(text, 300);
    Ok(Some(EvidenceHit {
        id: c.id,
        version: c.version,
        lo,
        hi,
        excerpt: c.body[lo..hi].to_owned(),
        label: "开头预览".into(),
        ..Default::default()
    }))
}

pub const DEFAULT_EXCERPT_CHARS: usize = 300;
pub const EXACT_TICKET_EXCERPT_CHARS: usize = 1600;
pub const DEFAULT_EXCERPT_BUDGET: usize = 12600;

fn is_sentence_boundary(ch: char) -> bool {
    matches!(ch, '。' | '！' | '？' | '\n' | '；')
}

fn is_clause_boundary(ch: char) -> bool {
    is_sentence_boundary(ch) || matches!(ch, '，' | '、' | ';' | ',' | '.' | '!' | '?')
}

/// Find the densest match cluster inside `text` and snap the window to sentence/clause boundaries.
pub(super) fn clip_passage(text: &str, terms: &BTreeSet<String>, max_chars: usize) -> (usize, usize) {
    let total_chars = text.chars().count();
    if total_chars <= max_chars {
        let lo = text.len() - text.trim_start().len();
        return (lo, lo + text.trim().len());
    }
    let lower = text.to_lowercase();
    let mut hits: Vec<(usize, usize)> = Vec::new();
    for (tid, term) in terms.iter().enumerate() {
        if term.is_empty() {
            continue;
        }
        let mut from = 0;
        while let Some(rel) = lower[from..].find(term.as_str()) {
            let byte_pos = from + rel;
            let char_pos = lower[..byte_pos].chars().count();
            hits.push((char_pos, tid));
            let step = term.len().max(1);
            from = byte_pos + step;
            if hits.len() >= 256 {
                break;
            }
        }
    }
    hits.sort_unstable_by_key(|&(pos, _)| pos);
    let cluster_width = (max_chars * 2 / 3).max(60);
    let (cluster_start, cluster_end) = if hits.is_empty() {
        (0, 0)
    } else {
        let mut best_score = (0usize, 0usize, usize::MAX);
        let mut best_span = (hits[0].0, hits[0].0);
        let mut right = 0usize;
        for left in 0..hits.len() {
            if right < left {
                right = left;
            }
            while right < hits.len() && hits[right].0 - hits[left].0 <= cluster_width {
                right += 1;
            }
            let distinct = hits[left..right]
                .iter()
                .map(|&(_, tid)| tid)
                .collect::<BTreeSet<_>>()
                .len();
            let count = right - left;
            let start_pos = hits[left].0;
            let score = (distinct, count, usize::MAX - start_pos);
            if score > best_score {
                best_score = score;
                best_span = (start_pos, hits[right - 1].0);
            }
        }
        best_span
    };
    let mid = (cluster_start + cluster_end) / 2;
    let mut start_char = mid.saturating_sub(max_chars / 2);
    if start_char + max_chars > total_chars {
        start_char = total_chars.saturating_sub(max_chars);
    }
    let mut end_char = (start_char + max_chars).min(total_chars);
    let char_starts: Vec<(usize, char)> = text.char_indices().collect();
    // Snap start_char forward/backward to a sentence boundary when close and not cutting off the cluster.
    if start_char > 0 {
        let look_lo = start_char.saturating_sub(40);
        let look_hi = (start_char + 40).min(cluster_start);
        let snapped = (look_lo..look_hi)
            .rev()
            .find(|&idx| is_sentence_boundary(char_starts[idx].1))
            .map(|idx| idx + 1)
            .or_else(|| {
                (look_lo..look_hi)
                    .rev()
                    .find(|&idx| is_clause_boundary(char_starts[idx].1))
                    .map(|idx| idx + 1)
            });
        if let Some(s) = snapped {
            if s < end_char && s <= cluster_start {
                start_char = s;
                end_char = (start_char + max_chars).min(total_chars);
            }
        }
    }
    // Snap end_char to a sentence/clause boundary inside the budget (never truncating before cluster_end).
    if end_char < total_chars {
        let min_end = (cluster_end + 12).min(end_char).max(start_char + 1);
        let snapped = (min_end..end_char)
            .rev()
            .find(|&idx| is_sentence_boundary(char_starts[idx].1))
            .map(|idx| idx + 1)
            .or_else(|| {
                (min_end..end_char)
                    .rev()
                    .find(|&idx| is_clause_boundary(char_starts[idx].1))
                    .map(|idx| idx + 1)
            });
        if let Some(e) = snapped {
            if e > start_char {
                end_char = e;
            }
        }
    }
    let start_byte = byte_at(text, start_char);
    let end_byte = byte_at(text, end_char);
    let raw = &text[start_byte..end_byte];
    let lo = start_byte + raw.len() - raw.trim_start().len();
    let trimmed_len = raw.trim().len();
    (lo, lo + trimmed_len)
}

fn clip(text: &str, terms: &BTreeSet<String>) -> (usize, usize) {
    clip_passage(text, terms, DEFAULT_EXCERPT_CHARS)
}

fn legacy_range(body: &str, passage: &str) -> Option<(usize, usize)> {
    if let Some(range) = locate(body, None, passage) {
        return Some(range);
    }
    let mut candidates = segments::legacy(body).into_iter().filter_map(|s| {
        let text = body.get(s.range.clone())?;
        let offset = s.range.start + text.len() - text.trim_start().len();
        if text == passage {
            Some((s.range.start, s.range.end))
        } else if text.trim() == passage {
            Some((offset, offset + passage.len()))
        } else {
            None
        }
    });
    let first = candidates.next()?;
    candidates.next().is_none().then_some(first)
}

pub fn select(
    db: &Connection,
    c: &Card,
    h: search::Hit,
    terms: &BTreeSet<String>,
    exact: bool,
) -> Result<Vec<EvidenceHit>> {
    let raw = raw_start(db, c)?;
    let mut choices = vec![];
    let mut unavailable = if c.source == "本地引用" {
        "仅保留链接 · 请重新收录原文件"
    } else {
        "没有可核对的原文 · 请在资料管理中核对原文，移除生成区后保存并审核发布"
    };
    let mut fallback = c.summary.clone();
    let mut add = |start: usize, end: usize, label: &str, semantic: bool| {
        let Some(raw) = raw else { return };
        let start = start.max(raw);
        let Some(passage) = c.body.get(start..end) else {
            return;
        };
        let (a, b) = if semantic || exact {
            (0, passage.len())
        } else {
            clip(passage, terms)
        };
        if a >= b {
            return;
        }
        let excerpt = &passage[a..b];
        let lower = excerpt.to_lowercase();
        let matched: Vec<_> = terms
            .iter()
            .filter(|t| lower.contains(*t))
            .cloned()
            .collect();
        if raw > 0 && !semantic && !exact && matched.is_empty() {
            return;
        }
        choices.push(EvidenceHit {
            id: c.id,
            version: c.version,
            lo: start + a,
            hi: start + b,
            excerpt: excerpt.into(),
            terms: matched,
            label: label.into(),
            lexical: if semantic { None } else { h.lexical },
            semantic: if semantic { h.semantic } else { None },
        });
    };
    if let Some(start) = raw {
        // For exact Jira matches, prefer term/heading/passage matches extracted
        // from inside the ticket before falling back to the (expanded) ticket head.
        for (i, p) in h.passages.iter().enumerate() {
            if i == 0 {
                fallback = search::excerpt(&p.text, terms)
            }
            let position = if p.pos.is_some() {
                locate(&c.body, p.pos, &p.text)
            } else {
                legacy_range(&c.body, &p.text)
            };
            if let Some((lo, hi)) = position {
                add(lo, hi, &p.label, false);
                if start > 0 {
                    unavailable = "AI 整理 · 没有可核对的原文"
                }
            } else {
                unavailable = "多处匹配或位置失效"
            }
        }
        if exact {
            let head_budget = if h.passages.is_empty() {
                EXACT_TICKET_EXCERPT_CHARS
            } else {
                400
            };
            let tail = &c.body[start..];
            let hi = start + byte_at(tail, head_budget);
            add(start, hi, "工单原文", false);
        }
        for n in h.starts {
            let lo = byte_at(&c.body, n);
            if lo < start {
                continue;
            }
            add(lo, lo + byte_at(&c.body[lo..], DEFAULT_EXCERPT_CHARS), "语义", true)
        }
    }
    let Some(mut first) = choices.first().cloned() else {
        return Ok(vec![EvidenceHit {
            id: c.id,
            version: c.version,
            label: unavailable.into(),
            excerpt: fallback,
            lexical: h.lexical,
            semantic: h.semantic,
            ..Default::default()
        }]);
    };
    let mut next = None;
    for hit in choices.into_iter().skip(1) {
        let shared = first.hi.min(hit.hi).saturating_sub(first.lo.max(hit.lo));
        if hit.excerpt == first.excerpt || shared * 2 >= (first.hi - first.lo).min(hit.hi - hit.lo)
        {
            first.semantic = first.semantic.or(hit.semantic);
            continue;
        }
        if next.is_none()
            && (hit.semantic.is_some() || hit.terms.iter().any(|s| !first.terms.contains(s)))
        {
            next = Some(hit)
        }
    }
    let mut selected = vec![first];
    selected.extend(next);
    Ok(selected)
}

pub fn verify(
    db: &Connection,
    c: &Citation,
    pos: Option<(usize, usize)>,
    scope: &Facets,
) -> Result<(usize, usize)> {
    let current = store::eligible_card(db, c.id, c.version, true)?;
    ensure!(
        scope.accepts(&current) && current.title == c.title,
        "请重新检索"
    );
    let raw = raw_start(db, &current)?;
    locate(&current.body, pos, &c.excerpt)
        .filter(|(lo, _)| raw.is_some_and(|start| *lo >= start))
        .ok_or_else(|| anyhow::anyhow!("这条依据已失效，请重新检索"))
}

pub(super) fn unavailable_reason(hits: &[EvidenceHit]) -> Option<String> {
    let mut reasons = BTreeSet::new();
    for h in hits {
        if h.hi <= h.lo && !h.label.trim().is_empty() {
            reasons.insert(h.label.trim().to_owned());
        }
    }
    if reasons.is_empty() {
        None
    } else {
        Some(reasons.into_iter().collect::<Vec<_>>().join("；"))
    }
}

pub type Sources = (Vec<Citation>, Vec<(usize, usize)>);
#[allow(dead_code)]
pub fn excerpts(
    db: &Connection,
    items: &[(i64, i64)],
    hits: &[EvidenceHit],
    scope: &Facets,
    browse: bool,
    limit: usize,
    strict: bool,
) -> Result<Sources> {
    Ok(excerpts_with_options(
        db,
        items,
        hits,
        scope,
        browse,
        limit,
        strict,
        DEFAULT_EXCERPT_CHARS,
        DEFAULT_EXCERPT_BUDGET,
    )?
    .0)
}

#[allow(clippy::too_many_arguments)]
pub fn excerpts_with_options(
    db: &Connection,
    items: &[(i64, i64)],
    hits: &[EvidenceHit],
    scope: &Facets,
    browse: bool,
    limit: usize,
    strict: bool,
    max_chars: usize,
    total_budget: usize,
) -> Result<(Sources, usize)> {
    let mut refs = vec![];
    let mut positions = vec![];
    let mut remaining = total_budget;
    let mut omitted = 0usize;
    for i in 0..2 {
        for &(id, version) in items {
            let hit = hits
                .iter()
                .filter(|h| h.id == id && h.version == version && h.hi > h.lo)
                .nth(i);
            if i == 1 && hit.is_none() {
                continue;
            }
            if refs.len() == limit || remaining == 0 {
                if hit.is_some() || (browse && i == 0) {
                    omitted += 1;
                }
                continue;
            }
            let c = store::eligible_card(db, id, version, true)?;
            ensure!(scope.accepts(&c), "范围已变化，请重新检索");
            let Some(start) = raw_start(db, &c)? else {
                ensure!(!strict, "没有可核对的原文");
                continue;
            };
            let (lo, hi, is_exact_ticket) = if let Some(h) = hit {
                (h.lo, h.hi, h.label == "工单原文")
            } else if browse && i == 0 {
                (
                    start,
                    start + byte_at(&c.body[start..], max_chars.max(DEFAULT_EXCERPT_CHARS)),
                    false,
                )
            } else {
                ensure!(!strict, "没有可核对的原文");
                continue;
            };
            let text = c
                .body
                .get(lo..hi)
                .ok_or_else(|| anyhow::anyhow!("原文位置无效"))?;
            let allowed_chars = if is_exact_ticket {
                max_chars.max(EXACT_TICKET_EXCERPT_CHARS)
            } else {
                max_chars.max(DEFAULT_EXCERPT_CHARS)
            };
            let char_len = text.chars().count();
            ensure!(
                lo >= start && !text.trim().is_empty() && char_len <= allowed_chars,
                "没有可核对的原文"
            );
            if char_len > remaining {
                omitted += 1;
                continue;
            }
            remaining -= char_len;
            refs.push(Citation {
                id,
                version,
                title: c.title,
                excerpt: text.into(),
            });
            positions.push((lo, hi));
        }
    }
    Ok(((refs, positions), omitted))
}
