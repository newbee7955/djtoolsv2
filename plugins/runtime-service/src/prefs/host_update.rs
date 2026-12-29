//! Official GitHub Releases host update engine.
//! Mirrors the redirect, Range-resume and retry semantics of plugin downloads.
use super::*;
use anyhow::bail;
use dj_native::host_release::{self, Artifact, Edition, HostRelease, InstallKind, RuntimeShape};
use ed25519_dalek::VerifyingKey;
use semver::Version;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use url::Url;

pub(super) const OFFICIAL: &str = "https://github.com/newbee7955/djtoolsv2/releases";
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const HOST_UPDATE_MSG: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 16;

pub(super) fn origin(text: &str) -> Result<Url> {
    let u = Url::parse(text).map_err(|_| anyhow::anyhow!("官方更新源地址无效"))?;
    ensure!(
        text.len() <= 2048
            && u.host().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.query().is_none()
            && u.fragment().is_none()
            && (u.scheme() == "https"
                || (u.scheme() == "http" && u.host_str() == Some("127.0.0.1"))),
        "主程序更新源需为不含凭据或参数的 HTTPS 地址"
    );
    Ok(u)
}

pub(super) fn source_origin() -> Result<Url> {
    origin(&std::env::var("DOUJIAO_HOST_SOURCE").unwrap_or_else(|_| OFFICIAL.to_owned()))
}

pub(super) fn redirect(base: &Url, link: &str) -> Result<Url> {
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
        "主程序更新源跳转到未授权的地址"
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
            anyhow::anyhow!("更新请求返回 HTTP {code}，请检查网络或稍后重试")
        }
        _ => anyhow::anyhow!("无法建立可信更新连接，请检查网络、证书和代理"),
    }
}

fn persist_partial(mut tmp: tempfile::NamedTempFile, path: &Path) -> Result<File> {
    let mut backoff = [20, 40, 80, 160, 320, 480, 640].into_iter();
    loop {
        match tmp.persist(path) {
            Ok(file) => return Ok(file),
            Err(e) => {
                if cfg!(windows) && matches!(e.error.raw_os_error(), Some(5 | 32 | 33)) {
                    if let Some(ms) = backoff.next() {
                        tmp = e.file;
                        std::thread::sleep(Duration::from_millis(ms));
                        continue;
                    }
                }
                return Err(e.error)
                    .context("无法保存下载缓存，请检查目录权限或文件占用后重新下载");
            }
        }
    }
}

fn rename_with_retry(from: &Path, to: &Path) -> Result<()> {
    let mut backoff = [20, 40, 80, 160, 320, 480, 640].into_iter();
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if cfg!(windows) && matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
                    if let Some(ms) = backoff.next() {
                        std::thread::sleep(Duration::from_millis(ms));
                        continue;
                    }
                }
                return Err(e).context("无法完成更新包保存，请检查目录权限或文件占用");
            }
        }
    }
}

fn transfer_lock(dir: &Path) -> Result<File> {
    fs::create_dir_all(dir)?;
    let f = File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("download.lock"))?;
    f.try_lock().context("已有更新下载正在进行中")?;
    Ok(f)
}

struct Client {
    base: Url,
    agent: ureq::Agent,
}

impl Client {
    fn new(base: Url, proxy: Option<&str>, allow_http: bool, seconds: u64) -> Result<Self> {
        ensure!(
            allow_http || base.scheme() == "https",
            "主程序更新源必须使用 HTTPS"
        );
        let eff_proxy = if base.scheme() == "http" {
            Some("")
        } else {
            proxy
        };
        let agent = crate::net::download_agent(eff_proxy, seconds)
            .map_err(|_| anyhow::anyhow!("代理设置无效"))?;
        Ok(Self { base, agent })
    }

