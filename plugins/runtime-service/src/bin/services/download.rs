//! One transfer per short-lived signed helper. No token, cookie, or arbitrary URL from the index.
use anyhow::{bail, ensure, Context, Result};
use dj_native::catalog::{self, Offer};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Seek, Write},
    path::{Path, PathBuf},
};
use url::Url;

const OFFICIAL: &str = "https://github.com/newbee7955/djtools-plugins/releases";

fn origin(text: &str) -> Result<Url> {
    let u = Url::parse(text)?;
    ensure!(
        text.len() <= 2048
            && u.host().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && (u.scheme() == "https"
                || (u.scheme() == "http" && u.host_str() == Some("127.0.0.1"))),
        "插件镜像需为不含凭据或参数的 HTTPS 地址"
    );
    Ok(u)
}

fn redirect(base: &Url, link: &str) -> Result<Url> {
    let next = base.join(link)?;
    let github_asset = base.host_str() == Some("github.com")
        && next.scheme() == "https"
        && next.port().is_none()
        && matches!(
            next.host_str(),
            Some(
                "release-assets.githubusercontent.com"
                    | "objects.githubusercontent.com"
                    | "github-releases.githubusercontent.com"
            )
        );
    ensure!(
        (next.origin() == base.origin() || github_asset)
            && next.username().is_empty()
            && next.password().is_none()
            && next.fragment().is_none(),
        "插件源跳转到未授权的地址"
    );
    Ok(next)
}

fn start(code: u16, range: Option<&str>, offset: u64, total: u64) -> Result<u64> {
    if code == 200 {
        return Ok(0);
    }
    ensure!(
        code == 206
            && offset > 0
            && offset < total
            && range == Some(format!("bytes {offset}-{}/{total}", total - 1).as_str()),
        "服务器续传范围不符"
    );
    Ok(offset)
}

// Only temporary failures while acquiring bytes are retryable. Validation,
// staging and installation errors must go straight back to the user.
#[derive(Debug)]
struct Transient(&'static str);
impl std::fmt::Display for Transient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for Transient {}

fn network_error(e: ureq::Error) -> anyhow::Error {
    match e {
        ureq::Error::StatusCode(408 | 429 | 500..=599)
        | ureq::Error::Timeout(_)
        | ureq::Error::Io(_)
        | ureq::Error::HostNotFound
        | ureq::Error::ConnectionFailed
        | ureq::Error::BodyStalled
        | ureq::Error::ConnectProxyFailed(_) => {
            Transient("连接中断或服务暂不可用，请检查网络和代理").into()
        }
        ureq::Error::StatusCode(code) => {
            anyhow::anyhow!("下载请求返回 HTTP {code}，请检查代理或同步目录")
        }
        _ => anyhow::anyhow!("无法建立可信下载连接，请检查网络、证书和代理"),
    }
}

// Windows can briefly deny a rename while a scanner or another reader
// holds the file. Retry the same handle without another HTTP request.
fn persist_partial(mut tmp: tempfile::NamedTempFile, path: &Path) -> Result<File> {
    let mut backoff = [20, 40, 80, 160, 320, 480, 640].into_iter();
    loop {
        match tmp.persist(path) {
            Ok(file) => return Ok(file),
            Err(e) => {
                if cfg!(windows) && matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) {
                    if let Some(ms) = backoff.next() {
                        tmp = e.file;
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                        continue;
                    }
                }
                return Err(e.error)
                    .context("无法保存下载缓存，请检查目录权限或文件占用后重新下载");
            }
        }
    }
}

