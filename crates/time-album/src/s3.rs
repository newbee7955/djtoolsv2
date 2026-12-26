//! Pure-Rust AWS SigV4 read-only client for S3 / OSS / COS / MinIO / R2 / Custom.
use anyhow::{bail, ensure, Context, Result};
use chrono::Utc;
use dj_studio::album::S3Provider;
use ring::hmac;
use roxmltree::{Document, Node, ParsingOptions};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::net::IpAddr;
use url::Url;

#[derive(Clone, Debug)]
pub struct S3EndpointConfig {
    pub provider: S3Provider,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
    pub path_style: bool,
}

#[derive(Clone, Debug)]
pub struct S3ObjectMeta {
    pub key: String,
    pub size: u64,
    pub last_modified: i64,
}

#[derive(Clone, Debug, Default)]
pub struct ListPage {
    pub objects: Vec<S3ObjectMeta>,
    pub next_token: Option<String>,
}

const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn is_private_or_loopback(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host == "[::1]" {
        return true;
    }
    if let Ok(ip) = host.trim_matches(['[', ']']).parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => {
                v4.is_loopback()
                    || v4.is_private()
                    || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
            }
            IpAddr::V6(v6) => v6.is_loopback() || ((v6.segments()[0] & 0xfe00) == 0xfc00),
        };
    }
    host.ends_with(".local")
}

pub fn validate_endpoint(raw: &str) -> Result<Url> {
    let trimmed = raw.trim().trim_end_matches('/');
    ensure!(!trimmed.is_empty(), "请填写对象存储 Endpoint 地址");
    let parsed = Url::parse(trimmed).context("Endpoint URL 格式无效")?;
    let host = parsed.host_str().context("Endpoint 缺少主机名")?;
    ensure!(
        parsed.username().is_empty() && parsed.password().is_none(),
        "Endpoint 中禁止携带账号或密码"
    );
    ensure!(
        parsed.query().is_none() && parsed.fragment().is_none(),
        "Endpoint 中禁止包含查询参数或锚点"
    );
    if let Ok(IpAddr::V4(v4)) = host.parse::<IpAddr>() {
        ensure!(
            !v4.is_link_local(),
            "出于安全考虑，禁止访问链路本地元数据地址 (169.254.x.x)"
        );
    }
    match parsed.scheme() {
        "https" => Ok(parsed),
        "http" if is_private_or_loopback(host) => Ok(parsed),
        "http" => bail!("公网对象存储必须使用 HTTPS，仅本机或内网 NAS 允许 HTTP"),
        _ => bail!("Endpoint 仅支持 HTTPS 或内网 HTTP"),
    }
}

fn use_path_style(cfg: &S3EndpointConfig, base: &Url) -> bool {
    if cfg.path_style {
        return true;
    }
    if matches!(cfg.provider, S3Provider::Minio | S3Provider::Custom) {
        return true;
    }
    // IP endpoints must always use path-style.
    base.host_str()
        .map(|h| {
            h.trim_matches(['[', ']']).parse::<IpAddr>().is_ok()
                || h.eq_ignore_ascii_case("localhost")
        })
        .unwrap_or(true)
}

