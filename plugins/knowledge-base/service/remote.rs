//! Shared, offline document conversion and the legacy single-request import path.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::{kb::Draft, Endpoint, Provider};
#[cfg(test)]
use serde_json::json;
use serde_json::Value;
use sha2::{Digest, Sha256};

use url::Url;

fn destination(s: &Endpoint) -> Result<Url> {
    let url = Url::parse(s.endpoint.trim()).context("服务地址无效")?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    ensure!(
        (url.scheme() == "https" || url.scheme() == "http" && local)
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "仅允许 HTTPS 或回环 HTTP，请勿在地址中嵌入凭据或查询参数"
    );
    ensure!(
        !s.account.contains(['\r', '\n', ':']) && !s.token.contains(['\r', '\n']),
        "凭据格式不正确"
    );
    Ok(url)
}
fn decode(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value> {
    let mut rsp = r.map_err(|e| match e {
        ureq::Error::StatusCode(401) => {
            anyhow::anyhow!("认证失败（HTTP 401），请检查账号、PAT 或密码")
        }
        ureq::Error::StatusCode(403) => {
            anyhow::anyhow!("访问被拒绝（HTTP 403），请核对账号权限或范围")
        }
        ureq::Error::StatusCode(404) => {
            anyhow::anyhow!("远端页面或接口不存在（HTTP 404），请检查地址与查询条件")
        }
        ureq::Error::StatusCode(429) => {
            anyhow::anyhow!("远端请求过于频繁（HTTP 429），请稍后重试")
        }
        ureq::Error::StatusCode(n @ 500..=599) => {
            anyhow::anyhow!("远端服务暂时不可用（HTTP {n}），请稍后重试")
        }
        ureq::Error::StatusCode(n) => anyhow::anyhow!("远端请求失败（HTTP {n}）"),
        ureq::Error::Timeout(_) => {
            anyhow::anyhow!("远端请求超时，请检查网络、代理或缩小查询范围")
        }
        ureq::Error::HostNotFound => {
            anyhow::anyhow!("无法解析远端域名（DNS 失败），请检查站点地址与网络")
        }
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => {
            anyhow::anyhow!("TLS 证书校验失败，请检查 HTTPS 证书与代理配置")
        }
        other => anyhow::anyhow!("网络连接失败（{other}），请检查地址、证书和超时"),
    })?;
    ensure!(rsp.status().is_success(), "拒绝跳转或异常状态");
    let b = rsp
        .body_mut()
        .with_config()
        .limit(5 << 20)
        .read_to_vec()
        .context("无法读取响应或响应超过 5 MiB")?;
    serde_json::from_slice(&b).context("远端没有返回有效 JSON")
}
fn jira_person(v: &Value) -> &str {
    v["displayName"]
        .as_str()
        .or_else(|| v["name"].as_str())
        .unwrap_or("")
}
fn drafts_with_report(p: Provider, data: &Value) -> Result<(Vec<Draft>, Vec<String>)> {
    let mut warnings = Vec::new();
    match p {
        Provider::Jira => {
            let issues = data["issues"].as_array().context("Jira 响应无效")?;
            let truncated =
                !data.get("nextPageToken").is_none_or(Value::is_null) || data["isLast"] == false;
            if truncated {
                warnings.push(
                    "结果超过一页（已截断，仅返回本页），请缩小 JQL 范围后重试或改用连接器同步"
                        .into(),
                );
            }
            let mut skipped = 0usize;
            let mut out = Vec::with_capacity(issues.len());
            for it in issues {
                let Some(key) = it["key"].as_str().filter(|s| !s.trim().is_empty()) else {
                    skipped += 1;
                    continue;
                };
                let f = &it["fields"];
                let Some(title) = f["summary"].as_str().filter(|s| !s.trim().is_empty()) else {
                    skipped += 1;
                    continue;
                };
                let project = f["project"]["key"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| key.split_once('-').map(|(proj, _)| proj))
                    .unwrap_or("");
                let category = if project.is_empty() {
                    "Jira".to_owned()
                } else {
                    format!("Jira/{project}")
                };
                let mut meta_lines = Vec::new();
                let mut push_field = |label: &str, val: &str| {
                    let v = val.trim();
                    if !v.is_empty() {
                        meta_lines.push(format!("- {label}：{v}"));
                    }
                };
                push_field("项目", project);
                push_field("类型", f["issuetype"]["name"].as_str().unwrap_or(""));
                push_field("状态", f["status"]["name"].as_str().unwrap_or(""));
                push_field("优先级", f["priority"]["name"].as_str().unwrap_or(""));
                push_field("解决方案", f["resolution"]["name"].as_str().unwrap_or(""));
                push_field("经办人", jira_person(&f["assignee"]));
                push_field("报告人", jira_person(&f["reporter"]));
                push_field("创建", f["created"].as_str().unwrap_or(""));
                push_field("更新", f["updated"].as_str().unwrap_or(""));
                let mut body = format!("{key}  {title}\n\n");
                if !meta_lines.is_empty() {
                    body.push_str(&meta_lines.join("\n"));
                    body.push_str("\n\n");
                }
                body.push_str(&jira_markdown(&f["description"]));
                if let Some(comments) = f["comment"]["comments"].as_array() {
                    if !comments.is_empty() {
                        body.push_str("\n\n## 评论");
                        for c in comments.iter().take(50) {
                            let author = jira_person(&c["author"]);
                            let when = c["created"].as_str().unwrap_or("");
                            let text = jira_markdown(&c["body"]);
                            if !text.trim().is_empty() {
                                body.push_str(&format!("\n\n### {author} · {when}\n{text}"));
                            }
                        }
                        if comments.len() > 50 {
                            warnings.push(format!(
                                "{key} 仅保留前 50 条评论（共 {} 条）",
                                comments.len()
                            ));
                        }
                    }
                }
                let tags = f["labels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_owned())
                    .filter(|s| !s.is_empty())
                    .take(32)
                    .collect();
                out.push(Draft {
                    title: format!("{key} {title}"),
                    body,
                    reference: key.into(),
                    category,
                    tags,
                    ..Default::default()
                });
            }
            if skipped > 0 {
                warnings.push(format!("已跳过 {skipped} 条缺少编号或标题的工单"));
            }
            Ok((out, warnings))
        }
        Provider::Confluence => {
            let body = data["body"]["storage"]["value"]
                .as_str()
                .context("页面无可读正文")?;
            let md = storage_markdown(body);
            let space = data["space"]["key"].as_str().unwrap_or("");
            let version = data["version"]["number"]
                .as_u64()
                .map(|n| n.to_string())
                .or_else(|| data["version"]["number"].as_str().map(str::to_owned))
                .unwrap_or_default();
            let updated = data["version"]["createdAt"]
                .as_str()
                .or_else(|| data["version"]["when"].as_str())
                .unwrap_or("");
            let body = if !space.is_empty() || !version.is_empty() || !updated.is_empty() {
                format!("> 空间 {space} · 版本 {version} · 更新 {updated}\n\n{md}")
            } else {
                md
            };
            let category = if space.is_empty() {
                "Confluence".to_owned()
            } else {
                format!("Confluence/{space}")
            };
            Ok((
                vec![Draft {
                    title: data["title"].as_str().context("页面无标题")?.into(),
                    reference: data["id"].as_str().context("页面无标识")?.into(),
                    body,
                    category,
                    ..Default::default()
                }],
                warnings,
            ))
        }
    }
}
#[cfg(test)]
fn drafts(p: Provider, data: &Value) -> Result<Vec<Draft>> {
    Ok(drafts_with_report(p, data)?.0)
}
pub fn fetch(s: &Endpoint, proxy: Option<&str>) -> Result<(String, Vec<Draft>)> {
    let (source, items, _) = fetch_with_report(s, proxy)?;
    Ok((source, items))
}
pub fn fetch_with_report(
    s: &Endpoint,
    proxy: Option<&str>,
) -> Result<(String, Vec<Draft>, Vec<String>)> {
    let mut url = destination(s)?;
    ensure!(
        url.path() == "/" && !s.query.trim().is_empty(),
        "请填写站点根地址和查询条件"
    );
    let name = match s.provider {
        Provider::Jira => {
            url.set_path("/rest/api/3/search/jql");
            url.query_pairs_mut()
                .append_pair("jql", s.query.trim())
                .append_pair(
                    "fields",
                    "summary,description,created,updated,project,issuetype,status,priority,resolution,assignee,reporter,labels,comment",
                )
                .append_pair("maxResults", "50");
            "Jira"
        }
        Provider::Confluence => {
            ensure!(
                s.query.trim().bytes().all(|x| x.is_ascii_digit()),
                "请输入数字页面 ID"
            );
            url.set_path(&format!("/wiki/api/v2/pages/{}", s.query.trim()));
            url.query_pairs_mut().append_pair("body-format", "storage");
            "Confluence"
        }
    };
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    let mut builder = crate::net::agent(if local { Some("") } else { proxy }, 35)?
        .get(url.as_str())
        .header("accept", "application/json");
    if !s.token.is_empty() {
        let auth = if s.account.is_empty() {
            format!("Bearer {}", s.token)
        } else {
            format!(
                "Basic {}",
                STANDARD.encode(format!("{}:{}", s.account, s.token))
            )
        };
        builder = builder.header("authorization", auth)
    }
    let rsp = decode(builder.call())?;
    let source = format!(
        "{name}-{}",
        &hex::encode(Sha256::digest(url.origin().ascii_serialization()))[..16]
    );
    let (items, warnings) = drafts_with_report(s.provider, &rsp)?;
    Ok((source, items, warnings))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn options(endpoint: &str) -> Endpoint {
        Endpoint {
            provider: Provider::Jira,
            account: String::new(),
            token: String::new(),
            query: "test".into(),
            endpoint: endpoint.into(),
        }
    }
    #[test]
    fn allow_only_explicit_origins() {
        for s in [
            "https://abc@example.com",
            "file:///abc",
            "http://example.com",
            "https://example.com?q=key",
        ] {
            assert!(destination(&options(s)).is_err());
        }
        assert!(destination(&options("http://127.0.0.1:11434/v1/chat/completions")).is_ok());
    }
    #[test]
    fn source_schemas() {
        let j = json!({"issues":[{"key":"DJ-2","fields":{"summary":"Example","description":{"content":[{"text":"synthetic"}]}}}]});
        assert!(drafts(Provider::Jira, &j).unwrap()[0]
            .body
            .contains("synthetic"));
        let c = json!({"title":"Document","id":"21","body":{"storage":{"value":"<p>one &amp; two</p>"}}});
        assert_eq!(
            drafts(Provider::Confluence, &c).unwrap()[0].body.trim(),
            "one & two"
        );
    }
    #[test]
    fn loopback_connector_never_follows_a_redirect() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = options(&format!("http://{}", listener.local_addr().unwrap()));
        let t = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = [0; 4096];
            assert!(c.read(&mut buf).unwrap() > 0);
            c.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/\r\nContent-Length: 0\r\n\r\n",
            )
            .unwrap();
        });
        assert!(fetch(&s, Some("http://127.0.0.1:1")).is_err());
        t.join().unwrap();
    }
}

