//! Explicit HTTPS downloads. Custom feeds and links never follow redirects.
use super::*;
use dj_studio::prefs::Package;
use semver::Version;
use std::io::{Read, Seek, Write};

const MAX: u64 = 512 << 20;

pub(super) fn hash_ok(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn url(text: &str, suffix: &str) -> Result<()> {
    let parsed = url::Url::parse(text).map_err(|_| anyhow::anyhow!("链接格式无效"))?;
    ensure!(
        text.len() <= 2048
            && text.starts_with("https://")
            && parsed.has_host()
            && parsed.scheme() == "https"
            && parsed.username().is_empty()
            && parsed.password().is_none()
            && parsed.query().is_none()
            && parsed.fragment().is_none()
            && !text.contains(['@', '\\', '%'])
            && !text.chars().any(|c| c.is_whitespace() || c.is_control())
            && parsed.path().to_ascii_lowercase().ends_with(suffix),
        "仅接受可信 HTTPS {suffix} 直链，请勿包含账号、查询参数或转义字符"
    );
    Ok(())
}

pub(super) fn feed(value: &str) -> Result<()> {
    url(value, ".json")?;
    ensure!(
        !value.to_ascii_lowercase().contains("/app-version.json"),
        "请使用豆角 2.x 独立的清单地址，不能使用旧版渠道"
    );
    Ok(())
}

fn get_with(agent: ureq::Agent, url: &str) -> Result<(impl Read, Option<u64>)> {
    let response = agent
        .get(url)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|_| anyhow::anyhow!("请求失败，请确认网络、证书和直链是否有效"))?;
    ensure!(
        response.status().as_u16() == 200,
        "需要直接返回文件的 HTTPS 链接，不允许跳转"
    );
    let len = response
        .headers()
        .get("Content-Length")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse().ok());
    ensure!(len.is_none_or(|n| n <= MAX), "下载超过 512 MiB");
    Ok((response.into_body().into_reader(), len))
}

fn get(proxy: Option<&str>, url: &str, seconds: u64) -> Result<(impl Read, Option<u64>)> {
    let agent = crate::net::agent(proxy, seconds).map_err(|_| anyhow::anyhow!("代理设置无效"))?;
    get_with(agent, url)
}

fn get_download(proxy: Option<&str>, url: &str, seconds: u64) -> Result<(impl Read, Option<u64>)> {
    let agent =
        crate::net::download_agent(proxy, seconds).map_err(|_| anyhow::anyhow!("代理设置无效"))?;
    get_with(agent, url)
}

pub(super) fn manifest(source: impl Read) -> Result<Package> {
    let mut bytes = Vec::new();
    source
        .take(16_385)
        .read_to_end(&mut bytes)
        .context("更新清单读取失败")?;
    ensure!(bytes.len() <= 16_384, "更新清单不能超过 16 KiB");
    let candidate: Package =
        serde_json::from_slice(bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes))
            .map_err(|_| anyhow::anyhow!("清单必须仅包含 version、url 和 sha256 三个字符串字段"))?;
    ensure!(
        candidate.version.len() <= 100
            && Version::parse(&candidate.version).is_ok_and(|v| v.major == 2),
        "仅支持豆角 2.x 的版本号"
    );
    url(&candidate.url, ".zip")?;
    ensure!(
        hash_ok(&candidate.sha256),
        "便携包需要 64 位十六进制 SHA-256"
    );
    Ok(candidate)
}

pub(super) fn check(address: &str, proxy: Option<&str>) -> Result<(String, Option<Package>)> {
    feed(address)?;
    let candidate = manifest(get(proxy, address, 15)?.0)?;
    let newer = Version::parse(&candidate.version)?
        .cmp_precedence(&Version::parse(host_version())?)
        .is_gt();
    let label = if newer {
        "发现更高版本"
    } else {
        "此清单未提供更高版本"
    };
    Ok((
        format!("{label} · v{}", candidate.version),
        newer.then_some(candidate),
    ))
}

fn destination<'a>(root: &Path, target: &'a str) -> Result<&'a Path> {
    let path = crate::session::local_file(target)?;
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("zip")),
        "请保存为 .zip 文件"
    );
    let parent = path
        .parent()
        .and_then(Path::to_str)
        .context("缺少保存目录")?;
    custom_dir(root, parent)?;
    ensure!(!path.try_exists()?, "文件已存在，请另选一个新文件名");
    Ok(path)
}

#[cfg(test)]
pub(super) fn save(
    root: &Path,
    target: &str,
    candidate: &Package,
    source: impl Read,
) -> Result<String> {
    save_stream(root, target, candidate, source, None)
}

