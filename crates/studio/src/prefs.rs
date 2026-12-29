//! Private desktop preferences. Replies never include proxy credentials.
use serde::{Deserialize, Serialize};

pub const VERSION: &str = include_str!("../../../release-version.txt");

/// A settings package can be upgraded on its own. The installed host, not
/// the package or the shared GPUI engine, determines the update baseline.
pub fn host_version() -> &'static str {
    static CURRENT: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CURRENT.get_or_init(|| {
        let valid = |s: &String| {
            s.len() < 64
                && s.starts_with("2.")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b))
        };
        if let Ok(v) = std::env::var("DOUJIAO_HOST_VERSION") {
            if valid(&v) {
                return v;
            }
        }
        // Hosts before Preview 13.1 only supplied their executable path.
        fn legacy() -> Option<String> {
            use std::io::Read;
            let host = std::path::PathBuf::from(std::env::var_os("DOUJIAO_HOST")?);
            if !host.is_absolute() || host.file_name()?.to_str()? != "dj-core.exe" {
                return None;
            }
            let mut v = String::new();
            std::fs::File::open(host.with_file_name("version.txt"))
                .ok()?
                .take(128)
                .read_to_string(&mut v)
                .ok()?;
            Some(v.trim().to_string())
        }
        legacy()
            .filter(valid)
            .unwrap_or_else(|| VERSION.trim().to_owned())
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Section {
    Network,
    Directories,
    Media,
    AlbumModels,
    Updates,
    Security,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    System,
    Direct,
    Manual,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Folder {
    Workspace,
    Downloads,
    Media,
    AlbumModels,
    Updates,
    HostUpdates,
}

#[derive(Serialize, Deserialize)]
pub enum Op {
    Switch(Mode),
    Manual {
        address: String,
        user: String,
        password: String,
    },
    ClearProxy,
    TestNetwork,
    Workspace(Option<String>),
    Downloads(Option<String>),
    LanDirectory(Option<String>),
    LanPin(bool),
    Open(Folder),
    Media(Option<String>),
    ImportMedia(String),
    DownloadMedia {
        url: String,
        sha256: String,
    },
    DetectMedia,
    CheckMedia,
    ProbeMedia {
        path: String,
        sha256: String,
    },
    OfficialMedia,
    Package(Option<String>),
    CheckUpdate,
    InstallUpdate,
    CheckHostUpdate,
    DownloadHostUpdate,
    ApplyHostUpdate,
    DiscardHostUpdate,
    AutoHostUpdate(bool),
    AutoCheck(bool),
    AutoStart(bool),
    Diagnose,
    DouyinOpenLogin,
    DouyinSaveCookie(String),
    DouyinClearAuth,
    AlbumModelDownload(String),
    AlbumModelVerify(String),
    AlbumModelRemove(String),
    AlbumModelImportZip(String),
    AlbumModelImportDir(String),
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct AlbumModelView {
    pub id: String,
    pub name: String,
    pub description: String,
    pub total_bytes: u64,
    pub downloaded_bytes: u64,
    pub ready: bool,
    pub partial: bool,
    pub error: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Report {
    pub ok: bool,
    pub message: String,
    pub checked_at: i64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct LanPreferences {
    pub auto_pin_in_qr: bool,
    pub save_directory: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum HostEdition {
    Online,
    Offline,
    #[default]
    Standalone,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum HostInstallKind {
    Setup,
    #[default]
    Portable,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct HostUpdateView {
    pub version: String,
    pub tag: String,
    pub notes: String,
    pub file: String,
    pub size: u64,
    pub sha256: String,
    pub partial_bytes: u64,
    pub runtime_abi_changed: bool,
    pub ready: bool,
    pub cached_path: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct View {
    #[serde(default)]
    pub lan: LanPreferences,
    #[serde(default)]
    pub edition: HostEdition,
    #[serde(default)]
    pub install_kind: HostInstallKind,
    #[serde(default)]
    pub auto_host_update: bool,
    #[serde(default)]
    pub host_update: Option<HostUpdateView>,
    #[serde(default)]
    pub host_update_report: Option<Report>,
    #[serde(default)]
    pub auto_feed: bool,
    pub mode: Mode,
    pub address: String,
    pub authenticated: bool,
    pub network: Option<Report>,
    pub workspace: String,
    pub custom_workspace: bool,
    /// Empty delegates to the Windows save dialog's default location.
    pub downloads: String,
    #[serde(default)]
    pub default_downloads: String,
    #[serde(default)]
    pub douyin_auth_ok: bool,
    #[serde(default)]
    pub douyin_auth_hint: String,
    #[serde(default)]
    pub album_models: Vec<AlbumModelView>,
    #[serde(default)]
    pub windows_ocr_ready: bool,
    pub media_path: String,
    #[serde(default)]
    pub media_hash: String,
    pub media: Option<Report>,
    pub package: String,
    pub update: Option<Report>,
    pub feed: String,
    pub online: Option<Report>,
    pub available: Option<Package>,
    pub auto_check: bool,
    /// None when an isolated test profile or registry policy precludes startup registration.
    pub auto_start: Option<bool>,
    pub diagnostics: Vec<Report>,
    pub notice: String,
}
