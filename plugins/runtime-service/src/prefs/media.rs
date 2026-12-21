//! Inspection and installation never run a component. Probe is an explicit separate action.
use super::*;
use std::io::{Read, Seek, SeekFrom, Write};

const LIMIT: u64 = 512 << 20;

pub(super) fn read(root: &Path, path: &str) -> Result<String> {
    ensure!(
        Path::new(path)
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("ffmpeg.exe")),
        "请选择本地 ffmpeg.exe"
    );
    inspect(local_input(root, path)?)
}

fn inspect(mut file: std::fs::File) -> Result<String> {
    file.rewind()?;
    let len = file.metadata()?.len();
    ensure!(
        (512..=LIMIT).contains(&len),
        "FFmpeg 文件大小异常或超过 512 MiB"
    );
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)?;
    let offset = u32::from_le_bytes(dos[60..64].try_into()?) as u64;
    ensure!(
        &dos[..2] == b"MZ" && (64..=len - 26).contains(&offset),
        "文件缺少有效 Windows 程序头"
    );
    file.seek(SeekFrom::Start(offset))?;
    let mut pe = [0u8; 26];
    file.read_exact(&mut pe)?;
    let flags = u16::from_le_bytes([pe[22], pe[23]]);
    ensure!(
        &pe[..6] == b"PE\0\0\x64\x86"
            && flags & 2 != 0
            && flags & 0x2000 == 0
            && &pe[24..] == b"\x0b\x02",
        "请选择 Windows x64 版 FFmpeg 可执行文件"
    );
    file.rewind()?;
    let mut buf = vec![0u8; 65536 + 32];
    let mut digest = Sha256::new();
    let (mut tool, mut codec, mut format) = (false, false, false);
    let mut count = 0u64;
    let mut tail = 0;
    loop {
        let n = file.read(&mut buf[tail..])?;
        if n == 0 {
            break;
        }
        count += n as u64;
        ensure!(count <= len, "读取时文件发生变化");
        digest.update(&buf[tail..tail + n]);
        if !tool || !codec || !format {
            let text = String::from_utf8_lossy(&buf[..tail + n]);
            tool |= text.contains("ffmpeg");
            codec |= text.contains("libavcodec") || text.contains("avcodec-");
            format |= text.contains("libavformat") || text.contains("avformat-");
            let end = tail + n;
            tail = 32.min(end);
            buf.copy_within(end - tail..end, 0);
        }
    }
    ensure!(
        count == len && tool && codec && format,
        "缺少 FFmpeg 编解码与封装组件标识"
    );
    Ok(hex::encode(digest.finalize()))
}

pub(super) fn detect(root: &Path) -> Result<(String, String)> {
    let env = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::split_paths(&env).take(128).collect();
    for extra in [r"C:\ffmpeg\bin", r"C:\Program Files\ffmpeg\bin"] {
        dirs.push(PathBuf::from(extra));
    }
    for folder in dirs {
        let path = folder.join("ffmpeg.exe");
        if let Some(name) = path.to_str() {
            if let Ok(digest) = read(root, name) {
                return Ok((name.into(), digest));
            }
        }
    }
    anyhow::bail!("PATH 及常见目录中未找到可识别的本地 Windows x64 版 FFmpeg，请手动选择")
}

pub(super) fn summary(hash: &str) -> String {
    format!(
        "Windows x64 · 文件头和 FFmpeg 标识已核对 · SHA-256 {}…",
        &hash[..16]
    )
}

pub(super) fn check(root: &Path, cfg: &Settings) -> Result<String> {
    let hash = if owned(root, cfg) {
        let path = Path::new(&cfg.media_path);
        let mut pins = crate::session::pinned_local(path, true)?;
        inspect(pins.pop().context("找不到已导入的组件")?)?
    } else {
        read(root, &cfg.media_path)?
    };
    ensure!(
        hash == cfg.media_hash,
        "FFmpeg 文件已发生变化，请核实来源后重新选择"
    );
    Ok(summary(&hash))
}

pub(super) fn owned(root: &Path, cfg: &Settings) -> bool {
    transfer::hash_ok(&cfg.media_hash)
        && Path::new(&cfg.media_path)
            == root
                .join("media")
                .join(format!("ffmpeg-{}.exe", cfg.media_hash))
}

