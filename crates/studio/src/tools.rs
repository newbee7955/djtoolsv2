//! Trusted desktop controls for the local tool service.
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Op {
    Refresh,
    Enable(bool),
    Allow {
        name: String,
        enabled: bool,
    },
    CopyConnection,
    ShowConnection,
    Rotate,
    Run {
        name: String,
        input: String,
    },
    ClearCalls,
    Directory(Option<String>),
    Subdirectories(bool),
    SetOcrLanguage(String),
    CaptureScreen,
    RecognizeFile(String),
    RecognizeFileWithLang {
        path: String,
        language: Option<String>,
    },
    Document {
        name: String,
        path: String,
        text: String,
    },
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub enabled: bool,
    pub running: bool,
    pub url: String,
    pub directory: Option<String>,
    #[serde(default)]
    pub subdirectories: bool,
    pub tools: Vec<Tool>,
    pub calls: Vec<Call>,
    pub notice: String,
    /// Only populated in the response to a deliberate copy operation.
    pub connection: Option<String>,
    /// Populated only for inline display without triggering clipboard copy.
    #[serde(default)]
    pub preview_connection: Option<String>,
    /// Local trial results are never part of the status snapshot.
    pub output: Option<String>,
    #[serde(default)]
    pub ocr_languages: Vec<String>,
    #[serde(default)]
    pub ocr_language: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub label: String,
    pub description: String,
    pub allowed: bool,
    pub available: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Call {
    pub name: String,
    pub remote: bool,
    pub status: String,
    pub time: i64,
    pub duration_ms: u64,
}
