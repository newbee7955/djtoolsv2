use super::*;
use std::{io::ErrorKind, os::windows::ffi::OsStrExt, ptr::null};
use windows_sys::Win32::{System::Com::*, UI::Shell::*};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE},
    RegKey,
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

fn entry(root: &Path) -> Result<(String, String)> {
    let profile = root
        .file_name()
        .and_then(|s| s.to_str())
        .context("缺少配置名")?;
    let exe = crate::bridge::host()?;
    ensure!(
        dj_contract::valid_profile(profile)
            && root.ends_with(Path::new("Doujiao2/profiles").join(profile))
            && exe
                .file_name()
                .is_some_and(|n| n.eq_ignore_ascii_case("dj-core.exe")),
        "此运行环境不允许设置开机启动"
    );
    let command = format!(
        "\"{}\" --profile {profile} --hidden",
        exe.to_str().context("程序路径编码无效")?
    );
    ensure!(
        command.encode_utf16().count() < 260,
        "程序路径过长，无法设置开机启动"
    );
    Ok((format!("Doujiao2.{profile}"), command))
}

pub(super) fn startup(root: &Path) -> Result<bool> {
    let (name, command) = entry(root)?;
    let result = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(RUN, KEY_READ)
        .and_then(|key| key.get_value::<String, _>(name));
    match result {
        Ok(value) => {
            ensure!(
                value == command,
                "当前配置已关联其他安装位置，未覆盖原启动项"
            );
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(_) => anyhow::bail!("无法读取当前用户的启动项"),
    }
}

/// Only reachable after an explicit click and confirmation. Never restored from backups.
pub(super) fn set_startup(root: &Path, enabled: bool) -> Result<bool> {
    if startup(root)? != enabled {
        let (name, command) = entry(root)?;
        let (key, _) = RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey_with_flags(RUN, KEY_SET_VALUE)
            .context("无法修改当前用户的启动项")?;
        if enabled {
            key.set_value(name, &command)?;
        } else {
            key.delete_value(name)?;
        }
    }
    let actual = startup(root)?;
    ensure!(actual == enabled, "启动项写入后未通过检查");
    Ok(actual)
}

pub(super) fn pin_dir(dir: &Path) -> Result<Vec<std::fs::File>> {
    // Only the pinned parent chain is opened; no child is created.
    crate::session::pinned_local(&dir.join("folder-check"), false)
}

pub(crate) fn show(dir: &Path) -> Result<()> {
    let _pin = pin_dir(dir)?;
    let wide = dir.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    // Resolve the pinned directory to a shell PIDL. No shell command or executable path.
    unsafe {
        ensure!(
            CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0,
            "无法初始化资源管理器"
        );
        let item = ILCreateFromPathW(wide.as_ptr());
        let opened = !item.is_null() && SHOpenFolderAndSelectItems(item, 0, null(), 0) >= 0;
        CoTaskMemFree(item.cast());
        CoUninitialize();
        ensure!(opened, "无法打开所选目录");
    }
    Ok(())
}

pub(crate) fn open_validated_url(url: &str) -> Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
    let trimmed = url.trim();
    let allowed = trimmed == "https://aka.ms/vs/17/release/vc_redist.x64.exe"
        || trimmed == "https://www.douyin.com/"
        || trimmed.starts_with("https://www.douyin.com/")
        || (trimmed.starts_with("http://127.0.0.1:") && trimmed.contains("/samba/stream?ticket="));
    ensure!(
        allowed
            && trimmed.len() <= 2048
            && !trimmed.chars().any(|c| c.is_control() || c.is_whitespace()),
        "不支持打开该外部链接"
    );
    let op = wide("open");
    let target = wide(trimmed);
    let res = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            target.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        ) as usize
    };
    ensure!(res > 32, "无法调用系统默认程序打开链接");
    Ok(())
}

pub(super) fn vault_probe(root: &Path) -> Result<String> {
    let _pin = pin_dir(root)?;
    let dir = tempfile::tempdir_in(root)?;
    let path = dir.path().join("probe");
    let marker = hex::encode(rand::random::<[u8; 24]>());
    crate::vault::save(&path, &marker)?;
    let stored = std::fs::read(&path)?;
    ensure!(
        !stored.windows(marker.len()).any(|s| s == marker.as_bytes())
            && crate::vault::load::<String>(&path)? == marker,
        "本机加密读写检查未通过"
    );
    dir.close()?;
    Ok("Windows DPAPI · 当前用户的临时样本加密和解密成功".into())
}

pub(super) fn bundles() -> Result<String> {
    let profile = crate::bridge::profile()?;
    let root = dj_native::profile_dir(&profile)?;
    let store = dj_native::Store::new(root, dj_native::public_key()?);
    let mut n = 0;
    for item in store.list()?.values().filter(|v| v.enabled) {
        store.entry(&item.current.id)?;
        n += 1;
    }
    Ok(format!("已验证 {n} 个已启用原生插件的签名和全部文件摘要"))
}

#[cfg(test)]
pub(super) fn verify_bundles(repo: &Path, key: &ed25519_dalek::VerifyingKey) -> Result<String> {
    let _pin = pin_dir(repo).context("未发现本机离线插件包")?;
    let mut ids = std::collections::HashSet::new();
    let mut count = 0;
    for (index, item) in std::fs::read_dir(repo)?.enumerate() {
        ensure!(index < 128, "离线目录文件数超限，无法完整核验");
        let path = item?.path();
        if !path
            .extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("djp"))
        {
            continue;
        }
        let _package = crate::session::pinned_local(&path, true)?;
        let _signature = crate::session::pinned_local(&path.with_extension("djp.sig"), true)?;
        let manifest = dj_catalog::inspect(&path, key).context("离线插件签名、摘要或有效期异常")?;
        ensure!(
            path.file_name()
                .is_some_and(|n| n
                    == std::ffi::OsStr::new(&format!("{}-{}.djp", manifest.id, manifest.version))),
            "插件文件名与签名清单不符"
        );
        ids.insert(manifest.id);
        count += 1;
    }
    ensure!(
        ["knowledge-base", "markdown-editor", "dev-toys"]
            .iter()
            .all(|id| ids.contains(*id)),
        "离线插件不完整"
    );
    Ok(format!(
        "离线插件 · {count} 个安装包的开发签名、有效期和内容摘要均已核对"
    ))
}
