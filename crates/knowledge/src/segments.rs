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

/// Split a block into chunks bounded by `max_chars`. Multiline blocks (such as
/// Markdown tables or fenced code) split on line boundaries so rows and lines
/// are not severed mid-token; single lines exceeding `max_chars` fall back to
/// character windows.
fn split_block(s: &str, base: usize, label: &str, out: &mut Vec<Segment>) {
    if s.chars().count() <= 600 || !s.contains('\n') {
        for range in windows(s, 600, 480) {
            out.push(Segment {
                range: base + range.start..base + range.end,
                label: label.to_owned(),
            });
        }
        return;
    }
    let mut start = 0;
    let mut offset = 0;
    let mut chars = 0;
    for line in s.split_inclusive('\n') {
        let len = line.chars().count();
        if len > 600 {
            if offset > start && !s[start..offset].trim().is_empty() {
                out.push(Segment {
                    range: base + start..base + offset,
                    label: label.to_owned(),
                });
            }
            for range in windows(line, 600, 480) {
                out.push(Segment {
                    range: base + offset + range.start..base + offset + range.end,
                    label: label.to_owned(),
                });
            }
            start = offset + line.len();
            chars = 0;
        } else if chars > 0 && chars + len > 600 {
            if !s[start..offset].trim().is_empty() {
                out.push(Segment {
                    range: base + start..base + offset,
                    label: label.to_owned(),
                });
            }
            start = offset;
            chars = len;
        } else {
            chars += len;
        }
        offset += line.len();
    }
    if start < s.len() && !s[start..].trim().is_empty() {
        out.push(Segment {
            range: base + start..base + s.len(),
            label: label.to_owned(),
        });
    }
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
        split_block(s, block.range.start, &block.label, &mut out);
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
        // CommonMark: backtick info strings must not contain backticks, so an
        // inline snippet like ```code``` does not open a fenced code block.
        if marker == '`' && line[n..].contains('`') {
            return None;
        }
        *fence = Some((marker, n));
        return None;
    }
    if marker != '#' || n > 6 || !line[n..].starts_with(char::is_whitespace) {
        return None;
    }
    Some((n, line[n..].trim()))
}

fn heading_label(headings: &[(usize, String)]) -> String {
    headings
        .iter()
        .map(|(_, s)| s.as_str())
        .collect::<Vec<_>>()
        .join(" / ")
        .chars()
        .take(96)
        .collect()
}

/// Merge short paragraphs within a heading only, and merge heading-only lines
/// with their following section. Split long paragraphs/tables/code blocks
/// without crossing line boundaries when multiline.
pub fn document(text: &str) -> Vec<Segment> {
    let mut groups: Vec<Segment> = vec![];
    let mut headings: Vec<(usize, String)> = vec![];
    let mut fence = None;
    let mut start = 0;
    let mut offset = 0;
    let mut chars = 0;
    let mut section_start = true;
    let mut heading_only = false;
    for line in text.split_inclusive('\n').chain(std::iter::once("")) {
        let h = heading(line, &mut fence);
        let end = offset + line.len();
        if h.is_some() || (fence.is_none() && line.trim().is_empty()) {
            let stop = if h.is_some() { offset } else { end };
            if h.is_some() && heading_only {
                // Consecutive headings (e.g. "# A\n## B\n正文"): keep `start`
                // anchored so no standalone heading-only segment is emitted.
                if let Some((level, title)) = h {
                    headings.retain(|(n, _)| *n < level);
                    headings.push((level, title.chars().take(48).collect()));
                    section_start = true;
                }
                offset = end;
                continue;
            }
            let para = &text[start..stop];
            let len = para.chars().count();
            if !para.trim().is_empty() && !(line.trim().is_empty() && heading_only) {
                if !section_start && chars + len <= 600 {
                    groups.last_mut().unwrap().range.end = stop;
                    chars += len;
                } else {
                    groups.push(Segment {
                        range: start..stop,
                        label: heading_label(&headings),
                    });
                    chars = len;
                }
                section_start = false;
                start = stop;
            } else if !heading_only {
                start = stop;
            }
            if let Some((level, title)) = h {
                headings.retain(|(n, _)| *n < level);
                headings.push((level, title.chars().take(48).collect()));
                section_start = true;
                heading_only = true;
            }
        } else if !line.trim().is_empty() {
            heading_only = false;
        }
        offset = end;
    }
    if start < text.len() && !text[start..].trim().is_empty() {
        groups.push(Segment {
            range: start..text.len(),
            label: heading_label(&headings),
        });
    }
    blocks(text, groups)
}
