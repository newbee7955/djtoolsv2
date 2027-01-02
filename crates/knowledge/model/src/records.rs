//! Owner-only knowledge organization. The window can name a revision but never a database.
use super::{Action, Card, Filter};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub type Revision = (i64, i64);
pub type Counts = Vec<(String, usize)>;

/// A query scope can only narrow the eligible published revision. The host
/// supplies unredacted metadata to this predicate, and redacts it afterwards.
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facets {
    pub space: String,
    pub category: String,
    pub kind: String,
    pub source: String,
    pub agent: String,
    pub project: String,
    pub claim: String,
    pub implementation: String,
    pub tags: Vec<String>,
    pub from: Option<i64>,
    /// Start of the local day following the requested last day.
    pub until: Option<i64>,
    pub invalid_dates: bool,
}
fn source_type(c: &Card) -> &str {
    let source = c.source.as_str();
    if source == "AI 会话" {
        return "agent";
    }
    if source.starts_with("Jira-") || source == "Jira" {
        return "jira";
    }
    if source.starts_with("Confluence-") || source == "Confluence" {
        return "confluence";
    }
    if source.starts_with("工作区-") {
        return "workspace";
    }
    if source == "本地文件" {
        return "file";
    }
    if source == "MCP" {
        return "mcp";
    }
    if source == "截图" {
        return "screenshot";
    }
    if source == "剪贴板" {
        return "clipboard";
    }
    if source == "手动收录" {
        return "manual";
    }
    if c.tags.iter().any(|s| s == "来源:MCP") || c.category == "AI 工具" {
        return "mcp";
    }
    if c.tags.iter().any(|s| s == "来源:截图")
        || (c.category == "快速收录" && c.title.starts_with("截图 "))
    {
        return "screenshot";
    }
    if c.tags.iter().any(|s| s == "来源:剪贴板") || c.category == "快速收录" {
        return "clipboard";
    }
    source
}
impl Facets {
    pub fn empty(&self) -> bool {
        self == &Self::default()
    }
    pub fn accepts(&self, c: &Card) -> bool {
        if c.published != Some(c.version)
            || c.private
            || c.paused
            || c.archived
            || c.trashed
            || self.invalid_dates
        {
            return false;
        }
        self.matches_metadata(c)
    }
    /// Owner-only filters. Callers must check visibility separately.
    pub fn matches_metadata(&self, c: &Card) -> bool {
        if self.empty() {
            return true;
        }
        let full = match c.category.as_str() {
            "" | "未分类" => "收件箱",
            name => name,
        };
        let (space, category) = full.split_once('/').unwrap_or((full, ""));
        let want_space = match self.space.trim() {
            "未分类" => "收件箱",
            s => s,
        };
        let prefix = self.category.trim().trim_matches('/');
        if !want_space.is_empty() && want_space != space {
            return false;
        }
        if !prefix.is_empty()
            && category != prefix
            && !category
                .strip_prefix(prefix)
                .is_some_and(|tail| tail.starts_with('/'))
        {
            return false;
        }
        let tagged = |prefix: &str| c.tags.iter().find_map(|s| s.strip_prefix(prefix));
        if !self.kind.is_empty() && self.kind != tagged("类型:").unwrap_or("knowledge") {
            return false;
        }
        if self.tags.iter().any(|tag| {
            let want = tag.trim().to_lowercase();
            !want.is_empty()
                && !c
                    .tags
                    .iter()
                    .any(|s| s.trim().to_lowercase() == want)
        }) {
            return false;
        }
        let source = source_type(c);
        if !self.source.is_empty()
            && self.source != source
            && !(self.source == "file" && source == "workspace")
        {
            return false;
        }
        let agent = source == "agent";
        if !agent
            && [
                &self.project,
                &self.claim,
                &self.implementation,
                &self.agent,
            ]
            .iter()
            .any(|s| !s.is_empty())
        {
            return false;
        }
        if agent {
            let kind = if self.agent == "claude-code" {
                "Claude Code"
            } else {
                self.agent.as_str()
            };
            if !kind.is_empty()
                && !c.tags.iter().any(|t| t.eq_ignore_ascii_case(kind))
                && !c
                    .reference
                    .split('/')
                    .next()
                    .is_some_and(|k| k.eq_ignore_ascii_case(kind))
            {
                return false;
            }
            if !self.project.is_empty()
                && tagged("项目:")
                    .is_none_or(|p| p.to_lowercase() != self.project.trim().to_lowercase())
            {
                return false;
            }
            let claim = match self.claim.as_str() {
                "decision" => "用户决策",
                "fact" => "观察事实",
                "proposal" => "设计方案",
                "experience" => "实践经验",
                "" => "",
                _ => return false,
            };
            let status = match self.implementation.as_str() {
                "planned" => "计划实施",
                "implemented" => "已实施",
                "unknown" => "实施未核实",
                "" => "",
                _ => return false,
            };
            if !claim.is_empty() || !status.is_empty() {
                let matched = c.tags.iter().any(|tag| {
                    let (label, state) = tag.split_once('（').unwrap_or((tag, ""));
                    let label = if label == "执行记录" {
                        "观察事实"
                    } else {
                        label
                    };
                    let state = state.trim_end_matches('）');
                    (claim.is_empty() || label == claim) && (status.is_empty() || state == status)
                });
                if !matched {
                    return false;
                }
            }
        }
        if self.from.is_none() && self.until.is_none() {
            return true;
        }
        let at = if agent {
            tagged("发生时间:")
                .and_then(|t| t.parse::<i64>().ok())
                .filter(|t| *t > 0)
                .unwrap_or(c.updated_at)
        } else {
            c.updated_at
        };
        self.from.is_none_or(|n| at >= n) && self.until.is_none_or(|n| at < n)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    All,
    Pending,
    Recent,
    Conflicts,
    Duplicates,
    History,
    Missing,
    Invalid,
    Directory,
    Timeline,
    Topic(i64),
    Similar(i64),
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Query {
    pub mode: Mode,
    pub filter: Filter,
    pub public_only: bool,
    pub category: String,
    pub kind: String,
    pub source: String,
    pub tag: String,
    pub text: String,
    pub from: Option<i64>,
    pub until: Option<i64>,
    pub offset: usize,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Field {
    pub key: String,
    pub label: String,
    pub kind: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Template {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub description: String,
    pub fields: Vec<Field>,
}
impl Template {
    pub fn builtin(&self) -> bool {
        matches!(
            self.id.as_str(),
            "knowledge" | "problem" | "journal" | "idea" | "reference"
        )
    }
    pub fn skeleton(&self) -> String {
        self.fields
            .iter()
            .map(|f| {
                format!(
                    "## {}\n{}\n",
                    f.label,
                    if f.kind == "list" { "- " } else { "" }
                )
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Library {
    pub spaces: BTreeMap<String, bool>,
    pub templates: Vec<Template>,
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Relation {
    Related,
    Conflict,
    Replaces,
    Duplicate,
}
impl Relation {
    pub fn name(self) -> &'static str {
        match self {
            Self::Related => "关联补充",
            Self::Conflict => "内容冲突",
            Self::Replaces => "取代旧版",
            Self::Duplicate => "重复资料",
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Edge {
    pub source: Revision,
    pub target: Revision,
    pub first: String,
    pub second: String,
    pub relation: Relation,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Disagreement {
    pub a: Revision,
    pub b: Revision,
    pub first: String,
    pub second: String,
    pub stale: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Row {
    pub affected_turns: usize,
    pub card: Card,
    pub captured: i64,
    pub kind: String,
    pub score: u8,
    pub replaced: bool,
    pub undo: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Activity {
    pub id: i64,
    pub title: String,
    pub label: String,
    pub time: i64,
    pub version: i64,
    pub source: String,
    pub category: String,
    pub private: bool,
    pub kind: String,
    pub replacement: Option<(i64, String)>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Suggestion {
    pub title: String,
    pub category: String,
    pub tags: Vec<String>,
    pub kind: String,
    pub summary: String,
    pub fields: BTreeMap<String, Vec<String>>,
    pub suggested: Option<Template>,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub pause: Option<PauseConfirmation>,
    pub query: Query,
    pub rows: Vec<Row>,
    pub events: Vec<Activity>,
    pub total: usize,
    pub config: Library,
    pub categories: Counts,
    pub tags: Counts,
    pub types: Counts,
    pub sources: Counts,
    pub edges: Vec<Edge>,
    pub disagreements: Vec<Disagreement>,
    pub selection: Vec<Revision>,
    pub suggestion: Option<Suggestion>,
    pub assessment: Option<(String, String)>,
    pub notice: String,
    pub anchor: Option<(Revision, String)>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Edit {
    Act(Action),
    Undo,
    Move(String),
    AddTag(String),
    RemoveTag(String),
    Type(String),
    Rename(String, String),
    Retag(String, String),
    Space(String, Option<bool>),
    SaveTemplate(Template),
    DeleteTemplate(String),
    Link(Relation),
    Unlink,
    Merge,
    UndoMerge,
    Accept(Suggestion, bool),
    RestoreVersion(i64),
    NoteDisagreement,
    ClearDisagreement,
    ConfirmPause {
        relation: Relation,
        expected_published: Option<i64>,
        expected_paused: bool,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PauseConfirmation {
    pub message: String,
    pub edit: Edit,
}
