use crate::{example, Output, MAX_OUTPUT, OUTPUT_ERROR};
use fancy_regex::{Expr, Regex, RegexBuilder};
use std::time::{Duration, Instant};

const MAX_MATCHES: usize = 4096;
const TOO_COMPLEX: &str = "正则表达式过于复杂，请缩小重复次数或简化分组";

// A size cap on the compiled automaton alone doesn't protect the analysis
// phase from nested counted repetitions or recursive subroutines.
fn expansion(expr: &Expr, depth: usize) -> Result<usize, String> {
    if depth > 48 {
        return Err(TOO_COMPLEX.into());
    }
    let iterations = match expr {
        Expr::Repeat { lo, hi, .. } => {
            if *hi == usize::MAX {
                *lo
            } else {
                *hi
            }
        }
        Expr::SubroutineCall(_) | Expr::KeepOut | Expr::Conditional { .. } => {
            return Err(TOO_COMPLEX.into())
        }
        _ => 1,
    };
    let mut size = 1usize;
    for child in expr.children_iter() {
        size = size.saturating_add(expansion(child, depth + 1)?);
    }
    let expanded = size.saturating_mul(iterations.max(1));
    if expanded > 65536 {
        return Err(TOO_COMPLEX.into());
    }
    Ok(expanded)
}

fn compile(expression: &str) -> Result<(Regex, bool), String> {
    if expression.len() > 4096 {
        return Err("正则表达式不能超过 4096 字节".into());
    }
    let (pattern, flags) = expression
        .strip_prefix('/')
        .and_then(|s| s.rsplit_once('/'))
        .unwrap_or((expression, "gi"));
    if pattern.is_empty() {
        return Err("请输入正则表达式".into());
    }
    for (index, flag) in flags.char_indices() {
        if !"gims".contains(flag) || flags[..index].contains(flag) {
            return Err("正则标志仅允许 g、i、m、s，不能重复".into());
        }
    }
    let syntax = |e| format!("正则表达式有误。{e}");
    let tree = Expr::parse_tree(pattern).map_err(syntax)?;
    if tree.contains_subroutines {
        return Err(TOO_COMPLEX.into());
    }
    expansion(&tree.expr, 0)?;
    let regex = RegexBuilder::new(pattern)
        .case_insensitive(flags.contains('i'))
        .multi_line(flags.contains('m'))
        .dot_matches_new_line(flags.contains('s'))
        .backtrack_limit(100_000)
        .max_prog_size(32_768)
        .delegate_size_limit(2 * 1024 * 1024)
        .delegate_dfa_size_limit(1024 * 1024)
        .delegate_dfa_skip_cache_capacity_check(false)
        .build()
        .map_err(syntax)?;
    if regex.captures_len() > 65 {
        return Err("正则表达式最多支持 64 个捕获分组".into());
    }
    Ok((regex, flags.contains('g')))
}

pub(crate) fn matches(action: &str, input: &str, extra: &str) -> Output {
    let expression = if extra.is_empty() && action != "regex" {
        example(action).1
    } else {
        extra
    };
    let (regex, global) = compile(expression)?;
    let names: Vec<_> = regex.capture_names().collect();
    let mut highlighted = String::with_capacity(input.len());
    let mut details = String::new();
    let mut count = 0;
    let mut cursor = 0;
    let mut offset = 0;
    let started = Instant::now();
    for result in regex.captures_iter(input) {
        let captures = result.map_err(|_| "正则匹配超过回溯上限，请简化表达式")?;
        if started.elapsed() > Duration::from_secs(2) {
            return Err("正则匹配耗时过长，请简化表达式".into());
        }
        count += 1;
        if count > MAX_MATCHES {
            return Err(format!("正则匹配超过 {MAX_MATCHES} 处，请缩小范围"));
        }
        let matched = captures.get(0).ok_or("正则匹配失败")?;
        let prefix = input
            .get(cursor..matched.start())
            .ok_or("正则匹配范围无效")?;
        offset += prefix.encode_utf16().count();
        highlighted.push_str(prefix);
        highlighted.push('【');
        highlighted.push_str(matched.as_str());
        highlighted.push('】');
        details.push_str(&format!("\n#{count}  位置 {offset}  "));
        details.push_str(matched.as_str());
        for (index, name) in names.iter().enumerate().skip(1) {
            details.push_str(&format!("\n  分组 {index}"));
            if let Some(name) = name {
                details.push_str(&format!(" ({name})"));
            }
            details.push_str("  ");
            details.push_str(
                captures
                    .get(index)
                    .map_or("（未参与匹配）", |group| group.as_str()),
            );
            if details.len() > MAX_OUTPUT {
                return Err(OUTPUT_ERROR.into());
            }
        }
        if details.len() + highlighted.len() > MAX_OUTPUT {
            return Err(OUTPUT_ERROR.into());
        }
        cursor = matched.end();
        offset += matched.as_str().encode_utf16().count();
        if !global {
            break;
        }
    }
    highlighted.push_str(&input[cursor..]);
    Ok(format!(
        "找到 {count} 处匹配，位置从 0 起按 UTF-16 计数\n\n{highlighted}\n{details}"
    ))
}
