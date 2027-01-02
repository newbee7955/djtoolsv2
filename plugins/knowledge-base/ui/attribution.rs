//! Format the same approved excerpt list that will be carried into the chat.
pub(crate) fn digest_sources(
    titles: &[String],
    indices: Option<&[usize]>,
    requested: usize,
) -> String {
    let mut lines = vec![format!("摘要采用 {} 段原文", titles.len())];
    if requested > titles.len() {
        lines.push(format!(
            "另有 {} 段超出字数上限，可缩小选择后重试",
            requested - titles.len()
        ));
    }
    match indices {
        None => lines.push("引用编号无效，请核对原文".into()),
        Some([]) => lines.push("摘要未标注引用，下列资料仅供核对".into()),
        _ => (),
    }
    let mut cited = Vec::new();
    let mut others = Vec::new();
    for (i, title) in titles.iter().enumerate() {
        let group = if indices.is_some_and(|items| items.contains(&i)) {
            &mut cited
        } else {
            &mut others
        };
        group.push(format!("[{}] {title}", i + 1));
    }
    for (label, group) in [("摘要引用", cited), ("其他参考", others)] {
        if !group.is_empty() {
            lines.push(format!("{label} · {}", group.join("  ·  ")));
        }
    }
    lines.join("\n")
}

pub(crate) fn digest_groups(
    count: usize,
    indices: Option<&[usize]>,
    requested: usize,
) -> (String, Vec<usize>, Vec<usize>) {
    let mut notes = vec![format!("摘要采用 {count} 段原文")];
    if requested > count {
        notes.push(format!(
            "另有 {} 段超出字数上限，可缩小选择后重试",
            requested - count
        ));
    }
    match indices {
        None => notes.push("引用编号无效，请核对原文".into()),
        Some([]) => notes.push("摘要未标注引用，下列资料仅供核对".into()),
        _ => (),
    }
    let mut cited = Vec::new();
    let mut others = Vec::new();
    for i in 0..count {
        if indices.is_some_and(|items| items.contains(&i)) {
            cited.push(i);
        } else {
            others.push(i);
        }
    }
    (notes.join(" · "), cited, others)
}

#[test]
fn distinguishes_references_without_renumbering() {
    let titles = ["制度 v1".into(), "文档 v2".into()];
    let s = digest_sources(&titles, Some(&[1]), 3);
    assert!(s.contains("采用 2 段") && s.contains("另有 1 段"));
    assert!(s.contains("摘要引用 · [2] 文档 v2") && s.contains("其他参考 · [1] 制度 v1"));
    let none = digest_sources(&titles, Some(&[]), 2);
    assert!(none.contains("未标注引用") && !none.contains("摘要引用"));
    assert!(!none.contains("另有"));
    assert!(digest_sources(&titles, None, 2).contains("编号无效"));
    let (note, cited, others) = digest_groups(2, Some(&[1]), 3);
    assert!(note.contains("采用 2 段") && note.contains("另有 1 段"));
    assert_eq!(cited, vec![1]);
    assert_eq!(others, vec![0]);
}
