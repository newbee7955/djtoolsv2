//! Only explicit sources are scanned. Encrypted state lives in the 2.x profile,
//! scoped by the selected library. Raw messages and source handles are transient.
use super::Studio;
use crate::vault;
use anyhow::{bail, ensure, Context, Result};
use dj_knowledge::Knowledge;
use dj_studio::{agents::*, kb, Update};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
macro_rules! rx {
    ($pattern:literal) => {{
        static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        RE.get_or_init(|| regex::Regex::new($pattern).expect("static pattern"))
    }};
}
fn digest(value: &impl Serialize) -> String {
    hex::encode(Sha256::digest(
        serde_json::to_vec(value).expect("serializable digest input"),
    ))
}
mod claims;
mod privacy;
mod publication;
mod source;
#[cfg(test)]
mod tests;
trait Model {
    fn config(&self) -> Option<(String, String)>;
    fn chat(&mut self, prompt: &str) -> Result<String>;
}
impl Model for crate::ai::Service {
    fn config(&self) -> Option<(String, String)> {
        self.view().chat("classify").map(|p| {
            (
                format!("{} · {} · {}", p.name, p.model, p.base_url),
                dj_studio::selection(p),
            )
        })
    }
    fn chat(&mut self, prompt: &str) -> Result<String> {
        self.chat("classify", prompt)
    }
}
struct Gated<'a>(&'a mut crate::ai::Service, bool);
impl Model for Gated<'_> {
    fn config(&self) -> Option<(String, String)> {
        if self.1 {
            self.0.config()
        } else {
            None
        }
    }
    fn chat(&mut self, prompt: &str) -> Result<String> {
        ensure!(self.1, "知识库 AI 处理已关闭");
        self.0.chat("classify", prompt)
    }
}
// Serialized by the controller event loop. Dropped before a window starts,
// so two writers never edit the same encrypted session buckets.
#[derive(Default)]
pub(crate) struct Background(Runtime);
impl Background {
    pub(crate) fn tick(&mut self, root: &Path, key: ed25519_dalek::VerifyingKey) -> Result<()> {
        let catalog = dj_catalog::Catalog::for_plugin(
            &crate::bridge::worker_cache(root)?
                .join("panels")
                .join(dj_studio::KB),
            &key,
            dj_studio::KB,
        )?;
        let state = catalog.state()?;
        if state.active.is_none() || !state.enabled || catalog.quarantined()? {
            *self = Self::default();
            return Ok(());
        }
        self.scan(root)
    }
    fn scan(&mut self, root: &Path) -> Result<()> {
        let home = super::capture::storage::home(root)?;
        let base = root
            .join("agents-v2")
            .join(digest(&home.to_string_lossy().to_lowercase()));
        if !base.join("settings.dat").is_file() {
            *self = Self::default();
            return Ok(());
        }
        let runtime = &mut self.0;
        runtime.load(&base)?;
        if runtime.due() {
            let scan = runtime.discover();
            runtime.scan_step(scan)?;
            while let Some(Job::Scan(scan)) = runtime.job.take() {
                runtime.scan_step(scan)?;
            }
        }
        Ok(())
    }
}
impl Studio {
    pub(crate) fn agent_action(&mut self, op: Op) -> Result<Update> {
        self.library.ensure_ready()?;
        let base = self
            .root
            .join("agents-v2")
            .join(digest(&self.kb_path().to_string_lossy().to_lowercase()));
        let enabled = super::capture::prefs(&self.root)?.ai;
        if matches!(op, Op::Tick) && self.agent_runtime.base == base && !self.agent_runtime.due() {
            return Ok(Update::Notice(String::new()));
        }
        if let Op::Distill { token, .. } | Op::TryDistill { token, .. } = &op {
            ensure!(
                self.scan.matches(*token),
                "知识库或文件选择已变更，请重新确认"
            );
        }
        self.agent_runtime.library_home = self.home.clone();
        self.agent_runtime.private_first = self.options.private_first;
        let mut view =
            self.agent_runtime
                .run(&base, &mut self.kb, &mut Gated(&mut self.ai, enabled), op)?;
        view.token = self.scan.scope_token();
        if view.more.is_none() && view.progress.is_none() {
            let db = rusqlite::Connection::open_with_flags(
                self.home.join("knowledge.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            if db.table_exists(None, "kb_policy")? {
                view.policies = super::processing::list(&db)?
                    .into_iter()
                    .filter(|(_, p)| p.recipe == Some(dj_studio::processing::Recipe::Conversation))
                    .collect();
            }
        }
        Ok(Update::Agents(Box::new(view)))
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Index {
    settings: Settings,
    salt: String,
    last_scan: i64,
    buckets: Vec<String>,
}
#[derive(Default, Serialize, Deserialize, Clone)]
struct Header {
    task: Task,
    hint: String,
    processed: u64,
    ignored: Option<Ignore>,
    before_ignore: State,
    project: String,
}
#[derive(Default, Serialize, Deserialize)]
struct History {
    #[serde(default)]
    target: Option<(String, i64)>,
    review: Review,
    hash: String,
    docs: bool,
    mode: Mode,
    #[serde(default)]
    done: bool,
    ids: Vec<String>,
    entries: Vec<Entry>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    note: i64,
    version: i64,
    claim: Claim,
    revision: u64,
    auto: bool,
    suspended: bool,
    withdrawn: bool,
}
impl History {
    fn load(base: &Path, item: &Ref) -> Result<Self> {
        ensure!(
            item.key.len() == 64 && item.key.bytes().all(|b| b.is_ascii_hexdigit()),
            "无效的会话引用"
        );
        vault::load(&base.join(format!("review-{}.dat", item.key)))
    }
    fn save(&self, base: &Path, item: &Ref) -> Result<()> {
        vault::save(&base.join(format!("review-{}.dat", item.key)), self)
    }
    fn counts(&self, t: &mut Task) {
        t.published = self
            .entries
            .iter()
            .filter(|p| !p.suspended && !p.withdrawn)
            .count();
        t.automatic = self
            .entries
            .iter()
            .filter(|p| p.revision == t.id.revision && p.auto && !p.suspended && !p.withdrawn)
            .count();
    }
}
struct Analysis {
    item: Ref,
    mode: Mode,
    docs: bool,
    token: Option<String>,
    material: privacy::Material,
    history: History,
    pending: Vec<Claim>,
    workflow: Option<claims::Workflow>,
    verified: bool,
}
struct Discovery {
    roots: VecDeque<(Kind, PathBuf)>,
    sources: HashMap<String, source::Source>,
    warnings: Vec<String>,
    progress: Progress,
}
enum Job {
    Scan(Discovery),
    Analyze(Box<Analysis>),
}
impl Job {
    fn progress(&self) -> &Progress {
        match self {
            Self::Scan(d) => &d.progress,
            Self::Analyze(a) => &a.workflow.as_ref().expect("pending model request").progress,
        }
    }
}
#[derive(Default)]
pub(super) struct Runtime {
    library_home: PathBuf,
    private_first: bool,
    base: PathBuf,
    index: Index,
    items: HashMap<String, Header>,
    sources: HashMap<String, source::Source>,
    warnings: Vec<String>,
    watcher: Option<notify::RecommendedWatcher>,
    changed: Arc<Mutex<Option<Instant>>>,
    last: Option<Instant>,
    job: Option<Job>,
    remaining: Option<(u64, VecDeque<Task>, View)>,
}
fn roots(settings: &Settings) -> VecDeque<(Kind, PathBuf)> {
    let mut list = VecDeque::new();
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from);
    for &k in &settings.enabled {
        if let Some(path) = settings.roots.get(&k) {
            list.push_back((k, path.into()));
            continue;
        }
        let Some(home) = home.as_ref() else { continue };
        match k {
            Kind::Codex => list.push_back((
                k,
                std::env::var_os("CODEX_HOME")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".codex")),
            )),
            Kind::Claude => list.push_back((
                k,
                std::env::var_os("CLAUDE_CONFIG_DIR")
                    .map(PathBuf::from)
                    .unwrap_or_else(|| home.join(".claude")),
            )),
            Kind::ZCode => list.push_back((k, home.join(".zcode"))),
            Kind::Antigravity => {
                for sub in ["antigravity", "antigravity-cli", "antigravity-ide"] {
                    list.push_back((k, home.join(".gemini").join(sub)))
                }
            }
            Kind::ChatGpt => {}
        }
    }
    list
}
impl Runtime {
    fn load(&mut self, base: &Path) -> Result<bool> {
        if self.base == base {
            return Ok(false);
        }
        let mut index: Index = vault::load(&base.join("settings.dat"))?;
        if index.salt.is_empty() {
            index.salt = hex::encode(rand::random::<[u8; 32]>())
        }
        let mut items = HashMap::new();
        for bucket in &index.buckets {
            ensure!(
                bucket.len() == 2 && bucket.bytes().all(|x| x.is_ascii_hexdigit()),
                "会话索引已损坏"
            );
            let group: Vec<Header> = vault::load(&base.join(format!("tasks-{bucket}.dat")))?;
            for h in group {
                items.insert(h.task.id.key.clone(), h);
            }
        }
        *self = Self {
            library_home: self.library_home.clone(),
            private_first: self.private_first,
            base: base.to_owned(),
            index,
            items,
            ..Default::default()
        };
        self.watch();
        Ok(true)
    }
    fn save(&mut self, item: Option<&Ref>) -> Result<()> {
        let mut groups = HashMap::<&str, Vec<&Header>>::new();
        for (key, header) in &self.items {
            let bucket = &key[..2];
            if item.is_none_or(|r| r.key.starts_with(bucket)) {
                groups.entry(bucket).or_default().push(header)
            }
        }
        for (bucket, rows) in groups {
            vault::save(&self.base.join(format!("tasks-{bucket}.dat")), &rows)?;
            if !self.index.buckets.iter().any(|b| b == bucket) {
                self.index.buckets.push(bucket.to_owned())
            }
        }
        vault::save(&self.base.join("settings.dat"), &self.index)
    }
    fn watch(&mut self) {
        use notify::{RecursiveMode, Watcher};
        self.watcher = None;
        let settings = &self.index.settings;
        if !settings.auto || settings.enabled.is_empty() {
            return;
        }
        let changed = self.changed.clone();
        let Ok(mut watcher) =
            notify::recommended_watcher(move |r: notify::Result<notify::Event>| {
                if let Ok(e) = r {
                    if !e.kind.is_access()
                        && e.paths.iter().any(|p| {
                            matches!(
                                p.extension()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("")
                                    .to_ascii_lowercase()
                                    .as_str(),
                                "sqlite"
                                    | "db"
                                    | "sqlite-wal"
                                    | "db-wal"
                                    | "json"
                                    | "jsonl"
                                    | "zip"
                                    | "zst"
                                    | "zstd"
                            )
                        })
                    {
                        if let Ok(mut slot) = changed.lock() {
                            *slot = Some(Instant::now())
                        }
                    }
                }
            })
        else {
            return;
        };
        for (kind, root) in roots(settings) {
            if source::validate_root(kind, &root).is_err() {
                continue;
            }
            let names: &[&str] = match kind {
                Kind::Codex => &["", "sessions", "archived_sessions"],
                Kind::ZCode => &["cli/db", "v2"],
                Kind::Claude if root.ends_with("projects") => &[""],
                Kind::Claude => &["projects"],
                Kind::Antigravity => &["", "brain"],
                Kind::ChatGpt => &[""],
            };
            for &name in names {
                let p = if name.is_empty() {
                    root.clone()
                } else {
                    root.join(name)
                };
                if !name.is_empty() && source::valid_dir(&p).is_err() {
                    continue;
                }
                let mode =
                    if matches!(name, "sessions" | "projects" | "brain") || kind == Kind::Claude {
                        RecursiveMode::Recursive
                    } else {
                        RecursiveMode::NonRecursive
                    };
                let _ = watcher.watch(&p, mode);
            }
        }
        self.watcher = Some(watcher);
    }
    fn due(&self) -> bool {
        self.index.settings.auto
            && !self.index.settings.enabled.is_empty()
            && (self
                .last
                .is_none_or(|i| i.elapsed() >= Duration::from_secs(180))
                || self
                    .changed
                    .lock()
                    .is_ok_and(|v| v.is_some_and(|i| i.elapsed() >= Duration::from_millis(2500))))
    }
    fn configure(&mut self, op: Op) -> Result<()> {
        let mut settings = self.index.settings.clone();
        match op {
            Op::Root(k, Some(p)) => {
                source::validate_root(k, Path::new(&p)).map_err(|_| {
                    anyhow::anyhow!("仅支持安全的本机来源，禁止应用目录、链接及网络路径")
                })?;
                settings.roots.insert(k, p);
                if !settings.enabled.contains(&k) {
                    settings.enabled.push(k)
                }
            }
            Op::Root(k, None) => {
                settings.roots.remove(&k);
                if k == Kind::ChatGpt {
                    settings.enabled.retain(|&x| x != k)
                }
            }
            Op::EnableLocal => {
                for k in Kind::ALL.into_iter().filter(|&k| k != Kind::ChatGpt) {
                    if !settings.enabled.contains(&k) {
                        settings.enabled.push(k)
                    }
                }
            }
            Op::Enable(k, enable) => {
                settings.enabled.retain(|&x| x != k);
                if enable {
                    settings.enabled.push(k)
                }
            }
            Op::Auto(auto) => settings.auto = auto,
            _ => bail!("设置无效"),
        }
        let old = std::mem::replace(&mut self.index.settings, settings);
        if let Err(e) = vault::save(&self.base.join("settings.dat"), &self.index) {
            self.index.settings = old;
            return Err(e);
        }
        self.sources.clear();
        self.watch();
        Ok(())
    }
    fn discover(&mut self) -> Discovery {
        let roots = roots(&self.index.settings);
        if let Ok(mut slot) = self.changed.lock() {
            *slot = None
        }
        let progress = Progress {
            nonce: rand::random(),
            stage: "扫描来源".into(),
            part: 0,
            parts: roots.len(),
            request: 0,
            characters: 0,
        };
        Discovery {
            roots,
            sources: HashMap::new(),
            warnings: vec![],
            progress,
        }
    }
    fn scan_step(&mut self, mut d: Discovery) -> Result<()> {
        if let Some((kind, path)) = d.roots.pop_front() {
            match source::scan(kind, &path) {
                Ok((rows, warnings)) => {
                    d.warnings.extend(warnings);
                    for row in rows {
                        let key = row.task.id.key.clone();
                        if let Some(prev) = d.sources.get_mut(&key) {
                            prev.merge(row)
                        } else {
                            d.sources.insert(key, row);
                        }
                    }
                }
                Err(e) => {
                    if self.index.settings.roots.contains_key(&kind) {
                        d.warnings.push(format!(
                            "{} 扫描失败（{e}），请检查文件格式、链接和读取权限",
                            kind.name()
                        ))
                    }
                }
            }
            d.progress.part += 1;
            if !d.roots.is_empty() {
                self.job = Some(Job::Scan(d));
                return Ok(());
            }
        }
        for &kind in &self.index.settings.enabled {
            if !d.sources.values().any(|s| s.task.kind == kind) {
                d.warnings.push(format!(
                    "{} 未找到可读取的会话，请检查来源位置",
                    kind.name()
                ));
            }
        }
        for (key, s) in &mut d.sources {
            let h = self.items.entry(key.clone()).or_default();
            let changed = h.hint != s.hint;
            let revision = if h.hint.is_empty() {
                1
            } else {
                h.task.id.revision + u64::from(changed)
            };
            let prev = &h.task;
            let mut task = s.task.clone();
            task.id.revision = revision;
            task.published = prev.published;
            if changed {
                h.hint = s.hint.clone();
                if h.ignored == Some(Ignore::Revision) {
                    h.ignored = None
                }
                if task.state != State::Unavailable && h.processed != 0 {
                    task.state = State::Updated
                }
                h.before_ignore = task.state;
            } else {
                task.state = prev.state;
                task.reason = prev.reason.clone();
                task.private_only = prev.private_only;
                task.automatic = prev.automatic;
                task.outcome = prev.outcome.clone();
                if task.started == 0 {
                    task.started = prev.started
                }
                if task.updated == 0 {
                    task.updated = prev.updated
                }
            }
            if h.ignored.is_some() && task.state != State::Unavailable {
                task.state = State::Ignored
            }
            h.project = if task.paths.len() == 1 {
                digest(&(
                    &self.index.salt,
                    task.paths[0].to_lowercase().replace('\\', "/"),
                ))
            } else if task.paths.is_empty() && !task.project.is_empty() {
                digest(&(&self.index.salt, task.kind, &task.project))
            } else {
                String::new()
            };
            s.task = task.clone();
            task.paths.clear();
            h.task = task;
        }
        self.sources = d.sources;
        self.warnings = d.warnings;
        self.last = Some(Instant::now());
        self.index.last_scan = chrono::Utc::now().timestamp();
        self.save(None)
    }
    fn current(&self, id: &Ref, disabled: bool) -> Result<&Header> {
        let h = self
            .items
            .get(&id.key)
            .filter(|h| h.task.id == *id && self.index.settings.enabled.contains(&h.task.kind))
            .context("会话版本已过期，请重新扫描")?;
        ensure!(
            disabled
                || self.sources.contains_key(&id.key)
                    && !matches!(h.task.state, State::Unavailable | State::Ignored),
            "来源不可用或会话已忽略"
        );
        Ok(h)
    }
    fn trial(
        &self,
        item: &Ref,
        space: &str,
        p: dj_studio::processing::Policy,
        model: &dyn Model,
    ) -> Result<String> {
        ensure!(
            self.job.is_none()
                && p.recipe == Some(dj_studio::processing::Recipe::Conversation)
                && !space.contains('/'),
            "请选择会话提炼模板，等待当前操作结束"
        );
        let h = self.current(item, false)?;
        let db = rusqlite::Connection::open_with_flags(
            self.library_home.join("knowledge.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        ensure!(
            super::processing::policy(&db, space)?.rev == p.rev,
            "策略已变化，请刷新"
        );
        let restricted = self.private_first
            || db
                .query_row(
                    "SELECT private FROM record_spaces WHERE name=?",
                    [space],
                    |r| r.get::<_, bool>(0),
                )
                .context("空间已删除，请刷新")?;
        let mut m = privacy::prepare(&self.sources[&item.key], &self.index.salt, false)?;
        m.evidence
            .retain(|e| matches!(e.role.as_str(), "user" | "assistant"));
        let history = History::load(&self.base, item)?;
        let first = if history
            .target
            .as_ref()
            .is_some_and(|(s, rev)| s == space && *rev == p.rev)
            && h.processed != item.revision
            && !history.docs
            && history.ids.len() < m.evidence.len()
            && history.ids.iter().zip(&m.evidence).all(|(a, b)| *a == b.id)
        {
            history.ids.len()
        } else {
            0
        };
        let n = m.evidence.len() - first;
        let blocked = if n == 0 {
            Some("没有可用的用户或助手消息")
        } else if restricted || m.restricted {
            Some("私密或敏感内容，仅允许本地解析")
        } else if !p.ask_ai {
            Some("策略已关闭 AI")
        } else if model.config().is_none() {
            Some("知识库 AI 已关闭或未配置模型")
        } else {
            None
        };
        let mode = if let Some(reason) = blocked {
            let eligible = claims::local(&m, first)
                .iter()
                .filter(|c| claims::has_support(c) && claims::numbers_supported(c))
                .count();
            format!("本地解析 · 预计 {eligible} 条可核实建议 · 提炼请求 0 次 · {reason}")
        } else {
            let parts = claims::Workflow::new(&m, first).progress.parts;
            if parts == 0 {
                "未选出可外发片段 · 提炼请求 0 次".to_owned()
            } else {
                format!("手动确认后使用模型 · 预计提炼请求 {parts} 次，合并与复核次数取决于候选")
            }
        };
        Ok(format!(
            "会话试跑 · {space} · {} · 预计 {n} 段 · {mode} · 实际请求 0 次，未保存",
            h.task.title.chars().take(36).collect::<String>()
        ))
    }
    fn check_target(&self, space: &str, rev: i64, external: bool) -> Result<bool> {
        use dj_studio::processing::{may_send, Recipe, Trigger};
        ensure!(
            !space.is_empty() && !space.contains('/') && !self.library_home.as_os_str().is_empty(),
            "请选择会话提炼空间"
        );
        let db = rusqlite::Connection::open_with_flags(
            self.library_home.join("knowledge.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let p = super::processing::policy(&db, space)?;
        ensure!(
            p.recipe == Some(Recipe::Conversation) && p.rev == rev,
            "会话策略已变更，请刷新后重新确认"
        );
        let restricted = self.private_first || super::processing::private_space(&db, space)?;
        ensure!(
            !external || may_send(Trigger::Manual, p.ask_ai, true, true, restricted),
            "该空间仅允许本地解析"
        );
        Ok(restricted)
    }
    fn start(
        &self,
        id: Ref,
        mode: Mode,
        docs: bool,
        consent: Option<String>,
        target: Option<(String, i64)>,
        model: &dyn Model,
        kb: &mut Knowledge,
    ) -> Result<Analysis> {
        let h = self.current(&id, false)?;
        if mode == Mode::Local {
            ensure!(
                !docs
                    && consent.is_none()
                    && matches!(h.task.state, State::New | State::Updated | State::Failed),
                "本地解析仅支持待处理会话"
            )
        } else {
            ensure!(
                consent.is_some() && consent == model.config().map(|x| x.1),
                "模型配置已变化，请重新确认"
            );
            ensure!(
                h.task.state != State::Done || h.task.published == 0 || mode == Mode::Manual,
                "核对已入库知识时需人工审核"
            )
        }
        let mut material = privacy::prepare(&self.sources[&id.key], &self.index.salt, docs)?;
        let mut history = History::load(&self.base, &id)?;
        if let Some((space, rev)) = &target {
            ensure!(
                matches!(mode, Mode::Manual | Mode::Local) && !docs,
                "会话提炼需要人工核实"
            );
            material.restricted |= self.check_target(space, *rev, mode == Mode::Manual)?;
        }
        // Compare against the entire source before excluding tool messages.
        // A disagreement needs review, but deleted evidence must be withdrawn.
        let manual_review = target.is_some() || history.target.is_some();
        if publication::suspend_affected(&mut history, &material, kb, manual_review)? {
            history.save(&self.base, &id)?;
        }
        if let Some((space, _)) = &target {
            material
                .evidence
                .retain(|e| matches!(e.role.as_str(), "user" | "assistant"));
            ensure!(
                !material.evidence.is_empty(),
                "没有可供提炼的用户或助手消息"
            );
            material.warnings.push(format!(
                "会话提炼 · {space} · 仅审核勾选的结论，普通知识仍需审核发布"
            ));
        }
        ensure!(
            mode == Mode::Local || !material.restricted,
            "检测到敏感或私密内容，请使用本地解析"
        );
        let append = history.target == target
            && h.processed != id.revision
            && !docs
            && !history.docs
            && !history.ids.is_empty()
            && history.ids.len() < material.evidence.len()
            && history
                .ids
                .iter()
                .zip(&material.evidence)
                .all(|(a, b)| a == &b.id);
        history.target = target;
        let start = if append { history.ids.len() } else { 0 };
        let mut pending = if append && !history.done && history.mode != Mode::Summary {
            history.review.claims.clone()
        } else {
            vec![]
        };
        pending.retain(|c| {
            !history
                .entries
                .iter()
                .any(|p| p.claim.id == c.id && !p.withdrawn)
        });
        for c in &mut pending {
            if c.reviewed {
                c.blocked = "会话已追加，请用模型重新分析后再核实".into()
            }
        }
        let workflow = if mode == Mode::Local {
            pending.extend(claims::local(&material, start));
            None
        } else {
            Some(claims::Workflow::new(&material, start))
        };
        Ok(Analysis {
            item: id,
            mode,
            docs,
            token: consent,
            material,
            history,
            pending,
            workflow,
            verified: false,
        })
    }
    fn verify(&self, item: &Ref, docs: bool, hash: &str) -> Result<()> {
        self.current(item, false)?;
        let m = privacy::prepare(&self.sources[&item.key], &self.index.salt, docs)?;
        ensure!(m.hash == hash, "会话或设计文档已变化，请重新扫描并核实");
        Ok(())
    }
    fn finish(&mut self, a: Analysis, kb: &mut Knowledge) -> Result<()> {
        let Analysis {
            item,
            mode,
            docs,
            material,
            mut history,
            mut pending,
            workflow,
            ..
        } = a;
        self.verify(&item, docs, &material.hash)?;
        let mut warnings = material.warnings.clone();
        if let Some(w) = workflow {
            pending.extend(w.claims);
            if w.discarded {
                warnings.push("已排除无效引用或复核不通过的候选".into())
            }
        }
        let mut candidates = claims::recheck(pending, &material);
        if mode != Mode::Summary {
            candidates.retain(|c| {
                !history
                    .entries
                    .iter()
                    .any(|p| p.claim.id == c.id && !p.withdrawn)
            })
        }
        if history.target.is_some() {
            for c in &mut candidates {
                if !claims::has_support(c)
                    || !claims::numbers_supported(c)
                    || !c.evidence.iter().any(|e| e.role == "user")
                {
                    c.blocked = "证据不足或仅为助手建议，请核对原会话".into();
                }
                for e in &c.evidence {
                    if let Some(i) = material.evidence.iter().position(|m| m.id == e.id) {
                        c.notes.push(format!(
                            "{} · 第 {} 条片段",
                            if e.role == "user" {
                                "用户请求"
                            } else {
                                "助手建议"
                            },
                            i + 1
                        ));
                    }
                }
            }
        }
        let previous = self.items[&item.key].processed;
        let mut task = self.items[&item.key].task.clone();
        if previous != 0 && previous != item.revision {
            warnings.push("会话已更新，请复核旧知识及关联证据".into())
        }
        history.review = Review {
            item: item.clone(),
            private_only: material.restricted,
            claims: candidates,
            warnings,
            previous: vec![],
        };
        history.ids = material.evidence.iter().map(|e| e.id.clone()).collect();
        history.hash = material.hash;
        history.mode = mode;
        history.docs = docs;
        task.state = State::Review;
        task.private_only = material.restricted;
        task.reason.clear();
        task.outcome.clear();
        if task.started == 0 {
            task.started = material
                .evidence
                .iter()
                .filter(|e| e.at != 0 && e.role != "document")
                .map(|e| e.at)
                .min()
                .unwrap_or_default()
        }
        if task.updated == 0 {
            task.updated = material
                .evidence
                .iter()
                .filter(|e| e.role != "document")
                .map(|e| e.at)
                .max()
                .unwrap_or_default()
        }
        match mode {
            Mode::Summary => {
                task.state = State::Done;
                task.outcome = "仅摘要".into()
            }
            Mode::Auto => self.auto(&mut task, &mut history, kb)?,
            _ if previous == item.revision
                && task.published > 0
                && history.review.claims.is_empty() =>
            {
                task.state = State::Done;
                task.outcome = "本次无新增".into()
            }
            _ => {}
        }
        history.counts(&mut task);
        history.done = task.state == State::Done;
        history.save(&self.base, &item)?;
        let h = self.items.get_mut(&item.key).unwrap();
        h.task = task;
        h.processed = item.revision;
        self.save(Some(&item))
    }
    fn view(&self, model: &dyn Model) -> View {
        let mut tasks = vec![];
        if self.job.is_none() {
            for (key, h) in &self.items {
                if !self.index.settings.enabled.contains(&h.task.kind) {
                    continue;
                }
                let mut task = h.task.clone();
                if let Some(s) = self.sources.get(key) {
                    task.paths = s.task.paths.clone()
                } else {
                    task.state = State::Unavailable;
                    task.reason = "本次未找到来源，请重新扫描".into()
                }
                tasks.push(task)
            }
            tasks.sort_by(|a, b| {
                b.updated
                    .max(b.started)
                    .cmp(&a.updated.max(a.started))
                    .then_with(|| a.title.cmp(&b.title))
                    .then_with(|| a.id.key.cmp(&b.id.key))
            })
        }
        View {
            settings: self.index.settings.clone(),
            tasks,
            last_scan: self.index.last_scan,
            model: model.config(),
            warnings: self.warnings.clone(),
            progress: self.job.as_ref().map(|j| j.progress().clone()),
            ..View::default()
        }
    }
    // Keep the full selection available to the native UI without raising
    // the private IPC frame limit. Evidence is sent only on the final page.
    fn page(&mut self, mut view: View, mut rows: VecDeque<Task>) -> Result<View> {
        // Retain room for the IPC envelope *and* the optional continuation
        // marker. Its random decimal width must never affect page safety.
        const PAGE_LIMIT: usize = dj_studio::FRAME_LIMIT - 4096 - 64;
        let mut size = serde_json::to_vec(&view)?.len();
        ensure!(size < PAGE_LIMIT, "审核内容太长，请缩小范围");
        let mut page = vec![];
        while let Some(task) = rows.front() {
            let n = serde_json::to_vec(task)?.len() + 1;
            if size + n >= PAGE_LIMIT {
                ensure!(!page.is_empty(), "清单条目太长，请缩小范围");
                let nonce = rand::random();
                let chunk = View {
                    tasks: page,
                    settings: view.settings.clone(),
                    more: Some(nonce),
                    tail: view.tail,
                    ..Default::default()
                };
                view.tail = true;
                self.remaining = Some((nonce, rows, view));
                return Ok(chunk);
            }
            size += n;
            page.push(rows.pop_front().expect("peeked task"));
        }
        view.tasks = page;
        Ok(view)
    }
    fn run(
        &mut self,
        base: &Path,
        kb: &mut Knowledge,
        model: &mut dyn Model,
        op: Op,
    ) -> Result<View> {
        if matches!(op, Op::TryDistill { .. }) {
            ensure!(
                self.base == base && !self.library_home.as_os_str().is_empty(),
                "请重新扫描会话"
            );
        }
        let fresh = self.load(base)?;
        if let Op::More(nonce) = op {
            let (_, rows, view) = self
                .remaining
                .take()
                .filter(|(token, _, _)| *token == nonce)
                .context("清单已过期，请刷新")?;
            return self.page(view, rows);
        }
        self.remaining = None;
        let mut notice = String::new();
        let mut failed = false;
        let mut review = None;
        let mut analyzing = None;
        if matches!(op, Op::Refresh) && self.job.is_some() {
            // Preserve active agent jobs on refresh instead of silently dropping them.
            let mut view = self.view(model);
            view.notice = "当前有进行中的会话任务，请等待完成或手动停止".into();
            return Ok(view);
        }
        if let Some(job) = self.job.as_ref() {
            ensure!(
                matches!(op,Op::Cancel(n)|Op::Next(n) if n==job.progress().nonce),
                "请先完成或停止当前会话任务"
            )
        }
        let result = (|| -> Result<()> {
            match op {
                Op::More(_) => unreachable!(),
                Op::Refresh | Op::Tick => {
                    if self.due()
                        || fresh
                            && self.index.settings.auto
                            && !self.index.settings.enabled.is_empty()
                    {
                        let d = self.discover();
                        self.scan_step(d)?
                    }
                }
                Op::Scan | Op::Root(..) | Op::Enable(..) | Op::EnableLocal | Op::Auto(..) => {
                    if !matches!(op, Op::Scan) {
                        self.configure(op)?
                    }
                    let d = self.discover();
                    self.scan_step(d)?;
                    notice = "已更新会话清单".into()
                }
                Op::Next(_) => match self.job.take().context("当前会话任务已结束")? {
                    Job::Scan(d) => {
                        self.scan_step(d)?;
                        notice = "已更新会话清单".into()
                    }
                    Job::Analyze(mut a) => {
                        analyzing = Some(a.item.clone());
                        ensure!(
                            a.token.is_some() && a.token == model.config().map(|x| x.1),
                            "模型配置已变化，请重新确认"
                        );
                        if let Some((space, rev)) = &a.history.target {
                            self.check_target(space, *rev, true)?;
                            self.verify(&a.item, a.docs, &a.material.hash)?;
                            crate::progress::check()?;
                        }
                        if a.verified {
                            self.finish(*a, kb)?;
                            notice = "模型解析完成".into()
                        } else {
                            let workflow = a.workflow.as_mut().unwrap();
                            if workflow.step(model, &a.material)? {
                                a.verified = true;
                                workflow.progress.stage = "核对来源并保存".into();
                                workflow.progress.part = 1;
                                workflow.progress.parts = 1;
                            }
                            self.job = Some(Job::Analyze(a))
                        }
                    }
                },
                Op::Cancel(_) => {
                    self.job = None;
                    notice = "已停止，未处理会话保留在列表中".into()
                }
                Op::Ignore(id, ignore) => {
                    self.current(&id, true)?;
                    let h = self.items.get_mut(&id.key).unwrap();
                    if ignore == Ignore::Restore {
                        if h.ignored.take().is_some() {
                            h.task.state = h.before_ignore
                        }
                    } else {
                        if h.ignored.is_none() {
                            h.before_ignore = h.task.state
                        }
                        h.ignored = Some(ignore);
                        h.task.state = State::Ignored;
                    }
                    self.save(Some(&id))?;
                }
                Op::TryDistill {
                    item,
                    space,
                    policy,
                    ..
                } => {
                    notice = self.trial(&item, &space, policy, model)?;
                }
                Op::Distill {
                    token: _,
                    item,
                    space,
                    rev,
                    mode,
                    consent,
                } => {
                    analyzing = Some(item.clone());
                    let a =
                        self.start(item, mode, false, consent, Some((space, rev)), model, kb)?;
                    if mode == Mode::Local {
                        self.finish(a, kb)?;
                        notice = "会话提炼完成，请核对原文证据".into()
                    } else {
                        self.job = Some(Job::Analyze(Box::new(a)))
                    }
                }
                Op::Parse {
                    item,
                    mode,
                    docs,
                    consent,
                } => {
                    analyzing = Some(item.clone());
                    let a = self.start(item, mode, docs, consent, None, model, kb)?;
                    if mode == Mode::Local {
                        self.finish(a, kb)?;
                        notice = "本地解析完成，请核对结论".into()
                    } else {
                        self.job = Some(Job::Analyze(Box::new(a)))
                    }
                }
                Op::Review(item) => review = Some(self.review(&item)?),
                Op::Publish {
                    item,
                    claims,
                    private,
                } => {
                    self.publish(&item, claims, private, kb)?;
                    notice = "已收录核实结论".into()
                }
                Op::Undo(item) => {
                    self.undo(&item, kb)?;
                    notice = "已撤销本版本自动入库，请重新核实".into()
                }
            }
            Ok(())
        })();
        if let Err(err) = result {
            let Some(id) = analyzing else { return Err(err) };
            let msg = err.to_string();
            let clean = msg
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>();
            let clean = clean.trim();
            // Preserve real sanitized errors (including HTTP/SQLite/timeout messages) instead of masking them.
            let has_path = clean.contains(":\\")
                || clean.contains("\\\\")
                || clean.contains("/Users/")
                || clean.contains("/home/");
            notice = if !clean.is_empty() && !has_path {
                clean.chars().take(180).collect()
            } else if !clean.is_empty() {
                "会话处理失败：来源路径或权限异常，请重新扫描并检查来源".into()
            } else {
                "会话处理失败，请重新扫描并检查来源".into()
            };
            failed = true;
            if let Some(h) = self.items.get_mut(&id.key).filter(|h| {
                h.task.id == id
                    && matches!(h.task.state, State::New | State::Updated | State::Failed)
            }) {
                h.task.state = if notice.contains("缺少最后一轮") {
                    State::Unavailable
                } else {
                    State::Failed
                };
                h.task.reason = notice.clone();
                self.save(Some(&id))?;
            }
        }
        let mut view = View {
            notice,
            review,
            failed,
            ..self.view(model)
        };
        let rows = std::mem::take(&mut view.tasks);
        self.page(view, rows.into())
    }
}