fn encode_uri_component(s: &str, encode_slash: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'~')
            || (!encode_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn sign_and_build_request_headers(
    cfg: &S3EndpointConfig,
    method: &str,
    host_header: &str,
    canonical_uri: &str,
    canonical_query: &str,
    range: Option<&str>,
) -> Vec<(&'static str, String)> {
    let now = Utc::now();
    let amz_date = now.format("%Y%m%dT%H%M%SZ").to_string();
    let date_stamp = now.format("%Y%m%d").to_string();
    let region = if cfg.region.trim().is_empty() {
        "us-east-1"
    } else {
        cfg.region.trim()
    };

    let mut canonical_headers = format!("host:{host_header}\n");
    let mut signed_headers = String::from("host");
    if let Some(r) = range {
        canonical_headers.push_str(&format!("range:{r}\n"));
        signed_headers.push_str(";range");
    }
    canonical_headers.push_str(&format!(
        "x-amz-content-sha256:{EMPTY_SHA256}\nx-amz-date:{amz_date}\n"
    ));
    signed_headers.push_str(";x-amz-content-sha256;x-amz-date");

    let canonical_request = format!(
        "{method}\n{canonical_uri}\n{canonical_query}\n{canonical_headers}\n{signed_headers}\n{EMPTY_SHA256}"
    );
    let request_hash = hex::encode(Sha256::digest(canonical_request.as_bytes()));
    let scope = format!("{date_stamp}/{region}/s3/aws4_request");
    let string_to_sign = format!("AWS4-HMAC-SHA256\n{amz_date}\n{scope}\n{request_hash}");

    let k_date = hmac::Key::new(
        hmac::HMAC_SHA256,
        format!("AWS4{}", cfg.secret_key).as_bytes(),
    );
    let k_region = hmac::Key::new(
        hmac::HMAC_SHA256,
        hmac::sign(&k_date, date_stamp.as_bytes()).as_ref(),
    );
    let k_service = hmac::Key::new(
        hmac::HMAC_SHA256,
        hmac::sign(&k_region, region.as_bytes()).as_ref(),
    );
    let k_signing = hmac::Key::new(
        hmac::HMAC_SHA256,
        hmac::sign(&k_service, b"aws4_request").as_ref(),
    );
    let k_final = hmac::Key::new(hmac::HMAC_SHA256, hmac::sign(&k_signing, b"s3").as_ref());
    // Wait: k_date -> k_region -> k_service -> k_signing order:
    let _ = k_final;
    let d1 = hmac::sign(&k_date, date_stamp.as_bytes());
    let d2 = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, d1.as_ref()),
        region.as_bytes(),
    );
    let d3 = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, d2.as_ref()), b"s3");
    let d4 = hmac::sign(
        &hmac::Key::new(hmac::HMAC_SHA256, d3.as_ref()),
        b"aws4_request",
    );
    let sig = hex::encode(
        hmac::sign(
            &hmac::Key::new(hmac::HMAC_SHA256, d4.as_ref()),
            string_to_sign.as_bytes(),
        )
        .as_ref(),
    );

    let auth = format!(
        "AWS4-HMAC-SHA256 Credential={}/{}, SignedHeaders={}, Signature={}",
        cfg.access_key.trim(),
        scope,
        signed_headers,
        sig
    );
    let mut headers = vec![
        ("Authorization", auth),
        ("x-amz-date", amz_date),
        ("x-amz-content-sha256", EMPTY_SHA256.to_string()),
    ];
    if let Some(r) = range {
        headers.push(("Range", r.to_string()));
    }
    headers
}

fn agent(proxy: Option<&str>, timeout_secs: u64) -> Result<ureq::Agent> {
    let mut builder = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(timeout_secs)))
        .max_redirects(0);
    match proxy {
        Some(p) if !p.is_empty() => {
            builder = builder.proxy(Some(ureq::Proxy::new(p)?));
        }
        _ => {}
    }
    Ok(builder.build().into())
}

fn host_and_port(url: &Url) -> String {
    let host = url.host_str().unwrap_or("");
    match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.to_string(),
    }
}

fn call_s3(
    cfg: &S3EndpointConfig,
    proxy: Option<&str>,
    bucket: Option<&str>,
    key: Option<&str>,
    query_pairs: &[(&str, &str)],
    range: Option<&str>,
    max_bytes: usize,
) -> Result<(u16, Vec<u8>)> {
    let base = validate_endpoint(&cfg.endpoint)?;
    let path_style = use_path_style(cfg, &base);
    let base_host = host_and_port(&base);
    let base_path = base.path().trim_end_matches('/');

    let (target_url_str, host_header, canonical_uri) = match bucket {
        Some(b) if !b.trim().is_empty() => {
            let b = b.trim();
            let key_part = key
                .map(|k| {
                    format!(
                        "/{}",
                        encode_uri_component(k.trim_start_matches('/'), false)
                    )
                })
                .unwrap_or_default();
            if path_style {
                let uri = format!("{base_path}/{}", encode_uri_component(b, true)) + &key_part;
                let uri = if uri.is_empty() { "/".to_string() } else { uri };
                let u = format!("{}://{}{}", base.scheme(), base_host, uri);
                (u, base_host, uri)
            } else {
                let vhost = format!("{b}.{base_host}");
                let uri = if key_part.is_empty() {
                    if base_path.is_empty() {
                        "/".to_string()
                    } else {
                        format!("{base_path}/")
                    }
                } else {
                    format!("{base_path}{key_part}")
                };
                let u = format!("{}://{}{}", base.scheme(), vhost, uri);
                (u, vhost, uri)
            }
        }
        _ => {
            let uri = if base_path.is_empty() {
                "/".to_string()
            } else {
                format!("{base_path}/")
            };
            let u = format!("{}://{}{}", base.scheme(), base_host, uri);
            (u, base_host, uri)
        }
    };

    let mut sorted_q: Vec<(String, String)> = query_pairs
        .iter()
        .map(|(k, v)| (encode_uri_component(k, true), encode_uri_component(v, true)))
        .collect();
    sorted_q.sort();
    let canonical_query = sorted_q
        .iter()
        .map(|(k, v)| format!("{k}={v}"))
        .collect::<Vec<_>>()
        .join("&");

    let full_url = if canonical_query.is_empty() {
        target_url_str
    } else {
        format!("{target_url_str}?{canonical_query}")
    };

    let hdrs = sign_and_build_request_headers(
        cfg,
        "GET",
        &host_header,
        &canonical_uri,
        &canonical_query,
        range,
    );
    let ag = agent(proxy, 30)?;
    let mut req = ag.get(&full_url);
    for (k, v) in hdrs {
        req = req.header(k, &v);
    }
    let rsp = req.call();
    match rsp {
        Ok(mut res) => {
            let status = res.status().as_u16();
            let mut buf = Vec::new();
            res.body_mut()
                .as_reader()
                .take((max_bytes + 1) as u64)
                .read_to_end(&mut buf)?;
            ensure!(buf.len() <= max_bytes, "对象响应体积超出上限");
            Ok((status, buf))
        }
        Err(ureq::Error::StatusCode(code)) => Ok((code, Vec::new())),
        Err(e) => Err(anyhow::anyhow!("连接对象存储失败：{e}")),
    }
}

