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

impl Turn {
    /// Zero-based citation indices. None denotes at least one invalid number.
    pub fn source_indices(&self) -> Option<Vec<usize>> {
        let text = self.visible_answer();
        let mut ordinary = vec![false; text.len()];
        let mut depth = 0;
        for (e, r) in Parser::new(&text).into_offset_iter() {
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
        let mut result = BTreeSet::new();
        for (i, _) in text.match_indices('[') {
            if !ordinary[i] || text[..i].bytes().rev().take_while(|b| *b == b'\\').count() % 2 != 0
            {
                continue;
            }
            let n = text[i + 1..].bytes().take_while(u8::is_ascii_digit).count();
            if n > 0
                && text.as_bytes().get(i + n + 1) == Some(&b']')
                && ordinary[i..i + n + 2].iter().all(|v| *v)
            {
                result.insert(source_index(&text[i + 1..i + n + 1], self.citations.len())?);
            }
        }
        Some(result.into_iter().collect())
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
