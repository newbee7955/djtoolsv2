//! Trusted side of one signed native app. Only the selected services are linked.
#[cfg(feature = "knowledge")]
use crate::remote;
use crate::session;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/agents/mod.rs"]
pub(crate) mod agents;
#[cfg(feature = "album")]
#[path = "../../time-album/service/mod.rs"]
pub(crate) mod album_svc;
#[cfg(feature = "analyzer")]
#[path = "../../video-analyzer/service/mod.rs"]
pub(crate) mod analyzer_svc;
#[cfg(feature = "assist")]
#[path = "../../remote-assist/service/mod.rs"]
pub(crate) mod assist_svc;
#[cfg(feature = "clips")]
#[path = "../../clipboard-history/service/mod.rs"]
pub(crate) mod clips_svc;
#[cfg(feature = "lan")]
#[path = "../../lan-transfer/service/mod.rs"]
pub(crate) mod lan_svc;
#[cfg(feature = "picture")]
#[path = "../../image-editor/service/mod.rs"]
pub(crate) mod picture_svc;
#[cfg(feature = "recorder")]
#[path = "../../screen-recorder/service/mod.rs"]
pub(crate) mod recorder_svc;
#[cfg(feature = "stash")]
#[path = "../../drop-shelf/service/mod.rs"]
pub(crate) mod stash_svc;
#[cfg(feature = "storage")]
#[path = "../../object-storage/service/mod.rs"]
pub(crate) mod storage_svc;

#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/capture/mod.rs"]
mod capture;
#[cfg(any(feature = "downloader", feature = "analyzer"))]
#[path = "../../video-downloader/service/mod.rs"]
pub(crate) mod downloader_svc;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/processing.rs"]
pub(crate) mod processing;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/records/mod.rs"]
pub(crate) mod records;
#[cfg(feature = "samba")]
#[path = "../../samba-manager/service/mod.rs"]
pub(crate) mod samba_svc;
#[path = "../../settings/service/config.rs"]
mod settings;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/sources/mod.rs"]
pub(crate) mod sources;
use anyhow::{bail, ensure, Context, Result};
use dj_catalog::{candidate_for, Catalog};
#[cfg(feature = "knowledge")]
use dj_knowledge::Knowledge;
use dj_studio::{fs::Op as File, kb::Op as Note, *};
use dj_supervisor::Worker;
use dj_workspace::Workspace;
use ed25519_dalek::VerifyingKey;
use sha2::{Digest, Sha256};
use std::{
    path::{Path, PathBuf},
    time::Instant,
};