struct Client {
    base: Url,
    agent: ureq::Agent,
}
impl Client {
    fn get(&self, suffix: &str, offset: u64, total: u64) -> Result<(impl Read, u64)> {
        let mut url = Url::parse(&format!(
            "{}/{}",
            self.base.as_str().trim_end_matches('/'),
            suffix
        ))?;
        for _ in 0..6 {
            let mut request = self
                .agent
                .get(url.as_str())
                .header("Accept-Encoding", "identity")
                .header("User-Agent", "Doujiao-Plugin-Center/2");
            if offset > 0 {
                request = request.header("Range", format!("bytes={offset}-"));
            }
            let response = request.call().map_err(network_error)?;
            let code = response.status().as_u16();
            if matches!(code, 301 | 302 | 303 | 307 | 308) {
                let location = response
                    .headers()
                    .get("Location")
                    .context("下载跳转地址缺失")?
                    .to_str()?;
                let target = url.join(location).context("下载跳转无效")?;
                url = redirect(&self.base, target.as_str())?;
                continue;
            }
            let from = start(
                code,
                response
                    .headers()
                    .get("Content-Range")
                    .and_then(|s| s.to_str().ok()),
                offset,
                total,
            )?;
            ensure!(
                response
                    .headers()
                    .get("Content-Encoding")
                    .is_none_or(|x| x == "identity"),
                "下载内容编码不受支持"
            );
            if let Some(len) = response.headers().get("Content-Length") {
                let n = len.to_str()?.parse::<u64>()?;
                ensure!(
                    n <= total - from && (offset == 0 || n == total - from),
                    "下载长度不匹配"
                );
            }
            return Ok((response.into_body().into_reader(), from));
        }
        bail!("插件下载跳转过多")
    }
    fn small(&self, name: &str, max: usize) -> Result<Vec<u8>> {
        let (stream, _) = self.get(&format!("latest/download/{name}"), 0, max as u64)?;
        let mut data = Vec::new();
        stream.take(max as u64 + 1).read_to_end(&mut data)?;
        ensure!(data.len() <= max, "插件目录过大");
        Ok(data)
    }
    fn download(&self, dir: &Path, offer: &Offer, out: &Path) -> Result<()> {
        let _lock = catalog::transfer_lock(dir)?;
        for delay in [1, 3] {
            match self.attempt(dir, offer, out) {
                Err(e) if e.is::<Transient>() => {
                    std::thread::sleep(std::time::Duration::from_secs(delay))
                }
                other => return other,
            }
        }
        self.attempt(dir, offer, out).map_err(|e| {
            if e.is::<Transient>() {
                e.context("已自动重试 2 次，仍未下载完成")
            } else {
                e
            }
        })
    }
    fn attempt(&self, dir: &Path, offer: &Offer, out: &Path) -> Result<()> {
        let path = dir.join(format!("{}.part", offer.sha256));
        // Replace rather than truncate an existing path. Revalidate the whole archive before decoding.
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        if let Ok(old) = File::open(&path) {
            if old.metadata()?.len() <= offer.size {
                io::copy(&mut old.take(offer.size), &mut tmp)?;
            }
        }
        let mut file = persist_partial(tmp, &path)?;
        let offset = file.stream_position()?;
        if offset < offer.size {
            let suffix = format!("download/{}/{}.zip", offer.release, offer.stem());
            let (stream, from) = self.get(&suffix, offset, offer.size)?;
            if from == 0 {
                file.set_len(0)?;
                file.rewind()?;
            }
            let mut body = stream.take(offer.size - from + 1);
            let mut buffer = [0u8; 65536];
            let mut pos = from;
            loop {
                let n = body
                    .read(&mut buffer)
                    .map_err(|_| Transient("传输中断，重试可续传"))?;
                if n == 0 {
                    break;
                }
                pos += n as u64;
                ensure!(pos <= offer.size, "下载长度超出清单限制");
                file.write_all(&buffer[..n])?;
            }
            if pos != offer.size {
                return Err(Transient("传输提前结束，重试可续传").into());
            }
        }
        file.flush()?;
        file.rewind()?;
        let mut hash = Sha256::new();
        io::copy(&mut file, &mut hash)?;
        if hex::encode(hash.finalize()) != offer.sha256 {
            drop(file);
            fs::remove_file(&path)?;
            bail!("插件压缩包校验失败，已丢弃损坏的下载");
        }
        file.rewind()?;
        unpack(file, offer, out)?;
        let _ = fs::remove_file(path);
        Ok(())
    }
}
fn unpack(file: File, offer: &Offer, out: &Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(file)?;
    ensure!(z.len() == 1, "插件 ZIP 应仅包含一个 .djn");
    let entry = z.by_index(0)?;
    let length = entry.size();
    ensure!(
        entry.name() == format!("{}.djn", offer.stem())
            && entry.is_file()
            && (1..=catalog::MAX_ZIP).contains(&length),
        "插件压缩包中的名称或大小无效"
    );
    let mut dest = File::create_new(out.join("package.djn"))?;
    ensure!(
        io::copy(&mut entry.take(length + 1), &mut dest)? == length,
        "插件解压长度不符"
    );
    dest.sync_all()?;
    Ok(())
}

