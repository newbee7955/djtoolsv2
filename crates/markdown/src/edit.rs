use std::ops::Range;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Heading(u8),
    Bold,
    Italic,
    Strike,
    InlineCode,
    CodeBlock,
    Quote,
    Bullet,
    Ordered,
    Task,
    Link,
    Image,
    Table,
    Rule,
    Math,
    MathBlock,
    Mermaid,
    RowAbove,
    RowBelow,
    DeleteRow,
    ColumnLeft,
    ColumnRight,
    DeleteColumn,
    Indent,
    Outdent,
    InsertBefore,
    InsertAfter,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit {
    pub text: String,
    pub selection: Range<usize>,
}
use Command::*;

fn changed(text: &str, range: Range<usize>, value: &str, focus: Range<usize>) -> Edit {
    let selection = range.start + focus.start..range.start + focus.end;
    let mut text = text.to_owned();
    text.replace_range(range, value);
    Edit { text, selection }
}

// Use the document's first newline as the default for insertions.
fn newline(text: &str) -> &'static str {
    if text
        .split_once('\n')
        .is_some_and(|(s, _)| s.ends_with('\r'))
    {
        "\r\n"
    } else {
        "\n"
    }
}

/// Formatting returns the replacement buffer and a selection in that buffer.
/// No-op if a destructive table operation has no unambiguous target.
pub fn edit(text: &str, selection: Range<usize>, command: Command) -> Edit {
    let a = text.floor_char_boundary(selection.start);
    let b = text.floor_char_boundary(selection.end);
    let selection = a.min(b)..a.max(b);
    let selected = &text[selection.clone()];
    let nl = newline(text);
    match command {
        RowAbove | RowBelow | DeleteRow | ColumnLeft | ColumnRight | DeleteColumn => {
            return table_edit(text, selection.start, command).unwrap_or_else(|| Edit {
                text: text.into(),
                selection,
            });
        }
        Heading(_) | Quote | Bullet | Ordered | Task | Indent | Outdent | InsertAfter
        | InsertBefore => return line_edit(text, selection, command),
        _ => {}
    }
    let mut line_break = String::new();
    let mut after = String::new();
    if matches!(command, CodeBlock | Table | Rule | MathBlock | Mermaid) {
        let before = &text[..selection.start];
        let rest = &text[selection.end..];
        if !before.is_empty() && !before.ends_with('\n') {
            line_break.push_str(nl)
        }
        if !rest.is_empty() && !rest.starts_with(['\n', '\r']) {
            after.push_str(nl)
        }
        if matches!(command, Table | Rule | MathBlock) {
            if !before.is_empty() {
                line_break.push_str(nl)
            }
            if !rest.is_empty() {
                after.push_str(nl)
            }
        }
    }
    let ticks = || {
        selected
            .split(|c| c != '`')
            .map(str::len)
            .max()
            .unwrap_or(0)
            + 1
    };
    let delimiter;
    let end;
    let (left, placeholder, right) = match command {
        Bold => ("**", "粗体", "**"),
        Italic => ("*", "斜体", "*"),
        Strike => ("~~", "删除线", "~~"),
        Math => ("$", "x^2", "$"),
        Link => ("[", "链接文字", "](https://)"),
        Image => ("![", "图片说明", "](./image.png)"),
        InlineCode => {
            let fence = "`".repeat(ticks());
            let space = if selected.starts_with('`') || selected.ends_with('`') {
                " "
            } else {
                ""
            };
            delimiter = format!("{fence}{space}");
            end = format!("{space}{fence}");
            (delimiter.as_str(), "代码", end.as_str())
        }
        Mermaid | CodeBlock | MathBlock => {
            let (fence, lang, body) = match command {
                Mermaid => (
                    "`".repeat(ticks().max(3)),
                    "mermaid",
                    "flowchart LR\n    A[开始] --> B[完成]",
                ),
                MathBlock => ("$$".into(), "", "E=mc^2"),
                _ => ("`".repeat(ticks().max(3)), "", "代码"),
            };
            delimiter = format!("{fence}{lang}{nl}");
            end = format!("{nl}{fence}");
            (delimiter.as_str(), body, end.as_str())
        }
        Table => {
            end = format!(" | 列2 | 列3 |{nl}| --- | --- | --- |{nl}|  |  |  |{nl}|  |  |  |");
            ("| ", "列1", end.as_str())
        }
        Rule => ("", "", "---"),
        _ => unreachable!(),
    };
    // **strong** has no italic marker. ***strong emphasis*** has both.
    let can_unwrap = if command == Italic {
        let before = text[..selection.start]
            .bytes()
            .rev()
            .take_while(|b| *b == b'*')
            .count();
        let after = text[selection.end..]
            .bytes()
            .take_while(|b| *b == b'*')
            .count();
        before.min(after) % 2 == 1
    } else {
        true
    };
    if can_unwrap
        && left == right
        && text[..selection.start].ends_with(left)
        && text[selection.end..].starts_with(right)
    {
        return changed(
            text,
            selection.start - left.len()..selection.end + right.len(),
            selected,
            0..selected.len(),
        );
    }
    let middle = if selected.is_empty() {
        placeholder.replace('\n', nl)
    } else if command == Table {
        selected
            .replace('|', "\\|")
            .replace("\r\n", "<br>")
            .replace('\n', "<br>")
    } else {
        selected.into()
    };
    if command == Rule && !middle.is_empty() {
        line_break.push_str("---");
        line_break.push_str(nl);
    }
    let suffix = if command == Rule && !middle.is_empty() {
        ""
    } else {
        right
    };
    let focus = line_break.len() + left.len();
    let value = format!("{line_break}{left}{middle}{suffix}{after}");
    changed(text, selection, &value, focus..focus + middle.len())
}