struct Panel {
    kind: Tool,
    db: Catalog,
    worker: Option<Worker>,
    pending_bundle: Option<(PathBuf, VerifyingKey)>,
}
fn launch(m: &dj_contract::Manifest, bytes: &[u8]) -> Result<Worker> {
    let actions = m
        .commands
        .iter()
        .filter_map(|c| c.id.split_once('.').map(|v| v.1.into()))
        .collect::<Vec<_>>();
    Worker::verified(bytes, &m.id, &m.version, rand::random(), &actions)
}
fn health(m: &dj_contract::Manifest, b: &[u8]) -> Result<()> {
    let mut w = launch(m, b)?;
    let action = if m.id == MD { "check" } else { "summarize" };
    let value = w
        .run(action, "# test", "", None)?
        .map_err(anyhow::Error::msg)?;
    ensure!(!value.trim().is_empty(), "插件启动测试失败");
    w.close();
    Ok(())
}
impl Panel {
    fn open(root: &Path, key: &VerifyingKey, kind: Tool) -> Result<Self> {
        Ok(Self {
            kind,
            db: Catalog::for_plugin(
                &crate::bridge::worker_cache(root)?
                    .join("panels")
                    .join(kind.id()),
                key,
                kind.id(),
            )?,
            worker: None,
            pending_bundle: None,
        })
    }
    fn deferred(root: &Path, key: &VerifyingKey, kind: Tool, repo: &Path) -> Result<Self> {
        let mut panel = Self::open(root, key, kind)?;
        panel.pending_bundle = Some((repo.to_path_buf(), *key));
        Ok(panel)
    }
    fn prepare_bundle(&mut self, repo: &Path, key: &VerifyingKey) -> Result<()> {
        let st = self.state(repo, key)?;
        if !st.digest.is_empty() {
            self.manage(Manage::Install { digest: st.digest }, repo, key)?;
        } else {
            ensure!(st.installed, "没有可验证的计算模块，请重新安装插件");
            if !st.enabled {
                self.manage(Manage::Enable(true), repo, key)?;
            }
        }
        Ok(())
    }
    fn state(&self, repo: &Path, key: &VerifyingKey) -> Result<State> {
        let s = self.db.state()?;
        let (available, digest) = candidate_for(repo, key, s.active.as_deref(), self.kind.id())
            .map(|(v, _, d, _)| (v, d))
            .unwrap_or_default();
        Ok(State {
            installed: s.active.is_some(),
            enabled: s.enabled && !self.db.quarantined()?,
            version: s.active.unwrap_or_default(),
            digest,
            available,
            previous: s.previous,
        })
    }
    fn stop(&mut self) {
        if let Some(w) = self.worker.take() {
            w.close()
        }
    }
    fn manage(&mut self, op: Manage, repo: &Path, key: &VerifyingKey) -> Result<()> {
        self.stop();
        match op {
            Manage::Install { digest } => {
                let (_, path, _, _) = candidate_for(
                    repo,
                    key,
                    self.db.state()?.active.as_deref(),
                    self.kind.id(),
                )
                .context("无可验证的新版本，请检查离线包")?;
                self.db.install_pinned(&path, Some(&digest), true, health)?;
            }
            Manage::Enable(on) => {
                if on {
                    let t = Instant::now();
                    let (m, b) = self.db.verified()?;
                    health(&m, &b)?;
                }
                self.db.enable(on)?;
            }
            Manage::Uninstall => self.db.uninstall()?,
            Manage::Rollback => self.db.rollback(health)?,
        }
        Ok(())
    }
    fn ensure_ready(&mut self) -> Result<&mut Worker> {
        if let Some((repo, key)) = self.pending_bundle.clone() {
            let t = Instant::now();
            self.prepare_bundle(&repo, &key)?;
            self.pending_bundle = None;
            dj_native::timing::current("worker_install_check", t);
        }
        let s = self.db.state()?;
        ensure!(
            s.active.is_some() && s.enabled && !self.db.quarantined()?,
            "请先在插件中心安装或启用{}",
            self.kind.label()
        );
        if self.worker.as_ref().is_some_and(|w| !w.alive()) {
            self.worker.take();
            self.db.record_crash()?;
            bail!("插件异常退出，请重试")
        }
        if self.worker.is_none() {
            let t = Instant::now();
            let (m, b) = self.db.verified()?;
            self.worker = Some(launch(&m, &b).inspect_err(|_| {
                let _ = self.db.record_crash();
            })?);
            dj_native::timing::current("worker_start", t);
        }
        Ok(self.worker.as_mut().unwrap())
    }
    fn run(
        &mut self,
        action: &str,
        text: &str,
        ext: &str,
        file: Option<std::fs::File>,
    ) -> Result<String> {
        let result = self.ensure_ready()?.run(action, text, ext, file);
        match result {
            Ok(r) => {
                self.db.clear_crashes()?;
                r.map_err(anyhow::Error::msg)
            }
            Err(_) => {
                self.stop();
                self.db.record_crash()?;
                bail!("插件超时或退出，请重试")
            }
        }
    }
}
struct Pending {
    nonce: u64,
    created: Instant,
    source: String,
    items: Vec<kb::Draft>,
}
pub struct Studio {
    #[cfg(feature = "knowledge")]
    scan: capture::Scan,

