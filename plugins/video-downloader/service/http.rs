use anyhow::{anyhow, bail, ensure, Context, Result};
use dj_video_downloader::{
    douyin::parse_ttwid_from_set_cookie,
    policy::{authorize_url, uses_douyin_login},
};
use serde_json::Value;
use std::{
    io::Read,
    sync::Mutex,
    time::{Duration, Instant},
};
use url::Url;

const MAX_REDIRECTS: usize = 8;
const MAX_TEXT_BODY: usize = 32 * 1024 * 1024;
const TTWID_TTL: Duration = Duration::from_secs(30 * 60);

struct CachedTtwid {
    value: String,
    fetched_at: Instant,
}

static TTWID_CACHE: Mutex<Option<CachedTtwid>> = Mutex::new(None);

pub struct HttpResponse {
    pub status: u16,
    pub final_url: String,
    pub location: Option<String>,
    pub body: Vec<u8>,
}

pub fn get_dynamic_ttwid(proxy: Option<&str>) -> Option<String> {
    if let Ok(guard) = TTWID_CACHE.lock() {
        if let Some(c) = guard.as_ref() {
            if c.fetched_at.elapsed() < TTWID_TTL && !c.value.is_empty() {
                return Some(c.value.clone());
            }
        }
    }
    let agent = crate::net::agent(proxy, 15).ok()?;
    let payload = serde_json::json!({
        "aid": 1768,
        "union": true,
        "needFid": false,
        "service": "www.ixigua.com",
        "region": "cn",
        "migrate_info": { "ticket": "", "source": "node" },
        "cbUrlProtocol": "https"
    });
    let req = ureq::http::Request::builder()
        .uri("https://ttwid.bytedance.com/ttwid/union/register/")
        .method("POST")
        .header("content-type", "application/json")
        .body(serde_json::to_vec(&payload).ok()?)
        .ok()?;
    let resp = agent.run(req).ok()?;
    let set_cookies: Vec<&str> = resp
        .headers()
        .get_all("set-cookie")
        .iter()
        .filter_map(|v| v.to_str().ok())
        .collect();
    let ttwid = parse_ttwid_from_set_cookie(set_cookies)?;
    if let Ok(mut guard) = TTWID_CACHE.lock() {
        *guard = Some(CachedTtwid {
            value: ttwid.clone(),
            fetched_at: Instant::now(),
        });
    }
    Some(ttwid)
}

fn same_origin(a: &Url, b: &Url) -> bool {
    a.scheme() == b.scheme()
        && a.host_str() == b.host_str()
        && a.port_or_known_default() == b.port_or_known_default()
}

pub fn build_douyin_cookie_header(ttwid: Option<&str>, user_cookie: &str) -> String {
    let mut parts = Vec::new();
    if let Some(t) = ttwid.filter(|s| !s.is_empty()) {
        if !user_cookie.contains("ttwid=") {
            parts.push(format!("ttwid={t}"));
        }
    }
    if !user_cookie.trim().is_empty() {
        parts.push(user_cookie.trim().to_string());
    }
    parts.join("; ")
}

