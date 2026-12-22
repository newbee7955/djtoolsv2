//! Pinned local AI / OCR / face model asset catalog for Doujiao 2.0 Settings & Time Album.
use anyhow::{anyhow, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use zip::ZipArchive;

const MAX_ZIP_ENTRIES: usize = 16;

#[derive(Clone, Copy)]
pub struct AssetSpec {
    pub file_name: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
    pub urls: &'static [&'static str],
}

#[derive(Clone, Copy)]
pub struct GroupSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub assets: &'static [AssetSpec],
}

pub const CATALOG: &[GroupSpec] = &[
    GroupSpec {
        id: "face",
        name: "人脸识别与聚类",
        description: "InsightFace SCRFD + ArcFace ONNX 离线权重，用于人物检测、对齐与聚类",
        assets: &[
            AssetSpec {
                file_name: "det_500m.onnx",
                bytes: 2_524_817,
                sha256: "5e4447f50245bbd7966bd6c0fa52938c61474a04ec7def48753668a9d8b4ea3a",
                urls: &[
                    "https://cdn.jsdelivr.net/gh/newbee7955/djtools@main/registry/models/face/det_500m.onnx",
                    "https://raw.githubusercontent.com/newbee7955/djtools/main/registry/models/face/det_500m.onnx",
                ],
            },
            AssetSpec {
                file_name: "w600k_mbf.onnx",
                bytes: 13_616_099,
                sha256: "9cc6e4a75f0e2bf0b1aed94578f144d15175f357bdc05e815e5c4a02b319eb4f",
                urls: &[
                    "https://cdn.jsdelivr.net/gh/newbee7955/djtools@main/registry/models/face/w600k_mbf.onnx",
                    "https://raw.githubusercontent.com/newbee7955/djtools/main/registry/models/face/w600k_mbf.onnx",
                ],
            },
        ],
    },
    GroupSpec {
        id: "vision",
        name: "智能搜图模型",
        description: "多模态图库检索模型包，支持离线安装包校验与统一模型仓管理",
        assets: &[AssetSpec {
            file_name: "visual.litertlm",
            bytes: 387_710_976,
            sha256: "92dcbea108899e5d6e30d919b0744f90d9967e80c67a4ab5503ac16d54f62eb0",
            urls: &[
                "https://github.com/newbee7955/djtools/releases/download/v1.3.2/visual.litertlm",
                "https://huggingface.co/litert-community/embeddinggemma-2-text-vision-440m-litert-lm/resolve/main/embeddinggemma-2-text-vision-440m.litertlm",
            ],
        }],
    },
    GroupSpec {
        id: "ocr",
        name: "照片文字识别模型",
        description: "中英文离线 OCR 字库（另支持 Windows 系统 OCR 引擎免下载识别）",
        assets: &[
            AssetSpec {
                file_name: "chi_sim.traineddata.gz",
                bytes: 1_718_768,
                sha256: "b8a23f10c7de500891eb458a8adc9cc58ab7f242f08b7d149f5e9aea4ad5db7c",
                urls: &[
                    "https://github.com/newbee7955/djtools/releases/download/v1.3.2/chi_sim.traineddata.gz",
                    "https://cdn.jsdelivr.net/npm/@tesseract.js-data/chi_sim@1.0.0/4.0.0_best_int/chi_sim.traineddata.gz",
                ],
            },
            AssetSpec {
                file_name: "eng.traineddata.gz",
                bytes: 2_952_873,
                sha256: "45b4cb346724ac1774f1c36f42f182b887bcdb28ebe63e6fff90ac41f3fcff91",
                urls: &[
                    "https://github.com/newbee7955/djtools/releases/download/v1.3.2/eng.traineddata.gz",
                    "https://cdn.jsdelivr.net/npm/@tesseract.js-data/eng@1.0.0/4.0.0_best_int/eng.traineddata.gz",
                ],
            },
        ],
    },
];

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupStatus {
    pub id: String,
    pub name: String,
    pub description: String,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub ready: bool,
    pub partial: bool,
    pub error: String,
}

pub fn find_group(id: &str) -> Result<&'static GroupSpec> {
    CATALOG
        .iter()
        .find(|g| g.id == id)
        .with_context(|| format!("未知相册模型组: {id}"))
}

