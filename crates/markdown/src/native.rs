use crate::model::*;
use gpui_kit::{
    div, px, AnyElement, Div, FontStyle, FontWeight, HighlightStyle, InteractiveElement,
    IntoElement, ParentElement, StatefulInteractiveElement, StrikethroughStyle, Styled, StyledText,
    UnderlineStyle,
};
use pulldown_cmark::Alignment;

use gpui_kit::rgb;
#[derive(Clone, Copy)]
pub struct PreviewStyle {
    pub text: u32,
    pub muted: u32,
    pub accent: u32,
    pub border: u32,
    pub block: u32,
    pub highlight: u32,
    pub on_highlight: u32,
    pub keyword: u32,
    pub number: u32,
    pub font_size: f32,
    pub radius: f32,
}
thread_local! {static STYLE:std::cell::Cell<PreviewStyle>=const {std::cell::Cell::new(PreviewStyle{
    text:0x172d29, muted:0x637571, accent:0x147855, border:0xdde6e2, block:0xf2f7f5,
    highlight:0xffefbf,on_highlight:0x172d29, keyword:0x6547a1, number:0xa23e1e, font_size:14.,radius:8.,
})};}
pub fn set_preview_style(style: PreviewStyle) {
    STYLE.set(style)
}
fn theme() -> PreviewStyle {
    STYLE.get()
}
fn size_pt(delta: f32) -> gpui_kit::Pixels {
    px((theme().font_size + delta).max(11.))
}

fn styled(rich: Rich) -> StyledText {
    let mut text = String::new();
    let mut highlights = Vec::new();
    let mut fonts = Vec::new();
    for (style, span) in rich.0 {
        if span.is_empty() {
            continue;
        }
        let start = text.len();
        if style & (SUP | SUB) != 0 {
            let sup = style & SUP != 0;
            let symbols = if sup {
                "⁰¹²³⁴⁵⁶⁷⁸⁹⁺⁻⁼⁽⁾"
            } else {
                "₀₁₂₃₄₅₆₇₈₉₊₋₌₍₎"
            };
            if let Some(script) = span
                .chars()
                .map(|c| {
                    "0123456789+-=()"
                        .find(c)
                        .and_then(|i| symbols.chars().nth(i))
                })
                .collect::<Option<String>>()
            {
                text.push_str(&script)
            } else {
                text.push_str(if sup { "^(" } else { "_(" });
                text.push_str(&span);
                text.push(')')
            }
        } else {
            text.push_str(&span);
        }
        if style == 0 {
            continue;
        }
        let range = start..text.len();
        let mut h = HighlightStyle::default();
        if style & BOLD != 0 {
            h.font_weight = Some(FontWeight::BOLD)
        }
        if style & ITALIC != 0 {
            h.font_style = Some(FontStyle::Italic)
        }
        if style & DELETE != 0 {
            h.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            })
        }
        if style & UNDERLINE != 0 {
            h.underline = Some(UnderlineStyle {
                thickness: px(1.),
                ..Default::default()
            })
        }
        if style & MARK != 0 {
            h.background_color = Some(rgb(theme().highlight).into())
        }
        if style & CODE != 0 {
            h.background_color = Some(rgb(theme().block).into());
            fonts.push((range.clone(), "Consolas".into()));
        } else if style & FORMULA != 0 {
            fonts.push((range.clone(), "Cambria Math".into()));
        }
        h.color = match style {
            s if s & MARK != 0 => Some(theme().on_highlight),
            s if s & KEYWORD != 0 => Some(theme().keyword),
            s if s & NUMBER != 0 => Some(theme().number),
            s if s & COMMENT != 0 => Some(theme().muted),
            s if s & (STRING | LINK | CODE) != 0 => Some(theme().accent),
            _ => None,
        }
        .map(|c| rgb(c).into());
        highlights.push((range, h));
    }
    StyledText::new(text)
        .with_highlights(highlights)
        .with_font_family_overrides(fonts)
}
fn column() -> Div {
    div().flex().flex_col().w_full().min_w_0().flex_none()
}

