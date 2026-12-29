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
            && a.file.len() > suffix.len()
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
        ensure!(
            self.schema == 1 && self.generation > 0,
            "主程序更新清单格式或序号无效"
        );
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
            self.notes.len() <= 2048 && self.notes.chars().all(|c| c == '\n' || !c.is_control()),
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
    let mut buf = Vec::new();
    match File::open(directory(root).join("release.v1")) {
        Ok(f) => f.take(LIMIT as u64 + 65).read_to_end(&mut buf)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        buf.len() > 64 && buf.len() <= LIMIT + 64,
        "缓存更新清单无效"
    );
    decode(&buf[64..], &buf[..64], key).map(Some)
}

pub fn store(root: &Path, data: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<HostRelease> {
    let next = decode(data, sig, key)?;
    let dir = directory(root);
    fs::create_dir_all(&dir)?;
    let _lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("release.lock"))?;
    _lock.try_lock().context("更新清单正在写入")?;
    // A corrupt cache can be recovered from a verified manifest.
    if let Some(prev) = current(root, key).unwrap_or(None) {
        prev.accepts(&next)?;
    }
    let mut f = tempfile::NamedTempFile::new_in(&dir)?;
    f.write_all(sig)?;
    f.write_all(data)?;
    f.as_file().sync_all()?;
    f.persist(dir.join("release.v1"))?;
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
            let is_file = entry.file_type().map(|t| t.is_file()).unwrap_or(false);
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            is_file && name.starts_with("unins") && name.ends_with(".exe")
        })
}

fn read_install_location() -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    // Link advapi32 directly so native/Cargo.toml stays identical to the published
    // runtime build's feature graph and preserves dj_gpui_v1.dll's exact ABI hash.
    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            subkey: *const u16,
            options: u32,
            sam: u32,
            result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *mut u32,
            kind: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }
    const HKEY_CURRENT_USER: isize = -2147483647;
    const KEY_READ: u32 = 0x20019;
    const REG_SZ: u32 = 1;
    let subkey: Vec<u16> = OsStr::new(UNINSTALL_KEY).encode_wide().chain([0]).collect();
    let value: Vec<u16> = OsStr::new("InstallLocation")
        .encode_wide()
        .chain([0])
        .collect();
    let mut hkey: isize = 0;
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
                && kind == REG_SZ
            {
                let len = (size as usize / 2).min(buf.len());
                let end = buf[..len].iter().position(|&c| c == 0).unwrap_or(len);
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
                online_zip: Artifact {
                    file: format!("Doujiao2-{version}-Online-win-x64.zip"),
                    size: 100,
                    sha256: hex.clone(),
                },
                offline_zip: Artifact {
                    file: format!("Doujiao2-{version}-win-x64.zip"),
                    size: 200,
                    sha256: hex.clone(),
                },
                online_setup: Artifact {
                    file: format!("Doujiao2-{version}-Online-win-x64-Setup.exe"),
                    size: 300,
                    sha256: hex.clone(),
                },
                offline_setup: Artifact {
                    file: format!("Doujiao2-{version}-win-x64-Setup.exe"),
                    size: 400,
                    sha256: hex,
                },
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
        let wrong_sig = key
            .sign(&[b"DOUJIAO2-PLUGIN-INDEX-v1\0", bytes.as_slice()].concat())
            .to_bytes();
        assert!(decode(&bytes, &wrong_sig, &pubkey).is_err());
        // Reject older generation and same-generation mutation.
        assert!(rel.accepts(&sample(9, "2.0.6")).is_err());
        assert!(rel.accepts(&sample(10, "2.0.6")).is_err());
        assert!(rel.accepts(&sample(10, "2.0.5")).is_ok());
        assert!(rel.accepts(&sample(11, "2.0.6")).is_ok());
        // Reject traversal filename, bare suffix, wrong extension, control char in notes.
        let mut bad = rel.clone();
        bad.artifacts.online_zip.file = "../evil.zip".into();
        assert!(bad.validate().is_err());
        let mut bad = rel.clone();
        bad.artifacts.online_zip.file = ".zip".into();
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
        // A directory named unins000.exe must not be accepted as an uninstaller.
        let fake_dir = base.join("uninstall/unins000.exe");
        fs::create_dir(&fake_dir)?;
        assert!(!is_registered_install(&base, Some(base.to_str().unwrap())));
        fs::remove_dir(&fake_dir)?;
        fs::write(&fake_dir, b"stub")?;
        assert!(is_registered_install(
            &base,
            Some(&format!("{}\\", base.display()))
        ));
        assert!(!is_registered_install(
            &base,
            Some(tmp.path().to_str().unwrap())
        ));
        assert!(!is_registered_install(&base, None));
        Ok(())
    }

    #[test]
    fn store_persists_manifest_and_selects_artifact_for_shape() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x42; 32]);
        let pubkey = key.verifying_key();
        assert!(current(tmp.path(), &pubkey)?.is_none());

        let r1 = sample(1, "2.0.5");
        let b1 = serde_json::to_vec(&r1)?;
        let s1 = sign(&b1, &key)?;
        assert_eq!(store(tmp.path(), &b1, &s1, &pubkey)?, r1);
        assert_eq!(current(tmp.path(), &pubkey)?, Some(r1.clone()));

        assert_eq!(
            r1.artifact_for(RuntimeShape {
                edition: Edition::Online,
                install: InstallKind::Setup
            }),
            Some(&r1.artifacts.online_setup)
        );
        assert_eq!(
            r1.artifact_for(RuntimeShape {
                edition: Edition::Offline,
                install: InstallKind::Setup
            }),
            Some(&r1.artifacts.offline_setup)
        );
        assert_eq!(
            r1.artifact_for(RuntimeShape {
                edition: Edition::Online,
                install: InstallKind::Portable
            }),
            Some(&r1.artifacts.online_zip)
        );
        assert_eq!(
            r1.artifact_for(RuntimeShape {
                edition: Edition::Offline,
                install: InstallKind::Portable
            }),
            Some(&r1.artifacts.offline_zip)
        );
        assert_eq!(
            r1.artifact_for(RuntimeShape {
                edition: Edition::Standalone,
                install: InstallKind::Portable
            }),
            None
        );

        let r_old = sample(1, "2.0.6");
        let b_old = serde_json::to_vec(&r_old)?;
        let s_old = sign(&b_old, &key)?;
        assert!(store(tmp.path(), &b_old, &s_old, &pubkey).is_err());

        let r2 = sample(2, "2.0.6");
        let b2 = serde_json::to_vec(&r2)?;
        let s2 = sign(&b2, &key)?;
        assert_eq!(store(tmp.path(), &b2, &s2, &pubkey)?, r2);
        assert_eq!(current(tmp.path(), &pubkey)?, Some(r2));

        // Corrupt cache fails current() but can be recovered by store().
        let cache = directory(tmp.path()).join("release.v1");
        fs::write(&cache, b"corrupt")?;
        assert!(current(tmp.path(), &pubkey).is_err());
        let r3 = sample(3, "2.0.7");
        let b3 = serde_json::to_vec(&r3)?;
        let s3 = sign(&b3, &key)?;
        assert_eq!(store(tmp.path(), &b3, &s3, &pubkey)?, r3);
        assert_eq!(current(tmp.path(), &pubkey)?, Some(r3));

        // Oversized cache is rejected by bounded read.
        fs::write(&cache, vec![0u8; LIMIT + 65])?;
        assert!(current(tmp.path(), &pubkey).is_err());
        Ok(())
    }
}
