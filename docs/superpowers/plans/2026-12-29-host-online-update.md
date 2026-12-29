# 豆角 2.0 主程序官方在线升级与界面优化 Implementation Plan

> 这是待评审的实施计划。本次只交付文档；编码、子任务派发、提交、推送和发行均按用户后续明确授权执行。

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 为豆角 2.x 主程序补齐基于官方 GitHub Releases 签名清单的在线升级能力（安装版自动进度条原位升级、便携版受管文件原位替换与自动回滚），精简移除自定义更新源 UI，并同步优化安装向导、应用设置更新页、原生更新进度窗和侧栏联动提醒。

**Architecture:** 严守 [ARCHITECTURE.md](../../../ARCHITECTURE.md) 的 ADR 001–004：清单验签与四象限形态识别放在零网络依赖的 `dj-native`；后台检查、302 CDN 白名单、断点续传下载与暂存准备复用 `plugins/runtime-service`；退出交接、同源 Win32 进度窗与受管文件原子替换由脱离目标目录运行的签名 `dj-core.exe` 执行。安装向导仅使用 Inno Setup 6.4+ 原生能力与 Python 标准库动态生成的品牌 BMP。

**Tech Stack:** Rust（`dj-native`、`dj-visual`、`dj-studio`、`dj-plugin-service`、`dj-plugin-window`）、Win32 API（`windows-sys`）、GPUI + `kit.rs`、Python 3.11+ 标准库、Inno Setup 6.4+、GitHub Actions（`gh` CLI）。

## Global Constraints

- **基线与规格**：对应设计规范 [2026-12-29-host-online-update-design.md](../specs/2026-12-29-host-online-update-design.md)，基线版本 `2.0.4`（[release-version.txt](../../../release-version.txt)）。
- **宿主轻量边界**：`native/` 保持独立 Cargo 工作区，严禁引入 HTTP、代理、ZIP 解压、GPUI、`dj-profile` 或新增第三方 crate（允许启用已有 `windows-sys` 的 `Win32_System_Registry` 特性）。
- **签名域分离**：主程序清单签名用途常量固定为 `b"DOUJIAO2-HOST-RELEASE-v1\0"`，清单上限 `65536` 字节，签名固定 `64` 字节，单个发行产物上限 `512 << 20` 字节；与插件目录（`DOUJIAO2-PLUGIN-INDEX-v1\0`）和包内清单（`DJ-PORTABLE-RELEASE-v1\0`）严格隔离。
- **源与重定向**：默认官方源 `https://github.com/newbee7955/djtoolsv2/releases`，环境变量 `DOUJIAO_HOST_SOURCE` 仅允许 HTTPS（或 `http://127.0.0.1` 回环回归），拒绝凭据/query/fragment；跳转白名单仅同源或 `release-assets.githubusercontent.com`、`objects.githubusercontent.com`、`github-releases.githubusercontent.com`。
- **窗口与交互协议**：宿主新增通知消息 `HOST_UPDATE = WM_APP + 16`（`wparam = 1/0`）；交接子命令固定为 `--apply-setup`、`--apply-portable`、`--cleanup-update`；`Setup.exe` 静默升级参数固定为 `/SILENT /SP- /NORESTART`。
- **零强杀与隔离**：所有测试仅使用临时 `APPDATA`/`LOCALAPPDATA`、随机配置名、`127.0.0.1` 回环服务和测试签名密钥；严禁强杀用户实例、操作真实配置或上传签名私钥至 GitHub。
- **UI 规范**：严格遵守 [docs/UI.md](../../UI.md)——严禁将 `accent` 直接叠在 `selected` 底色上，单卡片主按钮（`Primary`）最多 1 个，开关用 `kit::switch`，次要动作收入 `kit::row_actions`（`⋯`），四套主题对比度 ≥ 4.5∶1。
- **提交与构建**：未经用户明确授权不执行 `git commit` / `git push`；修改 `dj-services.exe` 或 `dj-core.exe` 后须通过完整发行构建验收，不得仅用 `-Plugin settings` 验证公共服务改动。

---

## File Structure Map

| 文件 | 变更 | 单一职责 |
| --- | --- | --- |
| `native/Cargo.toml` | 修改 | 为既有 `windows-sys` 增加 `Win32_System_Registry` 特性 |
| `native/src/host_release.rs` | 新增 | `HostRelease` Schema、Ed25519 验签、`generation` 防回滚、缓存读写、四象限运行形态判定 |
| `native/src/lib.rs` | 修改 | 导出 `pub mod host_release;` |
| `native/src/bin/dj-pack.rs` | 修改 | 增加 `--host-release` / `--verify-host-release` 子命令 |
| `native/src/center.rs` | 修改 | 注册 `HOST_UPDATE = WM_APP + 16` 并转发状态至侧栏 |
| `native/src/rail.rs`、`native/src/rail/draw.rs`、`native/src/rail/view.rs` | 修改 | 侧栏 `host_update` 状态、展开态 `"更新"` 胶囊、折叠态角标圆点与悬停提示 |
| `native/src/update_ui.rs` | 新增 | 主题感知 Win32 原生更新进度/阻塞/回滚结果窗（420×176 逻辑像素） |
| `native/src/updater.rs` | 新增 | 目录占用探测、安装版 `Setup.exe` 交接、便携版受管文件原子切换与自动回滚、临时目录清理 |
| `native/src/bin/dj-core.rs` | 修改 | 接入 `--apply-setup`、`--apply-portable`、`--cleanup-update` 入口 |
| `crates/studio/src/prefs.rs` | 修改 | 定义主程序更新视图模型与精简后的 `Op` 枚举 |
| `plugins/runtime-service/src/prefs/host_update.rs` | 新增 | 官方清单拉取、302 CDN 白名单、`Range` 续传、2 次短暂重试、`persist_partial`、缓存与启动检查 |
| `plugins/runtime-service/src/prefs/package.rs` | 修改 | 支持便携包暂存到同卷 `.dj-update-stage-<rand>` 与受管文件验证 |
| `plugins/runtime-service/src/prefs/platform.rs` | 修改 | 保留 `show`/`pin_dir` 并导出安装版形态与只读目录检测辅助函数 |
| `plugins/runtime-service/src/prefs/transfer.rs` | 修改 | 移除旧自定义 `feed` 拉取逻辑，保留 FFmpeg 组件下载逻辑 |
| `plugins/runtime-service/src/prefs.rs` | 修改 | 接入官方在线更新 `Op`；保留旧 `feed`/`auto_feed` 反序列化兼容与 `auto_host_update: Option<bool>` |
| `plugins/runtime-service/src/services.rs` | 修改 | 启动后台线程检查主程序更新并向已验证宿主发送 `WM_APP + 16` |
| `plugins/runtime-service/src/prefs/tests.rs` | 修改 | 更新单测，覆盖旧配置/备份兼容、精简 `feed`、回环下载与断点续传 |
| `plugins/settings/ui/prefs.rs` | 修改 | 按 `docs/UI.md` 重构「版本与更新」三卡布局，彻底移除自定义更新源 UI |
| `plugins/settings/ui/mod.rs` | 修改 | 设置导航树「系统与数据 → 版本与更新」及折叠组头显示 `accent` 圆点 |
| `tools/installer/brand.py` | 新增 | 纯标准库解码 `doujiao.ico` PNG 帧并生成 100/150/200% BMP 品牌资产 |
| `tools/installer/build.py` | 修改 | 临时目录调用 `brand.py` 生成品牌 BMP 并传入 `ISCC` |
| `tools/installer/setup.iss`、`tools/installer/zh-CN.isl` | 修改 | 多 DPI 品牌图、字号调整、手动升级跳页、`WizardSilent` 进度窗定制 |
| `tools/host_release.py` | 新增 | 本地签名生成 `release.json` + `release.sig` 并校验 4 个发行产物 |
| `tools/confirm_host_release.py`、`.github/workflows/host-release.yml` | 新增 | GitHub 草稿 Release 核验与转正流水线 |
| `tests/perf/update.py`、`tests/installer_isolated.py`、`tests/perf/installer_ui.py` | 修改 | 端到端便携原位升级/回滚、安装版 `/SILENT` 自动升级与向导 UI 验收 |
| `ARCHITECTURE.md`、`CONTRIBUTING.md`、`README.md` | 修改 | 同步 ADR 005、发布命令与用户更新说明 |

