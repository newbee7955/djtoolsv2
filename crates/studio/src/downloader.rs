pub use dj_video_downloader::{
    bilibili::{quality_label, BiliVideoInfo, BILI_QUALITY_OPTIONS},
    douyin::{
        format_duration, format_fans_count, DouyinParseResult, DouyinResultKind, DouyinUserItem,
        DouyinVideoItem,
    },
    policy::validate_cookie_header,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Platform {
    #[default]
    Douyin,
    Bilibili,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DouyinSubTab {
    #[default]
    Parse,
    Search,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthState {
    #[default]
    Unknown,
    Authorized,
    Expired,
    Unauthorized,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuthStatus {
    pub state: AuthState,
    pub checked_at: i64,
    pub hint: String,
    pub detail: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskStatus {
    Pending,
    Downloading,
    Merging,
    Completed,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadTask {
    pub task_id: String,
    pub platform: Platform,
    pub title: String,
    pub author: String,
    pub quality: String,
    pub filename: String,
    pub save_path: String,
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub progress: u8,
    pub speed: String,
    pub status: TaskStatus,
    pub error: Option<String>,
    pub created_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FfmpegStatus {
    pub available: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DouyinEnqueueItem {
    pub aweme_id: String,
    pub title: String,
    pub author_name: String,
    pub duration: u64,
    pub url: String,
    pub quality_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BiliEnqueuePage {
    pub cid: u64,
    pub page: u32,
    pub part: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub auth: AuthStatus,
    pub ffmpeg: FfmpegStatus,
    pub download_dir: String,
    pub douyin_result: Option<DouyinParseResult>,
    pub douyin_users: Vec<DouyinUserItem>,
    pub selected_user: Option<DouyinUserItem>,
    pub user_videos: Vec<DouyinVideoItem>,
    pub user_has_more: bool,
    pub user_cursor: i64,
    pub bili_info: Option<BiliVideoInfo>,
    pub tasks: Vec<DownloadTask>,
    pub notice: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    OpenDownloadDir,
    OpenDouyinLoginPage,
    SaveDouyinAuth {
        cookie: String,
    },
    CheckDouyinAuth,
    ClearDouyinAuth,
    ParseDouyin {
        input: String,
    },
    SearchDouyinUsers {
        keyword: String,
    },
    LoadDouyinUserPosts {
        sec_uid: String,
        cursor: i64,
        append: bool,
    },
    ClearDouyinUserSelection,
    ParseBili {
        input: String,
    },
    ClearBili,
    CheckFfmpeg,
    EnqueueDouyin {
        items: Vec<DouyinEnqueueItem>,
    },
    EnqueueBili {
        bvid: String,
        title: String,
        author: String,
        quality: u32,
        pages: Vec<BiliEnqueuePage>,
    },
    CancelTask {
        task_id: String,
    },
    RetryTask {
        task_id: String,
    },
    ClearTasks {
        only_finished: bool,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Event {
    TaskUpdate(DownloadTask),
    AuthUpdated(AuthStatus),
    Notice { text: String, warning: bool },
}