pub fn models_dir(root: &Path) -> PathBuf {
    root.join("album-models")
}

pub fn file_path(root: &Path, file_name: &str) -> PathBuf {
    models_dir(root).join(file_name)
}

fn part_path(root: &Path, file_name: &str) -> PathBuf {
    models_dir(root).join(format!("{file_name}.part"))
}

fn check_regular_non_link(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(!meta.file_type().is_symlink(), "模型文件不能是符号链接");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "模型路径不能是重解析点或目录连接"
        );
    }
    ensure!(meta.is_file(), "目标路径不是普通文件");
    Ok(meta)
}

pub fn status_of_group(root: &Path, group: &GroupSpec) -> GroupStatus {
    let mut total_bytes = 0u64;
    let mut downloaded_bytes = 0u64;
    let mut ready = true;
    let mut partial = false;
    let mut error = String::new();

    for asset in group.assets {
        total_bytes += asset.bytes;
        let final_p = file_path(root, asset.file_name);
        if let Ok(meta) = check_regular_non_link(&final_p) {
            if meta.len() == asset.bytes {
                downloaded_bytes += asset.bytes;
                continue;
            }
            ready = false;
            partial = true;
            error = format!("{} 文件长度不匹配", asset.file_name);
            continue;
        }
        ready = false;
        let part_p = part_path(root, asset.file_name);
        if let Ok(meta) = check_regular_non_link(&part_p) {
            let plen = meta.len().min(asset.bytes);
            if plen > 0 {
                partial = true;
                downloaded_bytes += plen;
            }
        }
    }

    GroupStatus {
        id: group.id.to_string(),
        name: group.name.to_string(),
        description: group.description.to_string(),
        total_bytes,
        downloaded_bytes,
        ready,
        partial,
        error,
    }
}

pub fn status(root: &Path) -> Vec<GroupStatus> {
    CATALOG.iter().map(|g| status_of_group(root, g)).collect()
}

pub fn group_ready(root: &Path, group_id: &str) -> bool {
    find_group(group_id).is_ok_and(|g| status_of_group(root, g).ready)
}

pub fn sha256_file(path: &Path, expected_len: u64) -> Result<String> {
    checked_hash(path, expected_len, &|| Ok(()))
}

fn checked_hash(path: &Path, expected_len: u64, check: &dyn Fn() -> Result<()>) -> Result<String> {
    let meta = check_regular_non_link(path)?;
    ensure!(
        meta.len() == expected_len,
        "文件长度不匹配（预期 {expected_len} 字节，实际 {} 字节）",
        meta.len()
    );
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        check()?;
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(total <= expected_len, "文件长度超出预期");
        hasher.update(&buf[..n]);
    }
    ensure!(total == expected_len, "文件读取不完整");
    Ok(hex::encode(hasher.finalize()))
}

pub fn verify(root: &Path, group_id: &str) -> Result<GroupStatus> {
    verify_with(root, group_id, || Ok(()))
}

pub fn verify_with(
    root: &Path,
    group_id: &str,
    check: impl Fn() -> Result<()>,
) -> Result<GroupStatus> {
    check()?;
    let group = find_group(group_id)?;
    let mut problems = Vec::new();
    for asset in group.assets {
        check()?;
        let p = file_path(root, asset.file_name);
        let valid = match check_regular_non_link(&p) {
            Ok(meta) if meta.len() != asset.bytes => Ok(false),
            Ok(_) => checked_hash(&p, asset.bytes, &check)
                .map(|hash| hash.eq_ignore_ascii_case(asset.sha256)),
            Err(e)
                if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::NotFound) =>
            {
                problems.push(format!("缺少 {}", asset.file_name));
                continue;
            }
            Err(e) => Err(e),
        };
        check()?;
        let name = asset.file_name;
        match valid {
            Ok(true) => {}
            Ok(false) => match fs::remove_file(&p) {
                Ok(()) => problems.push(format!("{name} 校验失败并已移除，请重新下载或导入")),
                Err(e) => problems.push(format!("{name} 校验失败，未能移除（{e}）")),
            },
            Err(e) => problems.push(format!(
                "{name} 暂时无法校验，文件已保留，请稍后重试（{e}）"
            )),
        }
    }
    let mut st = status_of_group(root, group);
    if !problems.is_empty() {
        st.ready = false;
        st.error = problems.join("；");
    }
    Ok(st)
}