fn line_edit(text: &str, selection: Range<usize>, command: Command) -> Edit {
    let start = text[..selection.start].rfind('\n').map_or(0, |n| n + 1);
    let last = if !selection.is_empty() && text[..selection.end].ends_with('\n') {
        selection.end - 1
    } else {
        selection.end
    };
    let end = text[last..].find('\n').map_or(text.len(), |n| last + n);
    let end = if end > start && text[..end].ends_with('\r') {
        end - 1
    } else {
        end
    };
    if command == InsertBefore {
        return changed(text, start..start, newline(text), 0..0);
    }
    if command == InsertAfter {
        let nl = newline(text);
        return changed(text, end..end, nl, nl.len()..nl.len());
    }
    let mut output = String::new();
    for (i, line) in text[start..end].split('\n').enumerate() {
        if i > 0 {
            output.push('\n')
        }
        let body = line.trim_start_matches([' ', '\t']);
        let indent = &line[..line.len() - body.len()];
        if command == Outdent {
            output.push_str(
                line.strip_prefix("  ")
                    .or_else(|| line.strip_prefix([' ', '\t']))
                    .unwrap_or(line),
            );
            continue;
        }
        output.push_str(indent);
        let (prefix, old) = match command {
            Heading(level) => {
                let count = body.bytes().take_while(|&b| b == b'#').count();
                let old = if count <= 6 && body[count..].starts_with(' ') && count > 0 {
                    count + 1
                } else {
                    0
                };
                let level = usize::from(level.clamp(1, 6));
                (
                    if old == level + 1 {
                        String::new()
                    } else {
                        format!("{} ", "#".repeat(level))
                    },
                    old,
                )
            }
            Task => {
                if body.starts_with("- [ ] ") {
                    ("- [x] ".into(), 6)
                } else if body.starts_with("- [x] ") || body.starts_with("- [X] ") {
                    ("- [ ] ".into(), 6)
                } else {
                    ("- [ ] ".into(), if body.starts_with("- ") { 2 } else { 0 })
                }
            }
            Indent => ("  ".into(), 0),
            _ => {
                let prefix = match command {
                    Ordered => format!("{}. ", i + 1),
                    Bullet => "- ".into(),
                    _ => "> ".into(),
                };
                if body.starts_with(&prefix) {
                    (String::new(), prefix.len())
                } else {
                    (prefix, 0)
                }
            }
        };
        output.push_str(&prefix);
        output.push_str(&body[old..]);
    }
    changed(text, start..end, &output, 0..output.len())
}

/// Literal, case-sensitive forward search. Wraps once. Empty queries never match.
pub fn find_next(text: &str, query: &str, from: usize) -> Option<Range<usize>> {
    if query.is_empty() {
        return None;
    }
    let from = text.ceil_char_boundary(from);
    let start = text[from..]
        .find(query)
        .map(|i| from + i)
        .or_else(|| text.find(query))?;
    Some(start..start + query.len())
}

/// Returns the replacement text and count. Refuse expansion beyond 32 MiB.
pub fn replace_all(text: &str, query: &str, replacement: &str) -> (String, usize) {
    let count = if query.is_empty() {
        0
    } else {
        text.matches(query).count()
    };
    if count == 0
        || replacement
            .len()
            .saturating_sub(query.len())
            .saturating_mul(count)
            .saturating_add(text.len())
            > 32 * 1024 * 1024
    {
        return (text.into(), 0);
    }
    (text.replace(query, replacement), count)
}