---

### Task 1: `dj-native` 主程序签名清单、运行形态识别与 `dj-pack` 签名命令

**Files:**
- Modify: `native/Cargo.toml`
- Create: `native/src/host_release.rs`
- Modify: `native/src/lib.rs`
- Modify: `native/src/bin/dj-pack.rs`

**Interfaces:**
- Consumes: `crate::release::{distribution, Distribution}`、`crate::{SigningKey, VerifyingKey, Signature}`
- Produces:
  - `pub const PURPOSE: &[u8] = b"DOUJIAO2-HOST-RELEASE-v1\0";`
  - `pub const LIMIT: usize = 65536;`
  - `pub const MAX_ARTIFACT: u64 = 512 << 20;`
  - `pub enum Edition { Online, Offline, Standalone }`
  - `pub enum InstallKind { Setup, Portable }`
  - `pub struct RuntimeShape { pub edition: Edition, pub install: InstallKind }`
  - `pub struct Artifact { pub file: String, pub size: u64, pub sha256: String }`
  - `pub struct Artifacts { pub online_zip: Artifact, pub offline_zip: Artifact, pub online_setup: Artifact, pub offline_setup: Artifact }`
  - `pub struct HostRelease { pub schema: u32, pub generation: u64, pub version: String, pub tag: String, pub runtime_version: String, pub runtime_abi: String, pub notes: String, pub artifacts: Artifacts }`
  - `impl HostRelease { pub fn validate(&self) -> Result<()>; pub fn accepts(&self, next: &Self) -> Result<()>; pub fn artifact_for(&self, shape: RuntimeShape) -> Option<&Artifact>; }`
  - `pub fn sign(bytes: &[u8], key: &SigningKey) -> Result<[u8; 64]>`
  - `pub fn decode(bytes: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<HostRelease>`
  - `pub fn directory(root: &Path) -> PathBuf`
  - `pub fn store(root: &Path, data: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<HostRelease>`
  - `pub fn current(root: &Path, key: &VerifyingKey) -> Result<Option<HostRelease>>`
  - `pub fn is_registered_install(base: &Path, registered_location: Option<&str>) -> bool`
  - `pub fn detect_shape(base: &Path, key: &VerifyingKey) -> Result<RuntimeShape>`
  - `dj-pack.exe <key> --host-release <release.json> <release.sig>`
  - `dj-pack.exe <key> --verify-host-release <release.json> <release.sig>`

- [ ] **Step 1: 为 `native/Cargo.toml` 启用 `Win32_System_Registry`**

在 `native/Cargo.toml` 的 `windows-sys` `features` 数组中追加 `"Win32_System_Registry"`，不引入任何新 crate。

- [ ] **Step 2: 编写 `native/src/host_release.rs` 单元测试与实现**

实现清单校验、域分离验签、缓存原子写入、注册表精确比对与形态判定；使用 `windows-sys` 的 `RegOpenKeyExW` + `RegQueryValueExW` 读取 `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\Doujiao2.Desktop_is1` 的 `InstallLocation`（禁止引入 `winreg`）。