    #[cfg(feature = "knowledge")]
    query_cache: Option<query::EmbeddingPage>,
    #[cfg(feature = "knowledge")]
    fill_grant: Option<query::FillGrant>,
    #[cfg(feature = "knowledge")]
    source_pending: Option<sources::Pending>,
    #[cfg(feature = "knowledge")]
    agent_runtime: agents::Runtime,
    root: PathBuf,
    #[cfg(feature = "knowledge")]
    home: PathBuf,
    options: Options,
    ai: crate::ai::Service,
    prefs: crate::prefs::Service,
    restore: Option<settings::Restore>,
    startup_notice: String,
    initial_config: bool,
    profile: String,
    repo: PathBuf,
    key: VerifyingKey,
    #[cfg(feature = "markdown")]
    md: Panel,
    #[cfg(feature = "knowledge")]
    library: Panel,
    files: Workspace,
    #[cfg(feature = "knowledge")]
    kb: Knowledge,
    #[cfg(feature = "downloader")]
    downloader: downloader_svc::Service,
    #[cfg(feature = "samba")]
    samba: samba_svc::Service,
    #[cfg(feature = "album")]
    album: album_svc::Service,
    #[cfg(feature = "clips")]
    clips: clips_svc::Service,
    #[cfg(feature = "lan")]
    lan: lan_svc::Service,
    #[cfg(feature = "picture")]
    picture: picture_svc::Service,
    #[cfg(feature = "stash")]
    stash: stash_svc::Service,
    #[cfg(feature = "assist")]
    pub(super) assist: assist_svc::Service,
    #[cfg(feature = "analyzer")]
    analyzer: analyzer_svc::Service,
    #[cfg(feature = "storage")]
    storage: storage_svc::Service,
    #[cfg(feature = "recorder")]
    recorder: recorder_svc::Service,

