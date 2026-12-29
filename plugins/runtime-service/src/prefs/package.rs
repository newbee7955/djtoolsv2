//! Inspections accept legacy manifests. Staging requires an authenticated, higher release.
use super::*;
use semver::Version;
use std::{collections::BTreeMap, io::Read};
use zip::ZipArchive;

const MAX: u64 = 512 << 20;

pub(super) fn check(root: &Path, file: &str) -> Result<(bool, String)> {
    ensure!(
        file.to_ascii_lowercase().ends_with(".zip"),
        "请选择豆角 2.x 的便携包 ZIP"
    );
    verify(local_input(root, file)?, None)
}

pub(super) fn verify(input: std::fs::File, expected: Option<&str>) -> Result<(bool, String)> {
    inspect(input, expected, None)
}

pub(super) fn stage_into(
    mut input: std::fs::File,
    expected_version: Option<&str>,
    expected_sha256: Option<&str>,
    stage: &Path,
) -> Result<(bool, String)> {
    use std::io::Seek;
    if let Some(expected_hash) = expected_sha256 {
        let size = input.metadata()?.len();
        ensure!(size <= MAX, "便携包不能超过 512 MiB");
        input.rewind()?;
        let mut digest = Sha256::new();
        let mut buf = [0u8; 65536];
        let mut counted = 0u64;
        let mut last_report = std::time::Instant::now() - std::time::Duration::from_secs(1);
        loop {
            crate::progress::check()?;
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            counted += n as u64;
            ensure!(counted <= MAX, "便携包不能超过 512 MiB");
            digest.update(&buf[..n]);
            if last_report.elapsed().as_millis() >= 200 || counted == size {
                last_report = std::time::Instant::now();
                let pct = ((counted * 80) / size.max(1)).min(80) as u8;
                crate::progress::report_progress("正在核验便携包完整性…", pct);
            }
        }
        ensure!(
            hex::encode(digest.finalize()).eq_ignore_ascii_case(expected_hash),
            "便携包 SHA-256 与签名清单不一致"
        );
        input.rewind()?;
    }
    inspect(input, expected_version, Some(stage))
}