pub fn remove(root: &Path, group_id: &str) -> Result<()> {
    let group = find_group(group_id)?;
    for asset in group.assets {
        let p = file_path(root, asset.file_name);
        if p.exists() {
            fs::remove_file(&p)?;
        }
        let part = part_path(root, asset.file_name);
        if part.exists() {
            fs::remove_file(&part)?;
        }
    }
    Ok(())
}

fn validate_url(raw: &str) -> Result<()> {
    let u = url::Url::parse(raw)?;
    ensure!(
        u.scheme() == "https" || matches!(u.host_str(), Some("127.0.0.1" | "localhost")),
        "仅允许 HTTPS 模型源"
    );
    ensure!(
        u.username().is_empty() && u.password().is_none(),
        "链接不能包含凭据"
    );
    Ok(())
}

pub fn download<F>(
    root: &Path,
    group_id: &str,
    proxy: Option<&str>,
    cancel: impl Fn() -> Result<()>,
    mut on_progress: F,
) -> Result<GroupStatus>
where
    F: FnMut(u64, u64),
{
    let group = find_group(group_id)?;
    let dir = models_dir(root);
    fs::create_dir_all(&dir)?;
    let mut cfg = ureq::Agent::config_builder()
        .max_redirects(3)
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .timeout_global(Some(Duration::from_secs(900)));
    if let Some(addr) = proxy {
        if !addr.is_empty() {
            cfg = cfg.proxy(Some(
                ureq::Proxy::new(addr).map_err(|_| anyhow!("代理地址无效"))?,
            ));
        }
    }
    let agent: ureq::Agent = cfg.build().into();
    let total_all: u64 = group.assets.iter().map(|a| a.bytes).sum();
    let mut done_before = 0u64;

    for asset in group.assets {
        cancel()?;
        let final_p = file_path(root, asset.file_name);
        if final_p.exists()
            && sha256_file(&final_p, asset.bytes)
                .is_ok_and(|h| h.eq_ignore_ascii_case(asset.sha256))
        {
            done_before += asset.bytes;
            on_progress(done_before, total_all);
            continue;
        }
        download_asset_urls(
            &agent,
            root,
            asset,
            asset.urls,
            done_before,
            total_all,
            &cancel,
            &mut on_progress,
        )?;
        done_before += asset.bytes;
        on_progress(done_before, total_all);
    }
    Ok(status_of_group(root, group))
}