fn save_stream(
    root: &Path,
    target: &str,
    candidate: &Package,
    mut source: impl Read,
    total: Option<u64>,
) -> Result<String> {
    let file = destination(root, target)?;
    let _pins = crate::session::pinned_local(file, false)?;
    let mut temp = tempfile::NamedTempFile::new_in(file.parent().context("缺少保存目录")?)?;
    let mut bytes = [0u8; 65536];
    let mut digest = Sha256::new();
    let mut size = 0u64;
    let start = std::time::Instant::now();
    let mut last_report = start;
    loop {
        crate::progress::check()?;
        let n = source
            .read(&mut bytes)
            .context("下载中断，请重新检查清单")?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= MAX, "下载超过 512 MiB，已取消");
        digest.update(&bytes[..n]);
        temp.write_all(&bytes[..n])?;
        if last_report.elapsed().as_millis() >= 200 || total == Some(size) {
            last_report = std::time::Instant::now();
            let msg = format!(
                "下载便携包 v{} · {}",
                candidate.version,
                progress_text(size, total, start.elapsed().as_secs_f64())
            );
            if let Some(n) = total.filter(|n| *n > 0) {
                let pct = ((size * 80) / n).min(80) as u8;
                crate::progress::report_progress(msg, pct);
            } else {
                crate::progress::report(&msg);
            }
        }
    }
    ensure!(total.is_none_or(|n| n == size), "下载不完整，请重新下载");
    crate::progress::report_progress("下载完成，正在核验摘要与包内文件", 80);
    ensure!(
        hex::encode(digest.finalize()).eq_ignore_ascii_case(&candidate.sha256),
        "便携包 SHA-256 与在线清单不一致，未保存文件"
    );
    temp.as_file().sync_all()?;
    let mut input = temp.as_file().try_clone()?;
    input.rewind()?;
    let (newer, summary) = package::verify(input, Some(&candidate.version))?;
    ensure!(newer, "仅可下载高于当前版本的 2.x 便携包");
    temp.persist_noclobber(file)
        .context("无法保存，请选择未被占用的新文件名")?;
    Ok(summary)
}

pub(super) fn download(
    root: &Path,
    target: &str,
    candidate: &Package,
    proxy: Option<&str>,
) -> Result<String> {
    destination(root, target)?;
    let (source, total) = get_download(proxy, &candidate.url, 180)?;
    save_stream(root, target, candidate, source, total)
}

pub(super) fn component(
    root: &Path,
    address: &str,
    hash: &str,
    proxy: Option<&str>,
) -> Result<(String, String)> {
    url(address, ".exe")?;
    ensure!(hash_ok(hash), "请填写 64 位十六进制 SHA-256");
    media::store(root, get_download(proxy, address, 180)?.0, Some(hash))
}

fn progress_text(size: u64, total: Option<u64>, seconds: f64) -> String {
    let mib = size as f64 / 1048576.;
    let amount = match total.filter(|n| *n > 0) {
        Some(n) => format!(
            "{:.1}% · {mib:.1} / {:.1} MiB",
            size as f64 * 100. / n as f64,
            n as f64 / 1048576.
        ),
        None => format!("{mib:.1} MiB · 总量未知"),
    };
    format!("{amount} · {:.2} MiB/s", mib / seconds.max(0.001))
}

const ASSET: &str = "ffmpeg-win32-x64.gz";
const RELEASE: &str = "https://api.github.com/repos/eugeneware/ffmpeg-static/releases/latest";
fn release_asset(data: &[u8]) -> Result<(String, String, u64)> {
    ensure!(data.len() <= 512 * 1024, "组件清单过大");
    let release: Value = serde_json::from_slice(data)?;
    ensure!(
        release["draft"] == false && release["prerelease"] == false,
        "仅支持正式发布"
    );
    let tag = release["tag_name"].as_str().context("缺少组件版本")?;
    ensure!(
        tag.len() <= 64
            && tag.starts_with('b')
            && tag[1..].split('.').count() >= 2
            && tag[1..]
                .split('.')
                .all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())),
        "组件版本无效"
    );
    let asset = release["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|v| v["name"] == ASSET))
        .context("未发布 Windows x64 组件")?;
    let link =
        format!("https://github.com/eugeneware/ffmpeg-static/releases/download/{tag}/{ASSET}");
    ensure!(asset["browser_download_url"] == link, "发布链接与预期不符");
    let digest = asset["digest"]
        .as_str()
        .and_then(|s| s.strip_prefix("sha256:"))
        .filter(|s| hash_ok(s))
        .context("发布方未提供 SHA-256，已停止下载。请改用已核验的本机文件")?;
    let size = asset["size"]
        .as_u64()
        .filter(|n| (1..=MAX).contains(n))
        .context("组件大小无效")?;
    Ok((link, digest.to_owned(), size))
}
fn asset_cdn(link: &str) -> Result<()> {
    let u = url::Url::parse(link)?;
    ensure!(
        u.scheme() == "https"
            && u.host_str() == Some("release-assets.githubusercontent.com")
            && u.username().is_empty()
            && u.password().is_none()
            && u.port().is_none()
            && u.fragment().is_none()
            && link.starts_with("https://release-assets.githubusercontent.com/"),
        "不受信任的组件下载地址"
    );
    Ok(())
}