```rust
//! Signed host release manifest and runtime shape detection. Zero HTTP or ZIP deps.
use super::*;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use semver::Version;
use std::os::windows::fs::MetadataExt;

pub const PURPOSE: &[u8] = b"DOUJIAO2-HOST-RELEASE-v1\0";
pub const LIMIT: usize = 65536;
pub const MAX_ARTIFACT: u64 = 512 << 20;
const UNINSTALL_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Doujiao2.Desktop_is1";
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edition {
    Online,
    Offline,
    Standalone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallKind {
    Setup,
    Portable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuntimeShape {
    pub edition: Edition,
    pub install: InstallKind,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Artifact {
    pub file: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Artifacts {
    pub online_zip: Artifact,
    pub offline_zip: Artifact,
    pub online_setup: Artifact,
    pub offline_setup: Artifact,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct HostRelease {
    pub schema: u32,
    pub generation: u64,
    pub version: String,
    pub tag: String,
    pub runtime_version: String,
    pub runtime_abi: String,
    pub notes: String,
    pub artifacts: Artifacts,
}

fn is_lower_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn check_artifact(a: &Artifact, suffix: &str) -> Result<()> {
    ensure!(
        (1..=128).contains(&a.file.len())
            && !a.file.contains("..")
            && a.file
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b))
            && a.file.to_ascii_lowercase().ends_with(suffix)
            && (1..=MAX_ARTIFACT).contains(&a.size)
            && is_lower_hex64(&a.sha256),
        "主程序发行附件元数据无效"
    );
    Ok(())
}

impl HostRelease {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.schema == 1 && self.generation > 0, "主程序更新清单格式或序号无效");
        let v = Version::parse(&self.version).context("主程序版本号无效")?;
        ensure!(v.major == 2, "仅支持豆角 2.x 主程序更新");
        ensure!(
            (1..=100).contains(&self.tag.len())
                && self.tag.as_bytes()[0].is_ascii_alphanumeric()
                && self
                    .tag
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)),
            "发行标签无效"
        );
        Version::parse(&self.runtime_version).context("共享运行时版本无效")?;
        ensure!(is_lower_hex64(&self.runtime_abi), "共享运行时 ABI 摘要无效");
        ensure!(
            self.notes.len() <= 2048
                && self.notes.chars().all(|c| c == '\n' || !c.is_control()),
            "更新说明过长或包含非法控制字符"
        );
        check_artifact(&self.artifacts.online_zip, ".zip")?;
        check_artifact(&self.artifacts.offline_zip, ".zip")?;
        check_artifact(&self.artifacts.online_setup, ".exe")?;
        check_artifact(&self.artifacts.offline_setup, ".exe")?;
        Ok(())
    }

    pub fn accepts(&self, next: &Self) -> Result<()> {
        ensure!(
            next.generation > self.generation || self == next,
            "拒绝过期或同序号内容不同的主程序更新清单"
        );
        Ok(())
    }

    pub fn artifact_for(&self, shape: RuntimeShape) -> Option<&Artifact> {
        match (shape.edition, shape.install) {
            (Edition::Online, InstallKind::Setup) => Some(&self.artifacts.online_setup),
            (Edition::Offline, InstallKind::Setup) => Some(&self.artifacts.offline_setup),
            (Edition::Online, InstallKind::Portable) => Some(&self.artifacts.online_zip),
            (Edition::Offline, InstallKind::Portable) => Some(&self.artifacts.offline_zip),
            (Edition::Standalone, _) => None,
        }
    }
}

pub fn sign(bytes: &[u8], key: &SigningKey) -> Result<[u8; 64]> {
    ensure!(bytes.len() <= LIMIT, "主程序更新清单过大");
    serde_json::from_slice::<HostRelease>(bytes)?.validate()?;
    Ok(key.sign(&[PURPOSE, bytes].concat()).to_bytes())
}

pub fn decode(bytes: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<HostRelease> {
    ensure!(
        bytes.len() <= LIMIT && sig.len() == 64,
        "主程序更新清单或签名长度无效"
    );
    key.verify_strict(&[PURPOSE, bytes].concat(), &Signature::from_slice(sig)?)
        .context("主程序更新清单签名无效")?;
    let rel: HostRelease = serde_json::from_slice(bytes)?;
    rel.validate()?;
    Ok(rel)
}

pub fn directory(root: &Path) -> PathBuf {
    root.join("native-v1").join("host-update")
}

pub fn current(root: &Path, key: &VerifyingKey) -> Result<Option<HostRelease>> {
    let dir = directory(root);
    let json_path = dir.join("release.v1.json");
    let sig_path = dir.join("release.v1.sig");
    if !json_path.try_exists()? || !sig_path.try_exists()? {
        return Ok(None);
    }
    let data = fs::read(json_path)?;
    let sig = fs::read(sig_path)?;
    Ok(Some(decode(&data, &sig, key)?))
}

pub fn store(root: &Path, data: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<HostRelease> {
    let next = decode(data, sig, key)?;
    if let Some(prev) = current(root, key)? {
        prev.accepts(&next)?;
    }
    let dir = directory(root);
    fs::create_dir_all(&dir)?;
    let write_atomic = |name: &str, bytes: &[u8]| -> Result<()> {
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(bytes)?;
        tmp.as_file().sync_all()?;
        tmp.persist(dir.join(name))?;
        Ok(())
    };
    write_atomic("release.v1.json", data)?;
    write_atomic("release.v1.sig", sig)?;
    Ok(next)
}

fn normalize_dir(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

fn is_not_reparse(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|m| m.is_dir() && (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) == 0)
        .unwrap_or(false)
}

pub fn is_registered_install(base: &Path, registered_location: Option<&str>) -> bool {
    let Some(loc) = registered_location.map(str::trim).filter(|s| !s.is_empty()) else {
        return false;
    };
    if normalize_dir(base) != normalize_dir(Path::new(loc)) {
        return false;
    }
    let uninstall = base.join("uninstall");
    if !is_not_reparse(base) || !is_not_reparse(&uninstall) {
        return false;
    }
    fs::read_dir(&uninstall)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| {
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            name.starts_with("unins") && name.ends_with(".exe")
        })
}

fn read_install_location() -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY_CURRENT_USER, KEY_READ, REG_SZ,
    };
    let subkey: Vec<u16> = OsStr::new(UNINSTALL_KEY).encode_wide().chain([0]).collect();
    let value: Vec<u16> = OsStr::new("InstallLocation").encode_wide().chain([0]).collect();
    let mut hkey = std::ptr::null_mut();
    unsafe {
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return None;
        }
        let mut kind = 0u32;
        let mut size = 0u32;
        let ok = RegQueryValueExW(
            hkey,
            value.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            std::ptr::null_mut(),
            &mut size,
        ) == 0
            && kind == REG_SZ
            && size >= 2
            && size <= 8192;
        let result = if ok {
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            if RegQueryValueExW(
                hkey,
                value.as_ptr(),
                std::ptr::null_mut(),
                &mut kind,
                buf.as_mut_ptr().cast(),
                &mut size,
            ) == 0
            {
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16(&buf[..end]).ok()
            } else {
                None
            }
        } else {
            None
        };
        RegCloseKey(hkey);
        result
    }
}

pub fn detect_shape(base: &Path, key: &VerifyingKey) -> Result<RuntimeShape> {
    let edition = match distribution(base, key)? {
        Distribution::Online => Edition::Online,
        Distribution::Offline(_) => Edition::Offline,
        Distribution::Standalone => Edition::Standalone,
    };
    let install = if is_registered_install(base, read_install_location().as_deref()) {
        InstallKind::Setup
    } else {
        InstallKind::Portable
    };
    Ok(RuntimeShape { edition, install })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(generation: u64, version: &str) -> HostRelease {
        let hex = "a".repeat(64);
        HostRelease {
            schema: 1,
            generation,
            version: version.into(),
            tag: format!("v{version}"),
            runtime_version: "2.2.2".into(),
            runtime_abi: hex.clone(),
            notes: "测试更新说明\n修复若干问题".into(),
            artifacts: Artifacts {
                online_zip: Artifact { file: format!("Doujiao2-{version}-Online-win-x64.zip"), size: 100, sha256: hex.clone() },
                offline_zip: Artifact { file: format!("Doujiao2-{version}-win-x64.zip"), size: 200, sha256: hex.clone() },
                online_setup: Artifact { file: format!("Doujiao2-{version}-Online-win-x64-Setup.exe"), size: 300, sha256: hex.clone() },
                offline_setup: Artifact { file: format!("Doujiao2-{version}-win-x64-Setup.exe"), size: 400, sha256: hex },
            },
        }
    }

    #[test]
    fn domain_separation_validation_and_rollback_protection() -> Result<()> {
        let key = SigningKey::from_bytes(&[0x42; 32]);
        let pubkey = key.verifying_key();
        let rel = sample(10, "2.0.5");
        let bytes = serde_json::to_vec(&rel)?;
        let sig = sign(&bytes, &key)?;
        assert_eq!(decode(&bytes, &sig, &pubkey)?, rel);
        // Reject signature signed under a different purpose tag.
        let wrong_sig = key.sign(&[b"DOUJIAO2-PLUGIN-INDEX-v1\0", bytes.as_slice()].concat()).to_bytes();
        assert!(decode(&bytes, &wrong_sig, &pubkey).is_err());
        // Reject older generation and same-generation mutation.
        assert!(rel.accepts(&sample(9, "2.0.6")).is_err());
        assert!(rel.accepts(&sample(10, "2.0.6")).is_err());
        assert!(rel.accepts(&sample(10, "2.0.5")).is_ok());
        assert!(rel.accepts(&sample(11, "2.0.6")).is_ok());
        // Reject traversal filename, wrong extension, control char in notes.
        let mut bad = rel.clone();
        bad.artifacts.online_zip.file = "../evil.zip".into();
        assert!(bad.validate().is_err());
        let mut bad = rel.clone();
        bad.artifacts.online_setup.file = "evil.zip".into();
        assert!(bad.validate().is_err());
        let mut bad = rel;
        bad.notes = "line1\x07bad".into();
        assert!(bad.validate().is_err());
        Ok(())
    }

    #[test]
    fn registered_install_requires_exact_dir_and_uninstaller() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let base = tmp.path().join("app");
        fs::create_dir_all(base.join("uninstall"))?;
        assert!(!is_registered_install(&base, Some(base.to_str().unwrap())));
        fs::write(base.join("uninstall/unins000.exe"), b"stub")?;
        assert!(is_registered_install(&base, Some(&format!("{}\\", base.display()))));
        assert!(!is_registered_install(&base, Some(tmp.path().to_str().unwrap())));
        assert!(!is_registered_install(&base, None));
        Ok(())
    }
}
```

