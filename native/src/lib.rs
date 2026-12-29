//! Signed, versioned native extensions. Packages contain a fixed entry executable
//! and optional signed sandbox workers. No archive paths are interpreted.
use anyhow::{ensure, Context, Result};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};
const MAGIC: &[u8; 8] = b"DJNATV01";
const MAX_SIZE: u64 = 160 << 20;
const MAX_META: usize = 65536;
pub const PROFILE: &str = "default";
#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct QuickAction {
    pub title: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    pub args: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Default, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct App {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<QuickAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime: Option<Runtime>,
    pub api: u32,
    pub id: String,
    pub title: String,
    pub version: String,
    pub summary: String,
    #[serde(default)]
    pub background: bool,
    #[serde(default)]
    pub order: u16,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    file: String,
    length: u64,
    digest: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    app: App,
    items: Vec<Item>,
}
// Legacy plugin processes strictly parse the nested App but permit extensions
// on the slot itself. Keep the portable index compatible in both directions.
// Signatures and the public App type still cover the entire navigation contract.
#[derive(Default, Serialize, Deserialize)]
struct Navigation {
    #[serde(default)]
    icon: String,
    #[serde(default)]
    keywords: Vec<String>,
    #[serde(default)]
    actions: Vec<QuickAction>,
}
impl Navigation {
    fn extract(a: &mut App) -> Option<Self> {
        if a.icon.is_empty() && a.keywords.is_empty() && a.actions.is_empty() {
            return None;
        }
        Some(Self {
            icon: std::mem::take(&mut a.icon),
            keywords: std::mem::take(&mut a.keywords),
            actions: std::mem::take(&mut a.actions),
        })
    }
    fn attach(self, a: &mut App) {
        a.icon = self.icon;
        a.keywords = self.keywords;
        a.actions = self.actions;
    }
}
#[derive(Serialize, Deserialize)]
struct DiskSlot {
    current: App,
    previous: Option<App>,
    enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    navigation: Option<Navigation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    previous_navigation: Option<Navigation>,
}
impl From<Slot> for DiskSlot {
    fn from(mut s: Slot) -> Self {
        Self {
            navigation: Navigation::extract(&mut s.current),
            previous_navigation: s.previous.as_mut().and_then(Navigation::extract),
            current: s.current,
            previous: s.previous,
            enabled: s.enabled,
        }
    }
}
impl From<DiskSlot> for Slot {
    fn from(mut s: DiskSlot) -> Self {
        if let Some(n) = s.navigation {
            n.attach(&mut s.current);
        }
        if let (Some(a), Some(n)) = (&mut s.previous, s.previous_navigation) {
            n.attach(a);
        }
        Self {
            current: s.current,
            previous: s.previous,
            enabled: s.enabled,
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(from = "DiskSlot", into = "DiskSlot")]
pub struct Slot {
    pub current: App,
    pub previous: Option<App>,
    pub enabled: bool,
}
pub const SETTINGS: &str = "settings";
pub const SERVICES: &str = "system-services";
/// Identity is fixed by the host, never by an editable index flag.
pub fn system_plugin(id: &str) -> bool {
    id == SETTINGS
}
pub fn check_action(id: &str, action: &Action) -> Result<()> {
    ensure!(valid_id(id) && id != SERVICES, "无效或保留的插件标识");
    ensure!(
        !system_plugin(id) || !matches!(action, Action::Disable | Action::Remove),
        "应用设置是内置系统插件，不能停用或卸载"
    );
    Ok(())
}

pub enum Action {
    Enable,
    Disable,
    Rollback,
    Remove,
}
type Index = BTreeMap<String, Slot>;
pub fn valid_id(id: &str) -> bool {
    (1..=60).contains(&id.len())
        && id.as_bytes()[0].is_ascii_lowercase()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !matches!(id, "con" | "prn" | "aux" | "nul")
        && !(id.len() == 4
            && matches!(&id[..3], "lpt" | "com")
            && id.as_bytes()[3].is_ascii_digit())
}
fn version(s: &str) -> Result<semver::Version> {
    ensure!(
        s.len() <= 40 && s.bytes().all(|b| b.is_ascii_digit() || b == b'.'),
        "仅接受数字三段版本号"
    );
    Ok(semver::Version::parse(s)?)
}
fn validate(a: &App) -> Result<()> {
    ensure!(
        valid_id(&a.id)
            && a.id != SERVICES
            && ((a.api == 1 && a.runtime.is_none())
                || (matches!(a.api, 2 | 3) && a.runtime.is_some())),
        "插件标识无效或需要更新宿主"
    );
    if let Some(rt) = &a.runtime {
        rt.validate()?;
        ensure!(
            (a.api == 3) == rt.abi.is_some(),
            "界面模块必须指定兼容的 GPUI 运行时"
        );
    }
    // Optional metadata is signed with the manifest. Only allow bounded
    // navigation tokens. No paths, shell commands, or controller switches.
    let word =
        |s: &String| !s.trim().is_empty() && s.len() <= 112 && !s.chars().any(char::is_control);
    let tags = |v: &[String]| v.len() <= 32 && v.iter().all(word);
    ensure!((a.icon.is_empty() || valid_id(&a.icon)) && tags(&a.keywords)
        && a.actions.len() <= 16 && a.actions.iter().all(|act| {
            word(&act.title) && tags(&act.keywords) &&
            matches!(&act.args[..], [token] if token == "--ask" || token == "--signal=capture" ||
                token.strip_prefix("--section=").is_some_and(valid_id))
        }), "插件图标、搜索词或快捷动作无效");
    version(&a.version)?;
    ensure!(
        !a.title.trim().is_empty()
            && a.title.len() <= 100
            && a.summary.len() <= 900
            && !a
                .title
                .chars()
                .chain(a.summary.chars())
                .any(char::is_control),
        "插件描述无效"
    );
    Ok(())
}
fn check(m: &Manifest) -> Result<()> {
    validate(&m.app)?;
    ensure!((1..=18).contains(&m.items.len()), "包内文件数无效");
    let mut names = BTreeSet::new();
    let mut total = 0;
    for (i, it) in m.items.iter().enumerate() {
        let name = it.file.as_str();
        let worker = name
            .strip_suffix(".djp.sig")
            .or_else(|| name.strip_suffix(".djp"));
        let allowed = worker.is_some_and(|base| {
            base.len() < 128
                && valid_id(base.split('.').next().unwrap_or(""))
                && base.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'.')
                })
        });
        ensure!(
            if i == 0 {
                name == "app.exe"
            } else {
                allowed || (m.app.api == 3 && name == "view.dll")
            } && names.insert(name),
            "包内文件名无效"
        );
        ensure!(
            it.length > 0 && it.length <= MAX_SIZE && it.digest.len() == 64,
            "插件文件信息无效"
        );
        total += it.length;
    }
    ensure!(
        m.app.api != 3 || names.contains("view.dll"),
        "缺少签名界面模块"
    );
    ensure!(total <= MAX_SIZE, "插件过大");
    Ok(())
}
fn path(dir: &Path, item: &Item) -> PathBuf {
    if matches!(item.file.as_str(), "app.exe" | "view.dll") {
        dir.join(&item.file)
    } else {
        dir.join("bundled").join(&item.file)
    }
}
/// Only absence or a content mismatch is repairable. Do not overwrite a
/// directory, a link or a file we failed to access.
fn damaged<'a>(dir: &Path, items: &'a [Item]) -> Result<Vec<&'a Item>> {
    let mut bad = Vec::new();
    for item in items {
        let target = path(dir, item);
        match fs::symlink_metadata(&target) {
            Ok(meta) => {
                ensure!(meta.is_file(), "插件文件类型错误");
                let mut file = File::open(&target)?;
                if meta.len() != item.length
                    || fingerprint(&mut file, &mut io::sink(), item.length)?.1 != item.digest
                {
                    bad.push(item);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => bad.push(item),
            Err(e) => return Err(e.into()),
        }
    }
    Ok(bad)
}
fn pin_program_path(path: &Path, directory: bool, share: u32) -> Result<File> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    // Open the reparse point itself, including directory junctions.
    let flags = 0x00200000 | if directory { 0x02000000 } else { 0 };
    let file = File::options()
        .read(true)
        .share_mode(share)
        .custom_flags(flags)
        .open(path)?;
    let m = file.metadata()?;
    ensure!(
        m.file_attributes() & 0x400 == 0 && if directory { m.is_dir() } else { m.is_file() },
        "程序文件或目录类型错误"
    );
    Ok(file)
}
fn pin_install_dir(path: &Path) -> Result<File> {
    // FILE_SHARE_READ | FILE_SHARE_WRITE lets children be replaced, while
    // denying replacement of the directory itself.
    pin_program_path(path, true, 3)
}
fn publish(from: &Path, dest: &Path, replace: bool) -> Result<()> {
    // Windows can briefly retain a handle after preflight exits. Retry
    // only this same-volume rename, never the check or the activation.
    let mut backoff = [20, 40, 80, 160, 320, 480, 640].into_iter();
    loop {
        match fs::rename(from, dest) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if matches!(e.raw_os_error(), Some(5 | 32 | 33))
                    && (replace || !dest.try_exists()?)
                {
                    if let Some(ms) = backoff.next() {
                        std::thread::sleep(std::time::Duration::from_millis(ms));
                        continue;
                    }
                }
                return Err(e).context("无法替换插件文件，请关闭插件后重试");
            }
        }
    }
}
fn fingerprint(input: &mut impl Read, output: &mut impl Write, max: u64) -> Result<(u64, String)> {
    let mut sha = Sha256::new();
    let mut buffer = vec![0; 65536];
    let mut sum = 0;
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        sum += n as u64;
        ensure!(sum <= max, "文件超出长度限制");
        output.write_all(&buffer[..n])?;
        sha.update(&buffer[..n]);
    }
    Ok((sum, hex::encode(sha.finalize())))
}
fn verify(item: &Item, input: &mut impl Read, out: &mut impl Write) -> Result<()> {
    let (n, h) = fingerprint(input, out, item.length)?;
    ensure!(
        n == item.length && h == item.digest,
        "插件校验失败，请重新安装"
    );
    Ok(())
}
fn header(file: &mut impl Read, key: &VerifyingKey) -> Result<(Manifest, Vec<u8>)> {
    let mut prefix = [0; 76];
    file.read_exact(&mut prefix)?;
    ensure!(&prefix[..8] == MAGIC, "请选择 .djn 原生插件包");
    let size = u32::from_le_bytes(prefix[8..12].try_into()?) as usize;
    ensure!(size <= MAX_META, "清单过大");
    let mut bytes = vec![0; size];
    file.read_exact(&mut bytes)?;
    key.verify_strict(&bytes, &Signature::from_slice(&prefix[12..])?)
        .context("插件签名或发布者无效")?;
    let m: Manifest = serde_json::from_slice(&bytes)?;
    check(&m)?;
    Ok((m, [prefix.as_slice(), bytes.as_slice()].concat()))
}
pub fn pack(
    target: &Path,
    app: App,
    entry: &Path,
    workers: &[PathBuf],
    key: &SigningKey,
) -> Result<()> {
    let mut items = vec![];
    let mut paths = vec![entry.to_owned()];
    paths.extend_from_slice(workers);
    for (i, p) in paths.iter().enumerate() {
        let file = if i == 0 {
            "app.exe".to_owned()
        } else {
            p.file_name()
                .and_then(|s| s.to_str())
                .context("文件名无效")?
                .into()
        };
        let (length, digest) = fingerprint(&mut File::open(p)?, &mut io::sink(), MAX_SIZE)?;
        items.push(Item {
            file,
            length,
            digest,
        });
    }
    let m = Manifest { app, items };
    check(&m)?;
    let bytes = serde_json::to_vec(&m)?;
    ensure!(bytes.len() <= MAX_META);
    let mut output = tempfile::NamedTempFile::new_in(target.parent().context("输出路径无效")?)?;
    output.write_all(MAGIC)?;
    output.write_all(&(bytes.len() as u32).to_le_bytes())?;
    output.write_all(&key.sign(&bytes).to_bytes())?;
    output.write_all(&bytes)?;
    for (p, it) in paths.iter().zip(&m.items) {
        verify(it, &mut File::open(p)?, &mut output)?
    }
    output.as_file().sync_all()?;
    output.persist(target)?;
    Ok(())
}
pub struct Store {
    base: PathBuf,
    key: VerifyingKey,
}
pub fn public_key() -> Result<VerifyingKey> {
    let k = hex::decode(
        option_env!("DJ_VERIFY_KEY").context("请使用 build.ps1 编译含发布公钥的构建")?,
    )?;
    Ok(VerifyingKey::from_bytes(k.as_slice().try_into()?)?)
}
pub fn profile_dir(profile: &str) -> Result<PathBuf> {
    ensure!(
        valid_id(profile)
            && profile.len() <= 32
            && !matches!(
                profile,
                "phase2" | "plugins5" | "shared6" | "workspace7" | "shared8"
            ),
        "需要独立的 2.0 插件配置"
    );
    Ok(
        PathBuf::from(std::env::var_os("LOCALAPPDATA").context("需要 LOCALAPPDATA")?)
            .join("Doujiao2/profiles")
            .join(profile),
    )
}
impl Store {
    pub fn new(root: PathBuf, key: VerifyingKey) -> Self {
        Self {
            base: root.join("native-v1"),
            key,
        }
    }
    pub fn inspect(&self, file: &Path) -> Result<App> {
        Ok(header(&mut File::open(file)?, &self.key)?.0.app)
    }
    pub fn available(&self, dir: &Path) -> Result<Vec<(App, PathBuf)>> {
        if !dir.exists() {
            return Ok(vec![]);
        }
        let mut offers = BTreeMap::new();
        for item in fs::read_dir(dir)? {
            let path = item?.path();
            if path.extension().is_some_and(|e| e == "djn") {
                let Ok(app) = self.inspect(&path) else {
                    continue;
                };
                let v = version(&app.version)?;
                let e = offers
                    .entry(app.id.clone())
                    .or_insert((app.clone(), path.clone()));
                if v > version(&e.0.version)? {
                    *e = (app, path)
                }
            }
        }
        let mut items = offers.into_values().collect::<Vec<_>>();
        items.sort_by_key(|a| a.0.order);
        Ok(items)
    }
    fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.base)?;
        let f = File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(self.base.join("install.lock"))?;
        f.lock()?;
        Ok(f)
    }
    fn index(&self) -> PathBuf {
        self.base.join("apps.json")
    }
    pub fn initialized(&self) -> bool {
        self.index().is_file()
    }
    /// Mark a fresh on-demand profile without installing or enabling any plugins.
    pub fn init_empty(&self) -> Result<()> {
        let _guard = self.lock()?;
        if !self.initialized() {
            self.commit(&Index::new())?;
        }
        Ok(())
    }
    pub fn list(&self) -> Result<Index> {
        let mut bytes = vec![];
        match File::open(self.index()) {
            Ok(f) => {
                f.take(1 << 20).read_to_end(&mut bytes)?;
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Index::new()),
            Err(e) => return Err(e.into()),
        }
        let idx: Index = serde_json::from_slice(&bytes)?;
        for (id, s) in &idx {
            for item in std::iter::once(&s.current).chain(s.previous.iter()) {
                validate(item)?;
                ensure!(&item.id == id, "插件索引无效");
            }
        }
        Ok(idx)
    }
    fn commit(&self, idx: &Index) -> Result<()> {
        let mut f = tempfile::NamedTempFile::new_in(&self.base)?;
        let data = serde_json::to_vec_pretty(idx)?;
        ensure!(data.len() < 1 << 20, "插件数量超出上限");
        f.write_all(&data)?;
        f.as_file().sync_all()?;
        f.persist(self.index())?;
        Ok(())
    }
    fn dir(&self, a: &App) -> PathBuf {
        self.base.join("apps").join(&a.id).join(&a.version)
    }
    pub fn needs_repair(&self, a: &App) -> Result<bool> {
        validate(a)?;
        let dir = self.dir(a);
        let mut f = File::open(dir.join("index.sig"))?;
        let (m, _) = header(&mut f, &self.key)?;
        ensure!(
            &m.app == a && f.read(&mut [0])? == 0,
            "安装清单与发布签名不符"
        );
        Ok(!damaged(&dir, &m.items)?.is_empty())
    }
    fn installed(&self, a: &App) -> Result<PathBuf> {
        ensure!(!self.needs_repair(a)?, "插件校验失败，请用原签名包修复");
        Ok(self.dir(a).join("app.exe"))
    }
    pub fn entry(&self, id: &str) -> Result<PathBuf> {
        let idx = self.list()?;
        let slot = idx.get(id).context("请先在插件中心安装此插件")?;
        ensure!(slot.enabled, "请先在插件中心启用此插件");
        self.installed(&slot.current)
    }

    fn clean(&self, a: &App) -> Result<()> {
        let dir = self.dir(a);
        let _apps = pin_install_dir(&self.base.join("apps"))?;
        let _parent = pin_install_dir(dir.parent().unwrap())?;
        let version = pin_install_dir(&dir)?;
        let mut sig = pin_program_path(&dir.join("index.sig"), false, 1)?;
        let (m, _) = header(&mut sig, &self.key)?;
        ensure!(
            m.app == *a && sig.read(&mut [0])? == 0,
            "安装清单与发布签名不符"
        );
        let bundled = dir.join("bundled");
        let workers = bundled
            .try_exists()?
            .then(|| pin_install_dir(&bundled))
            .transpose()?;
        for item in &m.items {
            if let Err(e) = fs::remove_file(path(&dir, item)) {
                if e.kind() != io::ErrorKind::NotFound {
                    return Err(e.into());
                }
            }
        }
        drop(workers);
        let _ = fs::remove_dir(bundled);
        // Keep the signed ownership record if unrelated files remain.
        if fs::read_dir(&dir)?.all(|e| e.is_ok_and(|f| f.file_name() == "index.sig")) {
            drop(sig);
            fs::remove_file(dir.join("index.sig"))?;
            drop(version);
            fs::remove_dir(dir)?;
        }
        Ok(())
    }
    pub fn install(&self, file: &Path) -> Result<App> {
        self.install_checked(file, None)
    }
    pub fn install_checked(&self, file: &Path, expected: Option<&App>) -> Result<App> {
        self.install_validated(file, expected, |_| Ok(()))
    }
    pub fn install_validated(
        &self,
        file: &Path,
        expected: Option<&App>,
        check: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<App> {
        let _lock = self.lock()?;
        let mut idx = self.list()?;
        let app = self.prepare_version(&idx, file, expected, check)?;
        let old = idx.get(&app.id);
        if old.is_some_and(|s| s.current == app) {
            // A repair does not switch versions or rewrite user choices.
            return Ok(app);
        }
        let slot = Slot {
            current: app.clone(),
            previous: old.map(|s| s.current.clone()),
            enabled: system_plugin(&app.id) || old.is_none_or(|s| s.enabled),
        };
        let obsolete = idx.insert(app.id.clone(), slot).and_then(|s| s.previous);
        self.commit(&idx)?;
        if let Some(a) = obsolete.filter(|a| a != &app) {
            let _ = self.clean(&a);
        }
        Ok(app)
    }
    /// Publish the initial index once. A failed import leaves only signed
    /// version directories, which the next attempt can verify and reuse.
    pub fn init_bundled(&self, packages: &[(App, PathBuf)]) -> Result<()> {
        let _lock = self.lock()?;
        ensure!(!self.initialized(), "插件已初始化，请重试");
        let mut idx = Index::new();
        for (app, file) in packages {
            ensure!(!idx.contains_key(&app.id), "随包插件重复");
            let current = self.prepare_version(&idx, file, Some(app), |_| Ok(()))?;
            idx.insert(
                app.id.clone(),
                Slot {
                    current,
                    previous: None,
                    enabled: true,
                },
            );
        }
        self.commit(&idx)
    }
    fn prepare_version(
        &self,
        idx: &Index,
        file: &Path,
        expected: Option<&App>,
        check: impl FnOnce(&Path) -> Result<()>,
    ) -> Result<App> {
        let mut f = File::open(file)?;
        let (m, bytes) = header(&mut f, &self.key)?;
        let app = &m.app;
        ensure!(expected.is_none_or(|a| a == app), "文件在确认后已改变");
        let old = idx.get(&app.id);
        let repair = old.is_some_and(|s| s.current == *app);
        let previous = old
            .and_then(|s| s.previous.as_ref())
            .filter(|p| p.version == app.version);
        if let Some(s) = old {
            ensure!(
                repair
                    || (version(&app.version)? > version(&s.current.version)?
                        && previous.is_none_or(|p| p == app)),
                "仅可安装更高版本或使用原签名包修复，降级请使用回滚"
            );
        }
        let dest = self.dir(app);
        let parent = dest.parent().unwrap();
        let apps = self.base.join("apps");
        fs::create_dir_all(&apps)?;
        let _apps = pin_install_dir(&apps)?;
        fs::create_dir_all(parent)?;
        let _parent = pin_install_dir(parent)?;
        let existing = dest.try_exists()?;
        ensure!(
            existing || (!repair && previous.is_none()),
            "无法核对已安装插件的原签名"
        );
        let mut pins = Vec::new();
        let broken = if existing {
            pins.push(pin_install_dir(&dest)?);
            let mut sig = pin_program_path(&dest.join("index.sig"), false, 1)
                .context("无法核对已安装插件的原签名")?;
            let mut installed = Vec::new();
            (&mut sig)
                .take(bytes.len() as u64 + 1)
                .read_to_end(&mut installed)?;
            ensure!(
                installed == bytes,
                "此版本已存在不同的签名内容，请提高插件版本"
            );
            pins.push(sig);
            let bundled = dest.join("bundled");
            if bundled.try_exists()? {
                pins.push(pin_install_dir(&bundled)?);
            }
            let broken = damaged(&dest, &m.items)?;
            ensure!(!repair || !broken.is_empty(), "已安装相同且完整的版本");
            broken
        } else {
            Vec::new()
        };
        let staging = tempfile::tempdir_in(parent)?;
        fs::create_dir(staging.path().join("bundled"))?;
        fs::write(staging.path().join("index.sig"), &bytes)?;
        for item in &m.items {
            let mut out = File::create_new(path(staging.path(), item))?;
            verify(item, &mut (&mut f).take(item.length), &mut out)?;
            out.sync_all()?;
        }
        ensure!(f.read(&mut [0])? == 0, "插件包包含额外内容");
        check(&staging.path().join("app.exe"))?;
        if existing {
            if !broken.is_empty() {
                ensure!(
                    damaged(staging.path(), &m.items)?.is_empty(),
                    "预检后插件文件发生变化"
                );
                if broken
                    .iter()
                    .any(|item| !matches!(item.file.as_str(), "app.exe" | "view.dll"))
                {
                    let bundled = dest.join("bundled");
                    fs::create_dir_all(&bundled)?;
                    pins.push(pin_install_dir(&bundled)?);
                }
                for item in broken {
                    publish(&path(staging.path(), item), &path(&dest, item), true)?;
                }
            }
            self.installed(app)?;
        } else {
            publish(staging.path(), &dest, false)?;
        }
        Ok(m.app)
    }
    pub fn change(&self, id: &str, action: Action) -> Result<()> {
        self.change_validated(id, action, |_, _| Ok(()))
    }
    /// Keep the selected slot stable between validation, window shutdown and commit.
    pub fn change_validated(
        &self,
        id: &str,
        action: Action,
        prepare: impl FnOnce(&Slot, Option<&App>) -> Result<()>,
    ) -> Result<()> {
        check_action(id, &action)?;
        let _lock = self.lock()?;
        let mut idx = self.list()?;
        let s = idx.get_mut(id).context("插件未安装")?;
        let target = match action {
            Action::Enable => Some(&s.current),
            Action::Rollback => Some(s.previous.as_ref().context("没有可回滚的旧版本")?),
            Action::Disable | Action::Remove => None,
        };
        if let Some(app) = target {
            self.installed(app)?;
        }
        prepare(s, target)?;
        match action {
            Action::Enable => s.enabled = true,
            Action::Disable => s.enabled = false,
            Action::Rollback => {
                let prev = s.previous.as_mut().context("没有可回滚的旧版本")?;
                std::mem::swap(&mut s.current, prev);
            }
            Action::Remove => {
                let old = idx.remove(id).unwrap();
                self.commit(&idx)?;
                let _ = self.clean(&old.current);
                if let Some(a) = old.previous {
                    let _ = self.clean(&a);
                }
                return Ok(());
            }
        }
        self.commit(&idx)
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Runtime {
    pub api: u64,
    pub min: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub abi: Option<String>,
}
impl Runtime {
    fn validate(&self) -> Result<semver::Version> {
        let min = version(&self.min)?;
        ensure!(
            self.api > 0 && min.major == self.api,
            "运行时版本和接口代号不匹配"
        );
        if let Some(abi) = &self.abi {
            ensure!(
                self.api == 2 && abi.len() == 64 && abi.bytes().all(|b| b.is_ascii_hexdigit()),
                "GPUI 构建标识错误"
            );
        }
        Ok(min)
    }
}
pub mod catalog;
pub mod host_release;
mod release;
pub use release::{distribution, release_file, sign_release, verify_release, Distribution};
pub const GPUI_DLL: &str = "dj_gpui_v1.dll";
pub fn gpui_digest(dir: &Path) -> Result<String> {
    let (n, h) = fingerprint(
        &mut File::open(dir.join(GPUI_DLL)).context("共享 GPUI 缺失")?,
        &mut io::sink(),
        MAX_SIZE,
    )?;
    ensure!(n > 0, "共享 GPUI 为空");
    Ok(h)
}
// Bind the exact compiler runtime and GPUI image to the same signature as
// the renderer. Reject supplementary DLLs in the application search directory.
fn ui_payload(dir: &Path, v: &str) -> Result<(Vec<u8>, Option<String>)> {
    let mut abi = None;
    let (n, hash) = fingerprint(
        &mut File::open(dir.join("dj-ui.exe")).context("运行时文件缺失")?,
        &mut io::sink(),
        MAX_SIZE,
    )?;
    ensure!(n > 0, "运行时为空");
    let mut signed = format!("Doujiao/ui/{v}/{n}/{hash}");
    if version(v)?.major == 2 {
        let gpui = gpui_digest(dir)?;
        abi = Some(gpui.clone());
        let mut stdlib = None;
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .into_string()
                .map_err(|_| anyhow::anyhow!("无效运行时文件名"))?;
            if !name.to_ascii_lowercase().ends_with(".dll") {
                continue;
            }
            ensure!(entry.file_type()?.is_file(), "运行时不能使用链接");
            if name == GPUI_DLL {
                continue;
            }
            let token = name
                .strip_prefix("std-")
                .and_then(|s| s.strip_suffix(".dll"))
                .unwrap_or("");
            ensure!(
                stdlib.is_none()
                    && token.len() == 16
                    && token.bytes().all(|b| b.is_ascii_hexdigit()),
                "运行时包含未签名的动态库"
            );
            let (size, h) = fingerprint(&mut File::open(entry.path())?, &mut io::sink(), MAX_SIZE)?;
            ensure!(size > 0, "Rust 运行库为空");
            stdlib = Some(format!("{name}/{size}/{h}"));
        }
        signed.push_str(&format!("/{gpui}/{}", stdlib.context("缺少 Rust 运行库")?));
    }
    Ok((signed.into_bytes(), abi))
}

// A direct invocation of the renderer cannot load an arbitrary external module.
// Keep a read-only handle while Windows maps this specific signed file.
#[cfg(windows)]
pub fn lock_view(dir: &Path, id: &str, runtime: &Path) -> Result<(PathBuf, File)> {
    use std::os::windows::fs::OpenOptionsExt;
    ensure!(dir.is_absolute() && valid_id(id), "界面目录错误");
    let (m, _) = header(&mut File::open(dir.join("index.sig"))?, &public_key()?)?;
    ensure!(m.app.api == 3 && m.app.id == id, "界面与插件不匹配");
    let rt = m.app.runtime.context("缺少界面运行时")?;
    ensure!(
        rt.abi.as_deref() == Some(&gpui_digest(runtime)?),
        "GPUI 运行时不匹配"
    );
    let module = dir.join("view.dll");
    ensure!(fs::symlink_metadata(&module)?.is_file(), "界面模块类型错误");
    let mut pin = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&module)?;
    let item = m
        .items
        .iter()
        .find(|i| i.file == "view.dll")
        .context("缺少界面")?;
    verify(item, &mut pin, &mut io::sink())?;
    Ok((module, pin))
}
pub fn sign_ui(dir: &Path, v: &str, key: &SigningKey) -> Result<()> {
    version(v)?;
    let sig = key.sign(&ui_payload(dir, v)?.0);
    fs::write(dir.join("ui.sig"), sig.to_bytes())?;
    Ok(())
}
fn select_ui(home: &Path, r: &Runtime) -> Result<(semver::Version, PathBuf)> {
    let min = r.validate()?;
    let latest = fs::read_dir(home)
        .context("未安装共享运行时，请保留宿主旁的 runtime 文件夹")?
        .filter_map(Result::ok)
        .filter_map(|f| {
            let v = version(&f.file_name().to_string_lossy()).ok()?;
            (v.major == r.api && v >= min && f.file_type().ok()?.is_dir()).then_some((v, f.path()))
        })
        .max_by_key(|(v, _)| v.clone())
        .with_context(|| format!("需要原生运行时 {} 或更高的兼容版本", r.min))?;
    Ok(latest)
}