pub(super) fn run() -> Result<()> {
    let mut args = env::args().skip(2);
    let root = dj_native::profile_dir(&env::var("DOUJIAO_PROFILE")?)?;
    let base = env::current_exe()?
        .parent()
        .context("缺少安装目录")?
        .to_owned();
    let key = dj_native::public_key()?;
    let u = origin(&env::var("DOUJIAO_PLUGIN_SOURCE").unwrap_or_else(|_| OFFICIAL.to_owned()))?;
    let id = args.next();
    let agent = dj_plugin_service::plugin_agent(
        &root,
        u.scheme() == "http",
        if id.is_some() { 600 } else { 15 },
    )?;
    let client = Client { base: u, agent };
    if let Some(id) = id {
        let dir = catalog::directory(&root);
        let digest = args.next().context("缺少包摘要")?;
        let dest = PathBuf::from(args.next().context("缺少临时目录")?);
        ensure!(
            dest.parent() == Some(&dir)
                && dest
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("stage-")),
            "插件临时目录无效"
        );
        let cat = catalog::current(&root, &base, &key)?.context("找不到已签名的插件目录")?;
        let offer = cat.find(&id)?;
        ensure!(digest == offer.sha256, "目录已更新，请刷新后再试");
        offer.compatible(include_str!("../../../../../release-version.txt").trim())?;
        client.download(&dir, offer, &dest)
    } else {
        let data = client.small("plugins.json", catalog::LIMIT)?;
        let sig = client.small("plugins.sig", 64)?;
        catalog::store(&root, &base, &data, &sig, &key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_limited_to_https_or_loopback() {
        assert!(origin(OFFICIAL).is_ok());
        assert!(origin("http://127.0.0.1:35122/releases").is_ok());
        for x in [
            "http://host/releases",
            "https://user:pw@example.com",
            "file:///C:/bad",
            "https://example.org?q=a",
            "https://example.org#x",
        ] {
            assert!(origin(x).is_err(), "{x}");
        }
        let base = origin(OFFICIAL).unwrap();
        assert!(redirect(
            &base,
            "https://release-assets.githubusercontent.com/path?x=1"
        )
        .is_ok());
        assert!(redirect(&base, "https://github.com.other.example/bad").is_err());
        assert!(redirect(&base, "http://github.com/bad").is_err());
    }
    #[test]
    fn retries_are_limited_to_transient_failures() {
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(network_error(ureq::Error::StatusCode(status)).is::<Transient>());
        }
        for status in [400, 401, 403, 404, 416] {
            assert!(!network_error(ureq::Error::StatusCode(status)).is::<Transient>());
        }
    }
    #[cfg(windows)]
    #[test]
    fn briefly_locked_partial_preserves_resume_position() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("fixture.part");
        fs::write(&path, b"old")?;
        // An open handle allowing read and write but not delete blocks replacement.
        let held = File::options().read(true).share_mode(3).open(&path)?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir.path())?;
        tmp.write_all(b"partial")?;
        let unlock = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(90));
            drop(held);
        });
        let result = persist_partial(tmp, &path);
        unlock.join().unwrap();
        let mut file = result?;
        assert_eq!(file.stream_position()?, 7);
        assert_eq!(fs::read(path)?, b"partial");
        Ok(())
    }
    #[test]
    fn resume_requires_exact_range() {
        assert_eq!(start(200, None, 42, 100).unwrap(), 0);
        assert_eq!(start(206, Some("bytes 42-99/100"), 42, 100).unwrap(), 42);
        assert!(start(206, Some("bytes 24-99/100"), 42, 100).is_err());
        assert!(start(206, Some("bytes 42-99/105"), 42, 100).is_err());
        assert!(start(206, None, 0, 100).is_err());
    }
}
