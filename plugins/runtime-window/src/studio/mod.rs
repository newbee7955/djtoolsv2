use super::*;
use dj_studio::{fs, kb, Manage, Op, Shelf, Tool, Update};
use dj_studio::{Appearance, Home, Options, Parts, Shortcut};
use fs::Op as F;
use kb::{Action as A, Filter, Op as K};
use std::collections::HashMap;
use std::time::Duration;
#[cfg(feature = "album")]
#[path = "../../../time-album/ui/mod.rs"]
mod album;
#[cfg(feature = "analyzer")]
#[path = "../../../video-analyzer/ui/mod.rs"]
mod analyzer;
#[cfg(feature = "assist")]
#[path = "../../../remote-assist/ui/mod.rs"]
mod assist;
#[cfg(feature = "clips")]
#[path = "../../../clipboard-history/ui/mod.rs"]
mod clips;
#[cfg(feature = "lan")]
#[path = "../../../lan-transfer/ui/mod.rs"]
mod lan;
#[cfg(feature = "picture")]
#[path = "../../../image-editor/ui/mod.rs"]
mod picture;
#[cfg(feature = "recorder")]
#[path = "../../../screen-recorder/ui/mod.rs"]
mod recorder;
#[cfg(feature = "stash")]
#[path = "../../../drop-shelf/ui/mod.rs"]
mod stash;
#[cfg(feature = "storage")]
#[path = "../../../object-storage/ui/mod.rs"]
mod storage;

#[cfg(feature = "downloader")]
#[path = "../../../video-downloader/ui/mod.rs"]
mod downloader;
#[cfg(feature = "markdown")]
#[path = "../../../markdown-editor/ui/mod.rs"]
mod editor;
#[cfg(feature = "files")]
#[path = "../../../file-workspace/ui/mod.rs"]
mod files;
#[cfg(feature = "knowledge")]
#[path = "../../../knowledge-base/ui/mod.rs"]
mod knowledge;
mod layout;
#[cfg(feature = "samba")]
#[path = "../../../samba-manager/ui/mod.rs"]
mod samba;
#[cfg(feature = "settings")]
#[path = "../../../settings/ui/mod.rs"]
mod settings;
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Page {
    Files,
    Editor,
    Library,
    Records,
    Timeline,
    Agents,
    Capture,
    Article,
    Compose,
    Ask,
    Connections,
    KnowledgeSettings,
    Settings,
    Plugins,
    Legacy,
    #[cfg(feature = "downloader")]
    Downloader,
    #[cfg(feature = "samba")]
    Samba,
    #[cfg(feature = "album")]
    Album,
    Clips,
    Lan,
    Picture,
    Stash,
    Assist,
    Analyzer,
    Storage,
    Recorder,
}
#[derive(Copy, Clone, PartialEq)]
enum Mode {
    Instant,
    Source,
    Split,
    Preview,
}
#[derive(Copy, Clone, PartialEq)]
enum Pane {
    Documents,
    Write,
    Find,
    Outline,
    Versions,
    Table,
    Check,
}
#[derive(Copy, Clone, PartialEq)]
enum List {
    Folder,
    Recent,
    Starred,
    Trash,
    Drafts,
    Search,
}
#[derive(Clone, Copy)]
enum Name {
    New,
    Folder,
    Move,
    Copy,
}
type Field = &'static str;
type Ctx<'a> = Context<'a, Desktop>;
pub(crate) struct Book {
    page: Page,
    started: bool,
    options: Options,
    ai: dj_studio::ai::View,
    #[cfg(feature = "settings")]
    ai_panel: settings::ai::Panel,
    prefs: dj_studio::prefs::View,
    #[cfg(feature = "settings")]
    prefs_panel: settings::prefs::Panel,
    tools: dj_studio::tools::View,
    #[cfg(feature = "settings")]
    tools_panel: settings::ai_tools::Panel,
    #[cfg(feature = "settings")]
    section: settings::Section,
    #[cfg(feature = "settings")]
    theme_editor: settings::theme::Editor,
    #[cfg(feature = "settings")]
    collapsed: [bool; 4],
    parts: Parts,
    restore_mode: dj_studio::RestoreMode,
    count: usize,
    shelf: Shelf,
    files: fs::View,
    #[cfg(feature = "markdown")]
    document_scroll: UniformListScrollHandle,
    lib: kb::View,
    filter: Filter,
    query: String,
    fields: HashMap<Field, Entity<InputState>>,
    #[cfg(feature = "markdown")]
    inline: Entity<TextareaState>,
    inline_range: std::ops::Range<usize>,
    inline_scroll: ScrollHandle,
    autosave: bool,
    ignored_version: String,
    saving_document: bool,
    editor: Entity<TextareaState>,
    body: Entity<TextareaState>,
    diff: Entity<TextareaState>,
    doc: Option<fs::Document>,
    dirty: bool,
    revision: u64,
    drafted: u64,
    drafting: Option<u64>,
    forget_on_success: bool,
    finish: bool,
    quit: bool,
    mode: Mode,
    pane: Pane,
    list: List,
    selected: String,
    op: Option<Name>,
    history: Vec<fs::Revision>,
    checked: String,
    editing: Option<i64>,
    private: bool,
    #[cfg(feature = "knowledge")]
    records: dj_studio::records::View,
    #[cfg(feature = "knowledge")]
    records_panel: knowledge::records::Panel,
    #[cfg(feature = "knowledge")]
    sources: dj_studio::sources::View,
    #[cfg(feature = "knowledge")]
    sources_panel: knowledge::sources::Panel,
    #[cfg(feature = "knowledge")]
    agents: dj_studio::agents::View,
    #[cfg(feature = "knowledge")]
    agents_panel: knowledge::agents::Panel,
    #[cfg(feature = "knowledge")]
    capture: dj_studio::capture::View,
    #[cfg(feature = "knowledge")]
    capture_panel: knowledge::capture::Panel,

    external: bool,
    chat_id: Option<i64>,
    partial: String,
    cancellable: bool,
    busy_percent: Option<u8>,
    busy_seq: u64,
    busy_visible: bool,
    background_poll: bool,
    #[cfg(feature = "knowledge")]
    filters_panel: knowledge::filters::Panel,
    digest: Option<kb::Turn>,
    #[cfg(feature = "downloader")]
    dl: dj_studio::downloader::View,
    #[cfg(feature = "downloader")]
    dl_panel: downloader::Panel,
    #[cfg(feature = "samba")]
    smb: dj_studio::samba::View,
    #[cfg(feature = "samba")]
    smb_panel: samba::Panel,
    #[cfg(feature = "album")]
    album: dj_studio::album::View,
    #[cfg(feature = "album")]
    album_panel: album::Panel,
    #[cfg(feature = "clips")]
    clips_panel: clips::Panel,
    #[cfg(feature = "clips")]
    clips: dj_studio::clips::View,
    #[cfg(feature = "lan")]
    lan_panel: lan::Panel,
    #[cfg(feature = "lan")]
    lan: dj_studio::lan::View,
    #[cfg(feature = "picture")]
    picture_panel: picture::Panel,
    #[cfg(feature = "picture")]
    picture: dj_studio::picture::View,
    #[cfg(feature = "stash")]
    stash_panel: stash::Panel,
    #[cfg(feature = "stash")]
    stash: dj_studio::stash::View,
    #[cfg(feature = "assist")]
    assist_panel: assist::Panel,
    #[cfg(feature = "assist")]
    assist: dj_studio::assist::View,
    #[cfg(feature = "analyzer")]
    analyzer_panel: analyzer::Panel,
    #[cfg(feature = "analyzer")]
    analyzer: dj_studio::analyzer::View,
    #[cfg(feature = "storage")]
    storage_panel: storage::Panel,
    #[cfg(feature = "storage")]
    storage: dj_studio::storage::View,
    #[cfg(feature = "recorder")]
    recorder_panel: recorder::Panel,
    #[cfg(feature = "recorder")]
    recorder: dj_studio::recorder::View,