#[test]
fn storage_tables_headings_code_and_lists_are_searchable() {
    let c = json!({"title":"Document","id":"21","body":{"storage":{"value":"<h1>主题</h1><ul><li>要点</li></ul><table><tr><th>姓名</th><th>值</th></tr><tr><td>甲</td><td>乙</td></tr></table><ac:structured-macro ac:name=\"code\"><ac:plain-text-body><![CDATA[x < y]]></ac:plain-text-body></ac:structured-macro>"}}});
    let b = &drafts(Provider::Confluence, &c).unwrap()[0].body;
    for expected in ["# 主题", "- 要点", "| 姓名 | 值 |", "| 甲 | 乙 |", "x < y"] {
        assert!(b.contains(expected), "{b}");
    }
}
#[test]
fn jira_wiki_and_adf_have_structure() {
    for (body, expected) in [
        (json!("h2. 标题\n* 要点\n{code:java}\nx\n{code}"), "## 标题"),
        (
            json!({"type":"doc","content":[{"type":"heading","attrs":{"level":2},"content":[{"type":"text","text":"Heading"}]}]}),
            "## Heading",
        ),
    ] {
        let j =
            json!({"issues":[{"key":"DJ-2","fields":{"summary":"Example","description":body}}]});
        assert!(drafts(Provider::Jira, &j).unwrap()[0]
            .body
            .contains(expected));
    }
}

