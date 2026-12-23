//! Trusted session review protocol. Only keys and revisions can authorize a change.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Ord, PartialOrd, Hash, Serialize, Deserialize,
)]
pub enum Kind {
    #[default]
    Codex,
    ZCode,
    Antigravity,
    Claude,
    ChatGpt,
}
impl Kind {
    pub const ALL: [Kind; 5] = [
        Self::Codex,
        Self::ZCode,
        Self::Antigravity,
        Self::Claude,
        Self::ChatGpt,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::ZCode => "ZCode",
            Self::Antigravity => "Antigravity",
            Self::Claude => "Claude Code",
            Self::ChatGpt => "ChatGPT",
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Ref {
    pub key: String,
    pub revision: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum State {
    #[default]
    New,
    Updated,
    Failed,
    Review,
    Done,
    Ignored,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Ignore {
    Revision,
    Always,
    Restore,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Mode {
    Local,
    #[default]
    Auto,
    Manual,
    Summary,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Op {
    Refresh,
    Scan,
    Tick,
    More(u64),
    Next(u64),
    Cancel(u64),
    EnableLocal,
    Enable(Kind, bool),
    Auto(bool),
    Root(Kind, Option<String>),
    Ignore(Ref, Ignore),
    Review(Ref),
    Undo(Ref),

    Parse {
        item: Ref,
        mode: Mode,
        docs: bool,
        consent: Option<String>,
    },
    Publish {
        item: Ref,
        claims: Vec<String>,
        private: bool,
    },
    TryDistill {
        token: u64,
        item: Ref,
        space: String,
        policy: crate::processing::Policy,
    },
    Distill {
        token: u64,
        item: Ref,
        mode: Mode,
        space: String,
        rev: i64,
        consent: Option<String>,
    },
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Task {
    pub id: Ref,
    pub kind: Kind,
    pub title: String,
    pub project: String,
    pub paths: Vec<String>,
    pub uuid: String,
    pub parent: String,
    pub started: i64,
    pub updated: i64,
    pub archived: bool,
    pub state: State,
    pub reason: String,
    pub published: usize,
    pub automatic: usize,
    pub outcome: String,
    pub private_only: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Evidence {
    pub id: String,
    pub role: String,
    pub text: String,
    pub at: i64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Claim {
    pub id: String,
    pub kind: String,
    pub text: String,
    pub evidence: Vec<Evidence>,
    pub blocked: String,
    pub notes: Vec<String>,
    pub implementation: String,
    pub reviewed: bool,
    pub automatic: bool,
}
impl Claim {
    pub fn eligible(&self) -> bool {
        self.kind != "unverified"
            && self.blocked.is_empty()
            && !self.evidence.is_empty()
            && !self.automatic
    }
    pub fn label(&self) -> &'static str {
        match self.kind.as_str() {
            "decision" => "用户决策",
            "fact" => "观察事实",
            "proposal" => "设计方案",
            "experience" => "实践经验",
            _ => "待核实",
        }
    }
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Previous {
    pub id: i64,
    pub text: String,
    pub at: i64,
    pub suspended: bool,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Review {
    pub item: Ref,
    pub private_only: bool,
    pub claims: Vec<Claim>,
    pub warnings: Vec<String>,
    pub previous: Vec<Previous>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Settings {
    pub enabled: Vec<Kind>,
    pub roots: BTreeMap<Kind, String>,
    pub auto: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: vec![],
            roots: BTreeMap::new(),
            auto: true,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Progress {
    pub nonce: u64,
    pub stage: String,
    pub part: usize,
    pub parts: usize,
    pub request: usize,
    pub characters: usize,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct View {
    #[serde(default)]
    pub token: u64,
    #[serde(default)]
    pub policies: Vec<(String, crate::processing::Policy)>,
    pub tasks: Vec<Task>,
    pub more: Option<u64>,
    pub tail: bool,
    pub settings: Settings,
    pub review: Option<Review>,
    pub progress: Option<Progress>,
    pub warnings: Vec<String>,
    pub last_scan: i64,
    pub notice: String,
    pub model: Option<(String, String)>,
    pub failed: bool,
}
