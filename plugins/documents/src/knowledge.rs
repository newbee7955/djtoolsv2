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
fn main() {
    let _ = dj_plugin_sdk::serve(
        "knowledge-base",
        "2.0.1",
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