- [ ] **Step 3: 在 `native/src/lib.rs` 导出 `pub mod host_release;` 并在 `native/src/bin/dj-pack.rs` 增加签名/校验子命令**

在 `native/src/bin/dj-pack.rs` 的 `--runtime` 分支前增加：

```rust
    if args[1].as_os_str() == "--host-release" {
        let bytes = fs::read(&args[2])?;
        fs::write(&args[3], dj_native::host_release::sign(&bytes, &key)?)?;
        return Ok(());
    }
    if args[1].as_os_str() == "--verify-host-release" {
        dj_native::host_release::decode(
            &fs::read(&args[2])?,
            &fs::read(&args[3])?,
            &key.verifying_key(),
        )?;
        return Ok(());
    }
```

- [ ] **Step 4: 运行单元测试验证通过**

Run: `cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host host_release`
Expected: `test result: ok. 2 passed; 0 failed`（若本地未设 `DJ_VERIFY_KEY`，先按 `CONTRIBUTING.md` 设置测试公钥环境变量）。

- [ ] **Step 5: 检查边界与暂存状态**

Run: `./tests/native-split.ps1`
Expected: PASS（`native/` 无 HTTP/ZIP/GPUI/`dj-profile` 依赖泄漏）。

---

### Task 2: 宿主轻量更新消息 `WM_APP + 16` 与侧栏无冲突提醒

**Files:**
- Modify: `native/src/center.rs`
- Modify: `native/src/rail.rs`
- Modify: `native/src/rail/draw.rs`
- Modify: `native/src/rail/view.rs`

**Interfaces:**
- Consumes: `dj_native::SETTINGS`、`dj_visual::Tokens`
- Produces:
  - `const HOST_UPDATE: u32 = WM_APP + 16;`（`native/src/center.rs`）
  - `pub(super) fn set_host_update(available: bool)`（`native/src/rail.rs`）
  - `State.host_update: bool` 与 `View.host_update: bool`（供 `draw.rs` 渲染与单测）

- [ ] **Step 1: 在 `native/src/rail/view.rs` 新增胶囊/圆点几何计算与单测**

在 `View` 上新增 `pub host_update: bool` 与辅助函数，避免展开态 `"更新"` 胶囊与 `Status::Open` 右侧圆点重叠：

```rust
pub fn update_badge_rect(&self, row_y: i32, row_h: i32, open_dot: bool) -> Option<RECT> {
    if self.popup || !self.host_update || self.compact {
        return None;
    }
    let right = self.width - self.u(if open_dot { 36 } else { 18 });
    let cy = row_y + row_h / 2;
    let half_h = self.u(10);
    Some(RECT {
        left: right - self.u(36),
        top: cy - half_h,
        right,
        bottom: cy + half_h,
    })
}
```

补充单元测试校验 `96 / 120 / 144 / 192` DPI 下 `update_badge_rect` 与 `Status::Open` 圆点（`width - u(24)`）不重叠、折叠态返回 `None`、悬停提示包含 `发现主程序新版本`。

- [ ] **Step 2: 在 `native/src/rail.rs` 增加 `set_host_update` 并更新悬停提示**

在 `State` 中增加 `host_update: bool`，同步到 `self.bar.host_update`，实现：

```rust
pub(super) fn set_host_update(available: bool) {
    let hwnd = change(|s| {
        if s.bar.host_update == available {
            return null_mut();
        }
        s.bar.host_update = available;
        s.bar.hwnd
    });
    if !hwnd.is_null() {
        unsafe {
            InvalidateRect(hwnd, null(), 0);
        }
    }
}
```

在悬停提示组装处：若目标为 `item.id == dj_native::SETTINGS && v.host_update`，在文案末尾追加 `" · 发现主程序新版本"`。

- [ ] **Step 3: 在 `native/src/rail/draw.rs` 绘制展开态 `"更新"` 胶囊与折叠态图标角标**

在绘制 `item.status` 后，当 `!v.popup && item.id == dj_native::SETTINGS && v.host_update`：
- 展开态（`!v.compact`）：调用 `v.update_badge_rect(y, line.h, matches!(item.status, Status::Open))`，先画 `t.accent` 边框圆角矩形，内缩 `1px` 填充 `t.selected`，居中绘制 `t.on_selected` 字色的小号 `"更新"`（字号 `u(t.font_size - 3)`）。
- 折叠态（`v.compact`）：在图标右上角 `(u(28) + u(8), cy - u(8))` 先画半径 `u(5)` 的 `base` 描边底圆，再画半径 `u(3.5)` 的 `t.accent` 实心圆点。

