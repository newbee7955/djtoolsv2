use super::Turn;
use pulldown_cmark::{Event, Parser, Tag, TagEnd};
use std::collections::BTreeSet;

fn matches_excerpt(body: &str, pos: Option<(usize, usize)>, excerpt: &str) -> bool {
    if excerpt.is_empty() {
        return false;
    }
    match pos {
        Some((lo, hi)) => body.get(lo..hi) == Some(excerpt),
        None => body
            .find(excerpt)
            .is_some_and(|lo| body.rfind(excerpt) == Some(lo)),
    }
}

fn source_index(digits: &str, count: usize) -> Option<usize> {
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits
        .parse::<usize>()
        .ok()?
        .checked_sub(1)
        .filter(|&n| n < count)
}

#[test]
fn locate_repeated_text() {
    let body = "甲七天乙七天";
    assert_eq!(locate(body, Some((12, 18)), "七天"), Some((12, 18)));
    assert_eq!(locate(body, Some((13, 18)), "七天"), None);
    assert_eq!(locate(body, None, "七天"), None);
    assert_eq!(locate(body, None, "乙"), Some((9, 12)));
    assert_eq!(locate("已修改", Some((12, 18)), "七天"), None);
}

pub fn locate(body: &str, pos: Option<(usize, usize)>, excerpt: &str) -> Option<(usize, usize)> {
    if !matches_excerpt(body, pos, excerpt) {
        return None;
    }
    let lo = match pos {
        Some((lo, _)) => lo,
        None => body.find(excerpt)?,
    };
    Some((lo, lo + excerpt.len()))
}

fn strip_citation_prefix(s: &str) -> &str {
    let s = s.trim();
    for p in ["来源", "引用", "参考", "资料", "source", "ref"] {
        if let Some(rest) = s
            .strip_prefix(p)
            .or_else(|| {
                s.get(..p.len())
                    .filter(|head| head.eq_ignore_ascii_case(p))
                    .and_then(|_| s.get(p.len()..))
            })
        {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(|c: char| c.is_ascii_digit() || c == ':' || c == '：') {
                return rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == '：');
            }
        }
    }
    s
}

/// Parse a bracket interior like `"1"`, `"1, 9"`, `"1-3"`, `"来源9"`, `"1, 3-5"`.
/// Returns:
/// - `None`: not a citation marker (e.g. `[TODO]`, `[2026-01-01]`)
/// - `Some(Err(()))`: syntactically a citation marker, but contains an invalid/out-of-range number
/// - `Some(Ok(indices))`: valid 0-based citation indices
fn parse_marker_inner(raw: &str, count: usize) -> Option<Result<Vec<usize>, ()>> {
    let body = strip_citation_prefix(raw);
    if body.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for part in body.split([',', '，', '、']) {
        let item = strip_citation_prefix(part);
        if item.is_empty() {
            return None;
        }
        let range = ['-', '–', '—', '~'].into_iter().find_map(|sep| {
            let (a, b) = item.split_once(sep)?;
            (!b.contains(sep)).then_some((a.trim(), b.trim()))
        });
        if let Some((a, b)) = range {
            if !a.bytes().all(|c| c.is_ascii_digit())
                || !b.bytes().all(|c| c.is_ascii_digit())
                || a.is_empty()
                || b.is_empty()
            {
                return None;
            }
            let (Some(lo), Some(hi)) = (source_index(a, count), source_index(b, count)) else {
                return Some(Err(()));
            };
            if hi < lo {
                return Some(Err(()));
            }
            for idx in lo..=hi {
                out.push(idx);
            }
        } else if item.bytes().all(|c| c.is_ascii_digit()) {
            let Some(idx) = source_index(item, count) else {
                return Some(Err(()));
            };
            out.push(idx);
        } else {
            return None;
        }
    }
    Some(Ok(out))
}

fn ordinary_mask(text: &str) -> Vec<bool> {
    let mut ordinary = vec![false; text.len()];
    let mut depth = 0;
    for (e, r) in Parser::new(text).into_offset_iter() {
        match e {
            Event::Start(
                Tag::CodeBlock(_) | Tag::Link { .. } | Tag::Image { .. } | Tag::HtmlBlock,
            ) => depth += 1,
            Event::End(
                TagEnd::CodeBlock | TagEnd::Link | TagEnd::Image | TagEnd::HtmlBlock,
            ) => depth -= 1,
            Event::Text(_) if depth == 0 => ordinary[r].fill(true),
            _ => (),
        }
    }
    ordinary
}