    fn get(&self, suffix: &str, offset: u64, total: u64) -> Result<(impl Read, u64)> {
        let mut url = Url::parse(&format!(
            "{}/{}",
            self.base.as_str().trim_end_matches('/'),
            suffix.trim_start_matches('/')
        ))?;
        for _ in 0..6 {
            crate::progress::check()?;
            let mut request = self
                .agent
                .get(url.as_str())
                .header("Accept-Encoding", "identity")
                .header("User-Agent", "Doujiao-Desktop-Update/2");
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
        bail!("主程序更新源跳转过多")
    }

    fn small(&self, name: &str, max: usize) -> Result<Vec<u8>> {
        let (stream, _) = self.get(&format!("latest/download/{name}"), 0, max as u64)?;
        let mut data = Vec::new();
        stream.take(max as u64 + 1).read_to_end(&mut data)?;
        ensure!(data.len() <= max, "更新清单过大");
        Ok(data)
    }

    fn download_file(&self, dir: &Path, rel: &HostRelease, artifact: &Artifact) -> Result<PathBuf> {
        let _lock = transfer_lock(dir)?;
        let final_path = dir.join(&artifact.file);
        if verify_existing_file(&final_path, artifact.size, &artifact.sha256) {
            return Ok(final_path);
        }
        if final_path.try_exists().unwrap_or(false) {
            let _ = fs::remove_file(&final_path);
        }
        for delay in [1u64, 3u64] {
            match self.attempt(dir, rel, artifact, &final_path) {
                Err(e) if e.is::<Transient>() => {
                    for _ in 0..(delay * 10) {
                        crate::progress::check()?;
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                other => return other,
            }
        }
        self.attempt(dir, rel, artifact, &final_path).map_err(|e| {
            if e.is::<Transient>() {
                e.context("已自动重试 2 次，仍未下载完成")
            } else {
                e
            }
        })
    }

    fn attempt(
        &self,
        dir: &Path,
        rel: &HostRelease,
        artifact: &Artifact,
        final_path: &Path,
    ) -> Result<PathBuf> {
        let part_path = dir.join(format!("{}.part", artifact.sha256));
        let mut file = match fs::symlink_metadata(&part_path) {
            Ok(meta)
                if meta.is_file()
                    && (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0
                    && meta.len() <= artifact.size =>
            {
                use std::os::windows::fs::OpenOptionsExt;
                let mut existing = File::options()
                    .read(true)
                    .write(true)
                    .custom_flags(0x0020_0000)
                    .open(&part_path)?;
                let opened = existing.metadata()?;
                if opened.is_file()
                    && (opened.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0
                    && opened.len() <= artifact.size
                {
                    existing.seek(io::SeekFrom::End(0))?;
                    existing
                } else {
                    drop(existing);
                    let tmp = tempfile::NamedTempFile::new_in(dir)?;
                    persist_partial(tmp, &part_path)?
                }
            }
            _ => {
                let tmp = tempfile::NamedTempFile::new_in(dir)?;
                persist_partial(tmp, &part_path)?
            }
        };
        let offset = file.stream_position()?;
        if offset < artifact.size {
            let suffix = format!("download/{}/{}", rel.tag, artifact.file);
            let (stream, from) = self.get(&suffix, offset, artifact.size)?;
            if from == 0 {
                file.set_len(0)?;
                file.rewind()?;
            }
            let mut body = stream.take(artifact.size - from + 1);
            let mut buffer = [0u8; 65536];
            let mut pos = from;
            let started = std::time::Instant::now();
            let mut last_report = started - Duration::from_secs(1);
            let initial = from;
            loop {
                crate::progress::check()?;
                let n = body
                    .read(&mut buffer)
                    .map_err(|_| Transient("传输中断，重试可续传"))?;
                if n == 0 {
                    break;
                }
                pos += n as u64;
                ensure!(pos <= artifact.size, "下载长度超出清单限制");
                file.write_all(&buffer[..n])?;
                if last_report.elapsed().as_millis() >= 200 || pos == artifact.size {
                    last_report = std::time::Instant::now();
                    let pct = ((pos * 80) / artifact.size.max(1)).min(80) as u8;
                    let elapsed = started.elapsed().as_secs_f64().max(0.001);
                    let speed = (pos.saturating_sub(initial) as f64 / 1048576.0) / elapsed;
                    crate::progress::report_progress(
                        format!(
                            "正在下载 v{} · {:.1}% · {:.1} / {:.1} MiB · {speed:.2} MiB/s",
                            rel.version,
                            (pos as f64 * 100.0) / artifact.size.max(1) as f64,
                            pos as f64 / 1048576.0,
                            artifact.size as f64 / 1048576.0,
                        ),
                        pct,
                    );
                }
            }
            if pos != artifact.size {
                return Err(Transient("传输提前结束，重试可续传").into());
            }
        }
        file.flush()?;
        file.sync_all()?;
        crate::progress::report_progress("下载完成，正在核验文件摘要…", 85);
        file.rewind()?;
        let mut digest = Sha256::new();
        let mut buffer = [0u8; 65536];
        let mut hashed = 0u64;
        loop {
            crate::progress::check()?;
            let n = file.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            hashed += n as u64;
            digest.update(&buffer[..n]);
        }
        let got = hex::encode(digest.finalize());
        if hashed != artifact.size || !got.eq_ignore_ascii_case(&artifact.sha256) {
            drop(file);
            let _ = fs::remove_file(&part_path);
            bail!("更新包 SHA-256 校验失败，已清理损坏的下载缓存");
        }
        drop(file);
        rename_with_retry(&part_path, final_path)?;
        crate::progress::report_progress("更新包校验完成，已就绪", 99);
        Ok(final_path.to_owned())
    }
}

fn verify_existing_file(path: &Path, expected_size: u64, expected_sha256: &str) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if !meta.is_file()
        || (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
        || meta.len() != expected_size
    {
        return false;
    }
    let Ok(mut f) = File::open(path) else {
        return false;
    };
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        match f.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                total += n as u64;
                hasher.update(&buf[..n]);
            }
            Err(_) => return false,
        }
    }
    total == expected_size && hex::encode(hasher.finalize()).eq_ignore_ascii_case(expected_sha256)
}

pub(super) fn is_newer(version: &str) -> bool {
    let (Ok(next), Ok(cur)) = (Version::parse(version), Version::parse(host_version())) else {
        return false;
    };
    next.cmp_precedence(&cur).is_gt()
}

pub(super) fn current_shape() -> RuntimeShape {
    let fallback = RuntimeShape {
        edition: Edition::Standalone,
        install: InstallKind::Portable,
    };
    let Ok(host) = crate::bridge::host() else {
        return fallback;
    };
    let Some(base) = host.parent() else {
        return fallback;
    };
    let Ok(key) = dj_native::public_key() else {
        return fallback;
    };
    host_release::detect_shape(base, &key).unwrap_or(fallback)
}

pub(super) fn runtime_abi_changed(root: &Path, base: Option<&Path>, rel: &HostRelease) -> bool {
    if let Ok(key) = dj_native::public_key() {
        let store = dj_native::Store::new(root.to_path_buf(), key);
        if let Ok(list) = store.list() {
            if let Some(abi) = list
                .get(dj_native::SETTINGS)
                .and_then(|s| s.current.runtime.as_ref())
                .and_then(|r| r.abi.as_deref())
            {
                return !abi.eq_ignore_ascii_case(&rel.runtime_abi);
            }
        }
    }
    let runtime_dir = std::env::var_os("DOUJIAO_UI")
        .map(PathBuf::from)
        .and_then(|p| p.parent().map(Path::to_owned))
        .or_else(|| {
            let rt = base?.join("runtime");
            fs::read_dir(rt)
                .ok()?
                .flatten()
                .map(|e| e.path())
                .find(|p| p.join(dj_native::GPUI_DLL).is_file())
        });
    if let Some(dir) = runtime_dir {
        if let Ok(abi) = dj_native::gpui_digest(&dir) {
            return !abi.eq_ignore_ascii_case(&rel.runtime_abi);
        }
    }
    false
}

pub(super) fn cached_state(root: &Path, artifact: &Artifact) -> (u64, bool, String) {
    let dir = host_release::directory(root);
    let final_path = dir.join(&artifact.file);
    if let Ok(meta) = fs::symlink_metadata(&final_path) {
        if meta.is_file()
            && (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0
            && meta.len() == artifact.size
        {
            return (
                artifact.size,
                true,
                final_path.to_string_lossy().into_owned(),
            );
        }
    }
    let part_path = dir.join(format!("{}.part", artifact.sha256));
    if let Ok(meta) = fs::symlink_metadata(&part_path) {
        if meta.is_file()
            && (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0
            && meta.len() <= artifact.size
        {
            return (meta.len(), false, String::new());
        }
    }
    (0, false, String::new())
}

pub(super) fn fetch_manifest_from(
    root: &Path,
    base: &Url,
    proxy: Option<&str>,
    allow_http: bool,
    key: &VerifyingKey,
) -> Result<HostRelease> {
    let client = Client::new(base.clone(), proxy, allow_http, 15)?;
    let data = client.small("release.json", host_release::LIMIT)?;
    let sig = client.small("release.sig", 64)?;
    let rel = host_release::store(root, &data, &sig, key)?;
    if !is_newer(&rel.version) {
        let _ = sweep_stale_artifacts(root, &[]);
    } else {
        let keep = keep_names_for(&rel);
        let keep_refs: Vec<&str> = keep.iter().map(String::as_str).collect();
        let _ = sweep_stale_artifacts(root, &keep_refs);
    }
    Ok(rel)
}

pub(super) fn fetch_manifest(
    root: &Path,
    proxy: Option<&str>,
    allow_http: bool,
) -> Result<HostRelease> {
    let base = source_origin()?;
    let key = dj_native::public_key()?;
    fetch_manifest_from(root, &base, proxy, allow_http, &key)
}

pub(super) fn download_artifact_from(
    root: &Path,
    base: &Url,
    rel: &HostRelease,
    artifact: &Artifact,
    proxy: Option<&str>,
    allow_http: bool,
) -> Result<PathBuf> {
    let client = Client::new(base.clone(), proxy, allow_http, 600)?;
    let dir = host_release::directory(root);
    client.download_file(&dir, rel, artifact)
}

pub(super) fn download_artifact(
    root: &Path,
    rel: &HostRelease,
    artifact: &Artifact,
    proxy: Option<&str>,
    allow_http: bool,
) -> Result<PathBuf> {
    let base = source_origin()?;
    download_artifact_from(root, &base, rel, artifact, proxy, allow_http)
}

fn is_artifact_file(path: &Path) -> bool {
    path.extension().is_some_and(|e| {
        e.eq_ignore_ascii_case("zip")
            || e.eq_ignore_ascii_case("exe")
            || e.eq_ignore_ascii_case("part")
    })
}

fn keep_names_for(rel: &HostRelease) -> Vec<String> {
    let mut keep = Vec::with_capacity(8);
    for a in [
        &rel.artifacts.online_zip,
        &rel.artifacts.offline_zip,
        &rel.artifacts.online_setup,
        &rel.artifacts.offline_setup,
    ] {
        keep.push(a.file.clone());
        keep.push(format!("{}.part", a.sha256));
    }
    keep
}

fn sweep_artifacts_locked(dir: &Path, keep_names: &[&str]) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if !is_artifact_file(&p) {
                continue;
            }
            let keep = p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| keep_names.iter().any(|k| name.eq_ignore_ascii_case(k)));
            if !keep {
                remove_regular(&p);
            }
        }
    }
}

