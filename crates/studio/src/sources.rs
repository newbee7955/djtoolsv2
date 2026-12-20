//! Only the trusted desktop submits drafts. Credentials never appear in views.
use super::Provider;
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub id: u64,
    pub provider: Provider,
    pub name: String,
    pub base: String,
    pub cloud: bool,
    pub basic: bool,
    pub account: String,
    pub has_secret: bool,
    pub allow_http: bool,
    pub keys: Vec<String>,
    pub pages: Vec<String>,
    pub labels: Vec<String>,
    pub extra: String,
    pub space: String,
    pub category: String,
    pub kind: String,
    pub private: bool,
    pub mirror: bool,
    pub comments: bool,
    pub enabled: bool,
    pub minutes: u32,
    pub limit: usize,
    pub delay: u32,
    pub direct: bool,
    pub ai: bool,
}
impl Config {
    pub fn new(provider: Provider) -> Self {
        Self {
            id: 0,
            provider,
            name: format!("{provider:?}"),
            base: String::new(),
            cloud: false,
            basic: false,
            account: String::new(),
            has_secret: false,
            allow_http: false,
            keys: vec![],
            pages: vec![],
            labels: vec![],
            extra: String::new(),
            space: "工作".into(),
            category: String::new(),
            kind: "reference".into(),
            private: true,
            mirror: false,
            comments: true,
            enabled: false,
            minutes: 60,
            limit: 5000,
            delay: 150,
            direct: false,
            ai: false,
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Draft {
    pub config: Config,
    pub token: Option<String>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Status {
    pub id: u64,
    pub last: String,
    pub state: String,
    pub running: bool,
    pub result: String,
    pub progress: String,
    pub cursor: String,
    pub full: String,
}
#[derive(Clone, Debug, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Action {
    #[default]
    Create,
    Update,
    Unchanged,
    Missing,
}
impl Action {
    pub fn label(self) -> &'static str {
        match self {
            Self::Create => "新增",
            Self::Update => "待更新",
            Self::Unchanged => "未变化",
            Self::Missing => "来源缺失",
        }
    }
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Summary {
    pub entry: Option<i64>,
    pub id: String,
    pub title: String,
    pub version: String,
    pub updated: String,
    pub action: Action,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    Range,
    Plan,
    Reconcile,
    Quick(String),
    Incremental,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preview {
    pub id: u64,
    pub nonce: u64,
    pub mode: Mode,
    pub items: Vec<Summary>,
    pub truncated: bool,
    pub offset: usize,
    pub total: usize,
    pub counts: [usize; 4],
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Origin {
    pub private: bool,
    pub archived: bool,
    pub category: String,
    pub bytes: u64,
    pub id: i64,
    pub title: String,
    pub path: String,
    pub status: String,
    pub connector: u64,
    pub reference: String,
    pub replacement: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct View {
    pub spaces: Vec<(String, bool)>,
    pub types: Vec<(String, String)>,
    pub counts: [usize; 5],
    pub updates: Vec<i64>,
    pub matched: Vec<i64>,
    pub filter: usize,
    pub search: String,
    pub reset: bool,
    pub configs: Vec<Config>,
    pub states: Vec<Status>,
    pub choices: Option<Vec<(String, String)>>,
    pub preview: Option<Preview>,
    pub local: Vec<Origin>,
    pub local_total: usize,
    pub local_offset: usize,
    pub inspected: bool,
    pub remap: Option<u64>,
    pub notice: String,
    pub saved: bool,
    pub changed: bool,
}
#[derive(Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Test(Draft),
    Discover(Draft),
    Save(Draft),
    Delete(u64),
    Start(u64, Mode),
    Poll(u64),
    Cancel(u64),
    Show(u64, usize),
    Apply {
        nonce: u64,
        groups: [bool; 4],
        exceptions: Vec<String>,
        ai: Option<String>,
    },
    Inspect(i64),
    Scan(usize),
    Find(usize, String, usize),
    Resync(Vec<i64>, Option<String>),
    Open(i64, bool),
    Remap(String),
    RemapPage(u64, usize),
    ApplyRemap(u64, Vec<i64>),
    Forget(Vec<i64>),
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn private_and_manual_by_default() {
        for p in [Provider::Jira, Provider::Confluence] {
            let c = Config::new(p);
            assert!(c.private && !c.enabled && !c.ai && !c.allow_http && !c.direct);
        }
    }
}
