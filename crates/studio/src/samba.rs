use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SambaConfigPublic {
    pub host: String,
    pub port: u16,
    pub share: String,
    pub base_path: String,
    pub username: String,
    pub domain: String,
    pub has_password: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct SambaProfileDraft {
    pub host: String,
    pub port: u16,
    pub share: String,
    pub base_path: String,
    pub username: String,
    pub password: Option<String>,
    pub domain: String,
}

impl std::fmt::Debug for SambaProfileDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SambaProfileDraft")
            .field("port", &self.port)
            .field("password_supplied", &self.password.is_some())
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SambaProfileView {
    pub id: String,
    pub name: String,
    pub config: SambaConfigPublic,
    pub created_at: i64,
    pub last_connected: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConnStatus {
    #[default]
    Disconnected,
    Connecting,
    Connected,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SambaEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub size: u64,
    pub mtime_ms: i64,
    pub ext: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SortBy {
    #[default]
    Name,
    Size,
    Mtime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ViewMode {
    #[default]
    Grid,
    List,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferKind {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferStatus {
    Transferring,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TransferTask {
    pub id: String,
    pub kind: TransferKind,
    pub profile_id: String,
    pub file_name: String,
    pub remote_path: String,
    pub local_path: String,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub progress: u8,
    pub speed: String,
    pub status: TransferStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TextPreview {
    pub name: String,
    pub path: String,
    pub content: String,
    pub encoding: String,
    pub truncated: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImagePreview {
    pub name: String,
    pub path: String,
    pub mime: String,
    pub is_png: bool,
    pub data_b64: String,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VideoInfo {
    pub session_id: u64,
    pub profile_id: String,
    pub name: String,
    pub path: String,
    pub stream_url: String,
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub ffmpeg_available: bool,
    pub can_play: bool,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThumbRequestItem {
    pub path: String,
    pub ext: String,
    pub size: u64,
    pub mtime_ms: i64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncDirection {
    #[default]
    Bidirectional,
    LocalToRemote,
    RemoteToLocal,
}

impl SyncDirection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bidirectional => "bidi",
            Self::LocalToRemote => "upload_only",
            Self::RemoteToLocal => "download_only",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "upload_only" => Self::LocalToRemote,
            "download_only" => Self::RemoteToLocal,
            _ => Self::Bidirectional,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Bidirectional => "双向同步",
            Self::LocalToRemote => "单向：本机 → 远端",
            Self::RemoteToLocal => "单向：远端 → 本机",
        }
    }

    pub fn delete_ignore_hint(self) -> &'static str {
        match self {
            Self::Bidirectional => "双向同步时，任一端删除文件均不同步删除另一端，也不会被重新拉回",
            Self::LocalToRemote | Self::RemoteToLocal => {
                "单向同步时，源目录删除文件不同步到目标目录"
            }
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncTaskState {
    #[default]
    Idle,
    Syncing,
    OfflineBackoff,
    Paused,
    Error,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncRuleDraft {
    pub id: Option<String>,
    pub name: String,
    pub profile_id: String,
    pub remote_path: String,
    pub local_path: String,
    pub direction: SyncDirection,
    pub interval_mins: u32,
    pub custom_ignore: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncRuleView {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub profile_name: String,
    pub remote_path: String,
    pub local_path: String,
    pub direction: SyncDirection,
    pub interval_mins: u32,
    pub custom_ignore: String,
    pub enabled: bool,
    pub state: SyncTaskState,
    pub status_message: String,
    pub last_sync_at: Option<i64>,
    pub next_sync_at: Option<i64>,
    pub backoff_until: Option<i64>,
    pub backoff_step: u32,
    pub tracked_files: u64,
    pub ignored_count: usize,
    pub conflict_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncProgress {
    pub rule_id: String,
    pub stage: String,
    pub current_file: String,
    pub done_files: u32,
    pub total_files: u32,
    pub transferred_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
    pub speed: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IgnoredDeletionItem {
    pub rel_path: String,
    pub side: String,
    pub size: u64,
    pub detected_at: i64,
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncConflictItem {
    pub id: i64,
    pub rel_path: String,
    pub conflict_copy_path: String,
    pub local_size: u64,
    pub local_mtime_ms: i64,
    pub remote_size: u64,
    pub remote_mtime_ms: i64,
    pub created_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictResolution {
    KeepBoth,
    KeepLocalDeleteCopy,
    UseCopyReplaceLocal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncActionKind {
    Upload,
    Download,
    IgnoredDelete,
    ConflictCopy,
    Skipped,
    Error,
}

impl SyncActionKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Upload => "upload",
            Self::Download => "download",
            Self::IgnoredDelete => "ignored_delete",
            Self::ConflictCopy => "conflict_copy",
            Self::Skipped => "skipped",
            Self::Error => "error",
        }
    }

    pub fn from_db(value: &str) -> Self {
        match value {
            "upload" => Self::Upload,
            "download" => Self::Download,
            "ignored_delete" => Self::IgnoredDelete,
            "conflict_copy" => Self::ConflictCopy,
            "error" => Self::Error,
            _ => Self::Skipped,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncRunItem {
    pub action: SyncActionKind,
    pub rel_path: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncRunSummary {
    pub id: i64,
    pub rule_id: String,
    pub trigger: String,
    pub started_at: i64,
    pub duration_ms: u64,
    pub status: String,
    pub uploaded: u32,
    pub downloaded: u32,
    pub ignored: u32,
    pub conflicts: u32,
    pub skipped: u32,
    pub errors: u32,
    pub items: Vec<SyncRunItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncDryRunResult {
    pub rule_id: Option<String>,
    pub name: String,
    pub direction: SyncDirection,
    pub local_path: String,
    pub remote_path: String,
    pub uploaded: u32,
    pub downloaded: u32,
    pub ignored: u32,
    pub conflicts: u32,
    pub skipped: u32,
    pub items: Vec<SyncRunItem>,
    pub truncated: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncDetailView {
    pub rule_id: String,
    pub ignored: Vec<IgnoredDeletionItem>,
    pub conflicts: Vec<SyncConflictItem>,
    pub runs: Vec<SyncRunSummary>,
    pub runs_total: usize,
    pub runs_more: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncOverview {
    pub rules: Vec<SyncRuleView>,
    pub active_progress: Option<SyncProgress>,
    pub background_active: bool,
    pub detail: Option<SyncDetailView>,
    pub dry_run: Option<SyncDryRunResult>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub profiles: Vec<SambaProfileView>,
    pub active_profile_id: Option<String>,
    pub conn_status: ConnStatus,
    pub current_path: String,
    pub dir_gen: u64,
    /// One incremental directory batch. Empty for unrelated replies.
    pub entries: Vec<SambaEntry>,
    #[serde(default)]
    pub more_entries: bool,
    pub transfers: Vec<TransferTask>,
    #[serde(default)]
    pub profile_saved: bool,
    pub test_report: Option<(bool, String)>,
    pub text_preview: Option<TextPreview>,
    pub video_info: Option<VideoInfo>,
    pub download_dir: String,
    pub notice: String,
    #[serde(default)]
    pub sync: SyncOverview,
    #[serde(default)]
    pub sync_rule_saved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    SaveProfile {
        id: Option<String>,
        name: String,
        config: SambaProfileDraft,
    },
    DeleteProfile {
        id: String,
    },
    TestConnection {
        id: Option<String>,
        config: SambaProfileDraft,
    },
    Connect {
        id: String,
    },
    Disconnect {
        id: String,
    },
    ListDir {
        profile_id: String,
        path: String,
        dir_gen: u64,
    },
    CreateDir {
        profile_id: String,
        parent_path: String,
        name: String,
    },
    RenameItem {
        profile_id: String,
        old_path: String,
        new_name: String,
    },
    DeleteItem {
        profile_id: String,
        path: String,
        is_dir: bool,
    },
    NextEntries {
        dir_gen: u64,
    },
    RequestThumbnails {
        profile_id: String,
        dir_gen: u64,
        items: Vec<ThumbRequestItem>,
    },
    CancelThumbnails {
        dir_gen: u64,
    },
    PreviewText {
        profile_id: String,
        path: String,
    },
    PreviewImage {
        profile_id: String,
        dir_gen: u64,
        id: u64,
        item: ThumbRequestItem,
    },
    CancelImage {
        id: u64,
    },
    OpenVideo {
        profile_id: String,
        path: String,
    },
    VideoPlay {
        profile_id: String,
        path: String,
        position_secs: f64,
        session_id: u64,
    },
    VideoPause {
        session_id: u64,
    },
    VideoStop {
        session_id: u64,
    },
    RevokeStreams {
        profile_id: String,
    },
    OpenExternalStream {
        url: String,
    },
    StartDownload {
        profile_id: String,
        remote_path: String,
        save_path: Option<String>,
    },
    StartUpload {
        profile_id: String,
        local_path: String,
        remote_dir: String,
        overwrite: bool,
    },
    CancelTransfer {
        task_id: String,
    },
    ClearFinishedTransfers,
    OpenDownloadDir,
    SyncRefresh {
        selected_rule_id: Option<String>,
        runs_limit: usize,
    },
    SyncSaveRule(SyncRuleDraft),
    SyncDeleteRule {
        rule_id: String,
    },
    SyncToggleRule {
        rule_id: String,
        enabled: bool,
    },
    SyncRunNow {
        rule_id: String,
    },
    SyncCancel {
        rule_id: String,
    },
    SyncDryRun {
        draft: SyncRuleDraft,
    },
    SyncRecoverIgnored {
        rule_id: String,
        rel_path: String,
    },
    SyncClearIgnored {
        rule_id: String,
        rel_path: String,
    },
    SyncResolveConflict {
        rule_id: String,
        conflict_id: i64,
        resolution: ConflictResolution,
    },
    SyncOpenLocalDir {
        rule_id: String,
    },
    SyncLoadMoreRuns {
        rule_id: String,
        limit: usize,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Event {
    Transfer(TransferTask),
    ImageProgress {
        id: u64,
        dir_gen: u64,
        percent: u8,
    },
    ImageReady {
        id: u64,
        dir_gen: u64,
        result: std::result::Result<ImagePreview, String>,
    },
    Thumbnail {
        dir_gen: u64,
        profile_id: String,
        path: String,
        #[serde(default)]
        missing_ffmpeg: bool,
        jpeg_b64: String,
    },
    VideoFrame {
        session_id: u64,
        position_secs: f64,
        duration_secs: f64,
        jpeg_b64: String,
    },
    VideoEnded {
        session_id: u64,
        error: Option<String>,
    },
    SyncProgress(SyncProgress),
    SyncUpdated(SyncOverview),
}
