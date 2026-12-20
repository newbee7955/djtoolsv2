use crate::model::*;
use html_escape::encode_text;
use std::fmt::Write;

fn rich(out: &mut String, rich: &Rich, pre: bool) {
    let tags = [
        (BOLD, "strong", "strong"),
        (ITALIC, "em", "em"),
        (DELETE, "del", "del"),
        (CODE, "code", "code"),
        (LINK, "span class=\"link\"", "span"),
        (FORMULA, "span class=\"math\"", "span"),
        (MARK, "mark", "mark"),
        (KEYWORD, "span class=\"keyword\"", "span"),
        (STRING, "span class=\"string\"", "span"),
        (NUMBER, "span class=\"number\"", "span"),
        (COMMENT, "span class=\"comment\"", "span"),
        (UNDERLINE, "u", "u"),
        (SUP, "sup", "sup"),
        (SUB, "sub", "sub"),
    ];
    for (style, text) in &rich.0 {
        // Only model-generated numeric identifiers can become local anchors.
        if style & (NOTE_REF | NOTE_DEF) != 0 {
            if let Ok(id) = text.trim().trim_matches(['[', ']']).parse::<usize>() {
                if style & NOTE_REF != 0 {
                    let _ = write!(out, r##"<sup><a href="#note-{id}">[{id}]</a></sup>"##);
                } else {
                    let _ = write!(out, r#"<strong id="note-{id}">[{id}]</strong> "#);
                }
                continue;
            }
        }
        for (mask, open, _) in tags {
            if style & mask != 0 {
                let _ = write!(out, "<{open}>");
            }
        }
        let escaped = encode_text(text);
        if pre {
            out.push_str(&escaped)
        } else {
            out.push_str(&escaped.replace('\n', "<br>"))
        }
        for (mask, _, close) in tags.iter().rev() {
            if style & mask != 0 {
                let _ = write!(out, "</{close}>");
            }
        }
    }
}

/// Produce a self-contained UTF-8 document. All user text is escaped, including
/// fenced code and outputs of math/diagram converters. No external assets or JS.
pub fn export_html(text: &str) -> String {
    let mut html = String::from(
        r#"<!doctype html>
<html lang="zh-CN"><head><meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Markdown</title><style>
body{max-width:50em;margin:2em auto;padding:0 1em;font:16px/1.75 system-ui,sans-serif;color:#172d29;overflow-wrap:anywhere}
h1,h2{line-height:1.4;border-bottom:1px solid #dde6e2;padding-bottom:.3em}
blockquote{margin:1em 0;border-left:3px solid #147855;padding:.1em 1em;background:#f3faf6}
pre,code{background:#f1f6f4;font-family:Consolas,monospace;border-radius:.3em}
code{padding:.1em .3em}pre{padding:1em;overflow:auto;line-height:1.35}
table{border-collapse:collapse;width:100%}th,td{padding:.5em .8em;border:1px solid #dde6e2}th{background:#e4f4ea}
.link,.string{color:#147855}.keyword{color:#6547a1}.number{color:#a23e1e}.comment{color:#61736e}
.math{font-family:"Cambria Math",serif}pre.math{font-size:1.25em;text-align:center}
</style></head><body>"#,
    );
    for block in parse(text, false) {
        if block.quote {
            html.push_str("<blockquote>")
        }
        match block.kind {
            Kind::Rule => html.push_str("<hr>"),
            Kind::Table(align, rows) => {
                html.push_str("<table>");
                for (i, row) in rows.iter().enumerate() {
                    let tag = if i == 0 { "th" } else { "td" };
                    html.push_str("<tr>");
                    for (j, cell) in row.iter().enumerate() {
                        use pulldown_cmark::Alignment;
                        let side = match align.get(j) {
                            Some(Alignment::Right) => "right",
                            Some(Alignment::Center) => "center",
                            _ => "left",
                        };
                        let _ = write!(html, "<{tag} style=\"text-align:{side}\">");
                        rich(&mut html, cell, false);
                        let _ = write!(html, "</{tag}>");
                    }
                    html.push_str("</tr>");
                }
                html.push_str("</table>");
            }
            kind => {
                let tag = match &kind {
                    Kind::Heading(n) => format!("h{n}"),
                    Kind::Text => "p".into(),
                    _ => "pre".into(),
                };
                let attrs = match kind {
                    Kind::Math => " class=\"math\"".to_owned(),
                    Kind::Code(label) => format!(
                        " title=\"{}\"",
                        html_escape::encode_double_quoted_attribute(&label)
                    ),
                    _ => String::new(),
                };
                let _ = write!(html, "<{tag}{attrs}>");
                rich(&mut html, &block.body, tag == "pre");
                let _ = write!(html, "</{tag}>");
            }
        }
        if block.quote {
            html.push_str("</blockquote>")
        }
        html.push('\n')
    }
    html.push_str("</body></html>");
    html
}