    after: Option<Box<Op>>,
    next: Option<Page>,
    return_to: Page,
}
impl Book {
    pub(crate) fn download_dir(&self) -> &str {
        &self.prefs.downloads
    }
    fn unsynced(&self) -> bool {
        if self.dirty {
            self.drafted != self.revision
        } else {
            self.drafted != 0
        }
    }
    fn forget_doc(&mut self) {
        self.doc = None;
        self.dirty = false;
        self.drafted = 0;
        self.drafting = None;
        self.revision += 1;
        self.history.clear();
        self.checked.clear();
    }
    pub fn is_legacy(&self) -> bool {
        self.page == Page::Legacy
    }
    pub fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let mut fields = HashMap::new();
        for (id, label) in [
            ("path", "名称或相对路径，如 读书/摘要.md"),
            #[cfg(not(feature = "markdown"))]
            ("files", "搜索文件名和正文"),
            #[cfg(feature = "markdown")]
            ("files", "搜索当前目录中的名称"),
            ("find", "查找"),
            #[cfg(feature = "markdown")]
            ("version-name", "里程碑名称或 Git 提交说明"),
            ("replace", "替换为"),
            ("query", "搜索标题、标签或正文"),
            ("title", "资料标题"),
            ("category", "分类，如 项目资料"),
            ("tags", "标签，用逗号分隔"),
            ("ask", "向已发布且可用的资料提问"),
            ("chat-name", "对话名称"),
            ("backup-pass", "至少 8 个字符的备份密码"),
            ("backup-confirm", "再次输入密码（导出时使用）"),
        ] {
            fields.insert(
                id,
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(label)
                        .masked(matches!(id, "token" | "backup-pass" | "backup-confirm"))
                }),
            );
        }
        Self {
            page: Page::Files,
            started: false,
            options: Options::default(),
            ai: Default::default(),
            prefs: Default::default(),
            #[cfg(feature = "settings")]
            ai_panel: settings::ai::Panel::new(w, cx),
            #[cfg(feature = "settings")]
            prefs_panel: settings::prefs::Panel::new(w, cx),
            tools: Default::default(),
            #[cfg(feature = "settings")]
            tools_panel: settings::ai_tools::Panel::new(w, cx),
            #[cfg(feature = "settings")]
            section: settings::Section::General,
            #[cfg(feature = "settings")]
            theme_editor: settings::theme::Editor::new(w, cx),
            #[cfg(feature = "settings")]
            collapsed: [false; 4],
            parts: Parts::default(),
            restore_mode: dj_studio::RestoreMode::Overwrite,
            count: 0,
            shelf: Shelf::default(),
            files: fs::View::default(),
            lib: kb::View::default(),
            filter: Filter::All,
            query: String::new(),
            fields,
            #[cfg(feature = "markdown")]
            inline: cx.new(|cx| TextareaState::new(w, cx)),
            inline_range: 0..0,
            inline_scroll: ScrollHandle::new(),
            autosave: false,
            ignored_version: String::new(),
            saving_document: false,
            editor: cx.new(|cx| TextareaState::new(w, cx).placeholder("写下你的内容…")),
            body: cx.new(|cx| TextareaState::new(w, cx).placeholder("正文，支持 Markdown")),
            diff: cx.new(|cx| TextareaState::new(w, cx).placeholder("选择历史版本查看差异")),
            doc: None,
            dirty: false,
            revision: 0,
            drafted: 0,
            drafting: None,
            forget_on_success: false,
            finish: false,
            quit: false,
            mode: Mode::Split,
            pane: Pane::Write,
            list: List::Folder,
            selected: String::new(),
            op: None,
            #[cfg(feature = "markdown")]
            document_scroll: Default::default(),
            history: vec![],
            checked: String::new(),
            editing: None,
            private: false,
            #[cfg(feature = "knowledge")]
            records: Default::default(),
            #[cfg(feature = "knowledge")]
            records_panel: knowledge::records::Panel::new(w, cx),
            #[cfg(feature = "knowledge")]
            sources: Default::default(),
            #[cfg(feature = "knowledge")]
            sources_panel: knowledge::sources::Panel::new(w, cx),
            #[cfg(feature = "knowledge")]
            agents: Default::default(),
            #[cfg(feature = "knowledge")]
            agents_panel: knowledge::agents::Panel::new(w, cx),
            #[cfg(feature = "knowledge")]
            capture: Default::default(),
            #[cfg(feature = "knowledge")]
            capture_panel: knowledge::capture::Panel::new(w, cx),

            external: false,
            chat_id: None,
            partial: String::new(),
            cancellable: false,
            busy_percent: None,
            busy_seq: 0,
            busy_visible: false,
            background_poll: false,
            #[cfg(feature = "knowledge")]
            filters_panel: knowledge::filters::Panel::new(w, cx),
            digest: None,
            #[cfg(feature = "downloader")]
            dl: Default::default(),
            #[cfg(feature = "downloader")]
            dl_panel: downloader::Panel::new(w, cx),
            #[cfg(feature = "samba")]
            smb: Default::default(),
            #[cfg(feature = "samba")]
            smb_panel: samba::Panel::new(w, cx),
            #[cfg(feature = "album")]
            album: Default::default(),
            #[cfg(feature = "album")]
            album_panel: album::Panel::new(w, cx),
            #[cfg(feature = "clips")]
            clips_panel: clips::Panel::new(w, cx),
            #[cfg(feature = "clips")]
            clips: Default::default(),
            #[cfg(feature = "lan")]
            lan_panel: lan::Panel::new(w, cx),
            #[cfg(feature = "lan")]
            lan: Default::default(),
            #[cfg(feature = "picture")]
            picture_panel: picture::Panel::new(w, cx),
            #[cfg(feature = "picture")]
            picture: Default::default(),
            #[cfg(feature = "stash")]
            stash_panel: stash::Panel::new(w, cx),
            #[cfg(feature = "stash")]
            stash: Default::default(),
            #[cfg(feature = "assist")]
            assist_panel: assist::Panel::new(w, cx),
            #[cfg(feature = "assist")]
            assist: Default::default(),
            #[cfg(feature = "analyzer")]
            analyzer_panel: analyzer::Panel::new(w, cx),
            #[cfg(feature = "analyzer")]
            analyzer: Default::default(),
            #[cfg(feature = "storage")]
            storage_panel: storage::Panel::new(w, cx),
            #[cfg(feature = "storage")]
            storage: Default::default(),
            #[cfg(feature = "recorder")]
            recorder_panel: recorder::Panel::new(w, cx),
            #[cfg(feature = "recorder")]
            recorder: Default::default(),

            after: None,
            next: None,
            return_to: Page::Library,
        }
    }
}
fn capture_work(action: &dj_studio::capture::Op) -> &dj_studio::capture::Op {
    match action {
        dj_studio::capture::Op::Confirm(inner, _) => inner,
        other => other,
    }
}
fn is_background_poll(op: &Op) -> bool {
    match op {
        Op::Agents(action) => matches!(**action, dj_studio::agents::Op::Tick),
        Op::Sources(action) => matches!(**action, dj_studio::sources::Op::Poll(_)),
        _ => false,
    }
}
fn is_cancellable(op: &Op) -> bool {
    match op {
        Op::Digest { .. }
        | Op::DigestPage { .. }
        | Op::RelatedText { .. }
        | Op::CheckCoverage { .. }
        | Op::FillVectors { .. }
        | Op::AskModel { .. }
        | Op::DownloadModel(_)
        | Op::Rebuild(_)
        | Op::Hybrid { .. } => true,
        Op::Sources(action) => matches!(
            &**action,
            dj_studio::sources::Op::Test(_)
                | dj_studio::sources::Op::Discover(_)
                | dj_studio::sources::Op::Start(_, _)
                | dj_studio::sources::Op::Scan(_)
                | dj_studio::sources::Op::Resync(_, _)
                | dj_studio::sources::Op::Retry(_)
                | dj_studio::sources::Op::Trial { .. }
        ),
        Op::Agents(action) => matches!(
            &**action,
            dj_studio::agents::Op::Scan
                | dj_studio::agents::Op::Next(_)
                | dj_studio::agents::Op::Parse { .. }
                | dj_studio::agents::Op::TryDistill { .. }
                | dj_studio::agents::Op::Distill { .. }
        ),
        Op::Records(action) => matches!(
            &**action,
            dj_studio::records::Op::Assist { .. } | dj_studio::records::Op::Export { .. }
        ),
        Op::Ai(action) => matches!(&**action, dj_studio::ai::Op::ImportLocal { .. }),
        Op::Prefs(action) => matches!(
            &**action,
            dj_studio::prefs::Op::DownloadMedia { .. }
                | dj_studio::prefs::Op::OfficialMedia
                | dj_studio::prefs::Op::DownloadHostUpdate
                | dj_studio::prefs::Op::AlbumModelDownload(_)
                | dj_studio::prefs::Op::AlbumModelVerify(_)
                | dj_studio::prefs::Op::AlbumModelImportZip(_)
                | dj_studio::prefs::Op::AlbumModelImportDir(_)
                | dj_studio::prefs::Op::Package(Some(_))
                | dj_studio::prefs::Op::CheckUpdate
                | dj_studio::prefs::Op::InstallUpdate
        ),
        Op::Capture(action) => matches!(
            capture_work(action),
            dj_studio::capture::Op::Queue
                | dj_studio::capture::Op::Scan(_)
                | dj_studio::capture::Op::Preview { .. }
                | dj_studio::capture::Op::ApplyPreview { .. }
                | dj_studio::capture::Op::Process { .. }
                | dj_studio::capture::Op::ProcessTo { .. }
                | dj_studio::capture::Op::Retry(_)
                | dj_studio::capture::Op::Reindex
        ),
        Op::Album(action) => matches!(
            &**action,
            dj_studio::album::Op::CopyOriginal(_) | dj_studio::album::Op::AnalyzePhotoWithAi { .. }
        ),
        _ => false,
    }
}