fn verify_ui(dir: &Path, version: &semver::Version, key: &VerifyingKey) -> Result<Option<String>> {
    let sig = fs::read(dir.join("ui.sig")).context("运行时签名缺失")?;
    let (payload, abi) = ui_payload(dir, &version.to_string())?;
    key.verify_strict(&payload, &Signature::from_slice(&sig)?)
        .context("共享运行时校验失败，已阻止启动")?;
    Ok(abi)
}
fn check_abi(r: &Runtime, actual: &Option<String>) -> Result<()> {
    ensure!(
        r.abi.is_none() || &r.abi == actual,
        "此插件需要匹配的 GPUI 运行时，请安装配套版本"
    );
    Ok(())
}
pub fn resolve_ui(home: &Path, r: &Runtime, key: &VerifyingKey) -> Result<PathBuf> {
    let (v, dir) = select_ui(home, r)?;
    check_abi(r, &verify_ui(&dir, &v, key)?)?;
    Ok(dir.join("dj-ui.exe"))
}

#[cfg(windows)]
mod ui_session;
#[cfg(windows)]
pub use ui_session::UiSession;
pub mod timing;

/// Optional idle hint from the host. Ignore stale handles and visible views.
#[cfg(windows)]
pub const IDLE_VIEW: u32 = windows_sys::Win32::UI::WindowsAndMessaging::WM_APP + 192;
#[cfg(windows)]
pub fn hidden_view(handle: usize, pid: u32) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetWindowThreadProcessId, IsWindowVisible};
    let view = handle as windows_sys::Win32::Foundation::HWND;
    let mut owner = 0;
    // SAFETY: observation only. Both calls reject invalid window handles.
    unsafe {
        pid != 0
            && GetWindowThreadProcessId(view, &mut owner) != 0
            && owner == pid
            && IsWindowVisible(view) == 0
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::*;
    #[test]
    fn legacy_index_and_signed_manifest_remain_distinct() {
        let original = App {
            api: 1,
            id: "demo".into(),
            title: "Demo".into(),
            version: "1.2.3".into(),
            ..Default::default()
        };
        let declared = App {
            icon: "book".into(),
            keywords: vec!["index".into()],
            actions: vec![QuickAction {
                title: "Open".into(),
                keywords: vec![],
                args: vec!["--section=notes".into()],
            }],
            ..original.clone()
        };
        validate(&declared).unwrap();
        let disk = serde_json::to_value(Slot {
            current: declared.clone(),
            previous: Some(original.clone()),
            enabled: true,
        })
        .unwrap();
        assert_eq!(disk["current"], serde_json::to_value(&original).unwrap());
        let mut slot: Slot = serde_json::from_value(disk).unwrap();
        assert_eq!(slot.current, declared);
        std::mem::swap(&mut slot.current, slot.previous.as_mut().unwrap());
        let rolled: Slot = serde_json::from_value(serde_json::to_value(slot).unwrap()).unwrap();
        assert_eq!(rolled.previous.as_ref(), Some(&declared));
        assert_eq!(rolled.current, original);
        for token in [
            "--rpc",
            "--hidden",
            "--section=../x",
            "--section=x y",
            "--section=",
        ] {
            let mut bad = declared.clone();
            bad.actions[0].args = vec![token.into()];
            assert!(validate(&bad).is_err());
        }
    }
}