pub(super) fn sweep_stale_artifacts(root: &Path, keep_names: &[&str]) -> Result<()> {
    let dir = host_release::directory(root);
    if !dir.exists() {
        return Ok(());
    }
    let Ok(_lock) = transfer_lock(&dir) else {
        return Ok(());
    };
    sweep_artifacts_locked(&dir, keep_names);
    Ok(())
}

pub(super) fn discard(root: &Path, _key: Option<&VerifyingKey>) -> Result<()> {
    let dir = host_release::directory(root);
    if !dir.exists() {
        return Ok(());
    }
    let _lock = transfer_lock(&dir)?;
    sweep_artifacts_locked(&dir, &[]);
    Ok(())
}

fn remove_regular(path: &Path) {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_file() && (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn file_contains(file: &mut File, needle: &[u8]) -> Result<bool> {
    if needle.is_empty() {
        return Ok(true);
    }
    file.rewind()?;
    let mut buf = vec![0u8; 65536 + needle.len()];
    let mut keep = 0usize;
    loop {
        let n = file.read(&mut buf[keep..])?;
        if n == 0 {
            return Ok(false);
        }
        let filled = keep + n;
        if buf[..filled].windows(needle.len()).any(|w| w == needle) {
            return Ok(true);
        }
        keep = filled.min(needle.len().saturating_sub(1));
        if keep > 0 {
            buf.copy_within(filled - keep..filled, 0);
        }
    }
}

fn verify_file_handle(file: &mut File, expected_size: u64, expected_sha256: &str) -> Result<()> {
    let size = file.metadata()?.len();
    ensure!(size == expected_size, "更新包大小与清单不符，请重新下载");
    file.rewind()?;
    let mut digest = Sha256::new();
    let mut buf = [0u8; 65536];
    let mut counted = 0u64;
    let mut last_report = std::time::Instant::now() - Duration::from_secs(1);
    loop {
        crate::progress::check()?;
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        counted += n as u64;
        digest.update(&buf[..n]);
        if last_report.elapsed().as_millis() >= 200 || counted == size {
            last_report = std::time::Instant::now();
            let pct = 80 + ((counted * 19) / size.max(1)).min(19) as u8;
            crate::progress::report_progress("正在复核更新包 SHA-256…", pct);
        }
    }
    ensure!(
        counted == expected_size
            && hex::encode(digest.finalize()).eq_ignore_ascii_case(expected_sha256),
        "更新包 SHA-256 校验失败，请清除缓存后重新下载"
    );
    Ok(())
}

pub(super) fn launch_apply(
    root: &Path,
    host: &Path,
    shape: RuntimeShape,
    rel: &HostRelease,
    artifact: &Artifact,
) -> Result<String> {
    ensure!(
        is_newer(&rel.version),
        "当前已是最新版本（v{}），无需安装",
        host_version()
    );
    let app_dir = host.parent().context("缺少主程序目录")?;
    let key = dj_native::public_key()?;
    let profile = crate::bridge::profile()?;
    let cached = host_release::directory(root).join(&artifact.file);
    ensure!(cached.is_file(), "未找到已下载的更新包，请先完成下载");

    match shape.install {
        InstallKind::Setup => {
            let mut setup_file = crate::session::pinned_local(&cached, true)?
                .pop()
                .context("无法打开已下载的安装包")?;
            verify_file_handle(&mut setup_file, artifact.size, &artifact.sha256)?;
            drop(setup_file);

            let mut core_handle = dj_native::release_file(app_dir, "dj-core.exe", &key)?;
            let supports_handover = file_contains(&mut core_handle, b"--apply-setup")?;
            if !supports_handover {
                bail!(
                    "当前宿主版本（v{}）不支持自动交接升级。安装包已通过 SHA-256 校验，请关闭豆角后直接运行：{}",
                    host_version(),
                    cached.display()
                );
            }

            let handover_dir = host_release::directory(root).join("handover");
            fs::create_dir_all(&handover_dir)?;
            let _pin = platform::pin_dir(&handover_dir)?;
            core_handle.rewind()?;
            let mut tmp = tempfile::NamedTempFile::new_in(&handover_dir)?;
            io::copy(&mut core_handle, &mut tmp)?;
            tmp.as_file().sync_all()?;
            let handover_exe = handover_dir.join("dj-core.exe");
            persist_partial(tmp, &handover_exe)?;
            drop(core_handle);

            Command::new(&handover_exe)
                .current_dir(&handover_dir)
                .arg("--profile")
                .arg(&profile)
                .arg("--apply-setup")
                .arg(&cached)
                .arg(&artifact.sha256)
                .arg(app_dir)
                .spawn()
                .context("无法启动安装交接程序，当前应用未关闭")?;
            Ok(format!(
                "已启动 v{} 原位升级交接，正在请求安全退出…",
                rel.version
            ))
        }
        InstallKind::Portable => {
            let _app_pin = platform::pin_dir(app_dir)
                .context("当前程序目录包含符号链接或不可访问，无法执行原位更新")?;
            let probe = tempfile::NamedTempFile::new_in(app_dir)
                .context("当前程序目录没有写入权限，无法原位更新。请将便携包移至可写目录，或下载安装包手动覆盖。")?;
            drop(probe);

            let stage = tempfile::Builder::new()
                .prefix(".dj-update-stage-")
                .tempdir_in(app_dir)?;
            let _stage_pin = platform::pin_dir(stage.path())?;

            let input = crate::session::pinned_local(&cached, true)?
                .pop()
                .context("无法打开已下载的便携包")?;
            package::stage_into(
                input,
                Some(&rel.version),
                Some(&artifact.sha256),
                stage.path(),
            )?;
            let _core = dj_native::release_file(stage.path(), "dj-core.exe", &key)?;
            let _services = dj_native::release_file(stage.path(), "dj-services.exe", &key)?;

            Command::new(stage.path().join("dj-core.exe"))
                .current_dir(stage.path())
                .arg("--profile")
                .arg(&profile)
                .arg("--apply-portable")
                .arg(app_dir)
                .spawn()
                .context("无法启动新版更新程序，当前应用未关闭")?;
            let kept = stage.keep();
            Ok(format!(
                "已暂存 v{} 到 {}，正在请求安全退出并替换受管文件…",
                rel.version,
                kept.display()
            ))
        }
    }
}

pub(super) fn notify_host(manager_pid: u32, class: &[u16], available: bool) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, PostMessageW,
    };
    unsafe {
        let target = FindWindowW(class.as_ptr(), std::ptr::null());
        let mut owner = 0u32;
        if !target.is_null()
            && GetWindowThreadProcessId(target, &mut owner) != 0
            && owner == manager_pid
        {
            PostMessageW(target, HOST_UPDATE_MSG, usize::from(available), 0);
        }
    }
}