- [ ] **Step 4: 在 `native/src/center.rs` 接收 `HOST_UPDATE = WM_APP + 16`**

在 `const APPEARANCE: u32 = WM_APP + 12;` 下方增加 `const HOST_UPDATE: u32 = WM_APP + 16;`，并在 `dispatch` 中处理：

```rust
HOST_UPDATE => rail::set_host_update(msg.wParam != 0),
```

- [ ] **Step 5: 运行单元测试与边界检查**

Run: `cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host rail; ./tests/native-split.ps1`
Expected: PASS。

---

### Task 3: 同源 Win32 原生更新进度窗与原子交接（`--apply-setup` / `--apply-portable` / `--cleanup-update`）

**Files:**
- Create: `native/src/update_ui.rs`
- Create: `native/src/updater.rs`
- Modify: `native/src/bin/dj-core.rs`

**Interfaces:**
- Consumes: `dj_native::host_release`, `dj_native::release_file`, `dj_visual::load` / `Tokens`, `center::request_exit`
- Produces:
  - `update_ui::ProgressWindow`：`open(profile_root: &Path, title: &str) -> Self`、`set_stage(&self, text: &str, percent: Option<u8>)`、`prompt_retry(&self, title: &str, detail: &str, retry_label: &str) -> bool`、`show_error(&self, title: &str, detail: &str, primary_label: &str)`、`hide(&self)`
  - `updater::apply_setup(setup: &Path, expected_sha256: &str, app_dir: &Path, profile: &str) -> Result<()>`
  - `updater::apply_portable(stage_dir: &Path, target_dir: &Path, profile: &str) -> Result<()>`
  - `updater::cleanup(dirs: &[PathBuf])`
  - 可独立单测的纯文件切换函数：`updater::swap_managed_files(stage_dir: &Path, target_dir: &Path, rollback_dir: &Path, key: &VerifyingKey, on_progress: impl FnMut(usize, usize)) -> Result<()>`

- [ ] **Step 1: 在 `native/src/updater.rs` 先写受管文件原子切换与回滚单测**

覆盖 4 个场景：
1. 正常切换：旧受管文件移入 `rollback_dir`、新受管文件全部移入 `target_dir`（`SHA256SUMS.txt` 与 `.sig` 最后移入）、非受管用户文件 `user-notes.txt` 完好保留、变空的旧 `runtime/2.2.1` 目录被移除。
2. 中途失败自动回滚：在模拟回调或只读目标触发失败后，已移入的新文件被移除、已移出的旧文件全部按原相对路径恢复、旧 `SHA256SUMS.sig` 验签通过。
3. 拒绝非法目标：指向 `Doujiao2/profiles/*`、含目录联接/符号链接或属于注册安装版目录时直接返回 `Err`。
4. 占用探测：`probe_locks(dir)` 在某个 `dj-core.exe` / `dj-services.exe` 被独占读打开（`share_mode(1)`）时准确返回占用列表。

- [ ] **Step 2: 实现 `native/src/update_ui.rs`**

使用 Win32 GDI + `CreateWindowExW` 创建 `420 × 176` 逻辑像素（DPI 适配、居中于主显示器工作区）的无边框/细边框对话窗：
- 从 `dj_visual::load(&profile_dir)` 读取主题色（损坏回退浅色默认主题）；
- 顶部显示豆角图标（`LoadImageW` 图标资源）与标题（如 `正在更新 豆角 2.0`）；
- 中部显示当前阶段说明文案（`Microsoft YaHei UI`，`DT_WORDBREAK`）；
- 底部绘制 `t.border_subtle()` 底槽与 `t.accent` 圆角进度条（`None` 时走温和定时跑马灯，仅局部 `InvalidateRect` 进度条区域；`Some(pct)` 绘制确定性比例）；
- 右下角按钮在等待/阻塞/失败态下动态切换为「取消升级」或「重试 / 取消升级」或「重启旧版本」。

- [ ] **Step 3: 实现 `native/src/updater.rs`**

按设计规范 5.1–5.3 实现：
- `wait_manager_exit(profile: &str, ui: &ProgressWindow) -> Result<bool>`：调用 `center::request_exit`，每 100ms 检查 `IsWindow`，最多 120s，响应用户点击「取消升级」立即返回 `Ok(false)`。
- `wait_locks_clear(target_dir: &Path, ui: &ProgressWindow) -> Result<bool>`：探测 `dj-core.exe`、`dj-services.exe` 与 `runtime/*/{dj-ui.exe,dj_gpui_v1.dll}` 写权限（`OpenOptions::new().write(true).share_mode(7)`）；若被其他 `--profile` 实例占用，调用 `ui.prompt_retry(...)` 等待用户退出其他实例后重试或取消，绝不强杀。
- `apply_setup(...)`：等待退出与释放锁 → 以只读共享句柄重算 `setup` 文件 SHA-256 核对 `expected_sha256` → `ui.hide()` → 以 `Command::new(setup).args(["/SILENT", "/SP-", "/NORESTART"]).status()` 运行 Inno Setup 自动进度条 → 退出码为 `0` 时拉起 `<app_dir>\dj-core.exe --profile <profile> --cleanup-update <handover_dir>`；非零则保留安装包、提示原因并尝试重启原 `<app_dir>\dj-core.exe --profile <profile>`。
- `apply_portable(...)`：等待退出与释放锁 → 调用 `swap_managed_files` → 校验新目录 `dj-core.exe`、`dj-services.exe` 签名 → 拉起 `<target_dir>\dj-core.exe --profile <profile> --cleanup-update <stage_dir> <rollback_dir>`；任一步失败则自动逆向回滚、核验旧签名并拉起旧版本且弹出中文错误窗。
- `cleanup(dirs)`：仅允许删除 basename 以 `.dj-update-stage-`、`.dj-rollback-` 开头或精确等于 `handover`（且父目录为 `host-update`）的目录；最多退避重试 20 次（每次 150ms）等待辅助进程退出。

- [ ] **Step 4: 在 `native/src/bin/dj-core.rs` 接入三个子命令**

在命令分派 `match op.as_str()` 中新增 `"--apply-setup"`、`"--apply-portable"` 和 `"--cleanup-update"`（`--cleanup-update` 先调用 `updater::cleanup` 后照常进入 `manager(...)`）。

- [ ] **Step 5: 运行单元测试与边界检查**

Run: `cargo test --manifest-path native/Cargo.toml --locked --target-dir target/host updater; ./tests/native-split.ps1`
Expected: PASS。

