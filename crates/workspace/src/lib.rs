//! Native file workspace for Doujiao 2. Dialog selections enter only through
//! host methods. Serialized operations never accept absolute paths.
mod browse;
mod changes;
mod disk;
mod git;
mod paths;
mod repository;
pub use paths::{external, external_lexical};

use anyhow::{ensure, Context, Result};
use disk::{Locked, Pin};
pub use dj_workspace_model::*;
use paths::{join, parent, under, validate};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_FILE: usize = 64 * 1024 * 1024;
const MAX_STATE: usize = 24 * 1024 * 1024;

/// Rename within a directory while retaining the original Windows file handle.
/// Both moves use create-only semantics, even if another writer claims a name.
#[cfg(windows)]
pub fn rename_file_with_commit(
    from: &Path,
    to: &Path,
    commit: impl FnOnce() -> Result<()>,
) -> Result<()> {
    ensure!(
        from.parent() == to.parent() && from.file_name().is_some() && to.file_name().is_some(),
        "只能在原目录内重命名文件"
    );
    let file = Locked::open(from, false, true).context("原文件不可用或正被占用")?;
    file.relocate(to)?;
    if let Err(err) = commit() {
        if file.relocate(from).is_err() {
            return Err(err).with_context(|| format!(
                "保存失败且无法恢复原名。原文件现位于「{}」，请核对「{}」是否被占用，手动恢复原名后重新扫描",
                to.display(), from.display()
            ));
        }
        return Err(err).context("保存失败，已恢复原文件名，请重试");
    }
    Ok(())
}

