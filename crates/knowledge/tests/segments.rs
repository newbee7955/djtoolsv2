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
