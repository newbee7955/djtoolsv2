//! Native capture. A scan nonce references pinned, hashed local paths held by the host.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub enabled: bool,
    pub clipboard: String,
    pub screenshot: String,
    pub archive: bool,
    pub limit_mb: u32,
    pub ai: bool,
    pub paused: bool,
}
impl Default for Prefs {
    fn default() -> Self {
        Self {
            enabled: false,
            clipboard: String::new(),
            screenshot: String::new(),
            archive: false,
            limit_mb: 20,
            ai: true,
            paused: false,
        }
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Candidate {
    pub name: String,
    pub size: u64,
    pub status: String,
    pub duplicate: bool,
    pub image: bool,
    pub blocked: bool,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Job {
    pub source: String,
    pub id: i64,
    pub title: String,
    pub state: String,
    pub entry: Option<i64>,
    pub version: i64,
    pub time: i64,
    pub path: bool,
    pub undo: bool,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub prefs: Prefs,
    pub home: String,
    pub custom: bool,
    pub installed: bool,
    pub registered: [bool; 2],
    pub published: usize,
    pub reviews: usize,
    pub total: usize,
    pub indexed: usize,
    pub vectors: usize,
    pub chunks: usize,
    pub vector_bytes: u64,
    pub jobs: Vec<Job>,
    pub templates: Vec<(String, String)>,
    pub files: Vec<Candidate>,
    pub token: u64,
    pub skipped: usize,
    pub notice: String,
    pub switched: bool,
}
#[derive(Default, Serialize, Deserialize)]
pub struct Metadata {
    pub category: String,
    pub tags: Vec<String>,
    pub kind: String,
    pub classify: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub enum Op {
    Confirm(Box<Op>, Metadata),
    Refresh,
    Save(Prefs),
    Switch {
        directory: Option<String>,
        existing: bool,
        migrate: bool,
    },
    OpenHome,
    Snapshot(String),
    Queue,
    Scan(Vec<String>),
    Process {
        token: u64,
        index: usize,
        archive: Option<bool>,
        vision: Option<String>,
    },
    ProcessTo {
        token: u64,
        index: usize,
        archive: Option<bool>,
        category: String,
        private: bool,
    },
    DropScan,
    Text {
        title: String,
        body: String,
        private: bool,
    },
    Image(String),
    Undo(i64),
    Retry(i64),
    Reindex,
    ClearHistory,
}

impl View {
    pub fn index_warning(&self) -> bool {
        self.chunks >= 40_000 || self.vector_bytes >= 150 * 1024 * 1024
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scale_thresholds() {
        let mut view = View {
            chunks: 39999,
            vector_bytes: 150 * 1024 * 1024 - 1,
            ..Default::default()
        };
        assert!(!view.index_warning());
        view.chunks += 1;
        assert!(view.index_warning());
        view.chunks = 0;
        view.vector_bytes += 1;
        assert!(view.index_warning());
    }
}