#[test]
fn storage_markdown_nested_lists_tables_attachments_and_panel_titles() {
    let html = concat!(
        "<ac:structured-macro ac:name=\"panel\"><ac:parameter ac:name=\"title\">重要提示</ac:parameter><ac:rich-text-body><p>内容</p></ac:rich-text-body></ac:structured-macro>",
        "<ol><li>第一<ul><li>子项</li></ul></li><li>第二</li></ol>",
        "<table><tr><th>列A</th><th>列B</th></tr><tr><td><p>一行</p><br/><p>二行</p></td><td>值</td></tr></table>",
        "<ri:attachment ri:filename=\"report.pdf\"/><ri:attachment ri:filename=\"pic.png\"/>",
        "<img src=\"/download/attachments/123/arch.png?version=1\" alt=\"架构图\"/>",
        "<code>inline_fn()</code>"
    );
    let md = storage_markdown(html);
    assert!(md.contains("> 重要提示"), "{md}");
    assert!(md.contains("1. 第一") && md.contains("  - 子项") && md.contains("2. 第二"), "{md}");
    assert!(md.contains("| 列A | 列B |\n| --- | --- |"), "{md}");
    assert!(md.contains("| 一行  二行 |") || md.contains("| 一行 二行 |"), "{md}");
    assert!(md.contains("[附件 report.pdf]") && !md.contains("[图片 report.pdf]"), "{md}");
    assert!(md.contains("[图片 pic.png]"), "{md}");
    assert!(md.contains("[图片 arch.png]"), "{md}");
    assert!(md.contains("`inline_fn()`"), "{md}");
}