---

### Task 4: `plugins/runtime-service` 官方在线更新引擎、后台检查通知与旧配置兼容

**Files:**
- Create: `plugins/runtime-service/src/prefs/host_update.rs`
- Modify: `crates/studio/src/prefs.rs`
- Modify: `plugins/runtime-service/src/prefs.rs`
- Modify: `plugins/runtime-service/src/prefs/package.rs`
- Modify: `plugins/runtime-service/src/prefs/transfer.rs`
- Modify: `plugins/runtime-service/src/prefs/platform.rs`
- Modify: `plugins/runtime-service/src/services.rs`
- Modify: `plugins/runtime-service/src/prefs/tests.rs`

**Interfaces:**
- Consumes: `dj_native::host_release::*`, `crate::net::download_agent`, `crate::progress::{check, report_progress}`
- Produces:
  - `dj_studio::prefs::{HostEdition, HostInstallKind, HostUpdateView, Op, View}`：
    - `Op::CheckHostUpdate`、`Op::DownloadHostUpdate`、`Op::ApplyHostUpdate`、`Op::DiscardHostUpdate`、`Op::AutoHostUpdate(bool)`（移除 `Op::Feed`、`Op::CheckFeed`、`Op::AutoFeed`、`Op::Download`）
    - `View` 新增 `edition: HostEdition`, `install_kind: HostInstallKind`, `auto_host_update: bool`, `host_update: Option<HostUpdateView>`, `host_update_report: Option<Report>`
  - `prefs::check_host_on_start(root: &Path, host: &Path, manager_pid: u32, class: &[u16]) -> Result<()>`

- [ ] **Step 1: 更新 `crates/studio/src/prefs.rs` 协议类型**

定义 `HostEdition`（`Online`/`Offline`/`Standalone`）、`HostInstallKind`（`Setup`/`Portable`）与 `HostUpdateView`（`version`、`tag`、`notes`、`file`、`size`、`sha256`、`partial_bytes`、`runtime_abi_changed`、`ready`、`cached_path`），并替换 `Op` 中已精简的自定义 `feed` 操作。

- [ ] **Step 2: 编写 `plugins/runtime-service/src/prefs/host_update.rs`**

复用 [download.rs](../../../plugins/runtime-service/src/bin/services/download.rs) 已验证的逻辑实现：
- `OFFICIAL = "https://github.com/newbee7955/djtoolsv2/releases"`，`origin()` 读取 `DOUJIAO_HOST_SOURCE` 并限制仅 HTTPS 或 `http://127.0.0.1`；
- `redirect()` 白名单放行同源与 GitHub 三个官方附件域名（最多 6 跳，无凭据）；
- `fetch_manifest(root, proxy, allow_http)` 拉取 `latest/download/release.json` 和 `release.sig`，调用 `dj_native::host_release::store` 验签并防降级落盘；
- `download_artifact(root, rel, artifact, proxy, allow_http)` 支持 `<sha256>.part` 断点续传、2 次短暂网络错误退避重试、Windows 锁冲突 `persist_partial` 退避、`crate::progress::report_progress`（0–80% 下载、80–99% 校验/解压）及取消检查；校验完成后重命名保存 `<file>` 并删除 `.part`；
- `launch_apply(root, host, shape, rel, artifact)`：
  - **安装版**：将当前已验签 `dj-core.exe` 复制到 `profile/native-v1/host-update/handover/dj-core.exe`，核验 `Setup.exe` 大小与 `sha256` 后拉起 `handover/dj-core.exe --profile <profile> --apply-setup <setup> <sha256> <app_dir>`；若检测当前宿主版本低于支持交接参数的版本，则返回明确提示并允许用户直接启动已校验 `Setup.exe`。
  - **便携版**：检查目标目录非链接、可写（不可写时返回明确错误指引）；同卷创建 `.dj-update-stage-<rand>`，调用 `package::stage_into(file, stage_dir)` 用同一 ZIP 文件句柄完成全部校验并解压，再拉起暂存目录新版 `dj-core.exe --profile <profile> --apply-portable <target_dir>`。
- `notify_host(manager_pid, class, available)`：核对窗口进程 PID 等于 `manager_pid` 后调用 `PostMessageW(target, WM_APP + 16, usize::from(available), 0)`。

- [ ] **Step 3: 修改 `plugins/runtime-service/src/prefs.rs`、`package.rs`、`transfer.rs`、`services.rs`**

- `Settings` 保留 `#[serde(default, skip_serializing)] feed: String` 与 `#[serde(default, skip_serializing)] auto_feed: bool`（兼容旧 `preferences.dat` 的 `deny_unknown_fields`），新增 `#[serde(default)] auto_host_update: Option<bool>`。
- `effective_auto_host_update(cfg, edition)`：`cfg.auto_host_update.unwrap_or(matches!(edition, Edition::Online))`。
- `Service::select_backup` 与 `decoded` 兼容 2.0.4 备份文件，忽略旧 `feed`，且绝不从备份继承 `auto_host_update = Some(true)`。
- `services.rs` 将启动线程改为调用 `crate::prefs::check_host_on_start(&updates, &host_copy, manager_pid, &class_copy)`；用户主动检查更新确认最新/完成时也通过同一消息通道更新圆点状态。
- `transfer.rs` 删掉 `feed`、`manifest`、`check`、`download` 等旧自定义更新源函数，保留 `official_component` 与 `component`（FFmpeg）。

- [ ] **Step 4: 更新 `plugins/runtime-service/src/prefs/tests.rs` 并运行单测**

补充并验证：
1. 旧 `preferences.dat`（含非空 `feed`、`auto_feed: true`）仍能反序列化且导出/保存后不再写出 `feed`；
2. 旧 `.dj2backup` 恢复不提升 `auto_host_update`；
3. 本地 `127.0.0.1` 回环 HTTP 测试覆盖：清单拉取与验签、302 跳转白名单拒绝非白名单域名、断点续传 `Range: bytes=N-` 校验、篡改摘要拒收且清理损坏分片。

Run: `cargo test --locked -p dj-plugin-service --no-default-features --features settings`
Expected: PASS。

---

### Task 5: 应用设置「版本与更新」页 UI 重构与导航树圆点联动

**Files:**
- Modify: `plugins/settings/ui/prefs.rs`
- Modify: `plugins/settings/ui/mod.rs`

**Interfaces:**
- Consumes: `dj_studio::prefs::{HostEdition, HostInstallKind, HostUpdateView, Op, View}`、`runtime/ui/src/kit.rs` 组件库
- Produces: 三卡重构后的「版本与更新」页面与设置导航树更新圆点。