#[cfg(test)]
mod capture_tests {
    use super::{is_cancellable, Op};
    #[test]
    fn cancellation_reaches_explorer_and_wrapped_batch_work() {
        use dj_studio::capture::Op as Capture;
        let can_cancel = |op| is_cancellable(&Op::Capture(Box::new(op)));
        assert!(can_cancel(Capture::Queue));
        let process = Capture::ProcessTo {
            token: 42,
            index: 0,
            archive: None,
            category: String::new(),
            private: true,
        };
        assert!(can_cancel(Capture::Confirm(
            Box::new(process),
            Default::default()
        )));
        assert!(!can_cancel(Capture::Confirm(
            Box::new(Capture::DropScan),
            Default::default()
        )));
    }
    #[test]
    fn background_poll_and_cancellable_ops() {
        use super::is_background_poll;
        use dj_studio::{agents::Op as A, records::Op as R, sources::Op as S};
        assert!(is_background_poll(&Op::Agents(Box::new(A::Tick))));
        assert!(is_background_poll(&Op::Sources(Box::new(S::Poll(7)))));
        assert!(!is_background_poll(&Op::Agents(Box::new(A::Scan))));
        assert!(!is_background_poll(&Op::Sources(Box::new(S::Refresh))));
        assert!(is_cancellable(&Op::Sources(Box::new(S::Start(
            1,
            dj_studio::sources::Mode::Plan
        )))));
        assert!(!is_cancellable(&Op::Sources(Box::new(S::Delete(1)))));
        assert!(is_cancellable(&Op::Agents(Box::new(A::Scan))));
        assert!(is_cancellable(&Op::Agents(Box::new(A::Next(9)))));
        assert!(!is_cancellable(&Op::Agents(Box::new(A::Ignore(
            Default::default(),
            dj_studio::agents::Ignore::Revision
        )))));
        assert!(is_cancellable(&Op::Records(Box::new(R::Export {
            selected: vec![],
            target: String::new(),
        }))));
        assert!(!is_cancellable(&Op::Records(Box::new(R::Restore {
            id: 1,
            version: 1,
        }))));
    }
}

fn is_immediate_busy(op: &Op) -> bool {
    is_cancellable(op)
        || match op {
            Op::Export { .. }
            | Op::ExportConfig { .. }
            | Op::PreviewConfig { .. }
            | Op::RestoreConfig(_) => true,
            Op::Prefs(action) => matches!(
                &**action,
                dj_studio::prefs::Op::TestNetwork
                    | dj_studio::prefs::Op::CheckHostUpdate
                    | dj_studio::prefs::Op::ApplyHostUpdate
                    | dj_studio::prefs::Op::DiscardHostUpdate
                    | dj_studio::prefs::Op::CheckMedia
                    | dj_studio::prefs::Op::ImportMedia(_)
                    | dj_studio::prefs::Op::ProbeMedia { .. }
            ),
            Op::Samba(action) => matches!(
                &**action,
                dj_studio::samba::Op::Connect { .. }
                    | dj_studio::samba::Op::TestConnection { .. }
                    | dj_studio::samba::Op::ListDir { .. }
                    | dj_studio::samba::Op::SyncDryRun { .. }
                    | dj_studio::samba::Op::SyncRecoverIgnored { .. }
            ),
            Op::Album(action) => matches!(
                &**action,
                dj_studio::album::Op::TestS3Connection(_)
                    | dj_studio::album::Op::ListS3Buckets(_)
                    | dj_studio::album::Op::AddLocalSource(_)
                    | dj_studio::album::Op::RescanActive { .. }
                    | dj_studio::album::Op::ConnectS3Source(_)
            ),
            _ => false,
        }
}

