use super::*;

#[test]
fn headings_have_utf8_offsets_and_ignore_code() {
    let src = "🍀\r\n\r\n# 标 **重**\r\n\r\n```md\r\n# 假\r\n```\r\n\r\n副标题\r\n---";
    let headings = outline(src);
    assert_eq!(headings.len(), 2);
    assert_eq!(
        headings[0],
        Heading {
            level: 1,
            offset: src.find('#').unwrap(),
            line: 3,
            title: "标 重".into()
        }
    );
    assert_eq!(
        headings[1],
        Heading {
            level: 2,
            offset: src.find('副').unwrap(),
            line: 9,
            title: "副标题".into()
        }
    );
}

#[test]
fn count_chinese_and_latin_words_and_trailing_line() {
    let s = stats("豆角 API_v2\nRust 2026\n");
    assert_eq!((s.words, s.minutes, s.lines, s.chars), (5, 1, 3, 20));
    assert_eq!(stats(&"甲".repeat(301)).minutes, 2);
}

#[test]
fn renders_native_and_export_semantics_from_one_model() {
    let source="# 标题\n\n> **粗*斜*** 和 ~~划掉~~ 与 `a<b`\n\n- [x] 完成\n- [ ] 待办\n\n| 左 | 右 |\n| :-- | --: |\n| A<br>B | <b>粗</b> |\n\n脚注[^1]\n\n[^1]: 备注";
    let html = export_html(source);
    for expected in [
        "<h1>标题</h1>",
        "<blockquote>",
        "<strong>",
        "<em>",
        "<del>划掉</del>",
        "<code>a&lt;b</code>",
        "☑",
        "☐",
        "<table>",
        "<th",
        "A<br>B",
        "<strong>粗</strong>",
        "备注",
    ] {
        assert!(html.contains(expected), "missing {expected:?} in {html}");
    }
}

#[test]
fn html_export_never_replays_untrusted_markup_or_fetches_resources() {
    let src = r#"<script>alert(1)</script>

<img src='https://spy' onerror='x'><iframe src='file:///secret'></iframe>
<a href='javascript:f()'>hello &amp; good</a>

[a](javascript:alert%281%29) ![图](https://spy/log) [文档](https://example.org/docs)

```html
</pre><img src=x>
```
"#;
    let html = export_html(src);
    for ban in [
        "<script",
        "<iframe",
        "<img",
        "onerror=",
        "href=\"javascript",
        "<svg",
        "<object",
        "file:///",
        "</pre><img",
    ] {
        assert!(!html.contains(ban), "found {ban} in {html}");
    }
    assert!(html.contains("Content-Security-Policy"));
    assert!(html.contains("default-src 'none'"));
    assert!(html.contains("hello &amp; good"));
    assert!(html.contains("图"));
    assert!(html.contains("文档"));
}

#[test]
fn renders_formula_and_mermaid_offline_and_preserves_unsupported_source() {
    let html = export_html(
        r#"能量 $E=mc^2$，角度 $\alpha$。

$$
\frac{a}{b}
$$

```mermaid
flowchart LR
 A[开始] --> B[完成]
```

```mermaid
unknownDiagram
X --> B
```

```rust
fn main() { let 甲 = 3; }
```
"#,
    );
    for item in [
        "mc²",
        "α",
        "class=\"math\"",
        "开始",
        "完成",
        "┌",
        "unknownDiagram",
        "class=\"keyword\"",
        "甲",
    ] {
        assert!(html.contains(item), "missing {item} in {html}");
    }
}

#[test]
fn preview_limits_do_not_truncate_export() {
    let text = "正文\n\n".repeat(2500) + "结尾";
    assert!(export_html(&text).contains("结尾"));
    assert!(preview(&text).len() < 2500);
}

#[cfg(feature = "native")]
#[test]
fn construct_native_preview_without_file_or_network_access() {
    drop(render_preview(
        "# 标题\n\n![图](https://example.com)\n\n- [x] 好\n\n|列|\n|-|\n|甲|\n\n$$x^2$$",
    ));
}

#[test]
fn nested_table_styles_images_and_shared_notes() {
    let html=export_html("|a|b|\n|-|-|\n|<b>A<strong>B</strong>C</b><sub>2</sub>|<img src='https://invalid.test' alt='样例'><sup>+</sup>|\n\n甲[^note]乙[^note]\n\n[^note]: 一处定义");
    assert!(html.contains("<strong>ABC</strong><sub>2</sub>"), "{html}");
    assert!(
        html.contains("样例") && html.contains("<sup>+</sup>") && !html.contains("invalid.test")
    );
    assert_eq!(html.matches("href=\"#note-1\"").count(), 2);
    assert_eq!(html.matches("id=\"note-1\"").count(), 1);
}

#[test]
fn language_specific_tokens_and_unicode_count() {
    let html =
        export_html("```python\na = 10 // 2 # half\n```\n\n```sql\nselect * from t -- query\n```");
    assert!(html.contains("class=\"keyword\">select</span>"));
    assert!(html.contains("class=\"comment\">-- query</span>"));
    assert!(html.contains("class=\"comment\"># half</span>"));
    assert!(!html.contains("class=\"comment\">//"));
    let s = stats("😀\n\n𠮷 A_9");
    assert_eq!((s.chars, s.lines, s.words), (8, 3, 2));
}

#[test]
fn long_derivation_and_additional_diagrams() {
    let lines = (1..32)
        .map(|n| format!(r"x_{n}&=\alpha^2"))
        .collect::<Vec<_>>()
        .join(r"\\");
    let html = export_html(&format!(
        "$$\n\\begin{{aligned}}{lines}\\end{{aligned}}\n$$"
    ));
    assert_eq!(html.matches('α').count(), 31, "{html}");
    for src in [
        "stateDiagram-v2\n[*] --> Ready\nReady --> Done",
        "timeline\n2026 : Ready\n2027 : Done",
    ] {
        let html = export_html(&format!("```mermaid\n{src}\n```"));
        assert!(
            html.contains("Ready") && html.contains("Done") && !html.contains("title=\"mermaid\""),
            "{html}"
        );
    }
}
