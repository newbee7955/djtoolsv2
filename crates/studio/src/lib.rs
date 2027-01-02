//! Private host ↔ native window protocol. No worker receives these handles or credentials.
use anyhow::{ensure, Result};
pub use dj_knowledge_model as kb;
pub use dj_workspace_model as fs;
pub mod agents;
pub mod ai;
pub mod album;
pub mod analyzer;
pub mod assist;
pub mod clips;
pub mod lan;
pub mod picture;
pub mod recorder;
pub mod stash;
pub mod storage;

pub mod capture;
pub mod downloader;
pub mod prefs;
pub mod processing;
pub mod records;
pub mod samba;
mod settings;
pub mod sources;
pub mod tools;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
pub use settings::*;
use std::io::{Read, Write};
pub const MD: &str = "markdown-editor";
pub const KB: &str = "knowledge-base";
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tool {
    Markdown,
    Knowledge,
}
impl Tool {
    pub fn id(self) -> &'static str {
        match self {
            Self::Markdown => MD,
            Self::Knowledge => KB,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Markdown => "Markdown 编辑器",
            Self::Knowledge => "知识库",
        }
    }
}
#[derive(Default, Clone, Debug, Serialize, Deserialize)]
pub struct State {
    pub installed: bool,
    pub enabled: bool,
    pub version: String,
    pub digest: String,
    pub available: String,
    pub previous: Option<String>,
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct Shelf {
    pub md: State,
    pub kb: State,
    pub profile: String,
}
impl Shelf {
    pub fn get(&self, t: Tool) -> &State {
        match t {
            Tool::Markdown => &self.md,
            Tool::Knowledge => &self.kb,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Manage {
    Install { digest: String },
    Enable(bool),
    Rollback,
    Uninstall,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Provider {
    Jira,
    Confluence,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Endpoint {
    pub provider: Provider,
    pub endpoint: String,
    pub account: String,
    pub token: String,
    pub query: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Op {
    Linked {
        root: Option<String>,
        writable: bool,
        op: Box<Op>,
    },
    Capture(Box<capture::Op>),
    Records(Box<records::Op>),
    Sources(Box<sources::Op>),
    Agents(Box<agents::Op>),
    Start,
    Settings,
    Album(Box<album::Op>),
    Clips(Box<clips::Op>),
    Lan(Box<lan::Op>),
    Picture(Box<picture::Op>),
    Stash(Box<stash::Op>),
    Assist(Box<assist::Op>),
    Analyzer(Box<analyzer::Op>),
    Storage(Box<storage::Op>),
    Recorder(Box<recorder::Op>),

    Downloader(Box<downloader::Op>),
    Samba(Box<samba::Op>),
    Tools(Box<tools::Op>),
    Ai(Box<ai::Op>),
    Prefs(Box<prefs::Op>),
    Configure(Options),
    ExportConfig {
        path: String,
        password: String,
        parts: Parts,
    },
    PreviewConfig {
        path: String,
        password: String,
        parts: Parts,
        #[serde(default)]
        mode: RestoreMode,
    },
    RestoreConfig(u64),
    CancelRestore,
    IndexStatus,
    Rebuild(String),
    DownloadModel(String),
    RenameChat(i64, String),
    ChatPage(i64, usize),
    Digest {
        selection: String,
        query: String,
        items: Vec<(i64, i64)>,
    },
    ContinueDigest,
    Hybrid {
        facets: Box<records::Facets>,
        key: Option<String>,
        query: String,
        offset: usize,
    },
    Manage(Tool, Manage),
    Files(fs::Op),
    OpenExternal {
        path: String,
        write: bool,
        new_text: Option<String>,
    },
    Mount {
        path: String,
        write: bool,
    },
    Import {
        path: String,
        dir: String,
    },
    Export {
        path: String,
        target: String,
    },
    SaveAs {
        target: String,
        text: String,
    },
    Check(String),
    Knowledge(kb::Op),
    Propose {
        title: String,
        text: String,
    },
    PreviewBatch(Vec<String>),
    PreviewSource(String),
    PreviewRemote(Endpoint),
    Commit(u64),
    Abort,
    ExportNote {
        id: i64,
        version: i64,
        target: String,
    },
    AskModel {
        #[serde(default)]
        private: bool,
        #[serde(default)]
        rewrite: bool,
        facets: Box<records::Facets>,
        /// The exact global selection presented for this one request.
        selection: Option<String>,
        vectors: Option<String>,
        conversation: Option<i64>,
        question: String,
    },
    /// Selection is restricted to a single page issued by this controller.
    DigestPage {
        selection: String,
        nonce: u64,
        items: Vec<(i64, i64)>,
    },
    /// An explicit, local-only search of related documents after an issue lookup.
    RelatedText {
        facets: Box<records::Facets>,
        query: String,
        offset: usize,
    },
    CheckCoverage {
        key: String,
        facets: Box<records::Facets>,
    },
    FillVectors {
        key: String,
        nonce: u64,
    },
}
impl Op {
    /// Automatic continuation and read-only lookups must not consume a digest.
    pub fn keeps_digest(&self) -> bool {
        matches!(
            self,
            Op::ContinueDigest | Op::Knowledge(kb::Op::Citation { .. })
        ) || matches!(self, Op::Hybrid { offset, .. } | Op::RelatedText { offset, .. }
                | Op::Knowledge(kb::Op::List { offset, filter: kb::Filter::Search, .. }) if *offset > 0)
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VectorPlan {
    pub key: String,
    pub facets: records::Facets,
    pub nonce: u64,
    pub expected: usize,
    pub valid: usize,
    pub missing: usize,
    pub reason: String,
    pub total_valid: usize,
    pub notice: String,
    #[serde(default)]
    pub coverage_ratio: f64,
    #[serde(default)]
    pub is_partial: bool,
    #[serde(default)]
    pub semantic_weight: f64,
}
#[derive(Serialize, Deserialize)]
pub enum Update {
    Digest(Box<kb::Turn>),
    Capture(Box<capture::View>),
    Records(Box<records::View>),
    Sources(Box<sources::View>),
    Agents(Box<agents::View>),
    Ready {
        profile: Box<Shelf>,
        files: Box<fs::View>,
        configuration: Box<Configuration>,
    },
    Configuration(Box<Configuration>),
    Album(Box<album::View>),
    Clips(Box<clips::View>),
    Lan(Box<lan::View>),
    Picture(Box<picture::View>),
    Stash(Box<stash::View>),
    Assist(Box<assist::View>),
    Analyzer(Box<analyzer::View>),
    Storage(Box<storage::View>),
    Recorder(Box<recorder::View>),

    Downloader(Box<downloader::View>),
    Samba(Box<samba::View>),
    Tools(Box<tools::View>),
    Restore {
        nonce: u64,
        summary: String,
    },
    Ai(Box<ai::View>),
    Prefs(Box<prefs::View>),
    Index {
        count: usize,
        notice: String,
    },
    Managed(Box<Shelf>),
    Files(Box<fs::View>),
    Drafted,
    Checked(String),
    Knowledge(Box<kb::View>),
    Batch {
        nonce: u64,
        summary: String,
    },
    Notice(String),
    VectorPlan(Box<VectorPlan>),
}
#[derive(Serialize, Deserialize)]
pub enum Client {
    Cancel,
    Quit,
    Tools(Box<dj_contract::Request>),
    Studio(Box<Op>),
}
#[derive(Serialize, Deserialize)]
pub enum Server {
    /// Release regenerable state only. No user or background task is suspended.
    Rest,
    Progress(String),
    Status {
        message: String,
        percent: Option<u8>,
    },
    AlbumEvent(Box<album::Event>),
    AssistEvent(Box<assist::View>),
    DownloaderEvent(Box<downloader::Event>),
    SambaEvent(Box<samba::Event>),
    Capture(u8),
    RequestQuit,
    Tools(Box<dj_contract::Reply>),
    Studio(Box<Update>),
    Failed(String),
}
// The trusted channel allows complete documents. The worker protocol keeps its own 1 MiB bound.
pub const FRAME_LIMIT: usize = 12 * 1024 * 1024;
pub fn write<T: Serialize>(writer: &mut impl Write, msg: &T) -> Result<()> {
    let data = serde_json::to_vec(msg)?;
    ensure!(data.len() <= FRAME_LIMIT, "内容过大，请缩小范围");
    writer.write_all(&(data.len() as u32).to_le_bytes())?;
    writer.write_all(&data)?;
    writer.flush()?;
    Ok(())
}
pub fn read<T: DeserializeOwned>(reader: &mut impl Read) -> Result<T> {
    let mut head = [0; 4];
    reader.read_exact(&mut head)?;
    let n = u32::from_le_bytes(head) as usize;
    ensure!((1..=FRAME_LIMIT).contains(&n), "窗口帧长度无效");
    let mut bytes = vec![0; n];
    reader.read_exact(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
#[test]
fn trusted_frames_do_not_change_worker_limits() {
    let mut bytes = vec![];
    write(
        &mut bytes,
        &Client::Studio(Box::new(Op::Check("中".repeat(380000)))),
    )
    .unwrap();
    assert!(read::<Client>(&mut &bytes[..]).is_ok());
    assert!(dj_contract::read::<Client>(&mut &bytes[..]).is_err());
    assert!(read::<Client>(&mut &u32::MAX.to_le_bytes()[..]).is_err());
}
