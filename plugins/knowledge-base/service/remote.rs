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
        ureq::Error::StatusCode(n) => anyhow::anyhow!("远端请求失败，HTTP {n}"),
        _ => anyhow::anyhow!("网络连接失败，请检查地址、证书和超时"),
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
fn drafts(p: Provider, data: &Value) -> Result<Vec<Draft>> {
    match p {
        Provider::Jira => {
            let issues = data["issues"].as_array().context("Jira 响应无效")?;
            ensure!(
                data.get("nextPageToken").is_none_or(Value::is_null) && data["isLast"] != false,
                "结果超过一页，请缩小 JQL 范围后重试"
            );
            Ok(issues
                .iter()
                .filter_map(|it| {
                    let key = it["key"].as_str()?;
                    let f = &it["fields"];
                    let title = f["summary"].as_str()?;
                    let mut body = format!("{key}  {title}\n\n");
                    body.push_str(&jira_markdown(&f["description"]));
                    Some(Draft {
                        title: format!("{key} {title}"),
                        body,
                        reference: key.into(),
                        category: "Jira".into(),
                        ..Default::default()
                    })
                })
                .collect())
        }
        Provider::Confluence => {
            let body = data["body"]["storage"]["value"]
                .as_str()
                .context("页面无可读正文")?;
            Ok(vec![Draft {
                title: data["title"].as_str().context("页面无标题")?.into(),
                reference: data["id"].as_str().context("页面无标识")?.into(),
                body: storage_markdown(body),
                category: "Confluence".into(),
                ..Default::default()
            }])
        }
    }
}
pub fn fetch(s: &Endpoint, proxy: Option<&str>) -> Result<(String, Vec<Draft>)> {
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
                .append_pair("fields", "summary,description")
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
    Ok((source, drafts(s.provider, &rsp)?))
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
    fn walk(v: &Value, text: &mut String) {
        let kind = v["type"].as_str().unwrap_or("");
        match kind {
            "heading" => text.push_str(&format!(
                "{} ",
                "#".repeat(v["attrs"]["level"].as_u64().unwrap_or(2).clamp(1, 6) as usize)
            )),
            "listItem" => text.push_str("- "),
            "blockquote" => text.push_str("> "),
            "codeBlock" => text.push_str("~~~\n"),
            "hardBreak" => text.push('\n'),
            "tableCell" | "tableHeader" => text.push_str("| "),
            "mention" | "status" => text.push_str(v["attrs"]["text"].as_str().unwrap_or("")),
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
            walk(child, text);
        }
        match kind {
            "codeBlock" => text.push_str("\n~~~\n"),
            "tableRow" => text.push_str("|\n"),
            "paragraph" | "heading" | "blockquote" => text.push('\n'),
            _ => {}
        }
    }
    let mut result = String::new();
    walk(v, &mut result);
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
    let mut result = String::new();
    let mut links = vec![];
    let mut cells = 0usize;
    let mut header = false;
    let mut skip = 0usize;
    let mut ordered = false;
    let mut cell = false;
    for token in Tokenizer::new(raw.as_ref()).flatten() {
        match token {
            Token::StartTag(t) => {
                if matches!(&t.name[..], b"script" | b"style" | b"ac:parameter") {
                    if !t.self_closing {
                        skip += 1;
                    }
                    continue;
                }
                if skip > 0 {
                    continue;
                }
                let attr = |name: &str| {
                    t.attributes
                        .iter()
                        .find(|(n, _)| &n[..] == name.as_bytes())
                        .map(|(_, v)| String::from_utf8_lossy(&v[..]).into_owned())
                        .unwrap_or_default()
                };
                match &t.name[..] {
                    b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                        result.push_str(&format!("\n{} ", "#".repeat((t.name[1] - b'0') as usize)))
                    }
                    b"br" => result.push('\n'),
                    b"ol" => ordered = true,
                    b"ul" => ordered = false,
                    b"li" => result.push_str(if ordered { "1. " } else { "- " }),
                    b"tr" => {
                        cells = 0;
                        header = false;
                        result.push('|');
                    }
                    b"th" | b"td" => {
                        cells += 1;
                        header |= &t.name[..] == b"th";
                        result.push(' ');
                        cell = true;
                    }
                    b"strong" | b"b" => result.push_str("**"),
                    b"i" | b"em" => result.push('*'),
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
                        result.push_str(&format!("[图片 {}]", inline(&attr("ri:filename"))))
                    }
                    b"ri:page" => result.push_str(&inline(&attr("ri:content-title"))),
                    b"ri:url" => result.push_str(&web_link(&attr("ri:value")).unwrap_or_default()),
                    b"img" => result.push_str(&format!("[图片 {}]", inline(&attr("alt")))),
                    _ => {}
                }
            }
            Token::EndTag(t) => {
                if matches!(&t.name[..], b"script" | b"style" | b"ac:parameter") {
                    skip = skip.saturating_sub(1);
                    continue;
                }
                if skip > 0 {
                    continue;
                }
                match &t.name[..] {
                    b"p" | b"li" | b"div" | b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6"
                    | b"blockquote"
                        if !cell =>
                    {
                        result.push('\n')
                    }
                    b"th" | b"td" => {
                        result.push_str(" |");
                        cell = false;
                    }
                    b"tr" => {
                        result.push('\n');
                        if header {
                            result.push_str(&format!("|{}\n", " --- |".repeat(cells)));
                        }
                    }
                    b"strong" | b"b" => result.push_str("**"),
                    b"i" | b"em" => result.push('*'),
                    b"pre" | b"ac:plain-text-body" => result.push_str("\n~~~\n"),
                    b"a" => {
                        if let Some(Some(link)) = links.pop() {
                            result.push_str(&format!("]({link})"))
                        }
                    }
                    _ => {}
                }
            }
            Token::String(s) if skip == 0 => result.push_str(&String::from_utf8_lossy(&s)),
            _ => {}
        }
    }
    result.trim().to_owned()
}