    pending: Option<Pending>,
    summary: Option<(kb::Turn, Vec<(usize, usize)>)>,
}
include!("source_guard.rs");
fn clean_title(s: &str) -> String {
    Path::new(s)
        .file_stem()
        .and_then(|p| p.to_str())
        .unwrap_or("未命名")
        .chars()
        .take(128)
        .collect()
}
#[cfg(feature = "knowledge")]
pub(crate) fn kb_home(root: &Path) -> Result<PathBuf> {
    capture::storage::home(root)
}
impl Studio {
    #[cfg(feature = "knowledge")]
    pub(crate) fn kb_path(&self) -> PathBuf {
        self.home.clone()
    }
    pub fn new(root: &Path, profile: &str, repo: &Path, key: VerifyingKey) -> Result<Self> {
        let mut files = Workspace::open(root)?;
        let mut startup_notice = String::new();
        let prefs = if cfg!(feature = "settings") {
            crate::prefs::Service::open(root)?
        } else {
            crate::prefs::Service::consumer(
                root,
                cfg!(any(
                    feature = "knowledge",
                    feature = "markdown",
                    feature = "files"
                )),
                false,
                cfg!(feature = "knowledge"),
            )?
        };
        if let Some(path) = prefs.workspace() {
            if files.mount_writable(&path).is_err() {
                startup_notice = "自定义目录无法打开，本次回到豆角本地目录".into();
            }
        }
        let mut ai = if cfg!(any(feature = "settings", feature = "knowledge")) {
            crate::ai::Service::open(root)?
        } else {
            crate::ai::Service::inactive(root)
        };
        ai.set_proxy(prefs.proxy()?);
        let options = dj_profile::options(root)?;
        #[cfg(feature = "knowledge")]
        let home = kb_home(root).unwrap_or_else(|_| {
            startup_notice =
                "自定义知识库不可用，本次使用本机默认库。请在知识库设置重新选择目录。".into();
            root.to_path_buf()
        });

        Ok(Self {
            root: root.to_owned(),
            #[cfg(feature = "knowledge")]
            scan: Default::default(),

            #[cfg(feature = "knowledge")]
            query_cache: None,
            #[cfg(feature = "knowledge")]
            fill_grant: None,
            #[cfg(feature = "knowledge")]
            source_pending: None,
            #[cfg(feature = "knowledge")]
            agent_runtime: Default::default(),
            ai,
            prefs,
            options,
            restore: None,
            startup_notice,
            initial_config: true,
            profile: profile.into(),
            repo: repo.into(),
            key,
            #[cfg(feature = "markdown")]
            md: Panel::deferred(root, &key, Tool::Markdown, repo)?,
            #[cfg(feature = "knowledge")]
            library: Panel::deferred(root, &key, Tool::Knowledge, repo)?,
            files,
            #[cfg(feature = "knowledge")]
            kb: Knowledge::open(&home)?,
            #[cfg(feature = "knowledge")]
            home,
            #[cfg(feature = "downloader")]
            downloader: downloader_svc::Service::new(root),
            #[cfg(feature = "samba")]
            samba: samba_svc::Service::new(root),
            #[cfg(feature = "album")]
            album: album_svc::Service::new(root),
            #[cfg(feature = "clips")]
            clips: clips_svc::Service::new(root)?,
            #[cfg(feature = "lan")]
            lan: lan_svc::Service::new(root)?,
            #[cfg(feature = "picture")]
            picture: picture_svc::Service::new(root)?,
            #[cfg(feature = "stash")]
            stash: stash_svc::Service::new(root)?,
            #[cfg(feature = "assist")]
            assist: assist_svc::Service::new(root)?,
            #[cfg(feature = "analyzer")]
            analyzer: analyzer_svc::Service::new(root)?,
            #[cfg(feature = "storage")]
            storage: storage_svc::Service::new(root)?,
            #[cfg(feature = "recorder")]
            recorder: recorder_svc::Service::new(root)?,

            pending: None,
            summary: None,
        })
    }
    pub(crate) fn attach_pipe(&mut self, pipe: crate::progress::Pipe) {
        #[cfg(feature = "downloader")]
        self.downloader.attach_pipe(pipe.clone());
        #[cfg(feature = "samba")]
        self.samba.attach_pipe(pipe.clone());
        #[cfg(feature = "album")]
        self.album.attach_pipe(pipe.clone());
        let _ = pipe;
    }
    // Free only stateless helpers. Proposals, import previews, drafts, streams,
    // audit state and authorisations live in the controller.
    #[cfg(feature = "album")]
    pub(crate) fn album_stream(&mut self, action: &dj_studio::album::Op) -> bool {
        self.album.stream(action, &self.prefs)
    }
    pub(crate) fn release_workers(&mut self) -> bool {
        #[allow(unused_mut)]
        let mut released = false;
        #[cfg(feature = "album")]
        self.album.release_inactive();
        #[cfg(feature = "markdown")]
        if self.md.worker.as_ref().is_some_and(Worker::alive) {
            self.md.stop();
            released = true;
        }
        #[cfg(feature = "knowledge")]
        if self.library.worker.as_ref().is_some_and(Worker::alive) {
            self.library.stop();
            released = true;
        }
        released
    }
    pub fn stop(&mut self) {
        #[cfg(feature = "knowledge")]
        {
            self.source_pending = None;
            self.query_cache = None;
            self.summary = None;
            self.fill_grant = None;
        }
        #[cfg(feature = "markdown")]
        self.md.stop();
        #[cfg(feature = "knowledge")]
        self.library.stop();
        #[cfg(feature = "downloader")]
        self.downloader.shutdown();
        #[cfg(feature = "samba")]
        self.samba.shutdown();
        #[cfg(feature = "album")]
        self.album.stop();
        self.pending = None;
    }
    fn shelf(&self) -> Result<Box<Shelf>> {
        let apps = crate::bridge::apps();
        let state = |id: &str| {
            let ok = std::env::var_os("DOUJIAO_CHECK").is_none() && apps.iter().any(|a| a.id == id);
            State {
                installed: ok,
                enabled: ok,
                ..Default::default()
            }
        };
        Ok(Box::new(Shelf {
            profile: self.profile.clone(),
            md: state(MD),
            kb: state(KB),
        }))
    }
    pub(crate) fn prepare(root: &Path, repo: &Path, key: &VerifyingKey) -> Result<()> {
        #[cfg(any(feature = "markdown", feature = "knowledge"))]
        {
            let kind = if cfg!(feature = "markdown") {
                Tool::Markdown
            } else {
                Tool::Knowledge
            };
            let mut p = Panel::open(root, key, kind)?;
            p.prepare_bundle(repo, key)?;
            p.ensure_ready()?;
            p.stop();
        }
        Ok(())
    }
    #[cfg(feature = "knowledge")]
    pub(crate) fn deactivate(root: &Path, profile: &str) -> Result<()> {
        capture::disable(root, profile)
    }
    #[cfg(feature = "knowledge")]
    pub(crate) fn config_rpc(&mut self, name: &str, input: &str) -> Result<String> {
        match name {
            "config.export" => Ok(serde_json::to_string(&self.export_sources()?)?),
            "config.validate" => {
                self.validate_sources(&serde_json::from_str(input)?)?;
                Ok(String::new())
            }
            "config.import-mode" => {
                let (v, mode) = serde_json::from_str(input)?;
                self.import_sources_mode(v, mode)?;
                Ok(String::new())
            }
            "config.import" => {
                self.import_sources(serde_json::from_str(input)?)?;
                Ok(String::new())
            }
            "config.count" => Ok(self.kb.vector_count(input)?.to_string()),
            _ => bail!("未知的来源服务"),
        }
    }
    #[cfg(feature = "knowledge")]
    fn preview(&mut self, source: String, mut items: Vec<kb::Draft>) -> Result<Update> {
        if self.options.private_first {
            for draft in &mut items {
                draft.private = true;
            }
        }
        ensure!(!items.is_empty(), "没有可导入的资料");
        ensure!(
            items.len() <= kb::MAX_ITEMS
                && items.iter().map(|a| a.body.len()).sum::<usize>() <= kb::MAX_BATCH_BYTES,
            "本次导入最多 200 篇、正文合计 3 MiB"
        );
        let mut summary = format!(
            "已读取 {} 篇资料，将作为待审核内容收录。未审核正文不参与问答。\n",
            items.len()
        );
        for draft in items.iter().take(6) {
            summary.push_str(&format!(
                "\n• {}  ·  {} 字",
                draft.title.chars().take(46).collect::<String>(),
                draft.body.chars().count()
            ));
        }
        if items.len() > 6 {
            summary.push_str("\n…")
        }
        let nonce = rand::random();
        self.pending = Some(Pending {
            nonce,
            created: Instant::now(),
            source,
            items,
        });
        Ok(Update::Batch { nonce, summary })
    }
    pub fn apply(&mut self, op: Op) -> Result<Update> {
        if matches!(
            op,
            Op::Files(_)
                | Op::OpenExternal { .. }
                | Op::Mount { .. }
                | Op::Import { .. }
                | Op::Export { .. }
                | Op::PreviewBatch(_)
        ) {
            let file = std::fs::File::options()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(self.root.join("files.lock"))?;
            file.lock()?;
            self.files.reload()?;
            return self.dispatch(op);
        }
        self.dispatch(op)
    }
    fn dispatch(&mut self, op: Op) -> Result<Update> {
        use Op::*;
        if !cfg!(feature = "settings") {
            ensure!(
                !matches!(
                    &op,
                    Ai(_)
                        | Prefs(_)
                        | ExportConfig { .. }
                        | PreviewConfig { .. }
                        | RestoreConfig(_)
                        | CancelRestore
                        | DownloadModel(_)
                ),
                "请在内置应用设置中管理公共配置"
            );
            ensure!(
                cfg!(feature = "knowledge") || !matches!(&op, Configure(_)),
                "此插件无权更改通用偏好"
            );
        }
        let fresh = std::mem::take(&mut self.initial_config) && matches!(op, Start);
        if !fresh
            && matches!(
                op,
                Settings
                    | Start
                    | Ai(_)
                    | AskModel { .. }
                    | IndexStatus
                    | Digest { .. }
                    | DigestPage { .. }
                    | CheckCoverage { .. }
                    | FillVectors { .. }
                    | Rebuild(_)
                    | Hybrid { .. }
                    | Capture(_)
                    | Agents(_)
                    | Sources(_)
                    | Records(_)
            )
        {
            self.options = dj_profile::options(&self.root)?;
            if cfg!(feature = "knowledge") {
                self.prefs = crate::prefs::Service::consumer(&self.root, true, false, true)?;
            }
            if cfg!(any(feature = "knowledge", feature = "settings")) {
                self.ai = crate::ai::Service::open(&self.root)?;
                self.ai.set_proxy(self.prefs.proxy()?);
            }
        }
        if !op.keeps_digest() {
            self.summary = None;
        }
        #[cfg(feature = "knowledge")]
        {
            if !matches!(op, FillVectors { .. }) {
                self.fill_grant = None;
            }
            if !matches!(
                &op,
                Hybrid { .. }
                    | RelatedText { .. }
                    | DigestPage { .. }
                    | Knowledge(
                        Note::List {
                            filter: kb::Filter::Search,
                            ..
                        } | Note::Citation { .. }
                    )
                    | ChatPage(..)
                    | Sources(_)
                    | Records(_)
            ) {
                self.query_cache = None;
            }
        }
        if !matches!(op, Commit(_)) {
            self.pending = None;
        }
        if !matches!(op, RestoreConfig(_)) {
            self.restore = None;
        }

        match op {
            Start => {
                self.stop();
                let notice = std::mem::take(&mut self.startup_notice);
                Ok(Update::Ready {
                    profile: self.shelf()?,
                    configuration: self.configuration(notice)?,
                    files: if cfg!(any(feature = "files", feature = "markdown")) {
                        Box::new(self.files.handle(File::List { dir: String::new() })?)
                    } else {
                        Box::default()
                    },
                })
            }
            #[cfg(feature = "knowledge")]
            Agents(action) => self.agent_action(*action),
            #[cfg(feature = "knowledge")]
            Sources(action) => self.source_action(*action),
            #[cfg(feature = "knowledge")]
            Records(action) => self.record_action(*action),
            #[cfg(feature = "knowledge")]
            Capture(action) => self.capture_action(*action),
            Settings => Ok(Update::Configuration(self.configuration(String::new())?)),
            #[cfg(feature = "downloader")]
            Downloader(action) => {
                self.prefs = crate::prefs::Service::consumer(&self.root, false, true, true)?;
                let view = self.downloader.handle(*action, &self.prefs)?;
                Ok(Update::Downloader(Box::new(view)))
            }
            #[cfg(feature = "samba")]
            Samba(action) => {
                self.prefs = crate::prefs::Service::consumer(&self.root, false, true, false)?;
                let view = self.samba.handle(*action, &self.prefs)?;
                Ok(Update::Samba(Box::new(view)))
            }
            #[cfg(feature = "album")]
            Album(action) => {
                self.prefs = crate::prefs::Service::consumer(&self.root, false, true, true)?;
                if matches!(&*action, dj_studio::album::Op::AnalyzePhotoWithAi { .. }) {
                    self.ai = crate::ai::Service::open(&self.root)?;
                    self.ai.set_proxy(self.prefs.proxy()?);
                }
                let view = self.album.handle(*action, &mut self.ai, &self.prefs)?;
                Ok(Update::Album(Box::new(view)))
            }
            #[cfg(feature = "clips")]
            Clips(action) => Ok(Update::Clips(Box::new(self.clips.handle(*action)?))),
            #[cfg(feature = "lan")]
            Lan(action) => Ok(Update::Lan(Box::new(self.lan.handle(*action)?))),
            #[cfg(feature = "picture")]
            Picture(action) => Ok(Update::Picture(Box::new(self.picture.handle(*action)?))),
            #[cfg(feature = "stash")]
            Stash(action) => Ok(Update::Stash(Box::new(self.stash.handle(*action)?))),
            #[cfg(feature = "assist")]
            Assist(action) => Ok(Update::Assist(Box::new(self.assist.handle(*action)?))),
            #[cfg(feature = "analyzer")]
            Analyzer(action) => Ok(Update::Analyzer(Box::new(self.analyzer.handle(*action)?))),
            #[cfg(feature = "storage")]
            Storage(action) => Ok(Update::Storage(Box::new(self.storage.handle(*action)?))),
            #[cfg(feature = "recorder")]
            Recorder(action) => Ok(Update::Recorder(Box::new(self.recorder.handle(*action)?))),
            Tools(_) => bail!("工具请求由独立公共服务管理"),
            Configure(options) => self.configure(options),
            Ai(cmd) => Ok(Update::Ai(Box::new(self.ai.handle(*cmd)?))),
            Prefs(cmd) => {
                let view = self.prefs.handle(*cmd)?;
                self.ai.set_proxy(self.prefs.proxy()?);
                Ok(Update::Prefs(Box::new(view)))
            }
            ExportConfig {
                path,
                password,
                parts,
            } => self.export_config(&path, password, parts),
            PreviewConfig {
                path,
                password,
                parts,
                mode,
            } => self.preview_config(&path, password, parts, mode),
            RestoreConfig(nonce) => self.restore_config(nonce),
            CancelRestore => Ok(Update::Notice("已取消，配置未变更".into())),
            DownloadModel(id) => self.download_model(&id),
            #[cfg(feature = "knowledge")]
            RenameChat(..)
            | ChatPage(..)
            | Digest { .. }
            | DigestPage { .. }
            | CheckCoverage { .. }
            | FillVectors { .. }
            | RelatedText { .. }
            | ContinueDigest
            | IndexStatus
            | Rebuild(_)
            | Hybrid { .. }
            | AskModel { .. } => self.query(op),

            Manage(..) => bail!("请从插件中心管理安装包"),
            Linked { root, writable, op } => {
                ensure!(
                    matches!(&*op, Files(File::Open { .. } | File::Create { .. }))
                        && cfg!(feature = "markdown")
                        || matches!(&*op, PreviewBatch(_)) && cfg!(feature = "knowledge"),
                    "不支持此插件操作"
                );
                if let Some(path) = root {
                    safe_source(&Path::new(&path).join("folder-check"))?;
                    if writable && cfg!(feature = "markdown") {
                        self.files.mount_writable(Path::new(&path))?;
                    } else {
                        self.files.mount(Path::new(&path))?;
                    }
                } else {
                    self.files = Workspace::open(&self.root)?;
                }
                self.apply(*op)
            }
            #[cfg(feature = "files")]
            op @ (Files(File::Open { .. } | File::Create { .. }) | PreviewBatch(_)) => {
                let (root, writable) = self.files.share();
                let id = if matches!(op, PreviewBatch(_)) {
                    KB
                } else {
                    MD
                };
                crate::route(
                    id,
                    crate::Link::Document {
                        root,
                        writable,
                        op: Box::new(op),
                    },
                )?;
                Ok(Update::Notice("已发送到目标插件".into()))
            }
            #[cfg(feature = "markdown")]
            Propose { title, text } => {
                crate::route(KB, crate::Link::Proposal { title, text })?;
                Ok(Update::Notice("已交给知识库待审核".into()))
            }
            #[cfg(any(feature = "markdown", feature = "files"))]
            Files(_) | Mount { .. } | Import { .. } | Export { .. } => self.workspace(op),
            #[cfg(feature = "markdown")]
            SaveAs { .. } | Check(_) | OpenExternal { .. } => self.editor(op),
            #[cfg(feature = "knowledge")]
            _ => self.knowledge(op),
            #[cfg(not(feature = "knowledge"))]
            _ => bail!("此操作属于其他插件，请从插件中心打开"),
        }
    }
}
#[cfg(feature = "markdown")]
#[path = "../../markdown-editor/service/ops.rs"]
mod editor_ops;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/ops.rs"]
mod kb_ops;
#[cfg(any(feature = "files", feature = "markdown"))]
#[path = "../../file-workspace/service/ops.rs"]
mod workspace_ops;

