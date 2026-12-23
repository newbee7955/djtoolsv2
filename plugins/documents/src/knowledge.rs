//! Bounded text extraction inside the worker. No system paths, remote content or macros.
use serde_json::Value;
use std::io::{Cursor, Read};
const MAX: usize = 512 * 1024;
type Output = Result<String, String>;
fn cap(s: String) -> Output {
    if s.len() > MAX {
        return Err("提取的文本超过 512 KiB，请分片导入".into());
    }
    if s.trim().is_empty() {
        return Err("未找到可提取的文字".into());
    }
    Ok(s)
}
fn xml(b: &[u8]) -> Output {
    use quick_xml::{events::Event, Reader};
    let mut r = Reader::from_reader(b);
    let mut text = String::new();
    let mut inside = false;
    loop {
        match r.read_event().map_err(|_| "文档 XML 无效")? {
            Event::Start(t) => {
                inside = t.local_name().as_ref() == b"t";
            }
            Event::End(t) => {
                inside = false;
                match t.local_name().as_ref() {
                    b"p" | b"tr" => text.push('\n'),
                    b"tc" => text.push('\t'),
                    _ => {}
                }
            }
            Event::Text(t) if inside => text.push_str(&t.decode().map_err(|_| "文字编码无效")?),
            Event::GeneralRef(t) if inside => {
                let name = t.decode().map_err(|_| "引用无效")?;
                text.push_str(
                    &quick_xml::escape::unescape(&format!("&{name};"))
                        .map_err(|_| "XML 实体无效")?,
                )
            }
            Event::Empty(t) if matches!(t.local_name().as_ref(), b"br" | b"tab") => text.push(' '),
            Event::DocType(_) => return Err("不能处理自定义 XML 声明".into()),
            Event::Eof => break,
            _ => {}
        }
        if text.len() > MAX {
            return Err("文档文本过长".into());
        }
    }
    Ok(text)
}
fn office(kind: &str, b: &[u8]) -> Output {
    let mut archive = zip::ZipArchive::new(Cursor::new(b)).map_err(|_| "压缩文档已损坏")?;
    if archive.len() > 4096 {
        return Err("条目过多".into());
    }
    let mut files = archive
        .file_names()
        .filter_map(|f| {
            if kind == "docx" && f == "word/document.xml" {
                Some((1, f.to_string()))
            } else if kind == "pptx" {
                Some((
                    f.strip_prefix("ppt/slides/slide")?
                        .strip_suffix(".xml")?
                        .parse::<usize>()
                        .ok()?,
                    f.into(),
                ))
            } else {
                None
            }
        })
        .collect::<Vec<_>>();
    files.sort();
    let mut out = String::new();
    let mut left = 24usize << 20;
    for (i, path) in files {
        let mut bytes = Vec::new();
        archive
            .by_name(&path)
            .map_err(|_| "无法打开文档")?
            .take(left as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| "无法读取内容")?;
        left = left.checked_sub(bytes.len()).ok_or("解压后超过 24 MiB")?;
        if kind == "pptx" {
            out.push_str(&format!("\n## 第 {i} 页\n"))
        }
        out.push_str(&xml(&bytes)?);
        if out.len() > MAX {
            return Err("内容过长".into());
        }
    }
    cap(out)
}
fn sheet(b: &[u8]) -> Output {
    use calamine::Reader;
    let mut x = calamine::open_workbook_auto_from_rs(Cursor::new(b)).map_err(|_| "无法打开表格")?;
    let mut out = String::new();
    for name in x.sheet_names() {
        out.push_str(&format!("## {name}\n"));
        let cells = x.worksheet_range(&name).map_err(|_| "读取工作表失败")?;
        for row in cells.rows() {
            for c in row {
                out.push_str(&c.to_string());
                out.push('\t');
                if out.len() > MAX {
                    return Err("表格过大".into());
                }
            }
            out.push('\n')
        }
    }
    cap(out)
}
fn html(input: &str) -> String {
    use html5gum::{Token, Tokenizer};
    let mut text = String::new();
    let mut skip = false;
    for t in Tokenizer::new(input).flatten() {
        match t {
            Token::StartTag(t)
                if matches!(&t.name[..], b"script" | b"style" | b"noscript" | b"head") =>
            {
                skip = true
            }
            Token::EndTag(t)
                if matches!(&t.name[..], b"script" | b"style" | b"noscript" | b"head") =>
            {
                skip = false
            }
            Token::StartTag(t)
                if !skip
                    && matches!(
                        &t.name[..],
                        b"br" | b"div" | b"p" | b"li" | b"td" | b"tr" | b"h1" | b"h2" | b"h3"
                    ) =>
            {
                text.push('\n')
            }
            Token::String(t) if !skip => text.push_str(&String::from_utf8_lossy(&t)),
            _ => {}
        }
    }
    text
}
fn conversation(node: &Value, out: &mut String, depth: usize) {
    if depth > 12 || out.len() > MAX {
        return;
    }
    if let Some(a) = node.as_array() {
        for v in a {
            conversation(v, out, depth + 1)
        }
        return;
    }
    let role = node["role"]
        .as_str()
        .or_else(|| node["author"]["role"].as_str());
    if let Some(role) = role {
        if !matches!(role, "user" | "assistant" | "human") {
            return;
        }
        let content = &node["content"];
        let chunks = content.as_array().or_else(|| content["parts"].as_array());
        let text = if let Some(parts) = chunks {
            parts
                .iter()
                .filter_map(|v| v.as_str().or_else(|| v["text"].as_str()))
                .collect::<Vec<_>>()
                .join("\n")
        } else {
            content.as_str().unwrap_or_default().into()
        };
        if !text.trim().is_empty() {
            out.push_str(if role == "assistant" {
                "\n\n### 助手\n"
            } else {
                "\n\n### 用户\n"
            });
            out.push_str(&text)
        }
        return;
    }
    for key in ["messages", "message", "payload", "conversations"] {
        if let Some(v) = node.get(key) {
            conversation(v, out, depth + 1)
        }
    }
    if let Some(map) = node["mapping"].as_object() {
        let mut order: Vec<_> = map.values().collect();
        order.sort_by_key(|v| v["message"]["create_time"].as_f64().unwrap_or_default() as u64);
        for v in order {
            conversation(v, out, depth + 1)
        }
    }
}
fn extract(kind: &str, b: &[u8]) -> Output {
    let s = match kind {
        "pdf" => pdf_extract::extract_text_from_mem(b).map_err(|_| "PDF 不可读取或已加密")?,
        "docx" | "pptx" => return office(kind, b),
        "xlsx" | "xls" | "ods" => return sheet(b),
        "html" | "htm" => html(std::str::from_utf8(b).map_err(|_| "请提供 UTF-8 HTML")?),
        "json" | "jsonl" => {
            let mut out = String::new();
            for v in serde_json::Deserializer::from_slice(b).into_iter::<Value>() {
                conversation(&v.map_err(|_| "JSON 无效")?, &mut out, 0);
            }
            if out.is_empty() {
                return Err("未找到会话消息。普通 JSON 请在编辑器中选择要收录的文本".into());
            }
            out
        }
        "md" | "markdown" | "txt" | "csv" | "tsv" | "rst" | "yaml" | "yml" | "log" => {
            if b.contains(&0) {
                return Err("不支持二进制文件".into());
            }
            if let Ok(t) = std::str::from_utf8(b) {
                t.trim_start_matches('\u{feff}').into()
            } else {
                let (s, _, bad) = encoding_rs::GBK.decode(b);
                if bad {
                    return Err("无法识别文本编码".into());
                }
                s.into_owned()
            }
        }
        _ => return Err("暂不支持该格式".into()),
    };
    cap(s)
}
type Group = (usize, usize, String);
fn sheet_groups(
    name: &str,
    cells: &calamine::Range<calamine::Data>,
    text: &mut String,
    groups: &mut Vec<Group>,
) -> Result<(), String> {
    let first = cells.start().map_or(0, |(first, _)| first);
    let name = name.replace("\r\n", "\n");
    let mut start = text.len();
    text.push_str(&format!("## {name}\n"));
    let mut count = text[start..].chars().count();
    let mut row_start = first as usize + 1;
    let mut last = row_start;
    let label = |a, b| {
        if a == b {
            format!("{name} · 第 {a} 行")
        } else {
            format!("{name} · 第 {a}–{b} 行")
        }
    };
    let mut any = false;
    for (i, row) in cells.rows().enumerate() {
        let n = first as usize + i + 1;
        let mut line = String::new();
        for c in row {
            line.push_str(&c.to_string().replace("\r\n", "\n"));
            line.push('\t');
            if line.len() + text.len() > MAX {
                return Err("表格过大".into());
            }
        }
        if line.trim().is_empty() {
            text.push_str(&line);
            text.push('\n');
            if text.len() > MAX {
                return Err("表格过大".into());
            }
            count += line.len() + 1;
            continue;
        }
        line.push('\n');
        let len = line.chars().count();
        if any && (count + len > 600 || n > last + 1) {
            groups.push((start, text.len(), label(row_start, last)));
            start = text.len();
            row_start = n;
            count = 0;
        }
        if !any {
            row_start = n;
        }
        any = true;
        text.push_str(&line);
        count += len;
        last = n;
    }
    if any {
        groups.push((start, text.len(), label(row_start, last)));
    } else {
        groups.push((start, text.len(), name));
    }
    Ok(())
}
fn structured(kind: &str, b: &[u8]) -> Output {
    use calamine::Reader;
    let mut groups = Vec::new();
    let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| -> Output {
        if matches!(kind, "xlsx" | "xls" | "ods") {
            let mut x =
                calamine::open_workbook_auto_from_rs(Cursor::new(b)).map_err(|_| "无法打开表格")?;
            let mut text = String::new();
            for name in x.sheet_names() {
                let cells = x.worksheet_range(&name).map_err(|_| "读取工作表失败")?;
                sheet_groups(&name, &cells, &mut text, &mut groups)?;
            }
            cap(text)
        } else {
            extract(kind, b).map(|s| s.replace("\r\n", "\n"))
        }
    }))
    .unwrap_or_else(|_| Err("文件损坏，无法提取文字".into()));
    let output = match read {
        Ok(text) => serde_json::json!({"status":"text","text":text,"groups":groups}),
        Err(reason) => {
            let status = match reason.as_str() {
                "未找到可提取的文字" => "empty",
                "暂不支持该格式" | "不支持二进制文件" => "unsupported",
                "不能处理自定义 XML 声明" => "blocked",
                "文档文本过长"
                | "表格过大"
                | "内容过长"
                | "提取的文本超过 512 KiB，请分片导入"
                | "条目过多"
                | "解压后超过 24 MiB" => "limit",
                _ => "failed",
            };
            let reason = if status == "empty" && kind == "pdf" {
                "PDF 无可提取文字，请先进行 OCR".to_owned()
            } else {
                reason
            };
            serde_json::json!({"status":status,"reason":reason})
        }
    }
    .to_string();
    if output.len() > 768 << 10 {
        return Ok(
            serde_json::json!({"status":"limit","reason":"提取结果和位置超过传输上限，请分片导入"})
                .to_string(),
        );
    }
    Ok(output)
}
fn main() {
    let _ = dj_plugin_sdk::serve(
        "knowledge-base",
        "2.0.2",
        vec!["summarize".into(), "extract".into()],
        |action, s, _, _| {
            if action == "summarize" {
                Ok(s.split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
                    .chars()
                    .take(260)
                    .collect())
            } else {
                Err("请先选择资料".into())
            }
        },
        |ext, reader| {
            let mut b = Vec::new();
            reader.read_to_end(&mut b).map_err(|_| "传输中断")?;
            if let Some(kind) = ext.strip_prefix("k2:") {
                return structured(kind, &b);
            }
            std::panic::catch_unwind(|| extract(ext, &b))
                .unwrap_or_else(|_| Err("文件损坏，无法提取文字".into()))
        },
    );
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_human_and_assistant_messages() {
        let text=extract("json",br#"{"messages":[{"role":"system","content":"hidden"},{"role":"user","content":"prompt"},{"role":"assistant","content":"reply"}]}"#).unwrap();
        assert!(text.contains("prompt") && text.contains("reply") && !text.contains("hidden"));
    }
    #[test]
    fn sheets_preserve_legacy_whitespace() {
        let mut cells = calamine::Range::new((6, 0), (8, 0));
        cells.set_value((6, 0), calamine::Data::String("甲".into()));
        cells.set_value((8, 0), calamine::Data::String("乙".into()));
        let mut text = String::new();
        let mut groups = vec![];
        sheet_groups("工作", &cells, &mut text, &mut groups).unwrap();
        sheet_groups("空", &calamine::Range::empty(), &mut text, &mut groups).unwrap();
        assert_eq!(text, "## 工作\n甲\t\n\t\n乙\t\n## 空\n");
        assert_eq!(groups[0].2, "工作 · 第 7 行");
        assert_eq!(groups[1].2, "工作 · 第 9 行");
        assert_eq!(groups[2].1, text.len());
    }
    #[test]
    fn typed_status_and_row_numbers() {
        let parse = |kind: &str, bytes: &[u8]| {
            serde_json::from_str::<Value>(&structured(kind, bytes).unwrap()).unwrap()
        };
        assert_eq!(parse("txt", b"  ")["status"], "empty");
        assert_eq!(parse("docx", b"bad")["status"], "failed");
        assert_eq!(parse("xlsm", b"bad")["status"], "unsupported");
        assert_eq!(parse("txt", &vec![b'a'; MAX + 1])["status"], "limit");
        let mut text = String::new();
        let mut groups = Vec::new();
        let mut cells = calamine::Range::new((6, 2), (7, 2));
        cells.set_value((6, 2), calamine::Data::String("甲".repeat(402)));
        cells.set_value((7, 2), calamine::Data::String("乙".repeat(402)));
        sheet_groups("样表", &cells, &mut text, &mut groups).unwrap();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].2, "样表 · 第 7 行");
        assert_eq!(groups[1].2, "样表 · 第 8 行");
        assert!(text[groups[1].0..groups[1].1].starts_with('乙'));
    }
    #[test]
    fn no_scripts() {
        let s = extract(
            "html",
            b"<html><style>bad</style><p>hello &amp; ok</p><script>evil</script></html>",
        )
        .unwrap();
        assert_eq!(s.trim(), "hello & ok");
    }
    #[test]
    fn docx_and_xml_bounds() {
        assert_eq!(xml(b"<w:p><w:t>text</w:t></w:p>").unwrap().trim(), "text");
        assert!(extract("docx", b"bad").is_err());
    }
}
