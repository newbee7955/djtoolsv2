use crate::{Output, MAX_OUTPUT, OUTPUT_ERROR};
use similar::{ChangeTag, TextDiff};
use std::time::{Duration, Instant};

pub(crate) fn compare(action: &str, original: &str, modified: &str) -> Output {
    if original == modified {
        return Ok(format!("文本一致，新增 +0  删除 -0\n\n{original}"));
    }
    let mut options = TextDiff::configure();
    let deadline = Instant::now() + Duration::from_millis(1500);
    options.deadline(deadline);
    let diff = match action {
        "diff-lines" => options.diff_lines(original, modified),
        "diff-words" => options.diff_unicode_words(original, modified),
        "diff-chars" => options.diff_chars(original, modified),
        _ => return Err("未知的文本比对方式".into()),
    };
    // A timed-out diff can silently report a non-minimal replacement.
    if Instant::now() >= deadline {
        return Err("比对耗时过长，请分段输入或改用按行比对".into());
    }

    let (mut added, mut removed) = (0, 0);
    let mut text = String::new();
    let mut last = ChangeTag::Equal;
    for change in diff.iter_all_changes() {
        let tag = change.tag();
        match tag {
            ChangeTag::Insert => added += 1,
            ChangeTag::Delete => removed += 1,
            ChangeTag::Equal => {}
        }
        if action == "diff-lines" {
            text.push_str(match tag {
                ChangeTag::Insert => "+ ",
                ChangeTag::Delete => "- ",
                ChangeTag::Equal => "  ",
            });
            text.push_str(change.value());
            if tag != ChangeTag::Equal && change.missing_newline() {
                text.push_str("\n  \\ 文件末尾无换行\n");
            }
        } else {
            if last != tag {
                text.push_str(close_marker(last));
                text.push_str(match tag {
                    ChangeTag::Insert => "{+",
                    ChangeTag::Delete => "[-",
                    ChangeTag::Equal => "",
                });
                last = tag;
            }
            text.push_str(change.value());
        }
        if text.len() > MAX_OUTPUT {
            return Err(OUTPUT_ERROR.into());
        }
    }
    text.push_str(close_marker(last));
    Ok(format!("新增 +{added}  删除 -{removed}\n\n{text}"))
}

fn close_marker(tag: ChangeTag) -> &'static str {
    match tag {
        ChangeTag::Insert => "+}",
        ChangeTag::Delete => "-]",
        ChangeTag::Equal => "",
    }
}