pub(super) fn notify_host_from_controller(available: bool) {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use windows_sys::Win32::{
        System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        },
        UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId, PostMessageW},
    };
    let (Ok(profile), Ok(host)) = (crate::bridge::profile(), crate::bridge::host()) else {
        return;
    };
    let class: Vec<u16> = format!("Doujiao2.Manager.{profile}")
        .encode_utf16()
        .chain([0])
        .collect();
    let expected = host.to_string_lossy().replace('/', "\\");
    unsafe {
        let target = FindWindowW(class.as_ptr(), std::ptr::null());
        let mut owner = 0u32;
        if target.is_null() || GetWindowThreadProcessId(target, &mut owner) == 0 || owner == 0 {
            return;
        }
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, owner);
        if handle.is_null() {
            return;
        }
        let handle = OwnedHandle::from_raw_handle(handle);
        let mut buffer = vec![0u16; 32768];
        let mut len = buffer.len() as u32;
        if QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut len) != 0
        {
            if let Ok(actual) = String::from_utf16(&buffer[..len as usize]) {
                if actual.eq_ignore_ascii_case(&expected) {
                    PostMessageW(target, HOST_UPDATE_MSG, usize::from(available), 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dj_native::host_release::Artifacts;
    use ed25519_dalek::SigningKey;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
        sync::{
            atomic::{AtomicUsize, Ordering},
            Arc,
        },
        thread,
    };

    fn sample_release(version: &str, generation: u64, file: &str, data: &[u8]) -> HostRelease {
        let digest = hex::encode(Sha256::digest(data));
        let dummy = "a".repeat(64);
        let art = Artifact {
            file: file.into(),
            size: data.len() as u64,
            sha256: digest,
        };
        HostRelease {
            schema: 1,
            generation,
            version: version.into(),
            tag: format!("v{version}"),
            runtime_version: "2.2.2".into(),
            runtime_abi: dummy.clone(),
            notes: "测试说明".into(),
            artifacts: Artifacts {
                online_zip: art.clone(),
                offline_zip: art.clone(),
                online_setup: Artifact {
                    file: format!("Doujiao2-{version}-Online-win-x64-Setup.exe"),
                    size: data.len() as u64,
                    sha256: hex::encode(Sha256::digest(data)),
                },
                offline_setup: Artifact {
                    file: format!("Doujiao2-{version}-win-x64-Setup.exe"),
                    size: data.len() as u64,
                    sha256: hex::encode(Sha256::digest(data)),
                },
            },
        }
    }

    fn spawn_server(
        handler: impl Fn(&str, Option<&str>) -> (u16, Vec<(&'static str, String)>, Vec<u8>)
            + Send
            + Sync
            + 'static,
        max_requests: usize,
    ) -> (Url, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            for stream in listener.incoming().take(max_requests) {
                let Ok(mut stream) = stream else {
                    break;
                };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut req_line = String::new();
                if reader.read_line(&mut req_line).unwrap_or(0) == 0 {
                    continue;
                }
                let path = req_line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                let mut range = None;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim_end_matches(['\r', '\n']);
                    if trimmed.is_empty() {
                        break;
                    }
                    if let Some((k, v)) = trimmed.split_once(':') {
                        if k.eq_ignore_ascii_case("Range") {
                            range = Some(v.trim().to_owned());
                        }
                    }
                }
                let (code, headers, body) = handler(&path, range.as_deref());
                let reason = match code {
                    200 => "OK",
                    206 => "Partial Content",
                    302 => "Found",
                    404 => "Not Found",
                    _ => "Error",
                };
                let mut head = format!(
                    "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                for (k, v) in headers {
                    head.push_str(&format!("{k}: {v}\r\n"));
                }
                head.push_str("\r\n");
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(&body);
                let _ = stream.flush();
            }
        });
        (
            Url::parse(&format!("http://127.0.0.1:{}/releases", addr.port())).unwrap(),
            handle,
        )
    }

    #[test]
    fn origin_and_redirect_enforce_whitelist() {
        assert!(origin(OFFICIAL).is_ok());
        assert!(origin("http://127.0.0.1:45678/releases").is_ok());
        for bad in [
            "http://example.com/releases",
            "https://user:pass@github.com/newbee7955/djtoolsv2/releases",
            "https://github.com/newbee7955/djtoolsv2/releases?token=1",
            "https://github.com/newbee7955/djtoolsv2/releases#frag",
            "file:///C:/tmp",
        ] {
            assert!(origin(bad).is_err(), "{bad}");
        }
        let base = origin(OFFICIAL).unwrap();
        for ok in [
            "https://release-assets.githubusercontent.com/a/b?sig=1",
            "https://objects.githubusercontent.com/a/b",
            "https://github-releases.githubusercontent.com/a/b",
        ] {
            assert!(redirect(&base, ok).is_ok(), "{ok}");
        }
        for bad in [
            "https://evil.example/a",
            "https://release-assets.githubusercontent.com.evil.example/a",
            "http://release-assets.githubusercontent.com/a",
            "https://user:pw@objects.githubusercontent.com/a",
        ] {
            assert!(redirect(&base, bad).is_err(), "{bad}");
        }
        assert_eq!(start(200, None, 10, 100).unwrap(), 0);
        assert_eq!(start(206, Some("bytes 10-99/100"), 10, 100).unwrap(), 10);
        assert!(start(206, Some("bytes 0-99/100"), 10, 100).is_err());
        assert!(start(206, Some("bytes 10-98/100"), 10, 100).is_err());
    }

    #[test]
    fn loopback_fetch_manifest_verifies_sig_and_rejects_bad_redirect() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x55; 32]);
        let pubkey = key.verifying_key();
        let rel = sample_release("2.1.0", 5, "Doujiao2-2.1.0-Online-win-x64.zip", b"payload");
        let manifest_bytes = serde_json::to_vec(&rel)?;
        let sig_bytes = host_release::sign(&manifest_bytes, &key)?.to_vec();
        let m_clone = manifest_bytes.clone();
        let s_clone = sig_bytes.clone();

        // 1. Valid manifest fetch with same-origin 302 redirect.
        let (base, server) = spawn_server(
            move |path, _| match path {
                "/releases/latest/download/release.json" => (
                    302,
                    vec![("Location", "/releases/cdn/release.json".into())],
                    Vec::new(),
                ),
                "/releases/cdn/release.json" => (
                    200,
                    vec![("Content-Encoding", "identity".into())],
                    m_clone.clone(),
                ),
                "/releases/latest/download/release.sig" => (200, vec![], s_clone.clone()),
                _ => (404, vec![], Vec::new()),
            },
            3,
        );
        let got = fetch_manifest_from(tmp.path(), &base, None, true, &pubkey)?;
        server.join().unwrap();
        assert_eq!(got, rel);
        assert_eq!(host_release::current(tmp.path(), &pubkey)?, Some(rel));

        // 2. Disallowed external redirect must be rejected.
        let (bad_base, bad_server) = spawn_server(
            |_, _| {
                (
                    302,
                    vec![("Location", "https://evil.example/release.json".into())],
                    Vec::new(),
                )
            },
            1,
        );
        let err = fetch_manifest_from(tmp.path(), &bad_base, None, true, &pubkey).unwrap_err();
        bad_server.join().unwrap();
        assert!(err.to_string().contains("未授权"), "{err}");
        Ok(())
    }

    #[test]
    fn loopback_resume_download_and_corrupt_cleanup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let data = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ".repeat(32);
        let file_name = "Doujiao2-2.2.0-Online-win-x64.zip";
        let rel = sample_release("2.2.0", 7, file_name, &data);
        let artifact = rel.artifacts.online_zip.clone();
        let dir = host_release::directory(tmp.path());
        fs::create_dir_all(&dir)?;

        // Pre-seed partial bytes.
        let offset = 300usize;
        let part_path = dir.join(format!("{}.part", artifact.sha256));
        fs::write(&part_path, &data[..offset])?;

        let saw_range = Arc::new(AtomicUsize::new(0));
        let saw_range_srv = saw_range.clone();
        let full = data.clone();
        let target_path = format!("/releases/download/{}/{file_name}", rel.tag);
        let (base, server) = spawn_server(
            move |path, range| {
                if path == target_path {
                    let expected = format!("bytes={offset}-");
                    assert_eq!(range, Some(expected.as_str()));
                    saw_range_srv.fetch_add(1, Ordering::SeqCst);
                    return (
                        206,
                        vec![
                            (
                                "Content-Range",
                                format!("bytes {offset}-{}/{}", full.len() - 1, full.len()),
                            ),
                            ("Content-Encoding", "identity".into()),
                        ],
                        full[offset..].to_vec(),
                    );
                }
                (404, vec![], Vec::new())
            },
            1,
        );
        let saved = download_artifact_from(tmp.path(), &base, &rel, &artifact, None, true)?;
        server.join().unwrap();
        assert_eq!(saw_range.load(Ordering::SeqCst), 1);
        assert_eq!(fs::read(&saved)?, data);
        assert!(!part_path.exists());

        // Tampered digest must be rejected and clean up .part.
        let tmp2 = tempfile::tempdir()?;
        let bad_dir = host_release::directory(tmp2.path());
        fs::create_dir_all(&bad_dir)?;
        let mut tampered = data.clone();
        tampered[0] ^= 0xFF;
        let target_path2 = format!("/releases/download/{}/{file_name}", rel.tag);
        let (bad_base, bad_server) = spawn_server(
            move |path, _| {
                if path == target_path2 {
                    return (200, vec![], tampered.clone());
                }
                (404, vec![], Vec::new())
            },
            1,
        );
        let err = download_artifact_from(tmp2.path(), &bad_base, &rel, &artifact, None, true)
            .unwrap_err();
        bad_server.join().unwrap();
        assert!(err.to_string().contains("SHA-256"), "{err}");
        assert!(!bad_dir.join(format!("{}.part", artifact.sha256)).exists());
        assert!(!bad_dir.join(file_name).exists());
        Ok(())
    }

    #[test]
    fn discard_and_sweep_remove_artifacts_and_preserve_metadata() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = host_release::directory(tmp.path());
        let handover = dir.join("handover");
        fs::create_dir_all(&handover)?;

        let keep_zip = dir.join("Doujiao2-2.2.2-Online-win-x64.zip");
        let old_zip = dir.join("Doujiao2-2.2.1-Online-win-x64.zip");
        let old_exe = dir.join("Doujiao2-2.2.1-Online-win-x64-Setup.exe");
        let old_part = dir.join("deadbeef.part");
        let release_file = dir.join("release.v1");
        let release_lock = dir.join("release.lock");
        let status_file = dir.join("status.dat");
        let handover_exe = handover.join("dj-core.exe");

        for p in [
            &keep_zip,
            &old_zip,
            &old_exe,
            &old_part,
            &release_file,
            &release_lock,
            &status_file,
            &handover_exe,
        ] {
            fs::write(p, b"data")?;
        }

        sweep_stale_artifacts(tmp.path(), &["Doujiao2-2.2.2-Online-win-x64.zip"])?;
        assert!(keep_zip.exists());
        assert!(!old_zip.exists());
        assert!(!old_exe.exists());
        assert!(!old_part.exists());
        assert!(release_file.exists());
        assert!(release_lock.exists());
        assert!(dir.join("download.lock").exists());
        assert!(status_file.exists());
        assert!(handover_exe.exists());

        discard(tmp.path(), None)?;
        assert!(!keep_zip.exists());
        assert!(release_file.exists());
        assert!(release_lock.exists());
        assert!(dir.join("download.lock").exists());
        assert!(status_file.exists());
        assert!(handover_exe.exists());
        Ok(())
    }
}
