//! Native Markdown tools. All public offsets and selections are UTF-8 byte positions.
mod edit;
pub use edit::{edit, find_next, replace_all, Command, Edit};
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub offset: usize,
    pub line: usize,
}
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub words: usize,
    pub chars: usize,
    pub lines: usize,
    pub minutes: usize,
}
mod export;
mod model;
pub use export::export_html;
#[cfg(feature = "native")]
mod native;
#[cfg(test)]
use model::preview;
#[cfg(feature = "native")]
pub use native::{render_preview, set_preview_style, PreviewStyle};

use pulldown_cmark::{Event, Parser, Tag, TagEnd};

/// Markdown headings in source order. Offsets refer to the original, unnormalised input.
pub fn outline(text: &str) -> Vec<Heading> {
    let mut headings = Vec::new();
    let mut active: Option<Heading> = None;
    let (mut last, mut line) = (0, 1);
    for (event, range) in Parser::new_ext(text, model::options()).into_offset_iter() {
        match event {
            Event::Start(Tag::Heading { level, .. }) => {
                line += text[last..range.start]
                    .bytes()
                    .filter(|b| *b == b'\n')
                    .count();
                last = range.start;
                active = Some(Heading {
                    level: level as u8,
                    offset: last,
                    line,
                    title: String::new(),
                });
            }
            Event::End(TagEnd::Heading(_)) => {
                if let Some(h) = active.take() {
                    headings.push(h)
                }
            }
            Event::Text(t) | Event::Code(t) | Event::InlineMath(t) => {
                if let Some(h) = active.as_mut() {
                    h.title.push_str(&t)
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(h) = active.as_mut() {
                    h.title.push(' ')
                }
            }
            _ => {}
        }
    }
    headings
}

/// Count each Han character and each run of letters or numbers as one word.
pub fn stats(text: &str) -> Stats {
    let mut s = Stats {
        lines: 1,
        ..Default::default()
    };
    let mut in_word = false;
    for c in text.chars() {
        s.chars += 1;
        if c == '\n' {
            s.lines += 1;
        }
        if matches!(c,'㐀'..='䶿'|'一'..='鿿'|'\u{20000}'..='\u{323af}') {
            s.words += 1;
            in_word = false;
        } else if c.is_alphanumeric() {
            s.words += usize::from(!in_word);
            in_word = true;
        } else if !matches!(c, '-' | '_') {
            in_word = false;
        }
    }
    s.minutes = s.words.div_ceil(300).max(1);
    s
}
#[cfg(test)]
mod tests;