fn nonce() -> String {
    hex::encode(rand::random::<[u8; 16]>())
}
fn hash(data: impl AsRef<[u8]>) -> String {
    hex::encode(Sha256::digest(data))
}
fn millis(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}
fn check_text(text: &str) -> Result<()> {
    ensure!(
        text.len() <= MAX_TEXT_BYTES && !text.contains('\0'),
        "仅可编辑 512 KiB 以内、无空字符的 UTF-8 文本"
    );
    Ok(())
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct State {
    favorites: Vec<String>,
    recent: Vec<String>,
    drafts: BTreeMap<String, Draft>,
    trash: Vec<Revision>,
    history: Vec<Revision>,
}
impl State {
    fn opened(&mut self, path: &str) {
        self.recent.retain(|p| p != path);
        self.recent.insert(0, path.into());
        self.recent.truncate(50);
    }
    fn remap(&mut self, from: &str, to: &str) {
        let rename = |s: &mut String| {
            if under(s, from) {
                s.replace_range(..from.len(), to)
            }
        };
        for p in self.recent.iter_mut().chain(self.favorites.iter_mut()) {
            rename(p);
        }
        for r in &mut self.history {
            rename(&mut r.path);
        }
        self.drafts = std::mem::take(&mut self.drafts)
            .into_iter()
            .map(|(mut key, v)| {
                rename(&mut key);
                (key, v)
            })
            .collect();
    }
}

pub struct Workspace {
    profile: PathBuf,
    root: PathBuf,
    root_id: String,
    store: PathBuf,
    state: State,
    read_only: bool,
    _pins: [Pin; 2],
}
impl Workspace {
    pub fn open(profile: &Path) -> Result<Self> {
        let profile = std::path::absolute(profile)?;
        paths::validate_profile(&profile)?;
        Self::connect(&profile, &profile.join("documents"), false, true)
    }
    fn connect(profile: &Path, root: &Path, read_only: bool, create: bool) -> Result<Self> {
        let root_pin = Pin::new(root, create)?;
        let root_id = hash(format!(
            "{}\n{}",
            root.to_string_lossy().replace('\\', "/").to_lowercase(),
            root_pin.identity()?
        ));
        let store = profile.join("workspace-v2").join(&root_id);
        let store_pin = Pin::new(&store, true)?;
        let state_file = store.join("index.json");
        let state: State = if state_file.try_exists()? {
            serde_json::from_slice(&disk::read(&state_file, MAX_STATE)?)
                .context("工作区索引损坏，未覆盖")?
        } else {
            State::default()
        };
        ensure!(
            state
                .history
                .iter()
                .chain(state.trash.iter())
                .all(|r| paths::valid_token(&r.id)),
            "快照记录无效"
        );
        for item in &state.trash {
            validate(&item.path)?;
        }
        Ok(Self {
            profile: profile.into(),
            root: root.into(),
            root_id,
            store,
            state,
            read_only,
            _pins: [root_pin, store_pin],
        })
    }
    pub fn share(&self) -> (Option<String>, bool) {
        let external = (self.root != self.profile.join("documents"))
            .then(|| self.root.to_string_lossy().to_string());
        (external, !self.read_only)
    }
    pub fn reload(&mut self) -> Result<()> {
        let current = Self::connect(&self.profile, &self.root, self.read_only, false)?;
        ensure!(
            current.root_id == self.root_id,
            "工作区已被替换，请重新选择"
        );
        self.state = current.state;
        Ok(())
    }
    pub fn root_id(&self) -> &str {
        &self.root_id
    }
    pub fn mount(&mut self, root: &Path) -> Result<View> {
        self.select(root, true)
    }
    pub fn mount_writable(&mut self, root: &Path) -> Result<View> {
        self.select(root, false)
    }
    fn select(&mut self, root: &Path, read_only: bool) -> Result<View> {
        paths::external(root, &self.profile)?;
        let next = Self::connect(&self.profile, root, read_only, false)?;
        let view = next.view("", None)?;
        *self = next;
        Ok(view)
    }
    fn writable(&self) -> Result<()> {
        ensure!(!self.read_only, "此工作区为只读，请另存副本或重新授权");
        Ok(())
    }
    fn path(&self, id: &str) -> Result<PathBuf> {
        validate(id)?;
        Ok(self.root.join(id))
    }
    fn persist(&mut self, new: State) -> Result<()> {
        let json = serde_json::to_vec(&new)?;
        ensure!(
            json.len() <= MAX_STATE,
            "草稿和历史索引空间已满，请先处理现有草稿"
        );
        disk::atomic(&self.store.join("index.json"), &json, true)?;
        self.state = new;
        Ok(())
    }
    fn decode(&self, path: &str, file: &Locked) -> Result<Document> {
        ensure!(paths::text(path), "当前文件类型仅支持复制、移动或导出");
        let bytes = file.bytes(MAX_TEXT_BYTES)?;
        let version = hash([self.root_id.as_bytes(), &bytes].concat());
        let text = String::from_utf8(bytes).context("文件编码不是 UTF-8，保留原文件")?;
        check_text(&text)?;
        Ok(Document {
            path: path.into(),
            version,
            text,
            draft: self.state.drafts.get(path).cloned(),
            read_only: self.read_only || file.read_only()?,
        })
    }
    pub fn read(&self, path: &str) -> Result<Document> {
        let f =
            Locked::open(&self.path(path)?, false, false).context("文件不存在、被占用或为链接")?;
        self.decode(path, &f)
    }
    fn opened(&mut self, path: &str) -> Result<View> {
        validate(path)?;
        let doc = match self.read(path) {
            Ok(doc) => doc,
            Err(error) => {
                let Some(draft) = self.state.drafts.get(path) else {
                    return Err(error);
                };
                let mut view = self.view("", None)?;
                view.doc = Some(Document {
                    path: path.into(),
                    version: draft.version.clone(),
                    text: draft.text.clone(),
                    draft: Some(draft.clone()),
                    read_only: true,
                });
                view.message = "原文件暂时不可读，已取回本地草稿。请另存为新文件".into();
                return bounded(view);
            }
        };
        let mut state = self.state.clone();
        state.opened(path);
        self.persist(state)?;
        self.view(parent(path), Some(doc))
    }
    fn draft(&mut self, path: &str, version: &str, text: &str) -> Result<()> {
        validate(path)?;
        check_text(text)?;
        ensure!(
            paths::text(path)
                && version.len() == 64
                && version.bytes().all(|b| b.is_ascii_hexdigit()),
            "文档版本或类型无效"
        );
        let mut state = self.state.clone();
        state.drafts.insert(
            path.into(),
            Draft {
                version: version.into(),
                text: text.into(),
            },
        );
        self.persist(state)
    }
    fn save(&mut self, path: &str, version: &str, text: &str, editing: bool) -> Result<View> {
        self.writable()?;
        check_text(text)?;
        let target = self.path(path)?;
        if editing {
            self.draft(path, version, text)?;
        }
        let old = Locked::replaceable(&target)
            .context("文件被移除、占用、只读或为链接，请重新打开或另存")?;
        let doc = self.decode(path, &old)?;
        ensure!(
            version == doc.version,
            "保存冲突，磁盘内容已变化。请重新打开比较草稿或另存为新文件"
        );
        if text != doc.text {
            let id = nonce();
            disk::atomic(&self.store.join(&id), doc.text.as_bytes(), false)?;
            let mut state = self.state.clone();
            state.history.insert(
                0,
                Revision {
                    label: String::new(),
                    id,
                    path: path.into(),
                    created: millis(SystemTime::now()),
                    size: doc.text.len() as u64,
                },
            );
            self.persist(state)?;
            old.replace(text.as_bytes())?;
        }
        drop(old);
        let mut state = self.state.clone();
        state.drafts.remove(path);
        state.opened(path);
        self.persist(state)?;
        self.view(parent(path), Some(self.read(path)?))
    }
    fn history(&self, path: &str, id: Option<&str>) -> Result<View> {
        let current = self.read(path)?;
        let mut v = self.view(parent(path), None)?;
        v.history = self
            .state
            .history
            .iter()
            .filter(|r| r.path == path)
            .take(256)
            .cloned()
            .collect();
        if let Some(id) = id {
            v.diff = diff(&self.snapshot(path, id)?, &current.text);
        }
        bounded(v)
    }
    fn snapshot(&self, path: &str, id: &str) -> Result<String> {
        validate(path)?;
        ensure!(
            paths::valid_token(id)
                && self
                    .state
                    .history
                    .iter()
                    .any(|r| r.path == path && r.id == id),
            "快照与文档不匹配"
        );
        Ok(String::from_utf8(disk::read(
            &self.store.join(id),
            MAX_TEXT_BYTES,
        )?)?)
    }
    pub fn handle(&mut self, op: Op) -> Result<View> {
        match op {
            Op::Home => {
                *self = Self::open(&self.profile)?;
                self.view("", None)
            }
            Op::List { dir } => self.view(&dir, None),
            Op::Search { query } => self.search(&query),
            Op::Open { path } => self.opened(&path),
            Op::Create { path, text } => {
                self.writable()?;
                check_text(&text)?;
                ensure!(paths::text(&path), "请指定 .md、.txt 等文本扩展名");
                disk::atomic(&self.path(&path)?, text.as_bytes(), false)?;
                self.opened(&path)
            }
            Op::Mkdir { path } => {
                self.writable()?;
                let dir = self.path(&path)?;
                let _pin = Pin::new(dir.parent().context("无效路径")?, false)?;
                fs::create_dir(dir).context("无法创建文件夹，可能存在重名")?;
                self.view(parent(&path), None)
            }
            Op::Save {
                path,
                version,
                text,
            } => self.save(&path, &version, &text, true),
            Op::Draft {
                path,
                version,
                text,
            } => {
                self.draft(&path, &version, &text)?;
                Ok(self.blank(parent(&path)))
            }
            Op::DiscardDraft { path } => {
                validate(&path)?;
                let mut state = self.state.clone();
                state.drafts.remove(&path);
                self.persist(state)?;
                Ok(self.blank(parent(&path)))
            }
            Op::Move { path, to } => self.transfer(&path, &to, false),
            Op::Copy { path, to } => self.transfer(&path, &to, true),
            Op::Trash { path } => self.trash(&path),
            Op::Restore { id } => self.restore(&id),
            Op::Favorite { path } => {
                let target = self.path(&path)?;
                let _pin = Pin::new(target.parent().context("无效路径")?, false)?;
                Locked::open(&target, target.is_dir(), false)?;
                let mut state = self.state.clone();
                if state.favorites.contains(&path) {
                    state.favorites.retain(|p| p != &path)
                } else {
                    ensure!(state.favorites.len() < 256, "收藏夹已满");
                    state.favorites.insert(0, path.clone())
                }
                self.persist(state)?;
                self.view(parent(&path), None)
            }
            Op::Probe { path, version } => {
                let doc = self.read(&path)?;
                let mut v = self.blank(parent(&path));
                if doc.version != version {
                    v.external = Some(doc)
                }
                Ok(v)
            }
            Op::Reveal { path } => {
                let target = if path.is_empty() {
                    self.root.clone()
                } else {
                    self.path(&path)?
                };
                let dir = target.is_dir();
                let _lock = Locked::open(&target, dir, false)?;
                #[cfg(windows)]
                {
                    let mut command = std::process::Command::new(
                        Path::new(&std::env::var_os("SystemRoot").context("缺少系统目录")?)
                            .join("explorer.exe"),
                    );
                    if !dir {
                        command.arg("/select,");
                    }
                    command.arg(target).spawn().context("无法打开资源管理器")?;
                }
                self.view(if dir { &path } else { parent(&path) }, None)
            }
            Op::RenameDocument { path, to, version } => {
                ensure!(
                    paths::text(&to) && self.read(&path)?.version == version,
                    "请检查文件名及磁盘版本"
                );
                self.transfer(&path, &to, false)?;
                self.opened(&to)
            }
            Op::Milestone { path, label, text } => {
                self.read(&path)?;
                check_text(&text)?;
                let label = label.trim();
                ensure!(
                    !label.is_empty() && label.len() <= 256 && !label.contains(char::is_control),
                    "请输入有效的里程碑名称（最多 256 字节）"
                );
                let id = nonce();
                disk::atomic(&self.store.join(&id), text.as_bytes(), false)?;
                let mut state = self.state.clone();
                state.history.insert(
                    0,
                    Revision {
                        id,
                        label: label.into(),
                        path: path.clone(),
                        created: millis(SystemTime::now()),
                        size: text.len() as u64,
                    },
                );
                self.persist(state)?;
                self.history(&path, None)
            }
            Op::DeleteSnapshot { path, id } => {
                self.snapshot(&path, &id)?;
                let file = Locked::open(&self.store.join(&id), false, true)?;
                let mut state = self.state.clone();
                state.history.retain(|h| h.path != path || h.id != id);
                let prev = self.state.clone();
                self.persist(state)?;
                if let Err(e) = file.remove() {
                    self.persist(prev)?;
                    return Err(e);
                }
                self.history(&path, None)
            }
            Op::CopySnapshot { path, id } => {
                let mut v = self.history(&path, None)?;
                v.clipboard = Some(self.snapshot(&path, &id)?);
                bounded(v)
            }
            Op::Repository { path, action } => self.repository(&path, action),
            Op::History { path } => self.history(&path, None),
            Op::Diff { path, id } => self.history(&path, Some(&id)),
            Op::Revert { path, id, version } => {
                self.save(&path, &version, &self.snapshot(&path, &id)?, false)
            }
            Op::Git { path } => self.git(&path),
        }
    }
}
fn diff(old: &str, new: &str) -> String {
    similar::TextDiff::configure()
        .timeout(std::time::Duration::from_millis(300))
        .diff_lines(old, new)
        .unified_diff()
        .header("历史版本", "当前文件")
        .to_string()
        .chars()
        .take(240_000)
        .collect()
}
fn bounded(mut view: View) -> Result<View> {
    if serde_json::to_vec(&view)?.len() > MAX_VIEW_BYTES {
        view.truncated = true;
        view.entries.clear();
        view.recent.clear();
        view.favorites.clear();
        view.trash.clear();
        view.drafts.clear();

        ensure!(
            serde_json::to_vec(&view)?.len() <= MAX_VIEW_BYTES,
            "内容超出通信限制，请缩小范围"
        );
    }
    Ok(view)
}
