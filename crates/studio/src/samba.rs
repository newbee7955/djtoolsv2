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
}