#[allow(clippy::too_many_arguments)]
pub fn download_asset_urls<F>(
    agent: &ureq::Agent,
    root: &Path,
    asset: &AssetSpec,
    urls: &[&str],
    done_before: u64,
    total_all: u64,
    cancel: &impl Fn() -> Result<()>,
    on_progress: &mut F,
) -> Result<()>
where
    F: FnMut(u64, u64),
{
    let dir = models_dir(root);
    fs::create_dir_all(&dir)?;
    let part_p = part_path(root, asset.file_name);
    let final_p = file_path(root, asset.file_name);
    let mut last_err = anyhow!("无可访问的下载地址");

    for &url_str in urls {
        cancel()?;
        if let Err(e) = validate_url(url_str) {
            last_err = e;
            continue;
        }
        let existing_len = part_p
            .exists()
            .then(|| fs::metadata(&part_p).ok().map(|m| m.len()))
            .flatten()
            .unwrap_or(0);
        let resume_from = if existing_len > 0 && existing_len < asset.bytes {
            existing_len
        } else {
            if existing_len >= asset.bytes {
                let _ = fs::remove_file(&part_p);
            }
            0
        };

        let mut req = agent.get(url_str).header("Accept-Encoding", "identity");
        if resume_from > 0 {
            req = req.header("Range", &format!("bytes={resume_from}-"));
        }
        let resp = match req.call() {
            Ok(r) => r,
            Err(e) => {
                last_err = anyhow!("请求失败（{url_str}）: {e}");
                continue;
            }
        };
        let code = resp.status().as_u16();
        let append = code == 206 && resume_from > 0;
        if !(code == 200 || append) {
            last_err = anyhow!("HTTP {code}（{url_str}）");
            continue;
        }

        let mut file = if append {
            OpenOptions::new().write(true).append(true).open(&part_p)?
        } else {
            File::create(&part_p)?
        };
        let mut written = if append { resume_from } else { 0 };
        let mut reader = resp.into_body().into_reader();
        let mut buf = [0u8; 64 * 1024];
        let mut io_failed = None;
        loop {
            if let Err(e) = cancel() {
                let _ = file.flush();
                return Err(e);
            }
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if written + n as u64 > asset.bytes {
                        let _ = fs::remove_file(&part_p);
                        io_failed = Some(anyhow!("文件体积超出预期上限"));
                        break;
                    }
                    if let Err(e) = file.write_all(&buf[..n]) {
                        io_failed = Some(e.into());
                        break;
                    }
                    written += n as u64;
                    on_progress(done_before + written, total_all);
                }
                Err(e) => {
                    io_failed = Some(anyhow!("下载中断: {e}"));
                    break;
                }
            }
        }
        let _ = file.flush();
        if let Some(e) = io_failed {
            last_err = e;
            continue;
        }
        if written != asset.bytes {
            last_err = anyhow!(
                "{} 下载不完整（{written} / {} 字节）",
                asset.file_name,
                asset.bytes
            );
            continue;
        }
        match sha256_file(&part_p, asset.bytes) {
            Ok(hash) if hash.eq_ignore_ascii_case(asset.sha256) => {
                if final_p.exists() {
                    let _ = fs::remove_file(&final_p);
                }
                fs::rename(&part_p, &final_p)?;
                return Ok(());
            }
            Ok(_) => {
                let _ = fs::remove_file(&part_p);
                last_err = anyhow!("{} SHA-256 校验失败，已清理损坏分片", asset.file_name);
            }
            Err(e) => {
                let _ = fs::remove_file(&part_p);
                last_err = e;
            }
        }
    }
    Err(last_err)
}

fn all_assets() -> impl Iterator<Item = &'static AssetSpec> {
    CATALOG.iter().flat_map(|g| g.assets.iter())
}

fn stage_asset(
    mut reader: impl Read,
    dest: &Path,
    asset: &AssetSpec,
    check: &dyn Fn() -> Result<()>,
) -> Result<()> {
    let mut out = File::create(dest)?;
    let mut buf = [0; 64 * 1024];
    let mut written = 0;
    let mut digest = Sha256::new();
    loop {
        check()?;
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        written += n as u64;
        ensure!(written <= asset.bytes, "模型文件超出预期大小");
        out.write_all(&buf[..n])?;
        digest.update(&buf[..n]);
    }
    ensure!(
        written == asset.bytes && hex::encode(digest.finalize()).eq_ignore_ascii_case(asset.sha256),
        "{} SHA-256 校验失败",
        asset.file_name
    );
    out.sync_all()?;
    Ok(())
}

fn install_staged(
    root: &Path,
    staging: &Path,
    files: Vec<String>,
    check: &dyn Fn() -> Result<()>,
) -> Result<Vec<String>> {
    // All staged bytes have been verified. Do not interrupt the short commit between files.
    check()?;
    for name in &files {
        fs::rename(staging.join(name), file_path(root, name))?;
        let _ = fs::remove_file(part_path(root, name));
    }
    Ok(files)
}

pub fn import_zip(root: &Path, zip_path: &Path) -> Result<Vec<String>> {
    import_zip_with(root, zip_path, || Ok(()))
}