fn busy_label(op: &Op) -> &'static str {
    match op {
        Op::DownloadModel(_) => "正在连接下载本地向量模型…",
        Op::Rebuild(_) => "正在重建向量索引…",
        Op::AskModel { .. } | Op::Digest { .. } | Op::DigestPage { .. } => "正在等待模型响应…",
        Op::Hybrid { .. } | Op::RelatedText { .. } => "正在检索知识库…",
        Op::CheckCoverage { .. } => "正在检查语义索引覆盖情况…",
        Op::FillVectors { .. } => "正在补建语义索引…",
        Op::Export { .. } | Op::ExportConfig { .. } => "正在导出备份…",
        Op::PreviewConfig { .. } => "正在读取备份清单…",
        Op::RestoreConfig(_) => "正在恢复备份…",
        Op::Ai(action) => match &**action {
            dj_studio::ai::Op::ImportLocal { .. } => "正在校验并导入本地模型…",
            dj_studio::ai::Op::Discover(_) => "正在获取模型列表…",
            dj_studio::ai::Op::ProbeOllama(_) => "正在探测本机 Ollama…",
            dj_studio::ai::Op::TestChat(_)
            | dj_studio::ai::Op::TestVision(_)
            | dj_studio::ai::Op::TestEmbedding(_) => "正在测试模型连接…",
            _ => "正在处理…",
        },
        Op::Prefs(action) => match &**action {
            dj_studio::prefs::Op::AlbumModelDownload(_) => "正在下载相册本地模型…",
            dj_studio::prefs::Op::AlbumModelVerify(_) => "正在校验相册模型完整性…",
            dj_studio::prefs::Op::AlbumModelImportZip(_)
            | dj_studio::prefs::Op::AlbumModelImportDir(_) => "正在导入并校验相册模型…",
            dj_studio::prefs::Op::OfficialMedia | dj_studio::prefs::Op::DownloadMedia { .. } => {
                "正在下载 FFmpeg 组件…"
            }
            dj_studio::prefs::Op::ImportMedia(_) | dj_studio::prefs::Op::ProbeMedia { .. } => {
                "正在校验 FFmpeg 组件…"
            }
            dj_studio::prefs::Op::CheckHostUpdate => "正在检查官方更新…",
            dj_studio::prefs::Op::DownloadHostUpdate => "正在下载官方更新包…",
            dj_studio::prefs::Op::ApplyHostUpdate => "正在校验并准备切换新版本…",
            dj_studio::prefs::Op::DiscardHostUpdate => "正在清除更新缓存…",
            dj_studio::prefs::Op::Package(_) | dj_studio::prefs::Op::CheckUpdate => {
                "正在校验更新包…"
            }
            dj_studio::prefs::Op::InstallUpdate => "正在准备安装更新…",
            dj_studio::prefs::Op::TestNetwork => "正在测试网络连接…",
            _ => "正在处理…",
        },
        Op::Capture(action) => match capture_work(action) {
            dj_studio::capture::Op::Queue | dj_studio::capture::Op::Scan(_) => {
                "正在扫描待收录文件…"
            }
            dj_studio::capture::Op::Preview { .. } => "正在本地试跑，未收录资料…",
            dj_studio::capture::Op::Process { .. }
            | dj_studio::capture::Op::ProcessTo { .. }
            | dj_studio::capture::Op::ApplyPreview { .. } => "正在解析并收录文件…",
            dj_studio::capture::Op::Retry(_) => "正在重试收录任务…",
            dj_studio::capture::Op::Reindex => "正在重建收录索引…",
            _ => "正在处理…",
        },
        Op::Samba(action) => match &**action {
            dj_studio::samba::Op::Connect { .. } => "正在连接 Samba 共享…",
            dj_studio::samba::Op::TestConnection { .. } => "正在测试 Samba 连接…",
            dj_studio::samba::Op::ListDir { .. } => "正在读取远程目录…",
            dj_studio::samba::Op::SyncDryRun { .. } => "正在扫描并生成试跑预览…",
            dj_studio::samba::Op::SyncRecoverIgnored { .. } => "正在恢复文件…",
            _ => "正在处理…",
        },
        Op::Album(action) => match &**action {
            dj_studio::album::Op::AddLocalSource(_) => "正在添加相册并启动后台扫描…",
            dj_studio::album::Op::RescanActive { .. } => "正在启动后台重新扫描…",
            dj_studio::album::Op::ConnectS3Source(_) => "正在挂载对象存储并启动扫描…",
            dj_studio::album::Op::TestS3Connection(_) => "正在测试对象存储连接…",
            dj_studio::album::Op::ListS3Buckets(_) => "正在获取存储桶列表…",
            dj_studio::album::Op::CopyOriginal(_) => "正在读取原图…",
            dj_studio::album::Op::AnalyzePhotoWithAi { .. } => "正在等待 AI 视觉分析…",
            _ => "正在处理…",
        },
        _ => "正在处理…",
    }
}

