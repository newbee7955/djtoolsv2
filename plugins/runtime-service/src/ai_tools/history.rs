//! Explicit, session-scoped access to Windows history. Never poll, persist,
//! or log the clipboard and never enable the system's history switch here.
use super::*;
use windows::ApplicationModel::DataTransfer::{
    Clipboard, ClipboardHistoryItemsResultStatus, StandardDataFormats,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Query {
    query: Option<String>,
    limit: Option<usize>,
}
fn parse(name: &str, input: &str) -> Result<(String, usize)> {
    let q: Query = serde_json::from_str(input)?;
    let limit = q.limit.unwrap_or(10);
    ensure!((1..=50).contains(&limit), "记录数量应为 1–50");
    let query = match (name, q.query) {
        (SEARCH, Some(q)) if (1..=200).contains(&q.trim().chars().count()) => {
            q.trim().to_lowercase()
        }
        (RECENT, None) => String::new(),
        _ => anyhow::bail!("请提供 1–200 字的搜索词"),
    };
    Ok((query, limit))
}
pub(super) fn read(name: &str, input: &str) -> Result<String> {
    let (needle, limit) = parse(name, input)?;
    ensure!(
        Clipboard::IsHistoryEnabled()?,
        "请先在 Windows 设置中开启剪贴板历史（Win+V）"
    );
    let result = Clipboard::GetHistoryItemsAsync()?.join()?;
    ensure!(
        result.Status()? == ClipboardHistoryItemsResultStatus::Success,
        "Windows 未允许访问剪贴板历史"
    );
    let history = result.Items()?;
    let mut items = Vec::new();
    let format = StandardDataFormats::Text()?;
    for i in 0..history.Size()?.min(256) {
        let item = history.GetAt(i)?;
        let content = item.Content()?;
        if !content.Contains(&format)? {
            continue;
        }
        let Ok(text) = content.GetTextAsync().and_then(|v| v.join()) else {
            continue;
        };
        let text = text.to_string();
        if text.is_empty()
            || text.starts_with("data:image/")
            || !text.to_lowercase().contains(&needle)
        {
            continue;
        }
        let timestamp = item.Timestamp()?.UniversalTime / 10_000 - 11_644_473_600_000i64;
        items.push(json!({"id":item.Id()?.to_string(),"timestamp":timestamp,"text":text.chars().take(10000).collect::<String>()}));
        if items.len() >= limit {
            break;
        }
    }
    Ok(json!({"items":items}).to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_before_reading() {
        assert_eq!(
            parse(SEARCH, r#"{"query":" AbC "}"#).unwrap(),
            ("abc".into(), 10)
        );
        assert!(parse(RECENT, r#"{"limit":51}"#).is_err());
        assert!(parse(SEARCH, r#"{"query":" "}"#).is_err());
    }
    #[test]
    fn no_implicit_access() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut service = Service::open(dir.path())?;
        for name in [SEARCH, RECENT, REGION] {
            assert!(run(&service.state, name, "{}", false).is_err());
            service.handle(Op::Allow {
                name: name.into(),
                enabled: true,
            })?;
            service.panels(&Default::default());
            assert!(run(&service.state, name, "{}", false).is_err());
        }
        Ok(())
    }
}