pub fn import_zip_with(
    root: &Path,
    zip_path: &Path,
    check: impl Fn() -> Result<()>,
) -> Result<Vec<String>> {
    check()?;
    check_regular_non_link(zip_path)?;
    let file = File::open(zip_path).context("无法打开模型压缩包")?;
    let mut archive = ZipArchive::new(file).context("无效的 ZIP 压缩包")?;
    ensure!(
        archive.len() <= MAX_ZIP_ENTRIES,
        "模型压缩包内文件过多（最多 {MAX_ZIP_ENTRIES} 个）"
    );

    let dir = models_dir(root);
    fs::create_dir_all(&dir)?;
    let staging = tempfile::tempdir_in(&dir)?;
    let mut imported = Vec::new();
    let mut seen = HashSet::new();

    for i in 0..archive.len() {
        check()?;
        let mut entry = archive.by_index(i)?;
        if entry.is_dir() {
            continue;
        }
        let raw_name = entry.name().replace('\\', "/");
        let leaf = raw_name.rsplit('/').next().unwrap_or("").trim().to_string();
        ensure!(
            !leaf.is_empty() && !raw_name.contains(".."),
            "压缩包内存在非法路径: {raw_name}"
        );
        let asset = all_assets()
            .find(|a| a.file_name == leaf)
            .with_context(|| format!("不支持未知模型文件: {leaf}"))?;
        ensure!(seen.insert(asset.file_name), "压缩包内存在重复文件: {leaf}");
        ensure!(
            entry.size() == asset.bytes,
            "{leaf} 大小不匹配（预期 {} 字节，实际 {} 字节）",
            asset.bytes,
            entry.size()
        );

        stage_asset(
            &mut entry,
            &staging.path().join(asset.file_name),
            asset,
            &check,
        )?;
        imported.push(asset.file_name.to_string());
    }

    ensure!(!imported.is_empty(), "压缩包内未找到任何有效的相册模型文件");
    install_staged(root, staging.path(), imported, &check)
}

pub fn import_dir(root: &Path, dir_path: &Path) -> Result<Vec<String>> {
    import_dir_with(root, dir_path, || Ok(()))
}

pub fn import_dir_with(
    root: &Path,
    dir_path: &Path,
    check: impl Fn() -> Result<()>,
) -> Result<Vec<String>> {
    check()?;
    let meta = fs::symlink_metadata(dir_path).context("所选目录不存在")?;
    ensure!(
        !meta.file_type().is_symlink() && meta.is_dir(),
        "请选择普通目录"
    );
    let dst_dir = models_dir(root);
    fs::create_dir_all(&dst_dir)?;
    let staging = tempfile::tempdir_in(&dst_dir)?;
    let mut matched = Vec::new();

    for asset in all_assets() {
        check()?;
        let candidate = dir_path.join(asset.file_name);
        if !candidate.try_exists()? {
            continue;
        }
        let meta = check_regular_non_link(&candidate)?;
        ensure!(meta.len() == asset.bytes, "{} 大小不匹配", asset.file_name);
        stage_asset(
            File::open(&candidate)?,
            &staging.path().join(asset.file_name),
            asset,
            &check,
        )?;
        matched.push(asset.file_name.to_string());
    }

    ensure!(
        !matched.is_empty(),
        "所选目录中未找到已校验匹配的相册模型文件"
    );
    install_staged(root, staging.path(), matched, &check)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};
    use std::thread;

    #[test]
    fn offline_status_verify_and_remove_preserve_user_files() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let unrelated = root.join("album-keep.txt");
        fs::write(&unrelated, b"keep")?;

        assert!(!group_ready(root, "face"));
        let st = status(root);
        assert_eq!(st.len(), 3);

        // Corrupt size fails verification & cleans file without touching unrelated user data
        let mdir = models_dir(root);
        fs::create_dir_all(&mdir)?;
        fs::write(file_path(root, "det_500m.onnx"), b"bad")?;
        let ver = verify(root, "face")?;
        assert!(!ver.ready);
        assert!(!ver.error.is_empty());
        assert!(!file_path(root, "det_500m.onnx").exists());

        remove(root, "face")?;
        assert_eq!(fs::read_to_string(&unrelated)?, "keep");
        Ok(())
    }

    #[test]
    fn import_zip_rejects_unknown_and_corrupt_entries() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();

        let bad_zip = dir.path().join("unknown.zip");
        {
            let mut z = zip::ZipWriter::new(File::create(&bad_zip)?);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("evil.exe", opts)?;
            z.write_all(b"123")?;
            z.finish()?;
        }
        assert!(import_zip(root, &bad_zip).is_err());

        let corrupt_zip = dir.path().join("corrupt.zip");
        {
            let mut z = zip::ZipWriter::new(File::create(&corrupt_zip)?);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("det_500m.onnx", opts)?;
            z.write_all(b"wrong-size")?;
            z.finish()?;
        }
        assert!(import_zip(root, &corrupt_zip).is_err());
        Ok(())
    }

    #[test]
    fn range_download_resumes_and_verifies_sha256() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let payload = b"synthetic-album-model-bytes-0123456789".to_vec();
        let digest = hex::encode(Sha256::digest(&payload));
        let digest_static: &'static str = Box::leak(digest.into_boxed_str());

        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let data_clone = payload.clone();
        let handle = thread::spawn(move || {
            if let Ok((mut s, _)) = listener.accept() {
                let mut buf = [0u8; 2048];
                let n = s.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let start: usize = req
                    .lines()
                    .find(|l| l.to_ascii_lowercase().starts_with("range:"))
                    .and_then(|l| l.split('=').nth(1))
                    .and_then(|r| r.split('-').next())
                    .and_then(|v| v.trim().parse().ok())
                    .unwrap_or(0);
                let slice = &data_clone[start..];
                let hdr = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {start}-{}/{}\r\nConnection: close\r\n\r\n",
                    slice.len(),
                    data_clone.len() - 1,
                    data_clone.len()
                );
                let _ = s.write_all(hdr.as_bytes());
                let _ = s.write_all(slice);
                let _ = s.flush();
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        });

        let root = dir.path();
        fs::create_dir_all(models_dir(root))?;
        fs::write(part_path(root, "mock.bin"), &payload[..10])?;
        let url_static: &'static str =
            Box::leak(format!("http://127.0.0.1:{port}/mock.bin").into_boxed_str());
        let urls: &'static [&'static str] = Box::leak(vec![url_static].into_boxed_slice());
        let spec = AssetSpec {
            file_name: "mock.bin",
            bytes: payload.len() as u64,
            sha256: digest_static,
            urls,
        };
        let agent: ureq::Agent = ureq::Agent::config_builder().build().into();
        let mut last = 0u64;
        download_asset_urls(
            &agent,
            root,
            &spec,
            urls,
            0,
            payload.len() as u64,
            &|| Ok(()),
            &mut |done, _| last = done,
        )?;
        let _ = handle.join();
        assert_eq!(last, payload.len() as u64);
        assert_eq!(fs::read(file_path(root, "mock.bin"))?, payload);
        assert!(!part_path(root, "mock.bin").exists());
        Ok(())
    }
}