fn inspect(
    input: std::fs::File,
    expected: Option<&str>,
    stage: Option<&Path>,
) -> Result<(bool, String)> {
    use std::io::Write;
    let size = input.metadata()?.len();
    ensure!(size <= MAX, "便携包不能超过 512 MiB");
    let mut archive = ZipArchive::new(input).context("无法打开便携包 ZIP")?;
    ensure!((5..=128).contains(&archive.len()), "便携包文件数量异常");
    let mut entries = BTreeMap::new();
    let mut folder = String::new();
    let mut total = 0;
    for i in 0..archive.len() {
        let entry = archive.by_index(i).context("便携包损坏或已加密")?;
        let (dir, name) = entry.name().split_once('/').context("便携包目录结构无效")?;
        if folder.is_empty() {
            ensure!(
                dir.starts_with("Doujiao2-")
                    && dir
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)),
                "仅支持豆角 2.x 便携包"
            );
            folder = dir.into();
        }
        ensure!(
            dir == folder
                && entry.is_file()
                && !entry.is_symlink()
                && name.split('/').all(|s| !s.is_empty()
                    && !s.starts_with('.')
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)))
                && entries.insert(name.to_owned(), i).is_none(),
            "便携包路径无效或包含重复文件"
        );
        ensure!(entry.size() <= MAX - total, "便携包解压后超过 512 MiB");
        total += entry.size();
    }
    let online = entries.contains_key("plugins.json") || entries.contains_key("plugins.sig");
    let packages = entries
        .keys()
        .any(|s| s.starts_with("plugins/") && s.ends_with(".djn"));
    if online {
        ensure!(
            !packages
                && entries.contains_key("plugins.json")
                && entries.contains_key("plugins.sig")
                && entries.contains_key("SHA256SUMS.sig"),
            "在线包必须包含完整签名目录且不混入离线插件"
        );
    }
    ensure!(
        ["version.txt", "dj-core.exe"]
            .iter()
            .all(|s| entries.contains_key(*s))
            && (online || packages),
        "缺少豆角 2.x 版本文件、应用或离线插件"
    );
    let manifest = entries
        .remove("SHA256SUMS.txt")
        .context("缺少 SHA256SUMS.txt")?;
    let mut checksums = String::new();
    archive
        .by_index(manifest)?
        .take(65_537)
        .read_to_string(&mut checksums)
        .context("校验清单内容无效")?;
    ensure!(checksums.len() <= 65_536, "校验清单过大");
    let signed = if let Some(index) = entries.remove("SHA256SUMS.sig") {
        let mut signature = Vec::new();
        archive
            .by_index(index)?
            .take(65)
            .read_to_end(&mut signature)?;
        dj_native::verify_release(checksums.as_bytes(), &signature, &dj_native::public_key()?)?;
        if let Some(dst) = stage {
            ensure!(
                entries.contains_key("dj-services.exe")
                    && (online
                        || entries
                            .keys()
                            .any(|n| n.starts_with("plugins/settings-") && n.ends_with(".djn")))
                    && entries
                        .keys()
                        .any(|n| n.starts_with("runtime/") && n.ends_with("/ui.sig")),
                "缺少系统插件、公共服务或界面运行时"
            );
            std::fs::File::create_new(dst.join("SHA256SUMS.sig"))?.write_all(&signature)?;
            std::fs::File::create_new(dst.join("SHA256SUMS.txt"))?
                .write_all(checksums.as_bytes())?;
        }
        true
    } else {
        ensure!(stage.is_none(), "旧版或未签名便携包只能检查，不能安装");
        false
    };
    let mut catalog = Vec::new();
    let mut signature = Vec::new();
    let mut version = None;
    let mut buffer = [0; 65536];
    let lines: Vec<&str> = checksums.trim_start_matches('\u{feff}').lines().collect();
    let total_files = lines.len().max(1);
    let mut last_report = std::time::Instant::now() - std::time::Duration::from_secs(1);
    for (idx, line) in lines.into_iter().enumerate() {
        crate::progress::check()?;
        let (hash, name) = line.split_once("  ").context("校验清单格式无效")?;
        let name = name.replace('\\', "/");
        let index = entries
            .remove(&name)
            .context("校验清单含重复或缺失的文件")?;
        let mut entry = archive.by_index(index)?;
        let length = entry.size();
        ensure!(
            length > 0
                && (name != "version.txt" || length <= 128)
                && (name != "plugins.json" || length <= dj_native::catalog::LIMIT as u64)
                && (name != "plugins.sig" || length == 64),
            "版本文件或包内容异常"
        );
        let mut output = if let Some(dst) = stage {
            let parts = name.split('/').collect::<Vec<_>>();
            ensure!(
                name.len() <= 200
                    && parts.iter().all(|s| !s.ends_with('.'))
                    && match parts.as_slice() {
                        ["dj-core.exe" | "dj-services.exe" | "README.md" | "version.txt"
                        | "plugins.json" | "plugins.sig" | "dependencies.txt"] => true,
                        ["plugins", id] => id.ends_with(".djn"),
                        ["runtime", v, id] =>
                            Version::parse(v).is_ok()
                                && (matches!(*id, "dj-ui.exe" | "dj_gpui_v1.dll" | "ui.sig")
                                    || (id.starts_with("std-") && id.ends_with(".dll"))),
                        _ => false,
                    },
                "不支持此版本的安装路径"
            );
            let file = dst.join(&name);
            std::fs::create_dir_all(file.parent().context("安装路径无效")?)?;
            Some(std::fs::File::create_new(file)?)
        } else {
            None
        };
        let mut digest = Sha256::new();
        let mut count = 0;
        let mut text = Vec::new();
        loop {
            crate::progress::check()?;
            let n = entry.read(&mut buffer).context("便携包内容损坏")?;
            if n == 0 {
                break;
            }
            count += n as u64;
            ensure!(count <= length, "便携包文件大小不符");
            if let Some(out) = output.as_mut() {
                out.write_all(&buffer[..n])?;
            }
            digest.update(&buffer[..n]);
            if name == "version.txt" {
                text.extend_from_slice(&buffer[..n]);
            } else if name == "plugins.json" {
                catalog.extend_from_slice(&buffer[..n]);
            } else if name == "plugins.sig" {
                signature.extend_from_slice(&buffer[..n]);
            }
        }
        ensure!(
            count == length && hex::encode(digest.finalize()).eq_ignore_ascii_case(hash),
            "SHA-256 校验失败，便携包内容已变化"
        );
        if last_report.elapsed().as_millis() >= 200 || idx + 1 == total_files {
            last_report = std::time::Instant::now();
            let done = (idx + 1) * 100 / total_files;
            let pct = if expected.is_some() {
                80 + done / 5
            } else {
                done
            };
            crate::progress::report_progress(
                format!("已校验便携包文件 {}/{total_files}", idx + 1),
                pct.min(99) as u8,
            );
        }
        if name == "version.txt" {
            let value = std::str::from_utf8(&text).context("版本文件无法识别")?;
            version = Some(
                Version::parse(value.trim_start_matches('\u{feff}').trim())
                    .context("版本号无效")?,
            );
        }
    }
    ensure!(entries.is_empty(), "存在未列入校验清单的文件");
    let version = version.context("版本文件缺失")?;
    if online {
        let index = dj_native::catalog::decode(&catalog, &signature, &dj_native::public_key()?)?;
        index
            .find(dj_native::SETTINGS)?
            .compatible(&version.to_string())?;
    }
    ensure!(version.major == 2, "仅支持豆角 2.x 便携包");
    if let Some(expected) = expected {
        ensure!(
            version.to_string() == expected,
            "便携包版本与在线清单不一致"
        );
    }
    let relation = version.cmp_precedence(&Version::parse(host_version())?);
    ensure!(
        stage.is_none() || relation.is_gt(),
        "只能安装比当前版本更高的正式签名包"
    );
    let auth = if signed {
        "发行签名有效"
    } else {
        "未签名，仅可检查"
    };
    let label = match relation {
        std::cmp::Ordering::Greater => "发现更高版本",
        std::cmp::Ordering::Equal => "与当前版本相同",
        std::cmp::Ordering::Less => "低于当前版本",
    };
    Ok((
        relation.is_gt(),
        format!(
            "{label} · v{version} · {:.1} MiB · SHA-256 与包内清单一致 · {auth}",
            size as f64 / 1048576.0
        ),
    ))
}

