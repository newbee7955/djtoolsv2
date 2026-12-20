use crate::{document, Output};
use base64::{
    engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE_NO_PAD},
    Engine,
};
use chrono::{DateTime, Utc};
use html5gum::{DefaultEmitter, Token, Tokenizer};
use percent_encoding::{percent_decode_str, utf8_percent_encode, AsciiSet, NON_ALPHANUMERIC};
use serde_json::Value;

// JavaScript encodeURIComponent's exact unescaped set.
const COMPONENT: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'_')
    .remove(b'.')
    .remove(b'!')
    .remove(b'~')
    .remove(b'*')
    .remove(b'\'')
    .remove(b'(')
    .remove(b')');

pub(crate) fn base64_encode(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub(crate) fn convert(action: &str, input: &str) -> Output {
    match action {
        "base64-decode" => {
            let text: String = input.split_ascii_whitespace().collect();
            let engine = if text.ends_with('=') {
                STANDARD
            } else {
                STANDARD_NO_PAD
            };
            let bytes = engine
                .decode(text)
                .map_err(|_| "无效的 Base64 编码，请检查字符和填充")?;
            String::from_utf8(bytes).map_err(|_| "解码结果不是有效的 UTF-8 文本".into())
        }
        "url-encode" => Ok(utf8_percent_encode(input, COMPONENT).to_string()),
        "url-decode" => {
            // percent_decode_str leaves malformed escapes intact. Reject those
            // before decoding, just like decodeURIComponent.
            for (index, _) in input.match_indices('%') {
                if !input
                    .as_bytes()
                    .get(index + 1..index + 3)
                    .is_some_and(|pair| pair.iter().all(u8::is_ascii_hexdigit))
                {
                    return Err(format!(
                        "URL 编码错误，第 {} 字节的 % 后需要两位十六进制数",
                        index + 1
                    ));
                }
            }
            percent_decode_str(input)
                .decode_utf8()
                .map(|s| s.into_owned())
                .map_err(|_| "URL 解码结果不是有效的 UTF-8 文本".into())
        }
        "html-encode" => Ok(escape_html(input)),
        "html-decode" => html_text(input),
        "jwt-decode" => jwt(input),
        _ => Err("未知的编解码操作".into()),
    }
}

fn escape_html(input: &str) -> String {
    let mut output = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#039;"),
            _ => output.push(ch),
        }
    }
    output
}

// Collect text tokens in document order. No rendering, script execution or
// external resource loading is involved.
fn html_text(input: &str) -> Output {
    let mut emitter = DefaultEmitter::default();
    emitter.naively_switch_states(true);
    let mut bytes = Vec::with_capacity(input.len());
    for token in Tokenizer::new_with_emitter(input, emitter) {
        let Ok(token) = token;
        if let Token::String(text) = token {
            bytes.extend_from_slice(&text);
        }
    }
    String::from_utf8(bytes).map_err(|_| "HTML 解析结果不是有效的 UTF-8 文本".into())
}

fn jwt_part(part: &str, label: &str) -> Result<Value, String> {
    let bytes = URL_SAFE_NO_PAD
        .decode(part)
        .map_err(|_| format!("JWT {label} 不是有效的 Base64URL 编码"))?;
    let object: Value = serde_json::from_slice(&bytes).map_err(|e| {
        format!(
            "JWT {label} 解析失败，第 {} 行第 {} 列",
            e.line(),
            e.column()
        )
    })?;
    if !object.is_object() {
        return Err(format!("JWT {label} 应为 JSON 对象"));
    }
    Ok(object)
}

fn jwt(input: &str) -> Output {
    let mut parts = input.trim().split('.');
    let (Some(h), Some(p), Some(signature), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err("JWT 应由三个以点分隔的部分组成".into());
    };
    let header = jwt_part(h, "Header")?;
    let payload = jwt_part(p, "Payload")?;
    if (signature.is_empty() && header["alg"] != "none")
        || URL_SAFE_NO_PAD.decode(signature).is_err()
    {
        return Err("JWT 签名段不是有效的 Base64URL 编码".into());
    }
    let expiry = if let Some(exp) = payload.get("exp") {
        let seconds = exp.as_f64().ok_or("JWT 的 exp 必须是秒级数字时间戳")?;
        let at = DateTime::from_timestamp_millis((seconds * 1000.).floor() as i64)
            .ok_or("JWT 的 exp 超出了有效时间范围")?;
        let remaining = at - Utc::now();
        let when = at.to_rfc3339();
        if remaining.num_milliseconds() <= 0 {
            format!("已过期，过期时间 {when}")
        } else {
            format!(
                "过期时间 {when}，剩余约 {} 天 {} 小时",
                remaining.num_days(),
                remaining.num_hours() % 24
            )
        }
    } else {
        "未声明 exp 过期时间".into()
    };
    let header = document::pretty(&header, "2")?;
    let payload = document::pretty(&payload, "2")?;
    Ok(format!("仅解析 JWT 内容，未验证签名\n{expiry}\n\nHeader 头部\n{header}\n\nPayload 载荷\n{payload}\n\nSignature 签名\n{signature}"))
}