#[cfg(all(test, windows))]
#[test]
fn review_transient_read_error_preserves_model() -> anyhow::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir()?;
    let spec = CATALOG[0].assets[0];
    std::fs::create_dir_all(models_dir(tmp.path()))?;
    let file = file_path(tmp.path(), spec.file_name);
    let h = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(4)
        .open(&file)?;
    h.set_len(spec.bytes)?;
    let code = std::fs::File::open(&file).unwrap_err().raw_os_error();
    assert_eq!(code, Some(32));
    let v = verify(tmp.path(), "face")?;
    drop(h);
    assert!(!v.ready && v.error.contains("文件已保留"));
    assert!(file.exists());
    Ok(())
}

#[test]
fn cancel_between_copy_chunks_preserves_existing_model() -> Result<()> {
    let root = tempfile::tempdir()?;
    let dest = models_dir(root.path());
    fs::create_dir_all(&dest)?;
    let asset = &CATALOG[0].assets[0];
    let installed = dest.join(asset.file_name);
    fs::write(&installed, b"previous")?;
    let calls = std::cell::Cell::new(0);
    let check = || {
        calls.set(calls.get() + 1);
        ensure!(calls.get() < 3, "停止");
        Ok(())
    };
    {
        let staging = tempfile::tempdir_in(&dest)?;
        let result = stage_asset(
            std::io::repeat(1),
            &staging.path().join(asset.file_name),
            asset,
            &check,
        );
        assert_eq!(result.unwrap_err().to_string(), "停止");
    }
    assert_eq!(fs::read(installed)?, b"previous");
    assert_eq!(fs::read_dir(&dest)?.count(), 1);
    Ok(())
}
