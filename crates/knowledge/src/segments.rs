//! Ranges always address the normalized source text, never a display prefix.
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub range: Range<usize>,
    pub label: String,
}

pub fn windows(text: &str, size: usize, step: usize) -> Vec<Range<usize>> {
    assert!(step > 0 && step <= size);
    let mut offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
    let n = offsets.len();
    offsets.push(text.len());
    let mut out = vec![];
    for start in (0..n).step_by(step) {
        let end = start.saturating_add(size).min(n);
        out.push(offsets[start]..offsets[end]);
        if end == n {
            break;
        }
    }
    out
}

pub fn legacy(text: &str) -> Vec<Segment> {
    windows(text, 600, 480)
        .into_iter()
        .map(|range| Segment {
            range,
            label: String::new(),
        })
        .collect()
}

/// External fields and sheet row groups have explicit, independent boundaries.
pub fn blocks(text: &str, blocks: Vec<Segment>) -> Vec<Segment> {
    let mut out = Vec::new();
    for block in blocks {
        let Some(s) = text.get(block.range.clone()) else {
            continue;
        };
        if s.trim().is_empty() {
            continue;
        }
        for range in windows(s, 600, 480) {
            let start = block.range.start;
            out.push(Segment {
                range: start + range.start..start + range.end,
                label: block.label.clone(),
            });
        }
    }
    out
}

fn heading<'a>(line: &'a str, fence: &mut Option<(char, usize)>) -> Option<(usize, &'a str)> {
    let line = line.trim_end();
    if line.starts_with("    ") || line.starts_with('\t') {
        return None;
    }
    let line = line.trim_start();
    if let Some((marker, width)) = *fence {
        if line.len() >= width && line.chars().all(|c| c == marker) {
            *fence = None
        }
        return None;
    }
    let marker = line.chars().next()?;
    let n = line.chars().take_while(|c| *c == marker).count();
    if matches!(marker, '~' | '`') && n >= 3 {
        *fence = Some((marker, n));
        return None;
    }
    if marker != '#' || n > 6 || !line[n..].starts_with(char::is_whitespace) {
        return None;
    }
    Some((n, line[n..].trim()))
}

/// Merge short paragraphs within a heading only. Split long paragraphs using
/// the same windows used by the legacy index.
pub fn document(text: &str) -> Vec<Segment> {
    let mut groups: Vec<Segment> = vec![];
    let mut headings: Vec<(usize, String)> = vec![];
    let mut fence = None;
    let mut start = 0;
    let mut offset = 0;
    let mut chars = 0;
    let mut section_start = true;
    for line in text.split_inclusive('\n').chain(std::iter::once("")) {
        let h = heading(line, &mut fence);
        let end = offset + line.len();
        if h.is_some() || (fence.is_none() && line.trim().is_empty()) {
            let stop = if h.is_some() { offset } else { end };
            let para = &text[start..stop];
            let len = para.chars().count();
            if !para.trim().is_empty() {
                if !section_start && chars + len <= 600 {
                    groups.last_mut().unwrap().range.end = stop;
                    chars += len;
                } else {
                    let label = headings
                        .iter()
                        .map(|(_, s)| s.as_str())
                        .collect::<Vec<_>>()
                        .join(" / ")
                        .chars()
                        .take(96)
                        .collect();
                    groups.push(Segment {
                        range: start..stop,
                        label,
                    });
                    chars = len;
                }
                section_start = false;
            }
            start = stop;
            if let Some((level, title)) = h {
                headings.retain(|(n, _)| *n < level);
                headings.push((level, title.chars().take(48).collect()));
                section_start = true;
            }
        }
        offset = end;
    }
    if start < text.len() {
        // Unclosed code fence
        groups.push(Segment {
            range: start..text.len(),
            label: headings
                .iter()
                .map(|(_, s)| s.as_str())
                .collect::<Vec<_>>()
                .join(" / ")
                .chars()
                .take(96)
                .collect(),
        });
    }
    blocks(text, groups)
}