fn name(s: &str) -> String {
    s.rsplit('/').next().unwrap_or(s).into()
}
fn date(n: i64) -> String {
    chrono::DateTime::from_timestamp(n, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
fn short(t: &str, n: usize) -> String {
    let s = t
        .chars()
        .take(n + 1)
        .collect::<String>()
        .replace(['\n', '\r'], " ");
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>())
    } else {
        s
    }
}
impl Desktop {
    pub(super) fn busy_ui(&self) -> bool {
        self.busy && !self.desk.background_poll
    }
    fn val(&self, id: Field, cx: &App) -> String {
        self.desk.fields[id].read(cx).value().to_string()
    }
    fn set(&self, id: Field, value: &str, w: &mut Window, cx: &mut Ctx) {
        self.desk.fields[id].update(cx, |f, cx| f.set_value(value.to_owned(), w, cx));
    }
    fn field(&self, id: Field) -> Input {
        match id {
            "files" | "find" | "query" => kit::search(&self.desk.fields[id]),
            _ => kit::input(&self.desk.fields[id]),
        }
    }
    fn text(&self, cx: &App) -> String {
        self.desk.editor.read(cx).value().to_string()
    }
    pub(crate) fn initialize(&mut self, w: &mut Window, cx: &mut Ctx) {
        #[cfg(feature = "markdown")]
        self.init_editor(w, cx);
        #[cfg(feature = "markdown")]
        cx.subscribe_in(&self.desk.editor, w, |s, _, event: &InputEvent, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let Some(d) = s.desk.doc.as_ref() else { return };
            let value = s.text(cx);
            s.desk.dirty = d.text != value;
            s.desk.revision += 1;
            s.desk.checked.clear();
            let rev = s.desk.revision;
            cx.notify();
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(700))
                    .await;
                let _ = view.update(cx, |s, cx| {
                    if s.desk.revision == rev
                        && s.desk.page == Page::Editor
                        && !s.busy
                        && !s.composing_markdown(cx)
                    {
                        if s.desk.autosave
                            && s.desk.dirty
                            && s.desk.doc.as_ref().is_some_and(|d| !d.read_only)
                        {
                            s.save(cx)
                        } else {
                            s.draft(cx)
                        }
                    }
                });
            })
            .detach();
        })
        .detach();
        for id in ["query", "files", "ask", "path", "find"] {
            cx.subscribe_in(
                &self.desk.fields[id],
                w,
                move |s, _, e: &InputEvent, w, cx| {
                    #[cfg(feature = "knowledge")]
                    if id == "query" && matches!(e, InputEvent::Change) {
                        s.query_changed(cx);
                    }
                    #[cfg(feature = "markdown")]
                    if id == "files" && matches!(e, InputEvent::Change) {
                        s.desk
                            .document_scroll
                            .scroll_to_item(0, ScrollStrategy::Top);
                        cx.notify();
                    }
                    if !s.busy && matches!(e, InputEvent::PressEnter { .. }) {
                        match id {
                            #[cfg(feature = "files")]
                            "files" => s.search_files(cx),
                            #[cfg(feature = "knowledge")]
                            "query" => s.list_notes(s.desk.filter, 0, cx),
                            #[cfg(feature = "knowledge")]
                            "ask" => s.ask(cx),
                            #[cfg(feature = "files")]
                            "path" => s.commit_name(cx),
                            #[cfg(feature = "markdown")]
                            "find" => s.find(w, cx),
                            #[cfg(all(feature = "markdown", not(feature = "files")))]
                            "path" => s.commit_document_name(cx),
                            #[cfg(all(feature = "markdown", not(feature = "files")))]
                            "files" => s.first_document(w, cx),
                            _ => {}
                        }
                    }
                },
            )
            .detach();
        }
        #[cfg(feature = "knowledge")]
        {
            for id in ["title", "category", "tags"] {
                cx.subscribe(&self.desk.fields[id], |s, _, e: &InputEvent, cx| {
                    if matches!(e, InputEvent::Change) && s.desk.page == Page::Compose {
                        s.desk.filters_panel.compose_dirty = true;
                        cx.notify();
                    }
                })
                .detach();
            }
            cx.subscribe(&self.desk.body, |s, _, e: &InputEvent, cx| {
                if matches!(e, InputEvent::Change) && s.desk.page == Page::Compose {
                    s.desk.filters_panel.compose_dirty = true;
                    cx.notify();
                }
            })
            .detach();
        }
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            weak.update(cx, |s, cx| s.should_close(false, cx))
                .unwrap_or(true)
        });
        #[cfg(feature = "tools")]
        {
            self.desk.page = Page::Legacy;
            self.send(Request::Open, cx);
        }
        #[cfg(not(feature = "tools"))]
        self.dispatch(Op::Start, cx);
    }
    pub(crate) fn has_unsaved(&self) -> bool {
        #[cfg(feature = "analyzer")]
        if self.desk.analyzer.busy || self.desk.analyzer.tasks.iter().any(|t| t.chat_dirty) {
            return true;
        }
        #[cfg(feature = "recorder")]
        if self.desk.recorder_panel.dirty {
            return true;
        }
        #[cfg(feature = "picture")]
        if self.desk.picture_panel.dirty {
            return true;
        }
        #[cfg(feature = "knowledge")]
        if self.desk.page == Page::Compose && self.desk.filters_panel.compose_dirty {
            return true;
        }
        self.desk.dirty
    }
    pub(crate) fn should_close(&mut self, quit: bool, cx: &mut Ctx) -> bool {
        if self.busy {
            self.alert("请等待当前操作完成后再关闭", cx);
            return false;
        }
        #[cfg(feature = "markdown")]
        if self.composing_markdown(cx) {
            self.alert("请先完成输入法选字再关闭", cx);
            return false;
        }
        self.desk.quit = quit;
        #[cfg(feature = "analyzer")]
        {
            if self.desk.analyzer.busy {
                self.alert("分析仍在运行，请先停止任务再关闭", cx);
                return false;
            }
            if self.desk.analyzer.tasks.iter().any(|t| t.chat_dirty) {
                self.confirm(
                    "追问记录尚未保存，确认放弃并关闭？",
                    cx,
                    |s, w, _| s.end_session(w),
                );
                return false;
            }
        }
        #[cfg(feature = "recorder")]
        if self.desk.recorder_panel.dirty {
            self.confirm(
                "正在录制，关闭会丢弃本次录制。确定取消并关闭？",
                cx,
                |s, w, _| s.end_session(w),
            );
            return false;
        }
        #[cfg(feature = "picture")]
        if self.desk.picture_panel.dirty {
            self.confirm(
                "画布有未保存的更改，确认放弃并关闭？",
                cx,
                |s, w, _| s.end_session(w),
            );
            return false;
        }
        #[cfg(feature = "knowledge")]
        if self.desk.page == Page::Compose && self.desk.filters_panel.compose_dirty {
            self.confirm(
                "知识库表单尚未提交，确定放弃并关闭？",
                cx,
                |s, w, _| s.end_session(w),
            );
            return false;
        }
        #[cfg(feature = "markdown")]
        if self.desk.unsynced() {
            if self.desk.dirty && self.text(cx).len() > fs::MAX_TEXT_BYTES {
                self.confirm(
                    "正文过长，未写入文件或草稿。确认放弃本次未保存的修改并关闭？",
                    cx,
                    |s, w, _| s.end_session(w),
                );
            } else {
                self.desk.finish = true;
                self.draft(cx);
            }
            return false;
        }
        #[cfg(feature = "downloader")]
        if self.dl_has_active_tasks() {
            self.confirm(
                "仍有视频正在下载或合并，确认取消并关闭？",
                cx,
                |s, w, _| s.end_session(w),
            );
            return false;
        }
        #[cfg(feature = "samba")]
        if self.smb_has_active_transfers() {
            self.confirm(
                "仍有 Samba 文件正在传输，确认取消并关闭？",
                cx,
                |s, w, _| s.end_session(w),
            );
            return false;
        }
        #[cfg(feature = "album")]
        if self.album_has_active_job() {
            self.confirm(
                "时光相册仍有后台索引/扫描任务运行中，确认中止并关闭？",
                cx,
                |s, w, _| s.end_session(w),
            );
            return false;
        }
        true
    }
    pub(crate) fn end_session(&self, w: &mut Window) {
        if self.desk.quit {
            let _ = self.tx.send(Client::Quit);
        } else {
            w.remove_window();
        }
    }
    pub(crate) fn finishing_close(&self) -> bool {
        self.desk.finish
    }
    fn dispatch(&mut self, op: Op, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let bg_poll = is_background_poll(&op);
        self.desk.background_poll = bg_poll;
        self.desk.saving_document = matches!(&op, Op::Files(F::Save { .. }));
        self.desk.forget_on_success = match &op {
            Op::Files(F::Move { path, .. } | F::Trash { path }) => {
                self.desk.doc.as_ref().is_some_and(|d| {
                    let current = d.path.to_lowercase();
                    let affected = path.to_lowercase();
                    current == affected || current.starts_with(&format!("{affected}/"))
                })
            }
            _ => false,
        };
        if !bg_poll {
            self.desk.partial.clear();
        }
        if !bg_poll && !op.keeps_digest() {
            self.desk.digest = None;
        }
        #[cfg(feature = "knowledge")]
        if !bg_poll {
            self.evidence_dispatch(&op);
            if matches!(&op, Op::Knowledge(K::Ask { .. }) | Op::AskModel { .. }) {
                self.desk.filters_panel.mark_ask_sent();
            }
        }
        self.desk.cancellable = !bg_poll && is_cancellable(&op);
        if !bg_poll {
            self.desk.busy_percent = None;
        }
        self.desk.busy_seq = self.desk.busy_seq.wrapping_add(1);
        let busy_seq = self.desk.busy_seq;
        let immediate = !bg_poll && (is_immediate_busy(&op) || self.desk.drafting.is_some());
        self.desk.busy_visible = immediate;
        let busy_msg = if self.desk.drafting.is_some() {
            "正在保留本地草稿…"
        } else {
            busy_label(&op)
        };
        #[cfg(feature = "settings")]
        {
            self.desk.prefs_panel.active_host_op = None;
            match &op {
                Op::DownloadModel(id) => {
                    self.desk.ai_panel.downloading_model = Some(id.clone());
                }
                Op::Ai(action) => {
                    if let dj_studio::ai::Op::ImportLocal { model, .. } = &**action {
                        self.desk.ai_panel.downloading_model = Some(model.clone());
                    }
                }
                Op::Prefs(action) => match &**action {
                    dj_studio::prefs::Op::AlbumModelDownload(id)
                    | dj_studio::prefs::Op::AlbumModelVerify(id) => {
                        self.desk.prefs_panel.active_album_model = Some(id.clone());
                    }
                    dj_studio::prefs::Op::CheckHostUpdate => {
                        self.desk.prefs_panel.active_host_op =
                            Some(settings::prefs::HostUpdateAction::Checking);
                    }
                    dj_studio::prefs::Op::DownloadHostUpdate => {
                        self.desk.prefs_panel.active_host_op =
                            Some(settings::prefs::HostUpdateAction::Downloading);
                    }
                    dj_studio::prefs::Op::ApplyHostUpdate => {
                        self.desk.prefs_panel.active_host_op =
                            Some(settings::prefs::HostUpdateAction::Applying);
                    }
                    _ => {}
                },
                _ => {}
            }
        }
        #[cfg(feature = "assist")]
        {
            self.desk.assist_panel.refreshing = self.desk.assist.phase == "connected"
                && matches!(&op, Op::Assist(action) if matches!(**action, dj_studio::assist::Op::Refresh));
        }
        #[cfg(feature = "assist")]
        let skip_preflight = matches!(
            &op,
            Op::Assist(action)
                if matches!(
                    **action,
                    dj_studio::assist::Op::Events { .. }
                        | dj_studio::assist::Op::Refresh
                        | dj_studio::assist::Op::Visible(_)
                )
        );
        #[cfg(not(feature = "assist"))]
        let skip_preflight = false;
        let request = Client::Studio(Box::new(op));
        if !skip_preflight && dj_studio::write(&mut std::io::sink(), &request).is_err() {
            self.failed("内容过长，请拆分".into(), cx);
            return;
        }
        self.busy = true;
        if !bg_poll {
            self.warning = false;
            self.notice = busy_msg.into();
        }
        if self.tx.send(request).is_err() {
            self.failed("核心连接已断开".into(), cx);
            return;
        }
        if bg_poll {
            return;
        }
        // Frame polling uses the same single in-flight request but does not
        // need a busy animation and a separate timer for every poll.
        #[cfg(feature = "assist")]
        if self.desk.assist_panel.refreshing {
            return;
        }
        if !immediate {
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                let _ = this.update(cx, |s, cx| {
                    if s.busy && s.desk.busy_seq == busy_seq && !s.desk.busy_visible {
                        s.desk.busy_visible = true;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        cx.notify()
    }
    fn request(&mut self, op: Op, next: Option<Page>, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        #[cfg(feature = "markdown")]
        if self.composing_markdown(cx) {
            self.alert("请先完成输入法选字", cx);
            return;
        }
        self.desk.next = next;
        #[cfg(feature = "markdown")]
        if self.desk.page == Page::Editor
            && self.desk.unsynced()
            && !matches!(
                op,
                Op::SaveAs { .. } | Op::Files(F::Save { .. } | F::Draft { .. })
            )
        {
            self.desk.after = Some(Box::new(op));
            self.draft(cx);
            return;
        }
        self.require(op, cx)
    }
    fn require(&mut self, op: Op, cx: &mut Ctx) {
        #[cfg(feature = "files")]
        if matches!(
            op,
            Op::Files(F::Open { .. } | F::Create { .. }) | Op::PreviewBatch(_)
        ) {
            self.desk.next = None;
            self.dispatch(op, cx);
            return;
        }
        #[cfg(feature = "markdown")]
        if matches!(op, Op::Propose { .. }) {
            self.desk.next = None;
        }
        self.dispatch(op, cx)
    }
    pub(crate) fn receive_part(&mut self, part: String, cx: &mut Ctx) {
        if self.busy && self.desk.cancellable && self.desk.partial.len() < 65536 {
            self.desk.partial.push_str(&part);
            cx.notify();
        }
    }
    pub(crate) fn receive_status(&mut self, message: String, percent: Option<u8>, cx: &mut Ctx) {
        if !self.busy {
            return;
        }
        self.notice = message;
        self.desk.busy_percent = percent;
        self.desk.busy_visible = true;
        cx.notify();
    }
    pub(crate) fn failed(&mut self, reason: String, cx: &mut Ctx) {
        #[cfg(feature = "album")]
        self.album_failed();
        #[cfg(feature = "samba")]
        self.samba_failed();
        #[cfg(feature = "settings")]
        {
            self.desk.ai_panel.downloading_model = None;
            self.desk.prefs_panel.active_album_model = None;
            self.desk.prefs_panel.active_host_op = None;
        }
        #[cfg(feature = "knowledge")]
        {
            self.agents_failed();
            self.evidence_failed();
            self.cancel_card_refresh();
            self.desk.capture_panel.failed();
        }
        self.desk.partial.clear();
        self.desk.cancellable = false;
        self.desk.busy_percent = None;
        self.desk.busy_visible = false;
        self.desk.background_poll = false;
        self.desk.busy_seq = self.desk.busy_seq.wrapping_add(1);
        self.busy = false;
        self.desk.after = None;
        self.desk.next = None;
        self.desk.finish = false;
        self.desk.drafting = None;
        self.desk.forget_on_success = false;
        self.alert(reason, cx)
    }
    pub(crate) fn received(&mut self, v: Update, w: &mut Window, cx: &mut Ctx) {
        #[cfg(feature = "settings")]
        {
            self.desk.ai_panel.downloading_model = None;
            self.desk.prefs_panel.active_album_model = None;
            self.desk.prefs_panel.active_host_op = None;
        }
        let was_poll = std::mem::take(&mut self.desk.background_poll);
        let prev_notice = if was_poll {
            self.notice.clone()
        } else {
            String::new()
        };
        let prev_warning = was_poll && self.warning;
        self.desk.partial.clear();
        self.desk.cancellable = false;
        self.desk.busy_percent = None;
        self.desk.busy_visible = false;
        self.desk.busy_seq = self.desk.busy_seq.wrapping_add(1);
        self.busy = false;
        if !was_poll {
            self.warning = false;
            self.notice.clear();
        }
        #[cfg(feature = "knowledge")]
        let v = {
            let mut v = v;
            if self.receive_citation(&mut v) {
                cx.notify();
                return;
            }
            if self.knowledge_append(&mut v, cx) {
                cx.notify();
                return;
            }
            v
        };
        match v {
            Update::Ready {
                profile,
                files,
                configuration,
            } => {
                self.desk.shelf = *profile;
                self.desk.files = *files;
                self.desk.page = Page::Files;
                self.apply_configuration(*configuration, w, cx);
                if !self.desk.started {
                    self.desk.started = true;
                    #[cfg(feature = "knowledge")]
                    {
                        self.go(Page::Records, w, cx);
                        return;
                    }
                    #[cfg(feature = "settings")]
                    {
                        self.desk.page = Page::Settings;
                    }
                    #[cfg(feature = "markdown")]
                    {
                        self.desk.page = Page::Editor;
                    }
                    #[cfg(feature = "downloader")]
                    {
                        self.desk.page = Page::Downloader;
                        self.dl_dispatch(dj_studio::downloader::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "samba")]
                    {
                        self.desk.page = Page::Samba;
                        self.smb_dispatch(dj_studio::samba::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "clips")]
                    {
                        self.desk.page = Page::Clips;
                        self.clips_dispatch(dj_studio::clips::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "lan")]
                    {
                        self.desk.page = Page::Lan;
                        self.lan_dispatch(dj_studio::lan::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "picture")]
                    {
                        self.desk.page = Page::Picture;
                        self.picture_dispatch(dj_studio::picture::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "stash")]
                    {
                        self.desk.page = Page::Stash;
                        self.stash_dispatch(dj_studio::stash::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "assist")]
                    {
                        self.desk.page = Page::Assist;
                        self.assist_dispatch(dj_studio::assist::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "analyzer")]
                    {
                        self.desk.page = Page::Analyzer;
                        self.analyzer_dispatch(dj_studio::analyzer::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "storage")]
                    {
                        self.desk.page = Page::Storage;
                        self.storage_dispatch(dj_studio::storage::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "recorder")]
                    {
                        self.desk.page = Page::Recorder;
                        self.recorder_dispatch(dj_studio::recorder::Op::Refresh, cx);
                        return;
                    }
                    #[cfg(feature = "album")]
                    {
                        self.desk.page = Page::Album;
                        self.album_dispatch(dj_studio::album::Op::Refresh, cx);
                        return;
                    }
                }
            }
            #[cfg(feature = "knowledge")]
            Update::Records(view) => {
                self.desk.records = *view;
                self.received_records(w, cx);
            }
            #[cfg(feature = "knowledge")]
            Update::Sources(view) => {
                self.desk.sources = *view;
                self.received_sources(w, cx);
                if was_poll && !self.warning && !prev_notice.is_empty() {
                    self.notice = prev_notice;
                    self.warning = prev_warning;
                }
            }
            #[cfg(feature = "knowledge")]
            Update::Agents(view) => {
                self.desk.agents = *view;
                self.received_agents(w, cx);
                if was_poll {
                    if self.warning && !self.notice.is_empty() && self.notice != prev_notice {
                        self.error = self.notice.clone();
                    } else if !self.warning && !prev_notice.is_empty() {
                        self.notice = prev_notice;
                        self.warning = prev_warning;
                    }
                }
            }
            #[cfg(feature = "knowledge")]
            Update::Capture(view) => {
                self.desk.capture = *view;
                self.received_capture(w, cx);
            }
            Update::Configuration(config) => self.apply_configuration(*config, w, cx),
            #[cfg(feature = "downloader")]
            Update::Downloader(view) => {
                self.desk.dl = *view;
                self.received_downloader(w, cx);
            }
            #[cfg(feature = "samba")]
            Update::Samba(view) => {
                self.desk.smb = *view;
                self.received_samba(w, cx);
            }
            #[cfg(feature = "clips")]
            Update::Clips(view) => {
                self.desk.clips = *view;
                self.received_clips(w, cx);
            }
            #[cfg(feature = "lan")]
            Update::Lan(view) => {
                self.desk.lan = *view;
                self.received_lan(w, cx);
            }
            #[cfg(feature = "picture")]
            Update::Picture(view) => {
                self.desk.picture = *view;
                self.received_picture(w, cx);
            }
            #[cfg(feature = "stash")]
            Update::Stash(view) => {
                self.desk.stash = *view;
                self.received_stash(w, cx);
            }
            #[cfg(feature = "assist")]
            Update::Assist(view) => {
                if std::mem::take(&mut self.desk.assist_panel.refreshing)
                    && *view == self.desk.assist
                {
                    self.assist_flush(cx);
                    return;
                }
                self.desk.assist = *view;
                self.received_assist(w, cx);
            }
            #[cfg(feature = "analyzer")]
            Update::Analyzer(view) => {
                self.desk.analyzer = *view;
                self.received_analyzer(w, cx);
            }
            #[cfg(feature = "storage")]
            Update::Storage(view) => {
                self.desk.storage.apply_update(*view);
                self.received_storage(w, cx);
            }
            #[cfg(feature = "recorder")]
            Update::Recorder(view) => {
                self.desk.recorder = *view;
                self.received_recorder(w, cx);
            }
            #[cfg(feature = "album")]
            Update::Album(view) => {
                self.apply_album_update(*view, w, cx);
            }
            #[cfg(feature = "settings")]
            Update::Tools(view) => {
                self.notice = view.notice.clone();
                self.desk.tools = *view;
                self.received_tools(w, cx);
            }
            #[cfg(feature = "settings")]
            Update::Ai(view) => {
                if view.embedding_id() != self.desk.ai.embedding_id() {
                    self.desk.count = 0
                }
                #[cfg(feature = "knowledge")]
                self.desk.filters_panel.check_trust_ai(&self.desk.ai, &view);
                self.notice = view.notice.clone();
                self.warning = view.failed;
                self.desk.ai = *view;
                self.received_ai(w, cx);
            }
            #[cfg(feature = "settings")]
            Update::Prefs(view) => {
                self.notice = view.notice.clone();
                self.desk.prefs = *view;
                self.received_prefs(w, cx)
            }
            Update::Index { count, notice } => {
                self.desk.count = count;
                self.notice = notice;
            }
            #[cfg(feature = "knowledge")]
            Update::VectorPlan(plan) => {
                self.desk.count = plan.total_valid;
                self.notice = plan.notice.clone();
                self.receive_coverage(*plan);
            }
            Update::Restore { nonce, summary } => {
                self.ask_user(summary, cx, move |s, yes, _, cx| {
                    s.dispatch(
                        if yes {
                            Op::RestoreConfig(nonce)
                        } else {
                            Op::CancelRestore
                        },
                        cx,
                    );
                });
                return;
            }
            #[cfg(feature = "markdown")]
            Update::Drafted => {
                let sent = self.desk.drafting.take().unwrap_or_default();
                if sent != self.desk.revision {
                    // Input changed during I/O. Keep the pending navigation or
                    // close until the newest content (or a revert) is durable.
                    self.desk.drafted = sent;
                    self.draft(cx);
                    return;
                }
                if self.desk.dirty {
                    self.desk.drafted = sent;
                    self.notice = "已保存本地恢复草稿".into();
                } else {
                    self.desk.drafted = 0;
                    self.notice = "已恢复文件原文".into();
                }
                if self.desk.finish {
                    self.desk.finish = false;
                    self.end_session(w);
                    return;
                }
            }
            Update::Checked(text) => {
                self.desk.checked = text;
                self.desk.pane = Pane::Check;
            }
            Update::Files(mut v) => {
                self.notice = v.message.clone();
                #[cfg(feature = "markdown")]
                if let Some(d) = v.external.take() {
                    if d.version != self.desk.ignored_version {
                        self.ask_user("磁盘文件已变化，重新载入并放弃当前编辑内容？选择否将忽略此版本并保留保存冲突保护。",cx,move|s,yes,w,cx|{
                            if yes{s.load_external(d,w,cx)}else{s.desk.ignored_version=d.version;s.desk.autosave=false;}
                        });
                    } else {
                        self.notice = "已忽略磁盘版本。当前内容可另存为。".into();
                        cx.notify()
                    }
                    return;
                }
                if let Some(value) = v.clipboard.take() {
                    cx.write_to_clipboard(ClipboardItem::new_string(value));
                    self.notice = "版本正文已复制".into();
                }
                #[cfg(feature = "markdown")]
                if self.desk.files.root_id != v.root_id || self.desk.files.dir != v.dir {
                    self.set("files", "", w, cx);
                    self.desk
                        .document_scroll
                        .scroll_to_item(0, ScrollStrategy::Top);
                }
                if let Some(d) = v.doc.take() {
                    self.desk.files = *v;
                    #[cfg(feature = "markdown")]
                    self.load_doc(d, w, cx);
                } else if self.desk.page == Page::Editor && self.desk.next == Some(Page::Editor) {
                    self.desk.history = std::mem::take(&mut v.history);
                    self.desk
                        .diff
                        .update(cx, |field, cx| field.set_value(v.diff.clone(), w, cx));
                    self.desk.pane = Pane::Versions;
                } else {
                    if self.desk.forget_on_success || self.desk.files.root_id != v.root_id {
                        self.desk.forget_doc();
                    }
                    self.desk.files = *v;
                    self.desk.selected.clear();
                    self.desk.op = None;
                }
            }
            #[cfg(feature = "knowledge")]
            Update::Knowledge(k) => {
                self.notice = k.notice.clone();
                if let Some(stats) = &k.sync {
                    self.notice = format!(
                        "新增 {}   更新 {}   无变更 {}   跳过 {}",
                        stats.added, stats.updated, stats.unchanged, stats.skipped
                    );
                }
                if let Some(c) = &k.chat {
                    let prev_id = self.desk.chat_id;
                    let clear_ask = self.desk.filters_panel.take_clear_ask();
                    let current_ask = self.val("ask", cx);
                    if !clear_ask && prev_id != Some(c.id) {
                        let save_key = prev_id.unwrap_or(0);
                        self.desk.filters_panel.save_ask_draft(save_key, current_ask);
                    }
                    self.desk.chat_id = Some(c.id);
                    let name = k
                        .conversations
                        .iter()
                        .find(|v| v.id == c.id)
                        .map_or("", |v| v.title.as_str());
                    self.set("chat-name", name, w, cx);
                    if clear_ask {
                        self.desk.filters_panel.clear_ask_draft(c.id);
                        self.desk.filters_panel.clear_ask_draft(0);
                        self.set("ask", "", w, cx);
                    } else if prev_id != Some(c.id) {
                        let restored = self.desk.filters_panel.ask_draft(c.id);
                        self.set("ask", &restored, w, cx);
                    }
                }
                if k.sync.is_some() {
                    self.desk.filter = Filter::All;
                    self.set("query", "", w, cx)
                }
                if self.desk.next == Some(Page::Article) && k.selected.is_none() {
                    self.desk.next = Some(Page::Library)
                }
                if self.desk.page == Page::Compose && self.desk.next == Some(Page::Article) {
                    self.desk.filters_panel.compose_dirty = false;
                }
                self.desk.lib = *k;
            }
            Update::Batch { nonce, summary } => {
                self.ask_user(
                    format!("{summary}\n\n确认收录到知识库？"),
                    cx,
                    move |s, yes, _, cx| {
                        if yes {
                            s.desk.next = Some(Page::Library);
                            s.dispatch(Op::Commit(nonce), cx)
                        } else {
                            s.desk.next = None;
                            s.dispatch(Op::Abort, cx)
                        }
                    },
                );
                return;
            }
            Update::Digest(turn) => {
                self.desk.digest = Some(*turn);
                self.notice = "已完成摘要，可继续提问".into()
            }
            Update::Notice(s) => self.notice = s,
            _ => self.notice = "当前插件不支持此操作".into(),
        }
        if let Some(op) = self.desk.after.take() {
            self.require(*op, cx);
            return;
        }
        if let Some(page) = self.desk.next.take() {
            self.desk.page = page;
            #[cfg(feature = "settings")]
            if page == Page::Settings && self.desk.section == settings::Section::Tools {
                self.request(Op::Tools(Box::new(dj_studio::tools::Op::Refresh)), None, cx);
                return;
            }
            #[cfg(feature = "tools")]
            if page == Page::Legacy {
                self.send(Request::Status, cx);
                return;
            }
        }
        #[cfg(feature = "markdown")]
        if self.desk.page == Page::Editor
            && self.desk.unsynced()
            && self.text(cx).len() <= fs::MAX_TEXT_BYTES
        {
            self.draft(cx)
        }
        cx.notify()
    }
    pub(crate) fn watch_theme(w: &mut Window, cx: &mut Ctx) {
        kit::watch(
            dj_plugin_service::profile_root().ok(),
            w,
            cx,
            super::palette::apply,
        );
    }
    pub(super) fn apply_configuration(
        &mut self,
        config: dj_studio::Configuration,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let d = &mut self.desk;
        if !d.started || config.options.model_first != d.options.model_first {
            d.external = config.options.model_first;
        }
        if !d.started || config.options.source_only != d.options.source_only {
            d.mode = if config.options.source_only {
                Mode::Source
            } else {
                Mode::Split
            };
        }
        #[cfg(feature = "knowledge")]
        d.filters_panel.check_trust_ai(&d.ai, &config.ai);
        d.count = config.count;
        d.options = config.options;
        d.ai = config.ai;
        d.prefs = config.prefs;
        self.notice = if config.notice.is_empty() {
            d.prefs.notice.clone()
        } else {
            config.notice
        };
        #[cfg(feature = "settings")]
        {
            self.desk.ai_panel.downloading_model = None;
            self.desk.prefs_panel.active_album_model = None;
            self.desk.prefs_panel.active_host_op = None;
            self.received_ai(w, cx);
            self.received_prefs(w, cx);
        }
    }

    #[cfg(feature = "knowledge")]
    fn set_options(&mut self, opts: Options, cx: &mut Ctx) {
        self.request(Op::Configure(opts), None, cx)
    }
    #[cfg(feature = "knowledge")]
    fn open_ai(&mut self, tab: usize, _: &mut Window, cx: &mut Ctx) {
        if let Err(e) = dj_plugin_service::route("settings", dj_plugin_service::Link::Ai(tab)) {
            self.alert(e.to_string(), cx)
        }
    }
    pub(crate) fn return_to_desk(&mut self, _: &mut Window, cx: &mut Ctx) {
        if let Err(e) = dj_plugin_service::open(None) {
            self.alert(e.to_string(), cx)
        }
    }
    pub(crate) fn incoming_link(&mut self, w: &mut Window, cx: &mut Ctx) {
        cx.spawn_in(w, async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            if view
                .update_in(cx, |s, w, cx| {
                    if s.busy || s.desk.next.is_some() {
                        return false;
                    }
                    match dj_plugin_service::receive() {
                        Ok(Some(link)) => {
                            s.follow(link, w, cx);
                            false
                        }
                        Ok(None) => true,
                        Err(e) => {
                            s.alert(e.to_string(), cx);
                            true
                        }
                    }
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach()
    }
    #[cfg(feature = "knowledge")]
    pub(crate) fn refresh_shared_settings(&mut self, cx: &mut Ctx) {
        if !self.busy && self.desk.started {
            self.dispatch(Op::Settings, cx)
        }
    }
    fn follow(&mut self, link: dj_plugin_service::Link, w: &mut Window, cx: &mut Ctx) {
        use dj_plugin_service::Link::*;
        match link {
            #[cfg(feature = "album")]
            Section(key) if matches!(key.as_str(), "timeline" | "map" | "trips") => {
                use dj_studio::album::Tab;
                let tab = match key.as_str() {
                    "map" => Tab::Memories,
                    "trips" => Tab::Trips,
                    _ => Tab::Timeline,
                };
                self.go_album_tab(tab, w, cx);
            }
            #[cfg(feature = "settings")]
            Section(key) if matches!(key.as_str(), "theme" | "keys") => {
                self.setting_section(
                    if key == "theme" {
                        settings::Section::Theme
                    } else {
                        settings::Section::Keys
                    },
                    w,
                    cx,
                );
            }
            #[cfg(feature = "settings")]
            Ai(tab) => self.open_ai(tab, w, cx),
            #[cfg(feature = "knowledge")]
            Ask => self.request(Op::Knowledge(K::Chats), Some(Page::Ask), cx),
            #[cfg(feature = "knowledge")]
            ClipboardPng(png) => {
                if png.len() <= 8 * 1024 * 1024 {
                    self.enqueue_card(dj_studio::capture::Op::Image(png), cx)
                }
            }
            #[cfg(feature = "knowledge")]
            Proposal { title, text } => {
                self.request(Op::Propose { title, text }, Some(Page::Article), cx)
            }
            #[cfg(any(feature = "markdown", feature = "knowledge"))]
            Document { root, writable, op } => {
                let target = if matches!(*op, Op::Files(_)) {
                    Some(Page::Editor)
                } else {
                    None
                };
                self.request(Op::Linked { root, writable, op }, target, cx)
            }
            _ => self.alert("此插件不支持该操作", cx),
        }
    }
}

impl Desktop {
    #[cfg(feature = "clips")]
    fn clips_dispatch(&mut self, action: dj_studio::clips::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Clips(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "lan")]
    fn lan_dispatch(&mut self, action: dj_studio::lan::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Lan(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "picture")]
    fn picture_dispatch(&mut self, action: dj_studio::picture::Op, cx: &mut Ctx) {
        if !self.busy {
            self.desk.picture_panel.prepare_edit(&action);
            self.request(Op::Picture(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "stash")]
    fn stash_dispatch(&mut self, action: dj_studio::stash::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Stash(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "assist")]
    pub(crate) fn received_assist_event(
        &mut self,
        view: dj_studio::assist::View,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        self.desk.assist = view;
        self.received_assist(w, cx);
    }
    #[cfg(feature = "assist")]
    fn assist_dispatch(&mut self, action: dj_studio::assist::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Assist(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "analyzer")]
    fn analyzer_dispatch(&mut self, action: dj_studio::analyzer::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Analyzer(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "storage")]
    fn storage_dispatch(&mut self, action: dj_studio::storage::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Storage(Box::new(action)), None, cx);
        }
    }
    #[cfg(feature = "recorder")]
    fn recorder_dispatch(&mut self, action: dj_studio::recorder::Op, cx: &mut Ctx) {
        if !self.busy {
            self.request(Op::Recorder(Box::new(action)), None, cx);
        }
    }
}
