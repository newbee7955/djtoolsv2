//! Offline, in-memory developer tools. Files and process lifetime are owned by the host.
#![forbid(unsafe_code)]

mod catalog;
mod codec;
mod diff;
mod document;
mod generator;
mod hash;
mod qr;
mod regex;
mod time;
pub use catalog::{actions, example, Action};
pub use hash::hash_reader;

const MAX_INPUT: usize = 256 * 1024;
const MAX_OUTPUT: usize = 768 * 1024;
const OUTPUT_ERROR: &str = "结果超过 768 KiB，请缩小输入范围";
type Output = Result<String, String>;

/// A byte slice takes precedence over text for Base64 encoding and unkeyed hashes.
pub fn run(action: &str, input: &str, extra: &str, file: Option<&[u8]>) -> Output {
    if input.len().saturating_add(extra.len()) > MAX_INPUT {
        return Err("输入文本合计不能超过 256 KiB".into());
    }
    if file.is_some_and(|bytes| bytes.len() > MAX_INPUT) {
        return Err("文件内容不能超过 256 KiB".into());
    }
    if !catalog::contains(action) {
        return Err("未知的开发工具操作".into());
    }
    if file.is_some()
        && !matches!(
            action,
            "base64-encode" | "hash-all" | "md5" | "sha1" | "sha256" | "sha512"
        )
    {
        return Err("此操作不支持文件，请直接输入文本".into());
    }
    let result = execute(action, input, extra, file)?;
    if result.len() > MAX_OUTPUT {
        return Err(OUTPUT_ERROR.into());
    }
    Ok(result)
}

fn execute(action: &str, input: &str, extra: &str, file: Option<&[u8]>) -> Output {
    let bytes = file.unwrap_or(input.as_bytes());
    match action {
        "format-json" | "minify-json" | "json-to-yaml" | "yaml-to-json" => {
            document::convert(action, input, extra)
        }
        "base64-encode" => Ok(codec::base64_encode(bytes)),
        "base64-decode" | "url-encode" | "url-decode" | "html-encode" | "html-decode"
        | "jwt-decode" => codec::convert(action, input),
        "hash-all" | "md5" | "sha1" | "sha256" | "sha512" => hash::hash_bytes(action, bytes, extra),
        id if id.starts_with("hmac-") => hash::authenticate(action, bytes, extra),
        "checksum" => hash::compare(input, extra),
        "uuid" => generator::uuids(input, extra),
        "password" => generator::passwords(input, extra),
        "color" => generator::color(input),
        "qr-code" => qr::render(input, extra),
        "time-now" | "timestamp-to-date" | "date-to-timestamp" => {
            time::convert(action, input, extra)
        }
        id if id.starts_with("cron") => time::cron(action, input, extra),
        id if id.starts_with("regex") => regex::matches(action, input, extra),
        "diff-lines" | "diff-words" | "diff-chars" => diff::compare(action, input, extra),
        _ => Err("未知的开发工具操作".into()),
    }
}