#[test]
fn jira_adf_marks_code_lang_lists_table_headers_dates_and_media() {
    let adf = json!({
        "type":"doc",
        "content":[
            {"type":"codeBlock","attrs":{"language":"rust"},"content":[{"type":"text","text":"fn main() {}"}]},
            {"type":"orderedList","attrs":{"order":1},"content":[
                {"type":"listItem","content":[{"type":"paragraph","content":[{"type":"text","text":"调用 "},{"type":"text","text":"foo()","marks":[{"type":"code"}]},{"type":"text","text":" 于 "},{"type":"date","attrs":{"timestamp":"1704067200000"}}]}]},
                {"type":"listItem","content":[{"type":"paragraph","content":[{"type":"text","text":"完成","marks":[{"type":"strike"}]}]}]}
            ]},
            {"type":"table","content":[
                {"type":"tableRow","content":[
                    {"type":"tableHeader","content":[{"type":"paragraph","content":[{"type":"text","text":"键"}]}]},
                    {"type":"tableHeader","content":[{"type":"paragraph","content":[{"type":"text","text":"值"}]}]}
                ]},
                {"type":"tableRow","content":[
                    {"type":"tableCell","content":[{"type":"paragraph","content":[{"type":"text","text":"A"}]}]},
                    {"type":"tableCell","content":[{"type":"paragraph","content":[{"type":"text","text":"B"}]}]}
                ]}
            ]},
            {"type":"mediaSingle","content":[{"type":"media","attrs":{"type":"file","alt":"spec.pdf"}}]}
        ]
    });
    let md = jira_markdown(&adf);
    assert!(md.contains("~~~rust\nfn main() {}\n~~~"), "{md}");
    assert!(md.contains("1. 调用 `foo()` 于 2024-01-01"), "{md}");
    assert!(md.contains("2. ~~完成~~"), "{md}");
    assert!(md.contains("| 键 | 值 |\n| --- | --- |\n| A | B |"), "{md}");
    assert!(md.contains("[附件 spec.pdf]"), "{md}");
}