- [ ] **Step 1: 重构 `plugins/settings/ui/prefs.rs`**

1. 从 `Panel` 移除 `feed: Entity<InputState>` 与 `pending_update: Option<String>`，增加 `show_checksum: bool` 与 `offline_expanded: bool`。
2. 替换旧 `result()` 函数（禁止 `accent` 叠在 `selected` 上），统一改为 `kit::banner(BadgeTone::Success | BadgeTone::Danger | BadgeTone::Warning, ...)`。
3. 使用 `kit::page_container(780.)` 组织三张卡片：
   - **主卡片「版本与在线更新」**：头部图标 + `豆角 v{host_version}` + 形态徽章（`BadgeTone::Neutral`）+ 状态徽章；右侧严格 1 个 `Primary` 按钮按状态流转（`检查更新` / `下载更新` / `继续下载` / `立即升级并重启`），下载中变为次级 `取消下载`；`kit::row_actions`（`⋯`）收纳「重新检查」「打开缓存目录」「丢弃缓存」。中部按状态渲染 `surface_subtle` 更新摘要卡（含可折叠 SHA-256 与可选 `BadgeTone::Warning` `runtimeAbi` 提醒）、`kit::progress_bar(percent)` 分阶段进度区、或 `BadgeTone::Danger` 错误横幅（含「重试」「前往网络与代理」）。底部用 `kit::card_divider()` + `kit::setting_row` + `kit::switch` 放「启动时自动检查更新」。
   - **第二张卡「启动与系统」**：用 `kit::setting_row` + `kit::switch` 重写「开机静默启动」，受阻时用 `kit::banner(BadgeTone::Warning, ...)`。
   - **第三张卡「离线便携包更新」**：默认折叠，展开后使用 `kit::status_row` + `kit::row_actions`（`⋯`），安装版下禁用 ZIP 安装按钮并说明改用在线更新或新版 `Setup.exe`。
4. 彻底删除 `online_source` 方法与所有自定义更新源按钮文案。

- [ ] **Step 2: 在 `plugins/settings/ui/mod.rs` 添加导航树更新圆点**

在 `settings_navigation` 中：
- 判定 `let has_update = self.desk.prefs.host_update.is_some();`
- 展开态的 `Other(Part::Updates)` 子项右侧绘制 `7px` `t.accent` 实心圆点（`rounded_full()`）；
- 若第 3 组「系统与数据」处于收起状态且 `has_update`，在组头图标旁显示同源 `t.accent` 圆点。

- [ ] **Step 3: 运行 UI 规范检查与设置插件构建验证**

Run: `python -B tests/ui-contract.py; ./build.ps1 -Plugin settings -SkipTests`
Expected: PASS（无 `accent`-on-`selected` 违规，编译无警告/错误）。

---

### Task 6: 安装向导品牌资产、流程分级与 `/SILENT` 进度条美化

**Files:**
- Create: `tools/installer/brand.py`
- Modify: `tools/installer/build.py`
- Modify: `tools/installer/setup.iss`
- Modify: `tools/installer/zh-CN.isl`
- Modify: `tests/installer_isolated.py`
- Modify: `tests/perf/installer_ui.py`

**Interfaces:**
- Produces: `tools/installer/brand.py::generate(icon_path: Path, out_dir: Path, label: str = "豆角 2.0") -> dict[str, str]`（返回 `wizard-side-{100,150,200}.bmp` 与 `wizard-small-{100,150,200}.bmp` 路径列表）。

- [ ] **Step 1: 编写 `tools/installer/brand.py`（纯 Python 标准库）**

仅用 `struct`、`zlib`、`pathlib`：解析 `native/resources/doujiao.ico` 目录项，提取最大的 PNG 帧（`256×256` RGBA，支持 PNG filter 0..4 与双线性缩放），合成到豆角绿 `#147855` → `#0F5E43` 纵向柔和渐变侧图与 `#F3F7F5` 顶标底板，输出标准 24 位无压缩 BMP：
- `wizard-side-{100,150,200}.bmp`：`164×314`、`246×471`、`328×628`；
- `wizard-small-{100,150,200}.bmp`：`55×58`、`83×87`、`110×116`。

- [ ] **Step 2: 接入 `tools/installer/build.py` 与 `tests/installer_isolated.py`**

在 `build.py` 的 `with tempfile.TemporaryDirectory(...)` 内调用 `brand.generate(ROOT / "native/resources/doujiao.ico", work)`，在 `tests/installer_isolated.py` 的复制清单中加上 `SOURCE / "tools/installer/brand.py"`。

- [ ] **Step 3: 更新 `tools/installer/setup.iss` 与 `tools/installer/zh-CN.isl`**

在 `setup.iss` 的 `[Setup]` 中配置：
```ini
WizardImageFile=wizard-side-100.bmp,wizard-side-150.bmp,wizard-side-200.bmp
WizardSmallImageFile=wizard-small-100.bmp,wizard-small-150.bmp,wizard-small-200.bmp
WizardImageStretch=yes
WizardSizePercent=112,110
```
在 `[Code]` 增加升级识别与静默窗标题定制：
```pascal
function IsUpgrade(): Boolean;
begin
  Result := GetPreviousData('InstalledDirectory', '') <> '';
end;

function ShouldSkipPage(PageID: Integer): Boolean;
begin
  Result := IsUpgrade() and ((PageID = wpSelectDir) or (PageID = wpSelectTasks));
end;

procedure InitializeWizard();
begin
  if WizardSilent() then begin
    WizardForm.Caption := '正在更新 {#ProductName}';
    WizardForm.PageNameLabel.Caption := '正在更新 {#ProductName} {#ReleaseLabel}';
    WizardForm.PageDescriptionLabel.Caption := '正在替换程序文件并保留你的配置与数据，请稍候…';
  end;
end;
```
在 `CurPageChanged` 中，当 `CurPageID = wpReady` 且 `IsUpgrade()` 时，将按钮文案改为 `'升级(&I)'` 并明确展示旧目录与数据保留说明。
在 `zh-CN.isl` 将 `DialogFontSize` 调为 `10`、`WelcomeFontSize` 调为 `13`。

- [ ] **Step 4: 验证 `brand.py` 产物与更新 `tests/perf/installer_ui.py`**

验证 6 张 BMP 的文件头 `b"BM"` 与精确像素宽高；扩展 `installer_ui.py` 支持 `--upgrade-from` 参数校验升级场景自动跳过 `wpSelectDir`/`wpSelectTasks` 并截图留存。