// GitHub API limits need not block access to Releases. A received document
// still has to pass all the normal tag, origin, size and digest checks.
fn component_source(data: Option<&[u8]>) -> Result<(String, String, u64)> {
    if let Some(data) = data {
        return release_asset(data);
    }
    crate::progress::report_progress("发布接口暂不可用，正在下载已核验的 ffmpeg-static b6.1.1", 0);
    Ok((
        format!("https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/{ASSET}"),
        "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77".into(),
        29_581_307,
    ))
}

pub(super) fn official_component(root: &Path, proxy: Option<&str>) -> Result<(String, String)> {
    crate::progress::report_progress("正在读取 ffmpeg-static 正式版清单", 0);
    let meta = crate::net::download_agent(proxy, 12)?
        .get(RELEASE)
        .header("User-Agent", "Doujiao-Desktop-2")
        .header("Accept", "application/vnd.github+json")
        .call();
    let data = match meta {
        Ok(meta) => {
            ensure!(meta.status().as_u16() == 200, "组件清单响应异常");
            let mut bytes = Vec::new();
            meta.into_body()
                .into_reader()
                .take(512 * 1024 + 1)
                .read_to_end(&mut bytes)
                .ok()
                .map(|_| bytes)
        }
        Err(ureq::Error::StatusCode(code)) if !matches!(code, 403 | 429 | 500..=599) => {
            anyhow::bail!("GitHub 发布接口返回 HTTP {code}，请检查代理设置或导入本地 FFmpeg")
        }
        Err(_) => None,
    };
    crate::progress::check()?;
    let (url, hash, total) = component_source(data.as_deref())?;
    let agent = crate::net::download_agent(proxy, 600)?;
    let mut response = agent
        .get(&url)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|_| {
            anyhow::anyhow!(
                "无法连接 GitHub 组件下载地址，请检查网络与代理后重试，或导入本地 FFmpeg"
            )
        })?;
    // One explicitly approved GitHub release CDN, no arbitrary redirects,
    // no forwarded credentials, no signed URL in progress/error output.
    if response.status().as_u16() == 302 {
        let cdn = response
            .headers()
            .get("Location")
            .and_then(|s| s.to_str().ok())
            .context("缺少下载地址")?;
        asset_cdn(cdn)?;
        response = agent
            .get(cdn)
            .header("Accept-Encoding", "identity")
            .call()
            .map_err(|_| anyhow::anyhow!("无法从组件发布 CDN 下载"))?;
    }
    ensure!(response.status().as_u16() == 200, "组件下载失败");
    let mut reader = response.into_body().into_reader();
    let mut compressed = tempfile::tempfile()?;
    let mut buf = [0u8; 65536];
    let mut size = 0;
    let mut digest = Sha256::new();
    let start = std::time::Instant::now();
    let mut last_report = start - std::time::Duration::from_secs(1);
    loop {
        crate::progress::check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        size += n as u64;
        ensure!(size <= total, "压缩包超过清单标注的长度");
        compressed.write_all(&buf[..n])?;
        digest.update(&buf[..n]);
        if last_report.elapsed().as_millis() >= 200 || size == total {
            last_report = std::time::Instant::now();
            let pct = if total > 0 {
                ((size * 100) / total).min(98) as u8
            } else {
                0
            };
            crate::progress::report_progress(
                format!(
                    "FFmpeg · {}",
                    progress_text(size, Some(total), start.elapsed().as_secs_f64())
                ),
                pct,
            );
        }
    }
    ensure!(
        size == total && hex::encode(digest.finalize()).eq_ignore_ascii_case(&hash),
        "组件下载不完整或摘要不符"
    );
    compressed.rewind()?;
    crate::progress::report_progress("正在解压并核对 Windows x64 组件", 99);
    media::store(root, flate2::read::GzDecoder::new(compressed), None)
}

#[cfg(test)]
#[test]
fn component_metadata_and_download_progress() {
    let mut release = serde_json::json!({"tag_name":"b6.1.1","draft":false,"prerelease":false,"assets":[{"name":ASSET,"size":100,"browser_download_url":"https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/ffmpeg-win32-x64.gz","digest":format!("sha256:{}","a".repeat(64))}]});
    assert!(release_asset(release.to_string().as_bytes()).is_ok());
    let (url, hash, size) = component_source(None).unwrap();
    assert!(url.ends_with("/b6.1.1/ffmpeg-win32-x64.gz"));
    assert!(hash_ok(&hash) && size == 29_581_307);
    assert!(component_source(Some(b"invalid")).is_err());
    release["assets"][0]["digest"] = Value::Null;
    assert!(release_asset(release.to_string().as_bytes()).is_err());
    assert!(asset_cdn("https://release-assets.githubusercontent.com.evil.test/abc").is_err());
    assert!(asset_cdn("https://release-assets.githubusercontent.com/abc?signature=1").is_ok());
    assert_eq!(
        progress_text(1 << 20, Some(4 << 20), 2.),
        "25.0% · 1.0 / 4.0 MiB · 0.50 MiB/s"
    );
    assert!(progress_text(100, None, 0.).contains("总量未知"));
}