/// Copy into a private, pinned directory. Never overwrite a previous executable.
pub(super) fn store(
    root: &Path,
    mut source: impl Read,
    expected: Option<&str>,
) -> Result<(String, String)> {
    let _profile = platform::pin_dir(root)?;
    let dir = root.join("media");
    if let Err(e) = std::fs::create_dir(&dir) {
        ensure!(
            e.kind() == std::io::ErrorKind::AlreadyExists,
            "无法创建独立组件目录"
        );
    }
    let _pins = platform::pin_dir(&dir)?;
    let mut temp = tempfile::NamedTempFile::new_in(&dir)?;
    let mut buf = [0u8; 65536];
    let mut n = 0u64;
    let mut last_report = std::time::Instant::now() - std::time::Duration::from_secs(1);
    loop {
        crate::progress::check()?;
        let k = source.read(&mut buf).context("无法读取完整组件")?;
        if k == 0 {
            break;
        }
        n += k as u64;
        ensure!(n <= LIMIT, "组件大小超过 512 MiB");
        temp.write_all(&buf[..k])?;
        if expected.is_some() && last_report.elapsed().as_millis() >= 200 {
            last_report = std::time::Instant::now();
            crate::progress::report(&format!(
                "正在下载 FFmpeg 组件 {:.1} MiB…",
                n as f64 / (1024.0 * 1024.0)
            ));
        }
    }
    temp.as_file().sync_all()?;
    crate::progress::report("正在校验 FFmpeg 组件摘要与版本…");
    let hash = inspect(temp.as_file().try_clone()?)?;
    if let Some(expected) = expected {
        ensure!(
            hash.eq_ignore_ascii_case(expected),
            "FFmpeg SHA-256 校验失败，未保存文件"
        );
    }
    let path = dir.join(format!("ffmpeg-{hash}.exe"));
    match temp.persist_noclobber(&path) {
        Ok(_) => {}
        Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
            let mut pins = crate::session::pinned_local(&path, true)?;
            ensure!(
                inspect(pins.pop().context("组件不可用")?)? == hash,
                "已存在不同文件，未覆盖"
            );
        }
        Err(_) => anyhow::bail!("无法将组件写入独立目录"),
    }
    Ok((path.display().to_string(), hash))
}

fn version_line(bytes: &[u8]) -> Result<String> {
    let line = String::from_utf8_lossy(bytes);
    let first = line.lines().next().unwrap_or_default().trim();
    ensure!(
        first.starts_with("ffmpeg version ")
            && first.len() <= 512
            && !first.chars().any(char::is_control),
        "未收到有效的 FFmpeg 版本信息"
    );
    Ok(first.to_owned())
}

pub(super) fn probe(root: &Path, cfg: &Settings) -> Result<String> {
    use std::{
        os::windows::fs::OpenOptionsExt,
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        time::{Duration, Instant},
    };
    ensure!(transfer::hash_ok(&cfg.media_hash), "请先选择并核验本机组件");
    let path = if owned(root, cfg) {
        Path::new(&cfg.media_path)
    } else {
        crate::session::local_file(&cfg.media_path)?
    };
    let _pins = crate::session::pinned_local(path, true)?;
    // Hold a non-writable, non-replaceable handle through launch and completion.
    let _guard = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)?;
    check(root, cfg)?;
    let mut stdout = tempfile::tempfile()?;
    let mut child = Command::new(path)
        .arg("-version")
        .creation_flags(0x08000000)
        .current_dir(path.parent().context("缺少本机组件目录")?)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout.try_clone()?))
        .stderr(Stdio::null())
        .env_remove("FFREPORT")
        .spawn()
        .context("无法启动 FFmpeg，请检查权限及 DLL")?;
    let start = Instant::now();
    let status = loop {
        if stdout.metadata().is_ok_and(|m| m.len() > 65536)
            || start.elapsed() > Duration::from_secs(6)
            || crate::progress::check().is_err()
        {
            let _ = child.kill();
            let _ = child.wait();
            anyhow::bail!("版本检查已取消或超时，请检查组件依赖")
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        std::thread::sleep(Duration::from_millis(40));
    };
    ensure!(
        status.success(),
        "FFmpeg 退出异常（{status}），请检查依赖及 DLL"
    );
    stdout.rewind()?;
    let mut output = Vec::new();
    std::io::BufRead::read_until(
        &mut std::io::BufReader::new(Read::take(stdout, 1024)),
        b'\n',
        &mut output,
    )?;
    version_line(&output)
}

#[cfg(test)]
#[test]
fn probe_requires_valid_version_line() {
    assert_eq!(
        version_line(b"ffmpeg version 7.0\r\nconfiguration...").unwrap(),
        "ffmpeg version 7.0"
    );
    assert!(version_line(b"other tool").is_err());
    assert!(version_line(b"ffmpeg version 7\x1b").is_err());
}
