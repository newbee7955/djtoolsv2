//! Detached signature of the complete portable release. The manager validates
//! the sidecar before launch; the updater checks every member before switching.
use super::*;
use std::os::windows::fs::OpenOptionsExt;
const PURPOSE: &[u8] = b"DJ-PORTABLE-RELEASE-v1\0";
pub fn sign_release(sums: &Path, sig: &Path, key: &SigningKey) -> Result<()> {
    fs::write(
        sig,
        key.sign(&[PURPOSE, &fs::read(sums)?].concat()).to_bytes(),
    )?;
    Ok(())
}
pub fn verify_release(sums: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<()> {
    ensure!(
        sums.len() <= 65536 && sig.len() == 64,
        "发行清单或签名大小无效"
    );
    key.verify_strict(&[PURPOSE, sums].concat(), &Signature::from_slice(sig)?)
        .context("发行签名不匹配，请使用相同发布者的完整安装包")
}
fn signed_files(base: &Path, key: &VerifyingKey) -> Result<BTreeMap<String, String>> {
    let mut sums = Vec::new();
    File::open(base.join("SHA256SUMS.txt"))?
        .take(65537)
        .read_to_end(&mut sums)?;
    let mut sig = Vec::new();
    File::open(base.join("SHA256SUMS.sig"))?
        .take(65)
        .read_to_end(&mut sig)?;
    verify_release(&sums, &sig, key)?;
    let mut files = BTreeMap::new();
    for line in std::str::from_utf8(&sums)?.lines() {
        let (hash, name) = line.split_once("  ").context("发行清单格式无效")?;
        ensure!(
            hash.len() == 64
                && hash.bytes().all(|b| b.is_ascii_hexdigit())
                && !name.is_empty()
                && files.insert(name.to_owned(), hash.to_owned()).is_none(),
            "发行清单含无效或重复文件"
        );
    }
    Ok(files)
}

pub enum Distribution {
    Standalone,
    Offline(BTreeSet<String>),
    Online,
}

pub fn distribution(base: &Path, key: &VerifyingKey) -> Result<Distribution> {
    // Bare hosts are used for local tests. Never interpret a partial release
    // or an unsigned catalog as a standalone build.
    if !base.join("SHA256SUMS.txt").try_exists()? && !base.join("SHA256SUMS.sig").try_exists()? {
        ensure!(
            !base.join("plugins.json").try_exists()?
                && !base.join("plugins.sig").try_exists()?
                && !base.join("dj-services.exe").try_exists()?,
            "缺少发行清单或签名"
        );
        return Ok(Distribution::Standalone);
    }
    let files = signed_files(base, key)?;
    let packages: BTreeSet<_> = files
        .keys()
        .filter_map(|p| p.strip_prefix("plugins/"))
        .filter(|name| name.ends_with(".djn"))
        .map(str::to_owned)
        .collect();
    match (
        files.contains_key("plugins.json"),
        files.contains_key("plugins.sig"),
    ) {
        (true, true) if packages.is_empty() => Ok(Distribution::Online),
        (false, false) => Ok(Distribution::Offline(packages)),
        _ => anyhow::bail!("发行清单中的在线目录与离线插件冲突或不完整"),
    }
}

pub fn release_file(base: &Path, name: &str, key: &VerifyingKey) -> Result<File> {
    ensure!(
        matches!(
            name,
            "dj-services.exe" | "dj-core.exe" | "plugins.json" | "plugins.sig"
        ),
        "未知系统组件"
    );
    let files = signed_files(base, key)?;
    let hash = files.get(name).context("系统组件未签名")?;
    let mut file = File::options()
        .read(true)
        .share_mode(1)
        .open(base.join(name))?;
    let (_, got) = fingerprint(&mut file, &mut io::sink(), MAX_SIZE)?;
    ensure!(hash.eq_ignore_ascii_case(&got), "系统组件内容已更改");
    Ok(file)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sidecar_and_index_must_both_match() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let p = dir.path();
        let key = SigningKey::from_bytes(&[73u8; 32]);
        let exe = p.join("dj-services.exe");
        let sums = p.join("SHA256SUMS.txt");
        fs::write(&exe, b"fixture")?;
        fs::write(
            &sums,
            format!("{:x}  dj-services.exe\n", Sha256::digest(b"fixture")),
        )?;
        sign_release(&sums, &p.join("SHA256SUMS.sig"), &key)?;
        release_file(p, "dj-services.exe", &key.verifying_key())?;
        fs::write(&exe, b"changed")?;
        assert!(release_file(p, "dj-services.exe", &key.verifying_key()).is_err());
        fs::write(&sums, b"other")?;
        assert!(release_file(p, "dj-services.exe", &key.verifying_key()).is_err());
        Ok(())
    }
}