fn is_identifier_attached(text: &str, open_idx: usize) -> bool {
    text[..open_idx]
        .chars()
        .next_back()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Renumber citation markers in visible answer text according to `mapping`
/// (old 0-based index -> new 0-based index). Preserves Markdown links, images,
/// code blocks, inline code, escaped brackets, and identifier-attached `[0]`.
pub fn remap_answer_indices(answer: &str, mapping: &[Option<usize>]) -> String {
    let ordinary = ordinary_mask(answer);
    let mut out = String::with_capacity(answer.len());
    let mut cursor = 0;
    let bytes = answer.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch_len = answer[i..].chars().next().map_or(1, char::len_utf8);
        if !ordinary[i] {
            out.push_str(&answer[cursor..i + ch_len]);
            i += ch_len;
            cursor = i;
            continue;
        }
        let open_char = if bytes[i] == b'[' {
            Some(('[', ']', 1usize))
        } else if answer[i..].starts_with('【') {
            Some(('【', '】', '【'.len_utf8()))
        } else {
            None
        };
        let Some((open_c, close_c, open_len)) = open_char else {
            i += ch_len;
            continue;
        };
        let escaped = answer[..i]
            .bytes()
            .rev()
            .take_while(|b| *b == b'\\')
            .count()
            % 2
            != 0;
        if escaped || is_identifier_attached(answer, i) {
            i += open_len;
            continue;
        }
        let close_len = close_c.len_utf8();
        let Some(rel_close) = answer[i + open_len..].find(close_c) else {
            i += open_len;
            continue;
        };
        let end = i + open_len + rel_close + close_len;
        if !ordinary[i..end].iter().all(|v| *v) {
            i += open_len;
            continue;
        }
        let inner = &answer[i + open_len..i + open_len + rel_close];
        if let Some(Ok(indices)) = parse_marker_inner(inner, mapping.len()) {
            let mut mapped: Vec<usize> = Vec::new();
            for old in indices {
                if let Some(Some(new_idx)) = mapping.get(old) {
                    if !mapped.contains(new_idx) {
                        mapped.push(*new_idx);
                    }
                }
            }
            if !mapped.is_empty() {
                out.push_str(&answer[cursor..i]);
                let rendered = mapped
                    .into_iter()
                    .map(|idx| format!("{}{}{}", open_c, idx + 1, close_c))
                    .collect::<String>();
                out.push_str(&rendered);
                cursor = end;
                i = end;
                continue;
            }
        }
        i += open_len;
    }
    out.push_str(&answer[cursor..]);
    // Also remap <!--CONFLICT:a->b|why--> indices.
    remap_conflict_tags(&out, mapping)
}

fn remap_conflict_tags(text: &str, mapping: &[Option<usize>]) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        let after = &rest[start + 4..];
        let Some(end) = after.find("-->") else {
            break;
        };
        let tag = &after[..end];
        if let Some((a, b, why)) = super::parse_conflict_tag(tag) {
            if let (Some(Some(na)), Some(Some(nb))) = (mapping.get(a), mapping.get(b)) {
                out.push_str(&rest[..start]);
                out.push_str(&format!("<!--CONFLICT:{}->{}|{why}-->", na + 1, nb + 1));
                rest = &after[end + 3..];
                continue;
            }
        }
        out.push_str(&rest[..start + 4 + end + 3]);
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    out
}

impl Turn {
    /// Zero-based citation indices. None denotes at least one invalid number.
    pub fn source_indices(&self) -> Option<Vec<usize>> {
        let text = self.visible_answer();
        let ordinary = ordinary_mask(&text);
        let mut result = BTreeSet::new();
        for (i, ch) in text.char_indices() {
            let close_c = match ch {
                '[' => ']',
                '【' => '】',
                _ => continue,
            };
            if !ordinary[i]
                || text[..i]
                    .bytes()
                    .rev()
                    .take_while(|b| *b == b'\\')
                    .count()
                    % 2
                    != 0
                || is_identifier_attached(&text, i)
            {
                continue;
            }
            let open_len = ch.len_utf8();
            let Some(rel_close) = text[i + open_len..].find(close_c) else {
                continue;
            };
            let inner = &text[i + open_len..i + open_len + rel_close];
            let end = i + open_len + rel_close + close_c.len_utf8();
            if inner.contains(['[', '【']) || !ordinary[i..end].iter().all(|v| *v) {
                continue;
            }
            match parse_marker_inner(inner, self.citations.len()) {
                Some(Ok(indices)) => result.extend(indices),
                Some(Err(())) => return None,
                None => {}
            }
        }
        Some(result.into_iter().collect())
    }
    /// True when the answer contains at least one valid citation marker.
    pub fn has_citations(&self) -> bool {
        self.source_indices().is_some_and(|v| !v.is_empty())
    }
    /// True when citations were retrieved but the model emitted zero `[n]` markers.
    pub fn is_uncited(&self) -> bool {
        !self.citations.is_empty() && self.source_indices() == Some(Vec::new())
    }
}

#[test]
fn markdown_numbers() {
    let mut t = Turn {
        question: String::new(),
        created_at: 0,
        retired: false,
        answer: "[1] [1] [9](https://example.org) ![9](image) \\[9] `[9]` <!-- [9] -->\n\n    [9]"
            .into(),
        citations: vec![super::Citation {
            id: 1,
            version: 1,
            title: String::new(),
            excerpt: String::new(),
        }],
    };
    assert_eq!(t.source_indices(), Some(vec![0]));
    for number in ["0", "01", "9999999999999999999999999"] {
        t.answer = format!("[{number}]");
        assert!(t.source_indices().is_none());
    }
}