pub fn request_bytes(
    url: &str,
    headers: &[(&str, &str)],
    proxy: Option<&str>,
    douyin_cookie: Option<&str>,
    timeout_secs: u64,
    allow_loopback_http: bool,
) -> Result<HttpResponse> {
    let mut current = authorize_url(url, "GET", allow_loopback_http)?;
    let initial_origin = current.clone();
    let agent = crate::net::agent(proxy, timeout_secs)?;

    for hop in 0..=MAX_REDIRECTS {
        let same = same_origin(&initial_origin, &current);
        let mut builder = ureq::http::Request::builder()
            .uri(current.as_str())
            .method("GET");
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("cookie") {
                continue;
            }
            if !same
                && (k.eq_ignore_ascii_case("referer") || k.eq_ignore_ascii_case("authorization"))
            {
                continue;
            }
            builder = builder.header(*k, *v);
        }
        if same && uses_douyin_login(&initial_origin) && uses_douyin_login(&current) {
            let ttwid = get_dynamic_ttwid(proxy);
            let cookie_val =
                build_douyin_cookie_header(ttwid.as_deref(), douyin_cookie.unwrap_or(""));
            if !cookie_val.is_empty() {
                builder = builder.header("Cookie", cookie_val);
            }
            builder = builder.header("Referer", "https://www.douyin.com/");
        }
        let req = builder.body(()).map_err(|_| anyhow!("HTTP 请求构建失败"))?;
        let resp = agent.run(req).map_err(|e| match e {
            ureq::Error::StatusCode(code) => anyhow!("HTTP 状态异常: {code}"),
            ureq::Error::Timeout(_) => anyhow!("网络请求超时"),
            _ => anyhow!("网络请求失败，请检查网络或代理设置"),
        })?;
        let status = resp.status().as_u16();
        let location = resp
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let Some(loc) = location else {
                bail!("重定向响应缺少 Location");
            };
            ensure!(hop < MAX_REDIRECTS, "重定向次数过多");
            let next_url = current.join(&loc).map_err(|_| anyhow!("重定向目标无效"))?;
            current = authorize_url(next_url.as_str(), "GET", allow_loopback_http)?;
            continue;
        }
        let mut body = Vec::new();
        resp.into_body()
            .into_reader()
            .take((MAX_TEXT_BODY + 1) as u64)
            .read_to_end(&mut body)
            .context("读取网络响应失败")?;
        ensure!(body.len() <= MAX_TEXT_BODY, "网络响应体过大");
        return Ok(HttpResponse {
            status,
            final_url: current.to_string(),
            location,
            body,
        });
    }
    bail!("重定向次数过多")
}

pub fn request_json(
    url: &str,
    headers: &[(&str, &str)],
    proxy: Option<&str>,
    douyin_cookie: Option<&str>,
    timeout_secs: u64,
) -> Result<Value> {
    let resp = request_bytes(url, headers, proxy, douyin_cookie, timeout_secs, false)?;
    ensure!(
        (200..300).contains(&resp.status),
        "接口返回异常状态码: HTTP {}",
        resp.status
    );
    serde_json::from_slice(&resp.body).context("接口返回非有效 JSON")
}

pub fn open_stream_with_redirects(
    url: &str,
    headers: &[(&str, &str)],
    proxy: Option<&str>,
    timeout_secs: u64,
    allow_loopback_http: bool,
) -> Result<(u64, Box<dyn Read + Send>)> {
    let mut current = authorize_url(url, "GET", allow_loopback_http)?;
    let initial_origin = current.clone();
    let agent = crate::net::agent(proxy, timeout_secs)?;

    for hop in 0..=MAX_REDIRECTS {
        let same = same_origin(&initial_origin, &current);
        let mut builder = ureq::http::Request::builder()
            .uri(current.as_str())
            .method("GET");
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("cookie") {
                continue;
            }
            if !same
                && (k.eq_ignore_ascii_case("referer") || k.eq_ignore_ascii_case("authorization"))
            {
                continue;
            }
            builder = builder.header(*k, *v);
        }
        let req = builder.body(()).map_err(|_| anyhow!("下载请求构建失败"))?;
        let resp = agent.run(req).map_err(|e| match e {
            ureq::Error::StatusCode(code) => anyhow!("HTTP 状态异常: {code}"),
            ureq::Error::Timeout(_) => anyhow!("下载连接超时"),
            _ => anyhow!("下载连接失败"),
        })?;
        let status = resp.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let loc = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .context("重定向缺少 Location")?;
            ensure!(hop < MAX_REDIRECTS, "下载重定向次数过多");
            let next_url = current.join(loc).map_err(|_| anyhow!("重定向目标无效"))?;
            current = authorize_url(next_url.as_str(), "GET", allow_loopback_http)?;
            continue;
        }
        ensure!((200..300).contains(&status), "HTTP 状态异常: {status}");
        let total = resp
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        return Ok((total, Box::new(resp.into_body().into_reader())));
    }
    bail!("下载重定向次数过多")
}