fn table_edit(source: &str, caret: usize, command: Command) -> Option<Edit> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    // Locate an actual GFM table, so examples inside fenced code cannot be edited.
    let span = Parser::new_ext(source, Options::ENABLE_TABLES)
        .into_offset_iter()
        .find_map(|(event, span)| match event {
            Event::Start(Tag::Table(_))
                if span.contains(&caret) || caret == span.end && caret == source.len() =>
            {
                Some(span)
            }
            _ => None,
        })?;
    let raw = source[span.clone()].trim_end_matches(['\r', '\n']);
    if raw.len() > 512 * 1024 || caret > span.start + raw.len() {
        return None;
    }
    let mut rows = Vec::new();
    let mut line_start = span.start;
    let mut target = None;
    for (i, line) in raw.lines().enumerate() {
        let mut cells = Vec::new();
        let mut escape = false;
        let mut left = 0;
        let mut column = 0;
        for (index, c) in line.char_indices() {
            if c == '|' && !escape {
                if left != 0 || !line[..index].trim().is_empty() {
                    cells.push(line[left..index].trim());
                    if caret > line_start + index {
                        column = cells.len()
                    }
                }
                left = index + 1;
            }
            escape = !escape && c == '\\';
        }
        if !line[left..].trim().is_empty() {
            cells.push(line[left..].trim())
        }
        if cells.is_empty()
            || cells.len() > 256
            || rows
                .first()
                .is_some_and(|r: &Vec<&str>| r.len() != cells.len())
        {
            return None;
        }
        if (line_start..=line_start + line.len()).contains(&caret) {
            target = Some((i, column.min(cells.len() - 1)))
        }
        rows.push(cells);
        line_start += line.len()
            + if source[line_start + line.len()..].starts_with("\r\n") {
                2
            } else {
                1
            };
    }
    let (mut row, mut col) = target?;
    let width = rows.first()?.len();
    if rows.len() < 2
        || !rows[1]
            .iter()
            .all(|cell| cell.trim_matches(':').chars().all(|c| c == '-'))
    {
        return None;
    }
    match command {
        RowAbove | RowBelow => {
            row = (row + usize::from(command == RowBelow)).max(2);
            rows.insert(row, vec![""; width]);
        }
        DeleteRow if row >= 2 => {
            rows.remove(row);
            row = row.min(rows.len() - 1);
        }
        ColumnLeft | ColumnRight => {
            col += usize::from(command == ColumnRight);
            for (i, cells) in rows.iter_mut().enumerate() {
                cells.insert(col, if i == 1 { "---" } else { "" })
            }
        }
        DeleteColumn if width > 1 => {
            for cells in &mut rows {
                cells.remove(col);
            }
            col = col.min(width - 2);
        }
        _ => return None,
    }
    let mut output = String::new();
    let mut focus = 0..0;
    let nl = newline(raw);
    for (i, cells) in rows.iter().enumerate() {
        if i != 0 {
            output.push_str(nl)
        }
        output.push('|');
        for (j, cell) in cells.iter().enumerate() {
            output.push(' ');
            if row == i && col == j {
                focus = output.len()..output.len() + cell.len()
            }
            output.push_str(cell);
            output.push_str(" |");
        }
    }
    Some(changed(
        source,
        span.start..span.start + raw.len(),
        &output,
        focus,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wraps_and_unwraps_non_ascii_text() {
        let before = "🍀豆角！";
        let first = edit(before, 4..10, Bold);
        assert_eq!(first.text, "🍀**豆角**！");
        assert_eq!(&first.text[first.selection.clone()], "豆角");
        let undo = edit(&first.text, first.selection, Bold);
        assert_eq!(
            undo,
            Edit {
                text: before.into(),
                selection: 4..10
            }
        );
        let inline = edit("a`b", 0..3, InlineCode);
        assert_eq!(inline.text, "``a`b``");
    }

    #[test]
    fn clamps_invalid_selection_and_keeps_only_placeholder_selected() {
        let result = edit("🍀", 2..2, Link);
        assert!(result.text.ends_with("🍀"));
        assert_eq!(&result.text[result.selection], "链接文字");
        let result = edit("ok", usize::MAX..usize::MAX, Italic);
        assert_eq!(result.text, "ok*斜体*");
        assert_eq!(&result.text[result.selection], "斜体");
    }

    #[test]
    fn toggles_whole_lines_without_changing_newline_style_or_following_line() {
        let source = "甲\r\n乙\r\n丙";
        let result = edit(source, 0..10, Ordered);
        assert_eq!(result.text, "1. 甲\r\n2. 乙\r\n丙");
        assert_eq!(edit(&result.text, result.selection, Ordered).text, source);
        assert_eq!(edit("## 原标题", 5..5, Heading(3)).text, "### 原标题");
        assert_eq!(edit("## 原标题", 5..5, Heading(2)).text, "原标题");
        assert_eq!(edit("- [ ] 完成", 0..0, Task).text, "- [x] 完成");
        assert_eq!(edit("- [x] 完成", 0..0, Task).text, "- [ ] 完成");
    }

    #[test]
    fn toolbar_indents_and_opens_lines_preserving_crlf() {
        let src = "- 甲\r\n- 乙";
        let indent = edit(src, 0..src.len(), Indent);
        assert_eq!(indent.text, "  - 甲\r\n  - 乙");
        assert_eq!(edit(&indent.text, indent.selection, Outdent).text, src);
        assert_eq!(edit(src, 0..0, InsertBefore).text, format!("\r\n{src}"));
        let result = edit(src, 0..0, InsertAfter);
        assert_eq!(result.text, "- 甲\r\n\r\n- 乙");
        assert_eq!(result.selection, 7..7);
    }

    #[test]
    fn block_commands_keep_selection_and_avoid_fence_collisions() {
        let src = "a\r\n```\r\nb";
        let result = edit(src, 3..6, CodeBlock);
        assert!(result.text.contains("````\r\n```\r\n````"));
        assert_eq!(&result.text[result.selection], "```");
        let result = edit("文", 0..3, Table);
        assert!(result.text.contains("文"));
        assert!(result.text.contains("| --- |"));
    }

    #[test]
    fn table_edits_preserve_escaped_pipes_alignment_and_preceding_rows() {
        let source = "引言\n\n| 甲 | 乙 |\n| :--- | ---: |\n| a\\|b | 值 |\n\n结束";
        let at = source.find('值').unwrap();
        let result = edit(source, at..at, ColumnLeft);
        assert_eq!(
            result.text,
            "引言\n\n| 甲 |  | 乙 |\n| :--- | --- | ---: |\n| a\\|b |  | 值 |\n\n结束"
        );
        let result = edit(source, at..at, DeleteColumn);
        assert_eq!(result.text, "引言\n\n| 甲 |\n| :--- |\n| a\\|b |\n\n结束");
        let result = edit(source, at..at, RowBelow);
        assert!(result.text.ends_with("|  |  |\n\n结束"));
        assert_eq!(edit(source, 0..0, DeleteRow).text, source);
        let fenced = "```\n| 表 |\n| --- |\n| 甲 |\n```";
        let at = fenced.find('甲').unwrap();
        assert_eq!(edit(fenced, at..at, DeleteRow).text, fenced);
    }

    #[test]
    fn toggling_italic_preserves_bold() {
        let result = edit("**中文**", 2..8, Italic);
        assert_eq!(result.text, "***中文***");
        assert_eq!(
            edit(&result.text, result.selection, Italic).text,
            "**中文**"
        );
    }
    #[test]
    fn insertion_checks_all_utf8_offsets() {
        let text = "🍀\r\n中\n";
        for command in [
            Heading(6),
            Bold,
            Italic,
            Strike,
            InlineCode,
            CodeBlock,
            Quote,
            Bullet,
            Ordered,
            Task,
            Link,
            Image,
            Table,
            Rule,
            Math,
            MathBlock,
            Mermaid,
            RowAbove,
            RowBelow,
            DeleteRow,
            ColumnLeft,
            ColumnRight,
            DeleteColumn,
            Indent,
            Outdent,
            InsertBefore,
            InsertAfter,
        ] {
            for a in 0..=text.len() + 1 {
                for b in 0..=text.len() + 1 {
                    let result = edit(text, a..b, command);
                    assert!(
                        result.text.get(result.selection).is_some(),
                        "{command:?} at {a}..{b}"
                    );
                }
            }
        }
    }
    #[test]
    fn literal_find_wraps_and_replacement_is_bounded() {
        assert_eq!(find_next("豆🍀豆", "豆", 1), Some(7..10));
        assert_eq!(find_next("豆🍀豆", "豆", 10), Some(0..3));
        assert_eq!(find_next("豆", "", 0), None);
        assert_eq!(replace_all("aaa", "aa", "$1"), ("$1a".into(), 1));
        assert_eq!(replace_all("aa", "", "xx"), ("aa".into(), 0));
        assert_eq!(
            replace_all(&"a".repeat(65536), "a", &"b".repeat(65536)).1,
            0
        );
    }
}