pub fn list_buckets(cfg: &S3EndpointConfig, proxy: Option<&str>) -> Result<Vec<String>> {
    ensure!(
        !cfg.access_key.trim().is_empty() && !cfg.secret_key.trim().is_empty(),
        "请填写 Access Key 和 Secret Key"
    );
    let (status, body) = call_s3(cfg, proxy, None, None, &[], None, 4 * 1024 * 1024)?;
    if status == 403 {
        bail!("当前密钥没有列举存储桶权限（ListAllMyBuckets 被拒绝），请直接手动填写存储桶名称");
    }
    ensure!(status == 200, "列举存储桶失败（HTTP {status}）");
    let doc = listing(&body, "ListAllMyBucketsResult")?;
    let list = doc
        .root_element()
        .children()
        .find(|n| n.has_tag_name("Buckets"))
        .context("服务未返回存储桶列表")?;
    let mut buckets = Vec::new();
    for bucket in list.children().filter(|n| n.has_tag_name("Bucket")) {
        buckets.push(required_field(bucket, "Name")?.to_owned());
    }
    buckets.sort();
    buckets.dedup();
    Ok(buckets)
}

pub fn test_connection(cfg: &S3EndpointConfig, proxy: Option<&str>) -> Result<String> {
    ensure!(
        !cfg.access_key.trim().is_empty() && !cfg.secret_key.trim().is_empty(),
        "请填写 Access Key 和 Secret Key"
    );
    let bucket = cfg.bucket.trim();
    if !bucket.is_empty() {
        list_objects_page(cfg, proxy, None, 1)?;
        return Ok(format!(
            "已通过桶级列表权限校验：存储桶「{bucket}」可正常读取"
        ));
    }
    let buckets = list_buckets(cfg, proxy)?;
    Ok(format!("连接成功，发现 {} 个可访问存储桶", buckets.len()))
}