#[test]
fn legacy_jira_drafts_keep_project_category_structured_fields_and_warnings() {
    let data = json!({
        "isLast": false,
        "issues": [
            {"key":"ERP-9","fields":{
                "summary":"修复缓存",
                "project":{"key":"ERP"},
                "status":{"name":"已完成"},
                "priority":{"name":"高"},
                "resolution":{"name":"已修复"},
                "assignee":{"displayName":"张三"},
                "reporter":{"displayName":"李四"},
                "updated":"2026-12-01T10:00:00Z",
                "description":"原因分析",
                "comment":{"comments":[{"author":{"displayName":"王五"},"created":"2026-12-01T11:00:00Z","body":"已验证"}]}
            }},
            {"key":"ERP-10","fields":{}}
        ]
    });
    let (items, warnings) = drafts_with_report(Provider::Jira, &data).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].category, "Jira/ERP");
    for field in ["项目：ERP", "状态：已完成", "优先级：高", "解决方案：已修复", "经办人：张三", "报告人：李四", "已验证"] {
        assert!(items[0].body.contains(field), "missing {field}: {}", items[0].body);
    }
    assert!(warnings.iter().any(|w| w.contains("超过一页") || w.contains("截断")), "{warnings:?}");
    assert!(warnings.iter().any(|w| w.contains("已跳过 1")), "{warnings:?}");
}

#[test]
fn decode_categorizes_http_errors() {
    for (code, expected) in [
        (401, "401"),
        (403, "403"),
        (404, "404"),
        (429, "429"),
        (503, "503"),
    ] {
        let msg = decode(Err(ureq::Error::StatusCode(code)))
            .unwrap_err()
            .to_string();
        assert!(msg.contains(expected), "{msg}");
    }
}

