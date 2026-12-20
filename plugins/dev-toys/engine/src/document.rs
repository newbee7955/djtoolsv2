use crate::{Output, MAX_OUTPUT, OUTPUT_ERROR};
use serde::Serialize;
use serde_json::{ser::PrettyFormatter, Serializer, Value};
use std::io::{self, Write};

// Stop a deeply indented document or a YAML alias expansion at the writer,
// before allocating the full expanded result.
#[derive(Default)]
struct BoundedText(Vec<u8>);

impl Write for BoundedText {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.len() > MAX_OUTPUT - self.0.len() {
            return Err(io::Error::other(OUTPUT_ERROR));
        }
        self.0.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl BoundedText {
    fn finish(self) -> Output {
        String::from_utf8(self.0).map_err(|_| "结果无法编码为 UTF-8".to_string())
    }
}

pub(crate) fn pretty(value: &impl Serialize, indent: &str) -> Output {
    let space = match indent.trim() {
        "" | "2" => "  ",
        "4" => "    ",
        text if text.eq_ignore_ascii_case("tab") => "\t",
        _ => return Err("缩进应为 2、4 或 tab".into()),
    };
    let mut buf = BoundedText::default();
    let format = PrettyFormatter::with_indent(space.as_bytes());
    value
        .serialize(&mut Serializer::with_formatter(&mut buf, format))
        .map_err(|e| e.to_string())?;
    buf.finish()
}

fn has_merge_key(value: &Value) -> bool {
    match value {
        Value::Object(m) => m.contains_key("<<") || m.values().any(has_merge_key),
        Value::Array(a) => a.iter().any(has_merge_key),
        _ => false,
    }
}
fn validate_yaml(value: &serde_yaml_ng::Value, allow_merge: bool) -> Result<(), String> {
    use serde_yaml_ng::Value as Y;
    match value {
        Y::Number(n) if n.as_f64().is_some_and(|n| !n.is_finite()) => {
            return Err("JSON 不支持非有限数字".into())
        }
        Y::Sequence(seq) => {
            for item in seq {
                validate_yaml(item, allow_merge)?;
            }
        }
        Y::Mapping(map) => {
            let mut seen = std::collections::HashSet::new();
            for (k, v) in map {
                validate_yaml(k, allow_merge)?;
                let key = match k {
                    Y::String(s) => s.clone(),
                    Y::Bool(b) => b.to_string(),
                    Y::Number(n) => serde_json::to_string(n).map_err(|e| e.to_string())?,
                    _ => return Err("JSON 不能表示此类 YAML 键".into()),
                };
                if key == "<<" && !allow_merge {
                    return Err("存在容易混淆的 YAML 合并键，请明确使用 <<: *别名 或改名".into());
                }
                if !seen.insert(key) {
                    return Err("转成 JSON 后存在同名键，请先修改字段名".into());
                }
                validate_yaml(v, allow_merge)?;
            }
        }
        Y::Tagged(_) => return Err("请先移除无法保留的 YAML 类型标签".into()),
        _ => {}
    }
    Ok(())
}
pub(crate) fn convert(action: &str, input: &str, indent: &str) -> Output {
    if action == "yaml-to-json" {
        if input.trim().is_empty() {
            return Err("请输入 YAML 文本".into());
        }
        // Stream aliases into a capped sink before materializing them for
        // duplicate-key checks and YAML merge-key resolution.
        if input.contains('*') {
            serde_transcode::transcode(
                serde_yaml_ng::Deserializer::from_str(input),
                &mut Serializer::new(BoundedText::default()),
            )
            .map_err(|e| format!("YAML 数据展开失败。{e}"))?;
        }
        let mut yaml: serde_yaml_ng::Value = serde_yaml_ng::from_str(input).map_err(|e| {
            if let Some(mark) = e.location() {
                format!(
                    "YAML 解析失败，第 {} 行第 {} 列。{e}",
                    mark.line(),
                    mark.column()
                )
            } else {
                format!("YAML 解析失败。{e}")
            }
        })?;
        validate_yaml(
            &yaml,
            input.lines().any(|line| {
                line.trim_start()
                    .strip_prefix("<<:")
                    .is_some_and(|s| s.trim_start().starts_with(['*', '[']))
            }) && !input.contains("\"<<\"")
                && !input.contains("'<<'"),
        )?;
        yaml.apply_merge()
            .map_err(|e| format!("YAML 合并键无效。{e}"))?;
        validate_yaml(&yaml, false)?;
        return pretty(&yaml, indent).map_err(|e| format!("YAML 转 JSON 失败。{e}"));
    }
    let value: Value = serde_json::from_str(input)
        .map_err(|e| format!("JSON 解析失败，第 {} 行第 {} 列。{e}", e.line(), e.column()))?;
    match action {
        "minify-json" => serde_json::to_string(&value).map_err(|e| format!("JSON 压缩失败。{e}")),
        "json-to-yaml" => {
            if has_merge_key(&value) {
                return Err("字段名 << 与 YAML 合并键冲突，请先改名".into());
            }
            let mut buf = BoundedText::default();
            serde_yaml_ng::to_writer(&mut buf, &value)
                .map_err(|e| format!("YAML 生成失败。{e}"))?;
            buf.finish()
        }
        _ => pretty(&value, indent),
    }
}
