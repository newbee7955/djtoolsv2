use dj_knowledge::segments::{blocks, document, windows, Segment};
#[test]
fn bounded_windows_keep_offsets() {
    let s = format!("{}😀末", "中".repeat(600));
    let ranges = windows(&s, 600, 480);
    assert_eq!(ranges.len(), 2);
    assert_eq!(&s[ranges[0].clone()], "中".repeat(600));
    assert!(s[ranges[1].clone()].ends_with("😀末"));
    assert_eq!(ranges[1].start, 480 * 3);
    assert!(windows("", 600, 480).is_empty());
}
#[test]
fn headings_retain_original_ranges() {
    let s = "# 标题\n短段\n\n第二段\n```rust\n## 代码\n```\n## 子标题\n例\n# 标题\n末";
    let chunks = document(s);
    assert_eq!(chunks.len(), 3);
    assert!(chunks[1].label.contains("标题 / 子标题"));
    assert_eq!(&s[chunks[2].range.clone()], "# 标题\n末");
    assert!(s[chunks[0].range.clone()].contains("## 代码"));
}
#[test]
fn long_paragraphs_and_external_blocks_never_cross_boundaries() {
    let s = format!("开头\n\n{}\n\n末尾", "段".repeat(800));
    let chunks = document(&s);
    assert_eq!(chunks.len(), 4);
    assert_eq!(&s[chunks[1].range.clone()], "段".repeat(600));
    let ranges = blocks(
        &s,
        vec![Segment {
            range: 8..2408,
            label: "评论 1".into(),
        }],
    );
    assert_eq!(ranges.len(), 2);
    assert_eq!(ranges[1].range, 1448..2408);
    assert_eq!(ranges[1].label, "评论 1");
}

#[test]
fn inline_triple_backticks_do_not_swallow_following_sections() {
    let s = "# 第一节\n行内代码 ```inline_code``` 说明文本\n\n## 第二节\n后续正文内容";
    let chunks = document(s);
    assert_eq!(chunks.len(), 2, "{chunks:?}");
    assert_eq!(chunks[0].label, "第一节");
    assert!(s[chunks[0].range.clone()].contains("```inline_code```"));
    assert_eq!(chunks[1].label, "第一节 / 第二节");
    assert!(s[chunks[1].range.clone()].contains("后续正文内容"));
}

#[test]
fn consecutive_headings_merge_with_following_section() {
    let s = "# 主标题\n## 子标题\n\n真正正文段落";
    let chunks = document(s);
    assert_eq!(chunks.len(), 1, "{chunks:?}");
    assert_eq!(chunks[0].label, "主标题 / 子标题");
    assert_eq!(&s[chunks[0].range.clone()], s);
}

#[test]
fn oversized_markdown_table_and_code_split_on_line_boundaries() {
    let mut table = String::from("| 项目 | 金额 | 说明 |\n| --- | --- | --- |\n");
    for i in 0..35 {
        table.push_str(&format!("| 报销明细{i:02} | {}元 | 差旅合规费用记录 |\n", 100 + i));
    }
    let chunks = document(&table);
    assert!(chunks.len() >= 2);
    for (idx, seg) in chunks.iter().enumerate() {
        let slice = &table[seg.range.clone()];
        assert!(slice.chars().count() <= 600, "chunk {idx} exceeded 600 chars");
        if idx + 1 < chunks.len() {
            assert!(slice.ends_with('\n'), "chunk {idx} split mid-row: {slice:?}");
        }
    }

    let mut code = String::from("```rust\n");
    for i in 0..40 {
        code.push_str(&format!("let item_{i:02} = compute_value({i});\n"));
    }
    code.push_str("```\n");
    let code_chunks = document(&code);
    assert!(code_chunks.len() >= 2);
    for (idx, seg) in code_chunks.iter().enumerate() {
        let slice = &code[seg.range.clone()];
        assert!(slice.chars().count() <= 600);
        if idx + 1 < code_chunks.len() {
            assert!(slice.ends_with('\n'), "code chunk {idx} split mid-line");
        }
    }
}
