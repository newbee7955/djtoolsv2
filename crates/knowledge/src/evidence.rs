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

fn clip(text: &str, terms: &BTreeSet<String>) -> (usize, usize) {
    let lower = text.to_lowercase();
    let center = terms
        .iter()
        .filter_map(|s| lower.find(s))
        .min()
        .map_or(0, |i| lower[..i].chars().count());
    let start = byte_at(text, center.saturating_sub(90));
    let raw = &text[start..start + byte_at(&text[start..], 300)];
    let lo = start + raw.len() - raw.trim_start().len();
    (lo, lo + raw.trim().len())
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
        if exact {
            add(
                start,
                start + byte_at(&c.body[start..], 300),
                "工单原文",
                false,
            )
        }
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
        for n in h.starts {
            let lo = byte_at(&c.body, n);
            if lo < start {
                continue;
            }
            add(lo, lo + byte_at(&c.body[lo..], 300), "语义", true)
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

pub type Sources = (Vec<Citation>, Vec<(usize, usize)>);
pub fn excerpts(
    db: &Connection,
    items: &[(i64, i64)],
    hits: &[EvidenceHit],
    scope: &Facets,
    browse: bool,
    limit: usize,
    strict: bool,
) -> Result<Sources> {
    let mut refs = vec![];
    let mut positions = vec![];
    let mut remaining = 12600;
    for i in 0..2 {
        for &(id, version) in items {
            if refs.len() == limit || remaining == 0 {
                return Ok((refs, positions));
            }
            let hit = hits
                .iter()
                .filter(|h| h.id == id && h.version == version && h.hi > h.lo)
                .nth(i);
            if i == 1 && hit.is_none() {
                continue;
            }
            let c = store::eligible_card(db, id, version, true)?;
            ensure!(scope.accepts(&c), "范围已变化，请重新检索");
            let Some(start) = raw_start(db, &c)? else {
                ensure!(!strict, "没有可核对的原文");
                continue;
            };
            let (lo, hi) = if let Some(h) = hit {
                (h.lo, h.hi)
            } else if browse && i == 0 {
                (start, start + byte_at(&c.body[start..], 300))
            } else {
                ensure!(!strict, "没有可核对的原文");
                continue;
            };
            let text = c
                .body
                .get(lo..hi)
                .ok_or_else(|| anyhow::anyhow!("原文位置无效"))?;
            ensure!(
                lo >= start && !text.trim().is_empty() && text.chars().count() <= 300,
                "没有可核对的原文"
            );
            if text.chars().count() > remaining {
                continue;
            }
            remaining -= text.chars().count();
            refs.push(Citation {
                id,
                version,
                title: c.title,
                excerpt: text.into(),
            });
            positions.push((lo, hi));
        }
    }
    Ok((refs, positions))
}