pub fn list_objects_page(
    cfg: &S3EndpointConfig,
    proxy: Option<&str>,
    cursor: Option<&str>,
    max_keys: usize,
) -> Result<ListPage> {
    let bucket = cfg.bucket.trim();
    ensure!(!bucket.is_empty(), "请指定存储桶名称");
    let max_keys = max_keys.clamp(1, 1000);
    let max_str = max_keys.to_string();
    let mut q: Vec<(&str, &str)> = vec![("list-type", "2"), ("max-keys", &max_str)];
    let prefix = cfg.prefix.trim().trim_start_matches('/');
    if !prefix.is_empty() {
        q.push(("prefix", prefix));
    }
    if let Some(tok) = cursor {
        q.push(("continuation-token", tok));
    }
    let (status, body) = call_s3(cfg, proxy, Some(bucket), None, &q, None, 8 * 1024 * 1024)?;
    match status {
        200 => {}
        403 => bail!("无权访问存储桶「{bucket}」（HTTP 403），请检查密钥与桶策略"),
        404 => bail!("存储桶「{bucket}」不存在或 Region/Endpoint 不匹配（HTTP 404）"),
        _ => bail!("列举对象失败（HTTP {status}）"),
    }
    // A successfully parsed final page authorizes pruning of unseen records.
    // Reject incomplete, inconsistent or scoped responses before returning any objects.
    let doc = listing(&body, "ListBucketResult")?;
    let root = doc.root_element();
    ensure!(
        root.children().filter(Node::is_text).all(|n| n
            .text()
            .unwrap_or_default()
            .trim()
            .is_empty()),
        "对象列表包含非预期文本"
    );
    let page_limit = match field(root, "MaxKeys")? {
        Some(value) => value
            .trim()
            .parse::<usize>()
            .context("对象列表分页上限无效")?
            .min(max_keys),
        None => max_keys,
    };
    ensure!(page_limit > 0, "对象列表分页上限无效");
    for (name, expected) in [
        ("Name", bucket),
        ("Prefix", prefix),
        ("ContinuationToken", cursor.unwrap_or_default()),
        ("Delimiter", ""),
        ("StartAfter", ""),
        ("EncodingType", ""),
    ] {
        ensure!(
            field(root, name)?.is_none_or(|s| s == expected),
            "对象列表与请求不符（{name}）"
        );
    }
    let truncated = required_field(root, "IsTruncated")?
        .trim()
        .parse::<bool>()
        .context("对象列表分页状态无效")?;
    let next_token = field(root, "NextContinuationToken")?.filter(|s| !s.trim().is_empty());
    ensure!(
        truncated == next_token.is_some() && (!truncated || next_token != cursor),
        "对象列表分页标记无效"
    );
    let mut objects = Vec::new();
    for block in root.children().filter(Node::is_element) {
        match block.tag_name().name() {
            "Contents" => {}
            "Name"
            | "Prefix"
            | "Delimiter"
            | "StartAfter"
            | "MaxKeys"
            | "EncodingType"
            | "KeyCount"
            | "IsTruncated"
            | "ContinuationToken"
            | "NextContinuationToken" => continue,
            _ => bail!("对象列表包含非预期内容"),
        }
        ensure!(objects.len() < page_limit, "对象列表超过每页上限");
        let key = required_field(block, "Key")?;
        ensure!(key.starts_with(prefix), "对象路径超出指定前缀");
        let size = required_field(block, "Size")?
            .trim()
            .parse::<u64>()
            .context("对象大小无效")?;
        ensure!(size <= i64::MAX as u64, "对象大小超出范围");
        let modified =
            chrono::DateTime::parse_from_rfc3339(required_field(block, "LastModified")?.trim())
                .context("对象修改时间无效")?;
        objects.push(S3ObjectMeta {
            key: key.to_owned(),
            size,
            last_modified: modified.timestamp(),
        });
    }
    if let Some(count) = field(root, "KeyCount")? {
        ensure!(
            count.trim().parse::<usize>().ok() == Some(objects.len()),
            "对象列表数量不符"
        );
    }
    Ok(ListPage {
        objects,
        next_token: next_token.map(str::to_owned),
    })
}

pub fn get_object_range(
    cfg: &S3EndpointConfig,
    proxy: Option<&str>,
    key: &str,
    start: u64,
    end: u64,
) -> Result<Vec<u8>> {
    let bucket = cfg.bucket.trim();
    ensure!(!bucket.is_empty(), "请指定存储桶名称");
    let range = format!("bytes={start}-{end}");
    let (status, body) = call_s3(
        cfg,
        proxy,
        Some(bucket),
        Some(key),
        &[],
        Some(&range),
        (end.saturating_sub(start) + 1) as usize + 65536,
    )?;
    ensure!(
        status == 200 || status == 206,
        "读取对象分片失败（HTTP {status}）"
    );
    Ok(body)
}

pub fn get_object(
    cfg: &S3EndpointConfig,
    proxy: Option<&str>,
    key: &str,
    max_bytes: usize,
) -> Result<Vec<u8>> {
    let bucket = cfg.bucket.trim();
    ensure!(!bucket.is_empty(), "请指定存储桶名称");
    let (status, body) = call_s3(cfg, proxy, Some(bucket), Some(key), &[], None, max_bytes)?;
    ensure!(
        (200..300).contains(&status),
        "下载对象失败（HTTP {status}）"
    );
    Ok(body)
}

fn listing<'a>(body: &'a [u8], root: &str) -> Result<Document<'a>> {
    let xml = std::str::from_utf8(body).context("对象存储响应编码无效")?;
    let options = ParsingOptions {
        nodes_limit: 100_000,
        ..Default::default()
    };
    let doc =
        Document::parse_with_options(xml, options).context("对象存储返回的 XML 不完整或无效")?;
    ensure!(
        doc.root_element().has_tag_name(root),
        "服务未返回预期的对象存储列表"
    );
    Ok(doc)
}

fn field<'a>(parent: Node<'a, '_>, name: &str) -> Result<Option<&'a str>> {
    let mut matches = parent.children().filter(|n| n.has_tag_name(name));
    let Some(node) = matches.next() else {
        return Ok(None);
    };
    ensure!(
        matches.next().is_none() && node.children().all(|c| c.is_text()),
        "对象存储列表字段重复或无效（{name}）"
    );
    Ok(Some(node.text().unwrap_or_default()))
}

fn required_field<'a>(parent: Node<'a, '_>, name: &str) -> Result<&'a str> {
    field(parent, name)?
        .filter(|value| !value.is_empty())
        .with_context(|| format!("对象存储列表缺少字段（{name}）"))
}
