//! A signed release index describes packages, never executable commands or arbitrary URLs.
use super::*;

pub const LIMIT: usize = 512 * 1024;
pub const MAX_ZIP: u64 = 256 << 20;
const PURPOSE: &[u8] = b"DOUJIAO2-PLUGIN-INDEX-v1\0";

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Offer {
    pub app: App,
    pub release: String,
    pub min_host: String,
    pub size: u64,
    pub sha256: String,
}
impl Offer {
    pub fn stem(&self) -> String {
        format!("{}-{}", self.app.id, self.app.version)
    }
    pub fn compatible(&self, host: &str) -> Result<()> {
        ensure!(
            version(host)? >= version(&self.min_host)?,
            "需要先更新豆角至 {} 或更高版本",
            self.min_host
        );
        Ok(())
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Catalog {
    pub schema: u32,
    pub generation: u64,
    pub plugins: Vec<Offer>,
}

impl Catalog {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            self.schema == 1 && self.generation > 0 && (1..=256).contains(&self.plugins.len()),
            "插件目录格式或版本无效"
        );
        let mut ids = BTreeSet::new();
        for offer in &self.plugins {
            let app = &offer.app;
            validate(app)?;
            ensure!(
                ids.insert(app.id.as_str())
                    && app.runtime.is_some()
                    && (!system_plugin(&app.id) || (!app.background && app.api == 3)),
                "插件重复或不兼容"
            );
            ensure!(
                version(&offer.min_host)?.major == 2
                    && (1..=MAX_ZIP).contains(&offer.size)
                    && offer.sha256.len() == 64
                    && offer
                        .sha256
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
                "插件版本、大小或摘要不正确"
            );
            let tag = &offer.release;
            ensure!(
                (1..=100).contains(&tag.len())
                    && tag.as_bytes()[0].is_ascii_alphanumeric()
                    && tag
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)),
                "插件发布标签不正确"
            );
        }
        ensure!(ids.contains(SETTINGS), "目录缺少应用设置");
        Ok(())
    }
    pub fn accepts(&self, next: &Self) -> Result<()> {
        ensure!(
            next.generation > self.generation || self == next,
            "拒绝过期或同序号内容不同的插件目录"
        );
        Ok(())
    }
    pub fn find(&self, id: &str) -> Result<&Offer> {
        self.plugins
            .iter()
            .find(|o| o.app.id == id)
            .context("此插件暂未上架")
    }
}
pub fn sign(bytes: &[u8], key: &SigningKey) -> Result<[u8; 64]> {
    ensure!(bytes.len() <= LIMIT, "插件目录过大");
    serde_json::from_slice::<Catalog>(bytes)?.validate()?;
    Ok(key.sign(&[PURPOSE, bytes].concat()).to_bytes())
}
pub fn decode(bytes: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<Catalog> {
    ensure!(
        bytes.len() <= LIMIT && sig.len() == 64,
        "插件目录或签名长度无效"
    );
    key.verify_strict(&[PURPOSE, bytes].concat(), &Signature::from_slice(sig)?)
        .context("插件目录签名无效")?;
    let cat: Catalog = serde_json::from_slice(bytes)?;
    cat.validate()?;
    Ok(cat)
}

pub fn seed(base: &Path, key: &VerifyingKey) -> Result<Option<Catalog>> {
    use std::io::Seek;
    if !matches!(distribution(base, key)?, Distribution::Online) {
        return Ok(None);
    }
    let mut index = release_file(base, "plugins.json", key)?;
    let mut signature = release_file(base, "plugins.sig", key)?;
    index.rewind()?;
    signature.rewind()?;
    let mut data = Vec::new();
    let mut sig = Vec::new();
    index.take(LIMIT as u64 + 1).read_to_end(&mut data)?;
    signature.take(65).read_to_end(&mut sig)?;
    decode(&data, &sig, key).map(Some)
}
pub fn directory(root: &Path) -> PathBuf {
    root.join("native-v1/plugin-center")
}
pub fn transfer_lock(dir: &Path) -> Result<File> {
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("transfer.lock"))?;
    lock.try_lock().context("已有插件正在下载")?;
    Ok(lock)
}
pub fn cached(root: &Path, key: &VerifyingKey) -> Result<Option<Catalog>> {
    let mut buf = Vec::new();
    match File::open(directory(root).join("catalog.v1")) {
        Ok(f) => f.take(LIMIT as u64 + 65).read_to_end(&mut buf)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(buf.len() > 64, "缓存目录无效");
    decode(&buf[64..], &buf[..64], key).map(Some)
}
pub fn current(root: &Path, base: &Path, key: &VerifyingKey) -> Result<Option<Catalog>> {
    let seed = seed(base, key)?;
    // A corrupt cache can be recovered from a verified seed or a new sync.
    let cache = cached(root, key).unwrap_or(None);
    Ok(match (seed, cache) {
        (Some(a), Some(b)) if a.generation >= b.generation => Some(a),
        (a, b) => b.or(a),
    })
}
pub fn store(root: &Path, base: &Path, bytes: &[u8], sig: &[u8], key: &VerifyingKey) -> Result<()> {
    let next = decode(bytes, sig, key)?;
    let dir = directory(root);
    fs::create_dir_all(&dir)?;
    let _lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .open(dir.join("catalog.lock"))?;
    _lock.try_lock().context("插件目录正在更新")?;
    if let Some(prev) = current(root, base, key)? {
        prev.accepts(&next)?;
    }
    let mut f = tempfile::NamedTempFile::new_in(&dir)?;
    f.write_all(sig)?;
    f.write_all(bytes)?;
    f.as_file().sync_all()?;
    f.persist(dir.join("catalog.v1"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Catalog {
        let mut settings: App =
            serde_json::from_str(include_str!("../../plugins/settings/app.json")).unwrap();
        settings.runtime.as_mut().unwrap().abi = Some("ab".repeat(32));
        Catalog {
            schema: 1,
            generation: 1,
            plugins: vec![Offer {
                app: settings,
                release: "plugins-1".into(),
                min_host: "2.0.2".into(),
                size: 1024,
                sha256: "12".repeat(32),
            }],
        }
    }
    #[test]
    fn authentic_bounded_catalog_only() {
        let key = SigningKey::from_bytes(&[3; 32]);
        let mut data = serde_json::to_vec(&sample()).unwrap();
        let sig = sign(&data, &key).unwrap();
        assert!(decode(&data, &sig, &key.verifying_key()).is_ok());
        assert!(decode(&data, &sig[..60], &key.verifying_key()).is_err());
        data.push(b' ');
        assert!(decode(&data, &sig, &key.verifying_key()).is_err());
        assert!(sign(&vec![0; LIMIT + 1], &key).is_err());
    }
    #[test]
    fn reject_ambiguous_assets_and_untrusted_paths() {
        let mut cat = sample();
        cat.plugins.push(cat.plugins[0].clone());
        assert!(cat.validate().is_err());
        for bad in ["", "../foo", "a/b", "x?y", "..", "a\\b", "v%2fx"] {
            let mut cat = sample();
            cat.plugins[0].release = bad.into();
            assert!(cat.validate().is_err(), "{bad}");
        }
        let mut cat = sample();
        cat.plugins[0].app.background = true;
        assert!(cat.validate().is_err());
        let mut cat = sample();
        cat.plugins.clear();
        assert!(cat.validate().is_err());
    }
    #[test]
    fn cache_cannot_downgrade_or_reuse_generation() -> Result<()> {
        let first = sample();
        let mut next = sample();
        first.accepts(&next)?;
        next.generation = 2;
        first.accepts(&next)?;
        assert!(next.accepts(&first).is_err());
        next.generation = 1;
        next.plugins[0].size += 1;
        assert!(first.accepts(&next).is_err());
        Ok(())
    }

    #[test]
    fn signed_release_selects_seed_even_if_both_catalog_files_disappear() -> Result<()> {
        let key = SigningKey::from_bytes(&[5; 32]);
        let public = key.verifying_key();
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let index = dir.join("plugins.json");
        let signature = dir.join("plugins.sig");
        let data = serde_json::to_vec(&sample())?;
        let sig = sign(&data, &key)?;
        let release = |members: &[&str]| -> Result<()> {
            let mut content = String::new();
            for name in members {
                let hash = Sha256::digest(fs::read(dir.join(name))?);
                content.push_str(&format!("{hash:x}  {name}\n"));
            }
            let sums = dir.join("SHA256SUMS.txt");
            fs::write(&sums, content)?;
            sign_release(&sums, &dir.join("SHA256SUMS.sig"), &key)
        };
        assert!(seed(dir, &public)?.is_none());
        fs::create_dir(dir.join("plugins"))?;
        fs::write(dir.join("plugins/demo-1.0.0.djn"), "fixture")?;
        release(&["plugins/demo-1.0.0.djn"])?;
        fs::write(&index, &data)?;
        fs::write(&signature, sig)?;
        assert!(seed(dir, &public)?.is_none(), "stale signed seed");
        release(&["plugins.json", "plugins.sig", "plugins/demo-1.0.0.djn"])?;
        assert!(seed(dir, &public).is_err(), "mixed release");
        release(&["plugins.json"])?;
        assert!(seed(dir, &public).is_err(), "incomplete release");
        release(&["plugins.json", "plugins.sig"])?;
        assert_eq!(seed(dir, &public)?, Some(sample()));
        let mut next = sample();
        next.generation += 1;
        let altered = serde_json::to_vec(&next)?;
        fs::write(&index, &altered)?;
        fs::write(&signature, sign(&altered, &key)?)?;
        assert!(seed(dir, &public).is_err(), "not the released seed");
        fs::remove_file(index)?;
        fs::remove_file(signature)?;
        assert!(seed(dir, &public).is_err(), "lost both files");
        Ok(())
    }
}
