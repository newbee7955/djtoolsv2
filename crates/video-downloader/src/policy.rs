use anyhow::{bail, ensure, Result};
use url::Url;

const DOUYIN_LOGIN_PATHS: [&str; 4] = [
    "/aweme/v1/web/aweme/detail/",
    "/aweme/v1/web/mix/aweme/",
    "/aweme/v1/web/aweme/post/",
    "/aweme/v1/web/discover/search/",
];

const ALLOWED_EXACT_HOSTS: [&str; 7] = [
    "www.douyin.com",
    "v.douyin.com",
    "m.douyin.com",
    "ttwid.bytedance.com",
    "api.bilibili.com",
    "www.bilibili.com",
    "b23.tv",
];

const ALLOWED_WILDCARD_SUFFIXES: [&str; 8] = [
    ".douyinvod.com",
    ".amemv.com",
    ".iesdouyin.com",
    ".bilivideo.com",
    ".bilivideo.cn",
    ".hdslb.com",
    ".edge.mountaintoys.cn",
    ".douyinpic.com",
];

const EXTRA_EXACT_HOSTS: [&str; 1] = ["bili2233.cn"];
const EXTRA_WILDCARD_SUFFIXES: [&str; 2] = [".byteimg.com", ".snssdk.com"];

pub fn host_allowed(host: &str) -> bool {
    let host = host.trim().to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    ALLOWED_EXACT_HOSTS.contains(&host.as_str())
        || EXTRA_EXACT_HOSTS.contains(&host.as_str())
        || ALLOWED_WILDCARD_SUFFIXES
            .iter()
            .chain(EXTRA_WILDCARD_SUFFIXES.iter())
            .any(|suffix| host.ends_with(suffix) && host.len() > suffix.len())
}

pub fn authorize_url(raw: &str, method: &str, allow_loopback_http: bool) -> Result<Url> {
    let method = method.trim().to_ascii_uppercase();
    ensure!(
        matches!(method.as_str(), "GET" | "POST" | "HEAD"),
        "不支持的请求方式: {method}"
    );
    let url = Url::parse(raw.trim()).map_err(|_| anyhow::anyhow!("链接格式无效"))?;
    ensure!(
        url.username().is_empty() && url.password().is_none() && url.fragment().is_none(),
        "链接不能包含凭据或锚点"
    );
    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("链接缺少主机名"))?;
    if allow_loopback_http && url.scheme() == "http" && matches!(host, "127.0.0.1" | "localhost") {
        return Ok(url);
    }
    ensure!(url.scheme() == "https", "仅允许 HTTPS 安全请求");
    ensure!(host_allowed(host), "网络目标域名未获授权: {host}");
    Ok(url)
}

pub fn uses_douyin_login(url: &Url) -> bool {
    if url.scheme() != "https"
        || url.port_or_known_default() != Some(443)
        || url.host_str() != Some("www.douyin.com")
    {
        return false;
    }
    let path = url.path();
    if DOUYIN_LOGIN_PATHS.contains(&path) {
        return true;
    }
    if let Some(rest) = path.strip_prefix("/collection/") {
        return !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

/// Validates user-pasted Cookie header string and checks whether Douyin session cookies exist.
pub fn validate_cookie_header(raw: &str) -> Result<(String, bool)> {
    let trimmed = raw.trim();
    let trimmed = trimmed
        .split_once(':')
        .filter(|(key, _)| key.eq_ignore_ascii_case("Cookie"))
        .map_or(trimmed, |(_, v)| v.trim());
    ensure!(!trimmed.is_empty(), "请输入抖音 Cookie");
    ensure!(
        !trimmed
            .chars()
            .any(|c| c == '\r' || c == '\n' || c.is_control()),
        "Cookie 不能包含换行或控制字符"
    );
    ensure!(trimmed.len() <= 32768, "Cookie 长度超过限制");

    let mut normalized = Vec::new();
    let mut has_session = false;
    for part in trimmed.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let Some((name, value)) = part.split_once('=') else {
            bail!("Cookie 格式错误，应为 name=value; name2=value2");
        };
        let name = name.trim();
        let value = value.trim();
        ensure!(
            (1..=128).contains(&name.len())
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "Cookie 名称无效"
        );
        ensure!(value.len() <= 4096, "Cookie 值过长");
        if matches!(
            name,
            "sessionid" | "sessionid_ss" | "passport_csrf_token" | "LOGIN_STATUS"
        ) && !value.is_empty()
        {
            has_session = true;
        }
        normalized.push(format!("{name}={value}"));
    }
    ensure!(!normalized.is_empty(), "未解析到有效的 Cookie 字段");
    Ok((normalized.join("; "), has_session))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_policy_and_douyin_login_paths() {
        assert!(authorize_url(
            "https://www.douyin.com/video/7300000000000000000",
            "GET",
            false
        )
        .is_ok());
        assert!(authorize_url("https://v5.douyinvod.com/abc/video.mp4", "GET", false).is_ok());
        assert!(authorize_url(
            "https://upos-sz-mirrorcos.bilivideo.com/upgcxcode/1.m4s",
            "GET",
            false
        )
        .is_ok());
        assert!(authorize_url("https://xy1x2.bilivideo.cn/upgcxcode/1.m4s", "GET", false).is_ok());
        assert!(authorize_url("https://evil.example.com/a.mp4", "GET", false).is_err());
        assert!(authorize_url("http://www.douyin.com/video/1", "GET", false).is_err());
        assert!(authorize_url("https://user:pass@www.douyin.com/video/1", "GET", false).is_err());

        let u1 =
            Url::parse("https://www.douyin.com/aweme/v1/web/aweme/detail/?aweme_id=123").unwrap();
        assert!(uses_douyin_login(&u1));
        let u2 = Url::parse("https://www.douyin.com/collection/7300000000000000001").unwrap();
        assert!(uses_douyin_login(&u2));
        let u3 = Url::parse("https://v.douyin.com/abc").unwrap();
        assert!(!uses_douyin_login(&u3));
        let u4 = Url::parse("https://www.douyin.com/video/7300000000000000000").unwrap();
        assert!(!uses_douyin_login(&u4));
        let u5 = Url::parse("https://api.bilibili.com/x/web-interface/view?bvid=BV1xx").unwrap();
        assert!(!uses_douyin_login(&u5));
    }

    #[test]
    fn cookie_validation() {
        let (norm, has_sess) = validate_cookie_header("ttwid=abc; sessionid=xyz123; ").unwrap();
        assert_eq!(norm, "ttwid=abc; sessionid=xyz123");
        assert!(has_sess);

        let (_, no_sess) = validate_cookie_header("ttwid=abc").unwrap();
        assert!(!no_sess);

        assert!(validate_cookie_header("bad\r\ncookie=1").is_err());
        assert!(validate_cookie_header("invalid_pair").is_err());
    }
}
