//! S3-compatible endpoints only. No redirects, environment credentials or implicit retries.
use super::*;
use chrono::Utc;
use ring::hmac;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Duration;
use url::Url;

pub(super) type Reply = ureq::http::Response<ureq::Body>;
type Query<'a> = &'a [(&'a str, &'a str)];
fn encode(s: &str, path: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"-._~".contains(&c) || (path && c == b'/') {
            out.push(c as char)
        } else {
            use std::fmt::Write;
            write!(out, "%{c:02X}").unwrap();
        }
    }
    out
}
fn query(pairs: Query) -> String {
    let mut fields = pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k, false), encode(v, false)))
        .collect::<Vec<_>>();
    fields.sort();
    fields.join("&")
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}
fn signature(secret: &str, region: &str, date: &str, scope: &str, request: &str) -> String {
    let mut key = hmac::Key::new(hmac::HMAC_SHA256, format!("AWS4{secret}").as_bytes());
    for part in [&date[..8], region, "s3", "aws4_request"] {
        key = hmac::Key::new(
            hmac::HMAC_SHA256,
            hmac::sign(&key, part.as_bytes()).as_ref(),
        );
    }
    let text = format!(
        "AWS4-HMAC-SHA256\n{date}\n{scope}\n{}",
        digest(request.as_bytes())
    );
    hex::encode(hmac::sign(&key, text.as_bytes()).as_ref())
}
fn endpoint(raw: &str, tls: bool, cdn: bool) -> Result<Url> {
    let scheme = if tls { "https" } else { "http" };
    let url = if raw.contains("://") {
        Url::parse(raw)
    } else {
        Url::parse(&format!("{scheme}://{raw}"))
    }
    .map_err(|_| anyhow!("域名格式无效"))?;
    ensure!(
        url.host().is_some()
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none()
            && (cdn || url.path() == "/")
            && !raw.contains(['\\', '@', '<', '>'])
            && raw.len() <= 512,
        "仅填写服务域名与端口，禁止凭据或查询参数"
    );
    ensure!(url.scheme() == scheme, "地址协议与 TLS 开关不一致");
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => {
            ensure!(!ip.is_link_local(), "禁止链路本地地址");
            ip.is_private() || ip.is_loopback()
        }
        Some(url::Host::Ipv6(ip)) => {
            ensure!(!ip.is_unicast_link_local(), "禁止链路本地地址");
            ip.is_unique_local() || ip.is_loopback()
        }
        _ => {
            url.host_str() == Some("localhost")
                || url.host_str().is_some_and(|s| s.ends_with(".local"))
        }
    };
    ensure!(tls || local, "公网端点必须启用 HTTPS");
    Ok(url)
}
pub(super) fn bucket_ok(s: &str) -> bool {
    (1..=128).contains(&s.len())
        && s.bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"-._".contains(&x))
        && !s.contains("..")
        && !s.starts_with('.')
        && !s.ends_with('.')
}
fn valid_key(s: &str) -> bool {
    s.len() <= 1024
        && !s.split('/').any(|part| matches!(part, "." | ".."))
        && !s.chars().any(char::is_control)
}
#[derive(Clone)]
pub(super) struct S3 {
    pub account: Account,
    base: Url,
    agent: ureq::Agent,
}
impl S3 {
    pub fn new(account: Account) -> Result<Self> {
        let p = &account.profile;
        ensure!(
            !p.region.is_empty()
                && p.region.len() <= 80
                && p.region
                    .bytes()
                    .all(|x| x.is_ascii_alphanumeric() || x == b'-'),
            "区域格式无效"
        );
        ensure!(p.bucket.is_empty() || bucket_ok(&p.bucket), "桶名无效");
        ensure!(
            (1..=256).contains(&account.auth.access.len())
                && account
                    .auth
                    .access
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                && (1..=1024).contains(&account.auth.secret.len()),
            "请填写有效的 Access Key 和 Secret Key"
        );
        let base = endpoint(&p.endpoint, p.tls, false)?;
        if !p.cdn.is_empty() {
            endpoint(&p.cdn, !p.cdn.starts_with("http://"), true)?;
        }
        let agent = ureq::Agent::config_builder()
            .proxy(None)
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(8)))
            .timeout_global(Some(Duration::from_secs(180)))
            .timeout_per_read(Some(Duration::from_secs(20)))
            .timeout_per_write(Some(Duration::from_secs(20)))
            .build()
            .into();
        Ok(Self {
            account,
            base,
            agent,
        })
    }
    fn target(&self, bucket: &str, key: &str) -> Result<(String, String)> {
        ensure!(bucket.is_empty() || bucket_ok(bucket), "桶名无效");
        ensure!(valid_key(key), "对象键含不安全的路径段或超出长度限制");
        let mut host = self.base[url::Position::BeforeHost..url::Position::AfterPort].to_owned();
        let mut path = String::from("/");
        if !bucket.is_empty() {
            if self.account.profile.path_style
                || self.base.domain().is_none()
                || self.base.domain() == Some("localhost")
            {
                path.push_str(bucket);
                path.push('/');
            } else {
                ensure!(
                    bucket == bucket.to_ascii_lowercase(),
                    "虚拟主机模式需要小写桶名"
                );
                host = format!("{bucket}.{host}");
            }
        }
        path.push_str(&encode(key, true));
        Ok((host, path))
    }
    pub fn link(&self, bucket: &str, key: &str, ttl: Option<u32>) -> Result<String> {
        let (host, path) = self.target(bucket, key)?;
        let raw = format!("{}://{host}{path}", self.base.scheme());
        let p = &self.account.profile;
        let Some(ttl) = ttl else {
            return if p.cdn.is_empty() {
                Ok(raw)
            } else {
                let cdn = endpoint(&p.cdn, !p.cdn.starts_with("http://"), true)?;
                Ok(format!(
                    "{}/{}",
                    cdn.as_str().trim_end_matches('/'),
                    encode(key, true)
                ))
            };
        };
        ensure!((1..=604800).contains(&ttl), "有效期为 1 秒至 7 天");
        let now = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let scope = format!("{}/{}/s3/aws4_request", &now[..8], p.region);
        let q = query(&[
            ("X-Amz-Algorithm", "AWS4-HMAC-SHA256"),
            (
                "X-Amz-Credential",
                &format!("{}/{scope}", self.account.auth.access),
            ),
            ("X-Amz-Date", &now),
            ("X-Amz-Expires", &ttl.to_string()),
            ("X-Amz-SignedHeaders", "host"),
        ]);
        let req = format!("GET\n{path}\n{q}\nhost:{host}\n\nhost\nUNSIGNED-PAYLOAD");
        let sig = signature(&self.account.auth.secret, &p.region, &now, &scope, &req);
        Ok(format!("{raw}?{q}&X-Amz-Signature={sig}"))
    }
    pub fn request(
        &self,
        method: &str,
        bucket: &str,
        key: &str,
        pairs: Query,
        headers: Query,
        data: &[u8],
    ) -> Result<Reply> {
        let (host, path) = self.target(bucket, key)?;
        let q = query(pairs);
        let mut target = format!("{}://{host}{path}", self.base.scheme());
        if !q.is_empty() {
            target.push('?');
            target.push_str(&q);
        }
        let now = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let region = &self.account.profile.region;
        let scope = format!("{}/{region}/s3/aws4_request", &now[..8]);
        let hash = digest(data);
        let mut h = BTreeMap::from([
            ("host", host.as_str()),
            ("x-amz-date", now.as_str()),
            ("x-amz-content-sha256", hash.as_str()),
        ]);
        h.extend(headers.iter().copied());
        let names = h.keys().copied().collect::<Vec<_>>().join(";");
        let canonical = h
            .iter()
            .map(|(k, v)| format!("{k}:{v}\n"))
            .collect::<String>();
        let req = format!("{method}\n{path}\n{q}\n{canonical}\n{names}\n{hash}");
        let auth = &self.account.auth;
        let sig = signature(&auth.secret, region, &now, &scope, &req);
        let mut builder=ureq::http::Request::builder().method(method).uri(target)
            .header("authorization",format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={sig}",auth.access))
            .header("accept-encoding","identity");
        for (name, value) in h {
            builder = builder.header(name, value);
        }
        let request = builder.body(data).map_err(|_| anyhow!("请求参数无效"))?;
        let reply = self
            .agent
            .run(request)
            .map_err(|_| anyhow!("无法连接服务或请求超时，请检查地址、网络与 TLS"))?;
        let status = reply.status().as_u16();
        if !(200..300).contains(&status) {
            let msg = match status {
                301 | 302 | 307 | 308 => "拒绝重定向，请检查区域与端点",
                401 | 403 => "请检查权限、签名、区域与系统时间",
                404 => "对象或桶不存在",
                409 | 412 => "目标已存在或源对象已变化",
                _ => "请求失败",
            };
            bail!("HTTP {status} · {msg}");
        }
        Ok(reply)
    }
    pub fn buckets(&self) -> Result<Vec<String>> {
        let xml = xml(self.request("GET", "", "", &[], &[], &[])?)?;
        let doc = parse(&xml)?;
        ensure!(
            doc.root_element().has_tag_name("ListAllMyBucketsResult"),
            "未返回 S3 存储桶列表"
        );
        Ok(doc
            .descendants()
            .filter(|n| n.has_tag_name("Bucket"))
            .map(|n| field(n, "Name"))
            .filter(|s| bucket_ok(s))
            .take(10000)
            .collect())
    }
    pub fn list(&self, bucket: &str, prefix: &str, token: &str) -> Result<(Vec<Item>, String)> {
        ensure!(!bucket.is_empty() && valid_key(prefix), "桶或前缀无效");
        let mut q = vec![
            ("delimiter", "/"),
            ("list-type", "2"),
            ("max-keys", "200"),
            ("prefix", prefix),
        ];
        if !token.is_empty() {
            q.push(("continuation-token", token));
        }
        let xml = xml(self.request("GET", bucket, "", &q, &[], &[])?)?;
        let doc = parse(&xml)?;
        let root = doc.root_element();
        ensure!(root.has_tag_name("ListBucketResult"), "未返回 S3 对象列表");
        let mut items = Vec::new();
        for n in root
            .children()
            .filter(|n| n.has_tag_name("Contents") || n.has_tag_name("CommonPrefixes"))
        {
            let folder = n.has_tag_name("CommonPrefixes");
            let key = field(n, if folder { "Prefix" } else { "Key" });
            if key == prefix || !key.starts_with(prefix) || !valid_key(&key) {
                continue;
            }
            let leaf = &key[prefix.len()..];
            if leaf.trim_end_matches('/').contains('/') || folder != key.ends_with('/') {
                continue;
            }
            let modified = field(n, "LastModified");
            let etag = field(n, "ETag");
            let class = field(n, "StorageClass");
            ensure!(
                modified.len() <= 128 && etag.len() <= 256 && class.len() <= 128,
                "对象元数据长度异常"
            );
            items.push(Item {
                key,
                folder,
                size: if folder {
                    0
                } else {
                    field(n, "Size").parse().context("对象大小无效")?
                },
                modified,
                etag,
                class,
                ..Default::default()
            });
            ensure!(items.len() <= 1000, "列表页过大");
        }
        let next = field(root, "NextContinuationToken");
        ensure!(
            field(root, "IsTruncated") != "true" || (!next.is_empty() && next != token),
            "分页令牌无效"
        );
        Ok((items, next))
    }
    pub fn copy(&self, bucket: &str, from: &Item, to: &str) -> Result<()> {
        let source = format!("/{bucket}/{}", encode(&from.key, true));
        let mut headers = vec![
            ("x-amz-copy-source", source.as_str()),
            ("if-none-match", "*"),
        ];
        if !from.etag.is_empty() {
            headers.push(("x-amz-copy-source-if-match", &from.etag));
        }
        let response = xml(self.request("PUT", bucket, to, &[], &headers, &[])?)?;
        ensure!(
            parse(&response)?
                .root_element()
                .has_tag_name("CopyObjectResult"),
            "服务未确认复制，已保留原对象"
        );
        Ok(())
    }
}
pub(super) fn xml(mut reply: Reply) -> Result<String> {
    reply
        .body_mut()
        .with_config()
        .limit(4 * 1024 * 1024)
        .read_to_string()
        .map_err(|_| anyhow!("读取服务响应失败或超过 4 MiB"))
}
pub(super) fn parse(xml: &str) -> Result<roxmltree::Document<'_>> {
    roxmltree::Document::parse(xml).map_err(|_| anyhow!("服务返回了无效 XML"))
}
pub(super) fn field(n: roxmltree::Node<'_, '_>, name: &str) -> String {
    n.children()
        .find(|x| x.has_tag_name(name))
        .and_then(|x| x.text())
        .unwrap_or_default()
        .to_string()
}