fn inline(s: &str) -> String {
    s.replace(['\r', '\n', '[', ']'], " ")
}
fn web_link(url: &str) -> Option<String> {
    let u = Url::parse(url).ok()?;
    (matches!(u.scheme(), "https" | "http") && u.username().is_empty() && u.password().is_none())
        .then(|| u.to_string().replace(')', "%29"))
}
pub(crate) fn jira_markdown(v: &Value) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static LINK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\[([^|\]\n]+)\|(https?://[^\]\n]+)\]").unwrap());
    static CODE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{(?:code|noformat)(?::([^}\n]+))?\}").unwrap());
    static IMAGE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"!([^!\n|]+\.(?i:png|jpe?g|webp|gif|bmp))(?:\|[^!\n]*)?!").unwrap()
    });
    if let Some(raw) = v.as_str() {
        let raw = CODE.replace_all(raw, "~~~$1");
        let raw = IMAGE.replace_all(&raw, "[图片 $1]");
        let raw = LINK.replace_all(&raw, |m: &regex::Captures| {
            web_link(&m[2]).map_or_else(|| m[1].to_string(), |u| format!("[{}]({u})", &m[1]))
        });
        return raw
            .lines()
            .map(|line| {
                if let Some(level) = line.strip_prefix('h').filter(|s| {
                    s.as_bytes()
                        .first()
                        .is_some_and(|x| (b'1'..=b'6').contains(x))
                        && s[1..].starts_with(". ")
                }) {
                    format!(
                        "{} {}",
                        "#".repeat((level.as_bytes()[0] - b'0') as usize),
                        &level[3..]
                    )
                } else if let Some(value) = line.strip_prefix("* ") {
                    format!("- {value}")
                } else if let Some(value) = line.strip_prefix("# ") {
                    format!("1. {value}")
                } else if let Some(value) = line.strip_prefix("bq. ") {
                    format!("> {value}")
                } else if line.starts_with("||") {
                    format!(
                        "{}\n|{}",
                        line.replace("||", "|"),
                        " --- |".repeat(line.matches("||").count().saturating_sub(1))
                    )
                } else {
                    line.replace("{{", "`").replace("}}", "`")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    #[derive(Default)]
    struct AdfState {
        lists: Vec<Option<usize>>,
        tables: Vec<(usize, bool, bool)>, // (cells, header, in_cell)
    }
    fn is_image_name(name: &str) -> bool {
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
        )
    }
    fn walk(v: &Value, text: &mut String, state: &mut AdfState) {
        let kind = v["type"].as_str().unwrap_or("");
        match kind {
            "heading" => text.push_str(&format!(
                "{} ",
                "#".repeat(v["attrs"]["level"].as_u64().unwrap_or(2).clamp(1, 6) as usize)
            )),
            "orderedList" => {
                let start = v["attrs"]["order"].as_u64().unwrap_or(1) as usize;
                state.lists.push(Some(start));
            }
            "bulletList" => state.lists.push(None),
            "listItem" => {
                let depth = state.lists.len().saturating_sub(1);
                let indent = "  ".repeat(depth);
                match state.lists.last_mut() {
                    Some(Some(n)) => {
                        text.push_str(&format!("{indent}{n}. "));
                        *n += 1;
                    }
                    _ => text.push_str(&format!("{indent}- ")),
                }
            }
            "blockquote" => text.push_str("> "),
            "panel" => {
                let ptype = v["attrs"]["panelType"].as_str().unwrap_or("info");
                text.push_str(&format!("> [{ptype}] "));
            }
            "codeBlock" => {
                let lang = v["attrs"]["language"].as_str().unwrap_or("").trim();
                text.push_str(&format!("~~~{lang}\n"));
            }
            "rule" => text.push_str("---\n"),
            "hardBreak" => {
                if state.tables.last().is_some_and(|t| t.2) {
                    text.push(' ');
                } else {
                    text.push('\n');
                }
            }
            "table" => state.tables.push((0, false, false)),
            "tableRow" => {
                if let Some(t) = state.tables.last_mut() {
                    t.0 = 0;
                    t.1 = false;
                }
            }
            "tableCell" | "tableHeader" => {
                if let Some(t) = state.tables.last_mut() {
                    t.0 += 1;
                    if kind == "tableHeader" {
                        t.1 = true;
                    }
                    t.2 = true;
                }
                text.push_str("| ");
            }
            "mention" | "status" => text.push_str(v["attrs"]["text"].as_str().unwrap_or("")),
            "emoji" => {
                let s = v["attrs"]["text"]
                    .as_str()
                    .or_else(|| v["attrs"]["shortName"].as_str())
                    .unwrap_or("");
                text.push_str(s);
            }
            "date" => {
                if let Some(ms) = v["attrs"]["timestamp"]
                    .as_i64()
                    .or_else(|| v["attrs"]["timestamp"].as_str()?.parse::<i64>().ok())
                {
                    if let Some(dt) = chrono::DateTime::from_timestamp_millis(ms) {
                        text.push_str(&dt.format("%Y-%m-%d").to_string());
                    }
                }
            }
            "media" => {
                let label = v["attrs"]["alt"]
                    .as_str()
                    .or_else(|| v["attrs"]["id"].as_str())
                    .unwrap_or("媒体");
                let clean = inline(label);
                let is_img = is_image_name(&clean)
                    || v["attrs"]["type"]
                        .as_str()
                        .is_some_and(|t| t.eq_ignore_ascii_case("image"));
                if is_img {
                    text.push_str(&format!("[图片 {clean}]"));
                } else {
                    text.push_str(&format!("[附件 {clean}]"));
                }
            }
            "attachment" => {
                let name = v["attrs"]["name"]
                    .as_str()
                    .or_else(|| v["attrs"]["filename"].as_str())
                    .unwrap_or("附件");
                text.push_str(&format!("[附件 {}]", inline(name)));
            }
            "inlineCard" => text.push_str(
                &v["attrs"]["url"]
                    .as_str()
                    .and_then(web_link)
                    .unwrap_or_default(),
            ),
            _ => {}
        }
        if let Some(s) = v["text"].as_str() {
            let mut value = s.to_owned();
            for m in v["marks"].as_array().into_iter().flatten() {
                value = match m["type"].as_str().unwrap_or("") {
                    "strong" => format!("**{value}**"),
                    "em" => format!("*{value}*"),
                    "code" => format!("`{value}`"),
                    "strike" => format!("~~{value}~~"),
                    "link" => m["attrs"]["href"]
                        .as_str()
                        .and_then(web_link)
                        .map(|u| format!("[{value}]({u})"))
                        .unwrap_or(value),
                    _ => value,
                }
            }
            text.push_str(&value)
        }
        for child in v["content"].as_array().into_iter().flatten() {
            walk(child, text, state);
        }
        match kind {
            "orderedList" | "bulletList" => {
                state.lists.pop();
            }
            "codeBlock" => text.push_str("\n~~~\n"),
            "tableCell" | "tableHeader" => {
                if let Some(t) = state.tables.last_mut() {
                    t.2 = false;
                }
                if !text.ends_with(' ') {
                    text.push(' ');
                }
            }
            "tableRow" => {
                text.push_str("|\n");
                if let Some(&(cells, header, _)) = state.tables.last() {
                    if header && cells > 0 {
                        text.push_str(&format!("|{}\n", " --- |".repeat(cells)));
                    }
                }
            }
            "table" => {
                state.tables.pop();
            }
            "paragraph" | "heading" | "blockquote" | "panel" => {
                if state.tables.last().is_some_and(|t| t.2) {
                    if !text.ends_with(' ') && !text.ends_with("| ") {
                        text.push(' ');
                    }
                } else {
                    text.push('\n');
                }
            }
            "mediaSingle" | "mediaGroup" => text.push('\n'),
            _ => {}
        }
    }
    let mut result = String::new();
    let mut state = AdfState::default();
    walk(v, &mut result, &mut state);
    result.trim().to_string()
}

pub(crate) fn storage_markdown(raw: &str) -> String {
    use html5gum::{Token, Tokenizer};
    use std::sync::LazyLock;
    static CDATA: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?s)<!\[CDATA\[(.*?)\]\]>").unwrap());
    let raw = CDATA.replace_all(raw, |m: &regex::Captures| {
        m[1].replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
    });
    struct TableState {
        cells: usize,
        header: bool,
        in_cell: bool,
    }
    let is_image_name = |name: &str| {
        let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
        matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
        )
    };
    let resolve_img_src = |src: &str, alt: &str| -> String {
        let s = src.trim();
        if !s.is_empty() {
            let path_part = s.split(['?', '#']).next().unwrap_or(s);
            if path_part.contains("/download/attachments/")
                || path_part.contains("/secure/attachment/")
            {
                if let Some(name) = path_part.rsplit('/').next().filter(|n| !n.is_empty()) {
                    let decoded = url::form_urlencoded::parse(format!("f={name}").as_bytes())
                        .next()
                        .map(|(_, v)| v.into_owned())
                        .unwrap_or_else(|| name.to_owned());
                    return format!("[图片 {}]", inline(&decoded));
                }
            }
            if let Some(u) = web_link(s) {
                let label = inline(alt);
                return format!("![{label}]({u})");
            }
        }
        format!("[图片 {}]", inline(alt))
    };
    let mut result = String::new();
    let mut links = vec![];
    let mut lists: Vec<Option<usize>> = vec![];
    let mut tables: Vec<TableState> = vec![];
    let mut skip = 0usize;
    let mut param_keep: Option<String> = None;
    let mut param_buf = String::new();
    let mut in_cell = false;
    for token in Tokenizer::new(raw.as_ref()).flatten() {
        match token {
            Token::StartTag(t) => {
                let attr = |name: &str| {
                    t.attributes
                        .iter()
                        .find(|(n, _)| &n[..] == name.as_bytes())
                        .map(|(_, v)| String::from_utf8_lossy(&v[..]).into_owned())
                        .unwrap_or_default()
                };
                if &t.name[..] == b"ac:parameter" {
                    let pname = attr("ac:name");
                    if matches!(pname.as_str(), "title" | "language") && !t.self_closing {
                        param_keep = Some(pname);
                        param_buf.clear();
                    } else if !t.self_closing {
                        skip += 1;
                    }
                    continue;
                }
                if matches!(&t.name[..], b"script" | b"style") {
                    if !t.self_closing {
                        skip += 1;
                    }
                    continue;
                }
                if skip > 0 || param_keep.is_some() {
                    continue;
                }
                match &t.name[..] {
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                        result.push_str(&format!("\n{} ", "#".repeat((t.name[1] - b'0') as usize)))
                    }
                    b"br" => {
                        if in_cell {
                            if !result.ends_with(' ') && !result.ends_with("| ") {
                                result.push(' ');
                            }
                        } else {
                            result.push('\n');
                        }
                    }
                    b"ol" => lists.push(Some(1)),
                    b"ul" => lists.push(None),
                    b"li" => {
                        if !result.is_empty() && !result.ends_with('\n') && !in_cell {
                            result.push('\n');
                        }
                        let depth = lists.len().saturating_sub(1);
                        let indent = "  ".repeat(depth);
                        match lists.last_mut() {
                            Some(Some(n)) => {
                                result.push_str(&format!("{indent}{n}. "));
                                *n += 1;
                            }
                            _ => result.push_str(&format!("{indent}- ")),
                        }
                    }
                    b"table" => tables.push(TableState {
                        cells: 0,
                        header: false,
                        in_cell: false,
                    }),
                    b"tr" => {
                        if let Some(tbl) = tables.last_mut() {
                            tbl.cells = 0;
                            tbl.header = false;
                        }
                        result.push('|');
                    }
                    b"th" | b"td" => {
                        if let Some(tbl) = tables.last_mut() {
                            tbl.cells += 1;
                            tbl.header |= &t.name[..] == b"th";
                            tbl.in_cell = true;
                        }
                        result.push(' ');
                        in_cell = true;
                    }
                    b"strong" | b"b" => result.push_str("**"),
                    b"i" | b"em" => result.push('*'),
                    b"code" => result.push('`'),
                    b"blockquote" => result.push_str("> "),
                    b"pre" | b"ac:plain-text-body" => result.push_str("\n~~~\n"),
                    b"a" => {
                        let u = web_link(&attr("href"));
                        if u.is_some() {
                            result.push('[')
                        }
                        links.push(u);
                    }
                    b"ri:attachment" => {
                        let name = inline(&attr("ri:filename"));
                        if is_image_name(&name) {
                            result.push_str(&format!("[图片 {name}]"));
                        } else {
                            result.push_str(&format!("[附件 {name}]"));
                        }
                    }
                    b"ri:page" => result.push_str(&inline(&attr("ri:content-title"))),
                    b"ri:url" => result.push_str(&web_link(&attr("ri:value")).unwrap_or_default()),
                    b"img" => result.push_str(&resolve_img_src(&attr("src"), &attr("alt"))),
                    _ => {}
                }
            }
            Token::EndTag(t) => {
                if &t.name[..] == b"ac:parameter" {
                    if let Some(pname) = param_keep.take() {
                        let val = param_buf.trim();
                        if !val.is_empty() && pname == "title" {
                            result.push_str(&format!("\n> {val}\n"));
                        }
                        param_buf.clear();
                    } else {
                        skip = skip.saturating_sub(1);
                    }
                    continue;
                }
                if matches!(&t.name[..], b"script" | b"style") {
                    skip = skip.saturating_sub(1);
                    continue;
                }
                if skip > 0 || param_keep.is_some() {
                    continue;
                }
                match &t.name[..] {
                    b"ol" | b"ul" => {
                        lists.pop();
                    }
                    b"p" | b"div" if in_cell => {
                        if !result.ends_with(' ') && !result.ends_with("| ") {
                            result.push(' ');
                        }
                    }
                    b"p" | b"li" | b"div" | b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6"
                    | b"blockquote"
                        if !in_cell =>
                    {
                        result.push('\n')
                    }
                    b"th" | b"td" => {
                        while result.ends_with(' ') {
                            result.pop();
                        }
                        result.push_str(" |");
                        if let Some(tbl) = tables.last_mut() {
                            tbl.in_cell = false;
                        }
                        in_cell = tables.iter().any(|tbl| tbl.in_cell);
                    }
                    b"tr" => {
                        result.push('\n');
                        if let Some(tbl) = tables.last() {
                            if tbl.header && tbl.cells > 0 {
                                result.push_str(&format!("|{}\n", " --- |".repeat(tbl.cells)));
                            }
                        }
                    }
                    b"table" => {
                        tables.pop();
                        in_cell = tables.iter().any(|tbl| tbl.in_cell);
                    }
                    b"strong" | b"b" => result.push_str("**"),
                    b"i" | b"em" => result.push('*'),
                    b"code" => result.push('`'),
                    b"pre" | b"ac:plain-text-body" => result.push_str("\n~~~\n"),
                    b"a" => {
                        if let Some(Some(link)) = links.pop() {
                            result.push_str(&format!("]({link})"))
                        }
                    }
                    _ => {}
                }
            }
            Token::String(s) => {
                if let Some(_) = &param_keep {
                    param_buf.push_str(&String::from_utf8_lossy(&s));
                } else if skip == 0 {
                    result.push_str(&String::from_utf8_lossy(&s));
                }
            }
            _ => {}
        }
    }
    result.trim().to_owned()
}