pub(super) fn install(root: &Path, file: &str) -> Result<PathBuf> {
    let key = dj_native::public_key()?;
    let host = crate::bridge::host()?;
    let target_dir = host.parent().context("缺少主程序目录")?.to_owned();
    let shape = dj_native::host_release::detect_shape(&target_dir, &key)?;
    ensure!(
        shape.install != dj_native::host_release::InstallKind::Setup,
        "当前为安装版，不支持使用离线 ZIP 便携包覆盖安装。请使用在线更新，或直接运行新版 Setup.exe。"
    );
    let _target_pin = platform::pin_dir(&target_dir)
        .context("当前程序目录包含符号链接或不可访问，无法原位更新")?;
    let probe = tempfile::NamedTempFile::new_in(&target_dir).context(
        "当前程序目录没有写入权限，无法原位更新。请将便携包移至可写目录，或下载安装包手动覆盖。",
    )?;
    drop(probe);

    let input = local_input(root, file)?;
    let stage = tempfile::Builder::new()
        .prefix(".dj-update-stage-")
        .tempdir_in(&target_dir)?;
    let _stage = platform::pin_dir(stage.path())?;
    inspect(input, None, Some(stage.path()))?;
    let _core = dj_native::release_file(stage.path(), "dj-core.exe", &key)?;
    let _services = dj_native::release_file(stage.path(), "dj-services.exe", &key)?;
    let profile = crate::bridge::profile()?;
    // Start the verified updater from the staged directory. It waits for the
    // running host to exit cleanly before replacing managed files.
    std::process::Command::new(stage.path().join("dj-core.exe"))
        .current_dir(stage.path())
        .arg("--profile")
        .arg(profile)
        .arg("--apply-portable")
        .arg(&target_dir)
        .spawn()
        .context("无法启动新版本更新程序，当前应用未关闭")?;
    Ok(stage.keep())
}

/// The test driver supplies disposable releases signed by this build's key.
/// Never launch a ZIP member here. The driver exercises the staged image
/// separately in its own Windows desktop and Job Object.
#[cfg(test)]
#[test]
#[ignore = "requires the signed portable fixture from tests/perf/update.py"]
fn stage_update_fixture() -> Result<()> {
    let root =
        PathBuf::from(std::env::var_os("DJ_TEST_UPDATE_ROOT").context("fixture path missing")?);
    ensure!(root
        .file_name()
        .is_some_and(|n| n.to_string_lossy().starts_with("dj-update-test-")));
    let output = root.join("staged");
    std::fs::create_dir(&output)?;
    for name in ["same.zip", "damaged.zip", "altered-index.zip"] {
        let dir = tempfile::tempdir_in(&root)?;
        ensure!(
            inspect(
                std::fs::File::open(root.join(name))?,
                None,
                Some(dir.path())
            )
            .is_err(),
            "{name} must not install"
        );
    }
    let (newer, _) = inspect(
        std::fs::File::open(root.join("next.zip"))?,
        None,
        Some(&output),
    )?;
    ensure!(newer);
    let key = dj_native::public_key()?;
    dj_native::release_file(&output, "dj-core.exe", &key)?;
    dj_native::release_file(&output, "dj-services.exe", &key)?;
    Ok(())
}