#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/smoke.rs"]
mod knowledge_smoke;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/query.rs"]
mod query;
#[cfg(feature = "knowledge")]
pub use knowledge_smoke::check;
#[cfg(feature = "markdown")]
#[path = "../../markdown-editor/service/smoke.rs"]
mod markdown_smoke;
#[cfg(feature = "markdown")]
pub use markdown_smoke::check;
#[cfg(feature = "settings")]
#[path = "../../settings/service/smoke.rs"]
mod settings_smoke;
#[cfg(feature = "settings")]
pub use settings_smoke::check;
#[cfg(feature = "downloader")]
#[path = "../../video-downloader/service/smoke.rs"]
mod downloader_smoke;
#[cfg(feature = "downloader")]
pub use downloader_smoke::check;
#[cfg(feature = "samba")]
#[path = "../../samba-manager/service/smoke.rs"]
mod samba_smoke;
#[cfg(feature = "samba")]
pub use samba_smoke::check;
#[cfg(feature = "album")]
#[path = "../../time-album/service/smoke.rs"]
mod album_smoke;
#[cfg(feature = "album")]
pub use album_smoke::check;

#[cfg(all(test, any(feature = "knowledge", feature = "markdown")))]
mod demand_tests {
    use super::*;
    #[test]
    fn unused_calculation_module_waits_for_real_work_and_failure_is_retryable() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = dj_native::public_key()?;
        let dir = tmp.path();
        let module = if cfg!(feature = "markdown") {
            Tool::Markdown
        } else {
            Tool::Knowledge
        };
        let mut panel = Panel::deferred(dir, &key, module, &dir.join("empty"))?;
        assert!(panel.worker.is_none());
        assert!(panel.pending_bundle.is_some());
        assert!(panel.ensure_ready().is_err());
        assert!(panel.pending_bundle.is_some());
        assert!(panel.worker.is_none());
        Ok(())
    }
}