fn table(align: Vec<Alignment>, rows: Vec<Vec<Rich>>) -> Div {
    let mut table = column()
        .rounded(px(theme().radius))
        .border_1()
        .border_color(rgb(theme().border))
        .overflow_hidden();
    for (i, cells) in rows.into_iter().enumerate() {
        let mut row = div().flex().w_full().flex_none();
        row = if i == 0 {
            row.bg(rgb(theme().block)).font_weight(FontWeight::BOLD)
        } else {
            row.border_t_1().border_color(rgb(theme().border))
        };
        for (j, content) in cells.into_iter().enumerate() {
            let mut cell = div()
                .flex_1()
                .min_w_0()
                .px_3()
                .py_2()
                .child(styled(content));
            if j != 0 {
                cell = cell.border_l_1().border_color(rgb(theme().border))
            }
            row = row.child(match align.get(j) {
                Some(Alignment::Center) => cell.text_center(),
                Some(Alignment::Right) => cell.text_right(),
                _ => cell,
            });
        }
        table = table.child(row)
    }
    table
}

fn render_block(index: usize, block: Block) -> Div {
    let mut row = column();
    if block.quote {
        row = row
            .bg(rgb(theme().block))
            .border_l_2()
            .border_color(rgb(theme().accent))
            .pl_3()
            .py_2();
    }
    match block.kind {
        Kind::Rule => row.h(px(1.)).my_2().bg(rgb(theme().border)),
        Kind::Table(align, rows) => row.child(table(align, rows)),
        Kind::Heading(level) => {
            let size = [27., 23., 20., 18., 16., 15.][usize::from(level - 1)];
            if level <= 2 {
                row = row.border_b_1().border_color(rgb(theme().border)).pb_2()
            }
            if index != 0 {
                row = row.mt_3()
            }
            row.font_weight(FontWeight::BOLD)
                .text_size(size_pt(size - 14.))
                .line_height(size_pt(size - 4.))
                .child(styled(block.body))
        }
        Kind::Text => row.child(styled(block.body)),
        kind => {
            let formula = matches!(kind, Kind::Math);
            let diagram = matches!(kind, Kind::Diagram);
            let mut panel = row
                .bg(rgb(theme().block))
                .rounded(px(theme().radius))
                .p_3()
                .gap_2();
            if let Kind::Code(lang) = kind {
                if !lang.is_empty() {
                    let name = &lang[..lang.floor_char_boundary(64)];
                    let name = if lang == "mermaid" {
                        "Mermaid · 源码"
                    } else {
                        name
                    };
                    panel = panel.child(
                        div()
                            .text_size(size_pt(-2.))
                            .text_color(rgb(theme().muted))
                            .child(name.to_owned()),
                    );
                }
            }
            let mut line = div()
                .id(("markdown-pre", index))
                .w_full()
                .min_w_0()
                .overflow_x_scroll()
                .whitespace_nowrap()
                .font_family("Consolas")
                .text_size(size_pt(0.));
            if formula {
                line = line
                    .text_size(size_pt(6.))
                    .text_center()
                    .line_height(size_pt(14.))
            }
            if diagram {
                line = line
                    .text_color(rgb(theme().accent))
                    .line_height(size_pt(2.))
            }
            panel.child(line.child(styled(block.body)))
        }
    }
}

/// Build the preview body. Embed in a vertical scroll container supplied by the caller.
pub fn render_preview(text: &str) -> AnyElement {
    let blocks = preview(text);
    let mut page = column()
        .gap_3()
        .text_color(rgb(theme().text))
        .text_size(size_pt(1.))
        .line_height(size_pt(11.));
    if blocks.is_empty() {
        page = page
            .text_color(rgb(theme().muted))
            .child("在编辑区输入 Markdown 后，这里会显示预览。")
    }
    page.children(
        blocks
            .into_iter()
            .enumerate()
            .map(|(i, b)| render_block(i, b)),
    )
    .into_any_element()
}