Run: `py -3 -c "from pathlib import Path; import struct, tempfile, sys; sys.path.insert(0,'tools/installer'); import brand; d=Path(tempfile.mkdtemp()); brand.generate(Path('native/resources/doujiao.ico'), d); print([(p.name, struct.unpack_from('<ii', p.read_bytes(), 18)) for p in sorted(d.glob('*.bmp'))])"`
Expected: 6 个 BMP 尺寸分别为 `(164, 314)`、`(246, 471)`、`(328, 628)`、`(55, 58)`、`(83, 87)`、`(110, 116)`。

---

### Task 7: 主程序签名发布脚本与 GitHub Draft Release 审核工作流

**Files:**
- Create: `tools/host_release.py`
- Create: `tools/confirm_host_release.py`
- Create: `.github/workflows/host-release.yml`

**Interfaces:**
- Consumes: `dj-pack.exe --host-release / --verify-host-release`、`build.ps1 -Online -Installer` 产出的 4 个发行包。
- Produces: `host-releases/<tag>/{release.json, release.sig}` 及控制台 `Release confirmation <sha256>`。

- [ ] **Step 1: 编写 `tools/host_release.py`**

对称复刻 [tools/plugin_release.py](../../../tools/plugin_release.py)：
- 参数：`--dist`、`--tag`、`--notes`（纯文本文件）、`--previous`（可选）、`--generation`（默认 Unix 时间戳）、`--pack`、`--key`、`--output`；
- 校验 4 个文件均存在且版本等于 `release-version.txt`，验签两份 ZIP 的 `SHA256SUMS.sig`，提取并校验两份 ZIP 的 `runtimeVersion` 与 `runtimeAbi`（`dj_gpui_v1.dll` SHA-256）一致；
- 若传入 `--previous`，校验 `generation` 严格递增且 `version` 高于旧版；
- 调用 `dj-pack.exe <key> --host-release release.json release.sig` 与 `--verify-host-release`，打印 `Release confirmation <sha256(release.json + release.sig)>`。

- [ ] **Step 2: 编写 `tools/confirm_host_release.py` 与 `.github/workflows/host-release.yml`**

对称复刻 [tools/confirm_plugins.py](../../../tools/confirm_plugins.py) 与 [plugin-release.yml](../../../.github/workflows/plugin-release.yml)：
- 目标仓库 `newbee7955/djtoolsv2`；
- 校验草稿 Release 的 6 个附件集合（`release.json`、`release.sig` + 4 个安装包）、确认摘要与 `previous` 最新标签递增关系后执行 `gh release edit <tag> --draft=false --latest`；
- 无需向 GitHub 提供签名私钥。

- [ ] **Step 3: 离线检查脚本语法与异常拒绝路径**

Run: `ruff check --no-cache tools/host_release.py tools/confirm_host_release.py tools/installer/brand.py`
Expected: 无 lint 错误。另用临时目录验证缺少附件、篡改字节、确认摘要不符与旧序号均抛出 `ValueError`。

---

### Task 8: 端到端回归测试与规范/用户文档同步

**Files:**
- Modify: `tests/perf/update.py`
- Modify: `tests/installer_isolated.py`
- Modify: `ARCHITECTURE.md`（追加 **ADR 005** 与 `WM_APP + 16`）
- Modify: `CONTRIBUTING.md`（补充主程序发布命令与验证矩阵条目）
- Modify: `README.md`（更新安装版/便携版在线升级说明，移除自定义更新源描述）

- [ ] **Step 1: 扩展 `tests/perf/update.py` 覆盖便携版原位升级与回滚**

使用 `127.0.0.1` 回环 HTTP 服务模拟 `release.json`、`release.sig` 与 302 跳转下载，依次验证：
1. 在线版启动检查收到 `WM_APP + 16`（`1`），篡改清单/摘要被拒绝；
2. 中断后再次下载触发 `Range` 续传并成功完成；
3. 原位替换后程序路径与注册表自启命令保持不变，目录内非受管用户文件保留；
4. 模拟替换中途失败时自动回滚并恢复旧版可用；
5. 未保存窗口拒绝退出时升级安全中止。

- [ ] **Step 2: 扩展 `tests/installer_isolated.py` 覆盖安装版 `/SILENT` 自动升级与非 default `--profile` 重启**

在隔离卸载标识与随机 `--profile` 下验证：旧安装版通过 `handover/dj-core.exe --apply-setup` 退出 → SHA-256 复核 → `/SILENT /SP- /NORESTART` 原位升级 → 保留原目录、快捷方式、卸载登记与旧包清理 → 以原 `--profile` 重启成功。

- [ ] **Step 3: 执行完整发行构建与界面/边界回归**

按 `AGENTS.md` 区分已验证与未覆盖的物理环境（如多显示器高 DPI、真实 GitHub 公网下载、Windows 代码签名）：
- `./build.ps1 -Online -Installer -OutputDirectory build/verify-host-update`
- `python -B tests/ui-contract.py`
- `./tests/native-split.ps1`
- `python -B tests/perf/views15.py <新解压 dj-core.exe> build/screens-update`
- `python -B tests/perf/installer_ui.py <Setup.exe> build/screens-wizard`
- `python -B tests/perf/update.py <新解压 dj-core.exe> ./target/host/release/dj-pack.exe ./build/local.key`
- `python -B tests/installer_isolated.py <newZip> --sha256 <newSha> --previous <oldZip> --previous-sha256 <oldSha>`

- [ ] **Step 4: 同步 `ARCHITECTURE.md`、`CONTRIBUTING.md`、`README.md` 与验收记录**

将 ADR 005、主程序发布命令、`WM_APP + 16` 与用户向升级说明同步落盘，保持历史验收记录不变。

---

## Self-Review Check

- **Spec Coverage**：官方签名清单与域分离（Task 1/4）、四象限形态识别（Task 1）、`WM_APP + 16` 与侧栏无冲突 `"更新"` 胶囊/折叠圆点（Task 2）、原生 Win32 进度窗与安装版/便携版交接及原子回滚（Task 3）、精简自定义 `feed` + 旧配置兼容（Task 4/5）、应用设置三卡重构与导航树圆点（Task 5）、安装向导多 DPI 品牌 BMP/跳页/`/SILENT` 样式（Task 6）、本地签名脚本与草稿转正工作流（Task 7）、端到端回归与文档同步（Task 8）。无遗漏。
- **Placeholders**：零 `TBD`/`TODO`/`FIXME`。
- **Type Consistency**：`HostRelease`、`RuntimeShape`、`Edition`、`InstallKind`、`WM_APP + 16`、`DOUJIAO2-HOST-RELEASE-v1\0`、`DOUJIAO_HOST_SOURCE`、`--apply-setup`、`--apply-portable`、`--cleanup-update`、`--host-release`、`--verify-host-release` 在规范与 Task 1–8 间完全一致。
