//! Offline document checker. This worker never receives a path.
use std::collections::HashSet;
fn analyze(text: &str) -> String {
    let (mut heads, mut tasks, mut done) = (0, 0, 0);
    let mut anchors = HashSet::new();
    let mut refs = vec![];
    let mut messages = vec![];
    let mut fence = None;
    for (i, line) in text.lines().enumerate() {
        let n = i + 1;
        let line = line.trim_start();
        if let Some((ch, _)) = fence {
            if line.starts_with(ch) {
                fence = None
            }
            continue;
        }
        if line.starts_with("~~~") || line.starts_with("```") {
            fence = Some((&line[..3], n));
            continue;
        }
        if let Some(q) = line.strip_prefix('#') {
            let name = q.trim_start_matches('#').trim();
            if name.is_empty() {
                messages.push(format!("第 {n} 行标题为空"));
            }
            if !anchors.insert(name.to_lowercase().replace(' ', "-")) {
                messages.push(format!("第 {n} 行标题重复"));
            }
            heads += 1;
        }
        if line.starts_with("- [ ]") || line.starts_with("* [ ]") {
            tasks += 1;
        }
        if line.to_ascii_lowercase().starts_with("- [x]") {
            done += 1;
            tasks += 1;
        }
        for target in line.split("](").skip(1) {
            let link = target.split(')').next().unwrap_or_default();
            if let Some(anchor) = link.strip_prefix('#') {
                refs.push((n, anchor.to_lowercase()))
            }
            if link.trim().is_empty() {
                messages.push(format!("第 {n} 行链接缺少目标"))
            }
        }
    }
    if let Some((_, n)) = fence {
        messages.push(format!("第 {n} 行代码块未结束"))
    }
    for (n, name) in refs {
        if !anchors.contains(&name) {
            messages.push(format!("第 {n} 行未找到对应标题"))
        }
    }
    messages.truncate(40);
    format!(
        "{} 行   ·   {} 个标题   ·   任务 {}/{}\n{}",
        text.lines().count(),
        heads,
        done,
        tasks,
        if messages.is_empty() {
            "未发现常见结构问题".into()
        } else {
            messages.join("\n")
        }
    )
}
fn main() {
    let _ = dj_plugin_sdk::serve(
        "markdown-editor",
        "2.0.0",
        vec!["check".into()],
        |_, s, _, _| Ok(analyze(s)),
        |_, _| Err("不支持".into()),
    );
}
#[test]
fn lint_balances_blocks() {
    assert!(analyze("~~~\nabc").contains("代码块"));
    assert!(analyze("# Title\n\n- [x] One").contains("1/1"));
}
