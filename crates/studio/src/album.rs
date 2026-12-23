//! Time Album (时光相册) native IPC protocol.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    #[default]
    Local,
    S3,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum S3Provider {
    #[default]
    AwsS3,
    AliyunOss,
    TencentCos,
    Minio,
    CloudflareR2,
    Custom,
}

impl S3Provider {
    pub fn label(self) -> &'static str {
        match self {
            Self::AwsS3 => "AWS S3",
            Self::AliyunOss => "阿里云 OSS",
            Self::TencentCos => "腾讯云 COS",
            Self::Minio => "MinIO",
            Self::CloudflareR2 => "Cloudflare R2",
            Self::Custom => "自定义 S3 兼容",
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct S3ProfileDraft {
    pub id: Option<String>,
    pub name: String,
    pub provider: S3Provider,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: Option<String>,
    pub secret_key: Option<String>,
    pub path_style: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct S3ProfilePublic {
    pub id: String,
    pub name: String,
    pub provider: S3Provider,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub has_credentials: bool,
    pub path_style: bool,
    pub created_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SourceView {
    pub id: String,
    pub kind: SourceKind,
    pub name: String,
    pub location: String,
    pub photo_count: usize,
    pub last_scanned: i64,
    pub offline_cached: bool,
    pub last_error: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum GridDensity {
    Compact,
    #[default]
    Standard,
    Large,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    #[default]
    Timeline,
    People,
    Discover,
    Organize,
    Memories,
    Trips,
    VideoSearch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatePreset {
    #[default]
    All,
    ThisYear,
    LastYear,
    Custom,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PhotoFilter {
    pub query: String,
    pub date_preset: DatePreset,
    pub date_from: String,
    pub date_to: String,
    pub color: String,
    pub smart_tag: String,
    pub custom_tag: String,
    pub person_ids: Vec<i64>,
    pub only_screenshots: bool,
    pub include_deleted: bool,
    pub place_name: String,
    pub trip_id: Option<i64>,
    #[serde(default)]
    pub photo_ids: Vec<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PhotoCard {
    pub id: i64,
    pub source_id: String,
    pub rel_key: String,
    pub file_name: String,
    pub media_type: String,
    pub taken_at: i64,
    pub date_day: String,
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
    pub dominant_color: String,
    pub place_name: String,
    pub smart_tags: Vec<String>,
    pub custom_tags: Vec<String>,
    pub ocr_text: String,
    pub ai_caption: String,
    pub blur_score: f32,
    pub is_screenshot: bool,
    pub has_thumb: bool,
    pub deleted_at: Option<i64>,
    pub similarity: Option<f32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FaceBadge {
    pub id: i64,
    pub person_id: Option<i64>,
    pub person_name: String,
    pub is_manual: bool,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PhotoDetail {
    pub card: PhotoCard,
    pub size_bytes: u64,
    pub make: String,
    pub model: String,
    pub lens: String,
    pub f_number: String,
    pub exposure: String,
    pub iso: String,
    pub focal_length: String,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub faces: Vec<FaceBadge>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TimelineSection {
    pub date_day: String,
    pub label: String,
    pub count: usize,
    pub photos: Vec<PhotoCard>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PersonView {
    pub id: i64,
    pub source_id: String,
    pub name: String,
    pub face_count: usize,
    pub photo_count: usize,
    pub cover_photo_id: Option<i64>,
    pub birthday: String,
    pub is_family: bool,
    pub is_manual: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ClusterBackupView {
    pub id: i64,
    pub created_at: i64,
    pub summary: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DuplicateGroup {
    pub group_id: usize,
    pub best_photo_id: i64,
    pub photos: Vec<PhotoCard>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SceneBucket {
    pub tag: String,
    pub count: usize,
    pub cover_photo_id: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MapPin {
    pub points: Vec<(i64, f64, f64, String)>,
    pub photo_ids: Vec<i64>,
    pub place_name: String,
    pub lat: f64,
    pub lng: f64,
    pub count: usize,
    pub cover_photo_id: Option<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TripGroup {
    pub trip_id: i64,
    pub title: String,
    pub place_name: String,
    pub start_day: String,
    pub end_day: String,
    pub count: usize,
    pub lat: f64,
    pub lng: f64,
    pub cover_photo_id: Option<i64>,
    pub photo_ids: Vec<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GrowthMilestone {
    pub person_id: i64,
    pub person_name: String,
    pub birthday: String,
    pub age_label: String,
    pub count: usize,
    pub cover_photo_id: Option<i64>,
    pub photo_ids: Vec<i64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VideoSourceView {
    pub id: i64,
    pub title: String,
    pub file_path: String,
    pub duration_secs: f64,
    pub frame_count: usize,
    pub indexed_frames: usize,
    pub status: String,
    pub last_error: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct VideoHit {
    pub frame_id: i64,
    pub video_id: i64,
    pub video_title: String,
    pub timestamp_secs: f64,
    pub similarity: f32,
    pub caption: String,
    pub ocr_text: String,
    pub thumb_b64: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct JobProgress {
    pub kind: String,
    pub running: bool,
    pub paused: bool,
    pub processed: usize,
    pub total: usize,
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub source_gen: u64,
    pub sources: Vec<SourceView>,
    pub active_source_id: Option<String>,
    pub s3_profiles: Vec<S3ProfilePublic>,
    pub s3_buckets: Vec<String>,
    pub s3_test_report: Option<(bool, String)>,
    #[serde(default)]
    pub append_at: Option<usize>,
    pub sections: Vec<TimelineSection>,
    pub total_photos: usize,
    pub timeline_ids: Vec<i64>,
    pub timeline_months: Vec<(String, usize, usize)>,
    pub timeline_start: usize,
    pub on_this_day: Vec<PhotoCard>,
    pub filter: PhotoFilter,
    pub selected_photo: Option<PhotoDetail>,
    pub people: Vec<PersonView>,
    pub active_person_photos: Vec<PhotoCard>,
    pub active_person_id: Option<i64>,
    pub cluster_backups: Vec<ClusterBackupView>,
    pub duplicates: Vec<DuplicateGroup>,
    pub scenes: Vec<SceneBucket>,
    pub group_photos: Vec<PhotoCard>,
    pub ocr_hits: Vec<PhotoCard>,
    pub map_pins: Vec<MapPin>,
    pub missing_gps_count: usize,
    pub trips: Vec<TripGroup>,
    pub growth: Vec<GrowthMilestone>,
    pub videos: Vec<VideoSourceView>,
    pub video_hits: Vec<VideoHit>,
    #[serde(default)]
    pub video_searching: bool,
    #[serde(default)]
    pub video_note: String,
    pub search_results: Vec<PhotoCard>,
    pub ai_answer: String,
    pub face_model_ready: bool,
    pub vision_model_ready: bool,
    pub windows_ocr_ready: bool,
    pub ai_enabled: bool,
    pub osm_tiles_enabled: bool,
    pub idle_face_scan: bool,
    pub ffmpeg_ready: bool,
    pub unindexed_visual: usize,
    pub semantic_ready: usize,
    pub semantic_total: usize,
    pub search_note: String,
    pub searching: bool,
    pub face_threshold: f32,
    pub needs_repair: bool,
    pub face_review: Vec<(i64, i64)>,
    pub unscanned_faces: usize,
    pub missing_faces_count: usize,
    pub un_ocred_count: usize,
    pub job: Option<JobProgress>,
    pub notice: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    AddLocalSource(String),
    RemoveSource(String),
    SelectSource(String),
    RescanActive {
        source_gen: u64,
    },
    SaveS3Profile(S3ProfileDraft),
    DeleteS3Profile(String),
    TestS3Connection(S3ProfileDraft),
    ListS3Buckets(S3ProfileDraft),
    ConnectS3Source(String),
    SetFilter(PhotoFilter),
    TimelinePage(usize),
    AppendTimeline {
        source_gen: u64,
        start: usize,
        ids: Vec<i64>,
    },
    CancelPreview,
    RestorePreview(i64, u8),
    IdleScan(u64),
    RotatePreview(i64, u8),
    RequestMapTiles(Vec<(u32, u32, u32)>),
    RequestThumbs {
        source_gen: u64,
        photo_ids: Vec<i64>,
    },
    OpenPhoto(i64),
    OpenPhotoOriginal(i64),
    ClosePhoto,
    ToggleAiConsent(bool),
    ToggleOsmTiles(bool),
    ToggleIdleFaceScan(bool),
    RunBatchVision {
        source_gen: u64,
        photo_ids: Vec<i64>,
    },
    RunVisualIndex {
        source_gen: u64,
        resume: bool,
    },
    PauseJob,
    CancelJob,
    AnalyzePhotoWithAi {
        photo_id: i64,
        selection: Option<String>,
        question: Option<String>,
    },
    AddCustomTag {
        photo_id: i64,
        tag: String,
    },
    RemoveCustomTag {
        photo_id: i64,
        tag: String,
    },
    CopyFilePath(i64),
    CopyOriginal(i64),
    RevealInExplorer(i64),
    RenamePhoto {
        photo_id: i64,
        new_name: String,
    },
    TrashPhotos(Vec<i64>),
    RestorePhotos(Vec<i64>),
    PurgePhotos(Vec<i64>),
    // People (AL-024..AL-034)
    RepairFaces(u64),
    ScanFaces {
        source_gen: u64,
        only_missing: bool,
    },
    ReclusterCachedFaces {
        threshold: f32,
    },
    ResetAndRescanFaces {
        source_gen: u64,
    },
    RestoreClusterBackup(i64),
    CreatePerson {
        name: String,
        birthday: String,
        is_family: bool,
    },
    RenamePerson {
        person_id: i64,
        name: String,
    },
    DeletePerson(i64),
    MergePeople {
        target_id: i64,
        source_id: i64,
    },
    SplitPersonPhotos {
        from_person_id: i64,
        photo_ids: Vec<i64>,
        new_name: String,
    },
    AssignPhotoToPerson {
        photo_id: i64,
        person_id: i64,
    },
    AssignPhotosToPerson {
        photo_ids: Vec<i64>,
        person_id: i64,
    },
    RemovePhotoFromPerson {
        photo_id: i64,
        person_id: i64,
    },
    SetPersonCover {
        person_id: i64,
        photo_id: i64,
    },
    SetPersonBirthday {
        person_id: i64,
        birthday: String,
        is_family: bool,
    },
    SelectPerson(Option<i64>),
    // Discover / Organize / Memories (AL-035..AL-045)
    VisualSearchText {
        query: String,
        person_ids: Vec<i64>,
        year: String,
    },
    VisualSearchImage {
        path: String,
        #[serde(default)]
        person_ids: Vec<i64>,
        #[serde(default)]
        year: String,
    },
    FindSimilarToPhoto(i64),
    ClearSearch,
    ComputeDuplicates,
    QueryGroupPhotos(Vec<i64>),
    RunPhotoOcr {
        source_gen: u64,
    },
    SearchPhotoOcr(String),
    BackfillMissingGps {
        source_gen: u64,
    },
    RequestMapTile {
        z: u32,
        x: u32,
        y: u32,
    },
    // Video search & playback (AL-046..AL-047)
    AddLocalVideo(String),
    IndexVideo {
        video_id: i64,
        resume: bool,
    },
    RemoveVideo(i64),
    SearchVideos(String),
    CancelVideoSearch,
    VideoOpen {
        video_id: i64,
        seek_secs: f64,
    },
    VideoPlayPause,
    VideoSeek(f64),
    VideoStop,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Event {
    ThumbReady {
        source_gen: u64,
        source_id: String,
        photo_id: i64,
        b64: String,
    },
    OriginalReady {
        turns: u8,
        photo_id: i64,
        b64: String,
    },
    MapTileReady {
        z: u32,
        x: u32,
        y: u32,
        b64: String,
    },
    VideoFrameReady {
        video_id: i64,
        timestamp_secs: f64,
        duration_secs: f64,
        playing: bool,
        b64: String,
    },
    VideoPlaybackEnded {
        video_id: i64,
    },
    SearchReady(u64),
    JobUpdated(JobProgress),
    StateChanged(Box<View>),
}

pub const SCENES: [&str; 10] = [
    "山川森林",
    "海边湖泊",
    "美食",
    "宠物",
    "人像合影",
    "建筑街景",
    "夜景",
    "花卉",
    "文档截图",
    "室内",
];
