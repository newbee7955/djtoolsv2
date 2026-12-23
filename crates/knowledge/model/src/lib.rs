//! Local knowledge UI protocol. Only the trusted owner UI may use management operations.
pub mod records;
use serde::{Deserialize, Serialize};

pub const PAGE_SIZE: usize = 40;
pub const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_BATCH_BYTES: usize = 3 * 1024 * 1024;
pub const MAX_ITEMS: usize = 200;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    List {
        filter: Filter,
        query: String,
        offset: usize,
    },
    Open {
        id: i64,
    },
    Capture(Draft),
    Sync {
        source: String,
        items: Vec<Draft>,
    },
    Edit {
        id: i64,
        draft: Draft,
    },
    Change {
        id: i64,
        action: Action,
    },
    Version {
        id: i64,
        version: i64,
    },
    Citation {
        id: i64,
        version: i64,
    },
    Ask {
        conversation: Option<i64>,
        question: String,
    },
    Chats,
    Chat {
        id: i64,
    },
    DeleteChat {
        id: i64,
    },
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Filter {
    #[default]
    All,
    Review,
    Draft,
    Published,
    Paused,
    Private,
    Favorite,
    Archived,
    Trash,
    /// Only the currently eligible published revision can match.
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    Submit,
    Withdraw,
    Publish,
    Pause,
    Resume,
    Private(bool),
    Favorite(bool),
    Archive,
    Trash,
    Restore,
    /// Discard the pending revision and return to the published version.
    Reject,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub title: String,
    pub body: String,
    pub category: String,
    pub tags: Vec<String>,
    /// Required only for Sync. A relative source key, never a path to open.
    pub reference: String,
    pub private: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct View {
    #[serde(default)]
    pub page_nonce: u64,
    #[serde(default)]
    pub hits: Vec<EvidenceHit>,
    #[serde(default)]
    pub positions: Vec<Vec<Option<(usize, usize)>>>,
    #[serde(default)]
    pub exact: bool,

    pub cards: Vec<Card>,
    pub total: usize,
    pub offset: usize,
    pub selected: Option<Card>,
    /// An explicit revision is always a read-only snapshot, even after rejection.
    #[serde(default)]
    pub historical: bool,
    pub versions: Vec<Version>,
    pub timeline: Vec<Event>,
    pub conversations: Vec<Conversation>,
    pub chat: Option<Chat>,
    pub notice: String,
    pub sync: Option<SyncStats>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Card {
    pub id: i64,
    pub version: i64,
    pub published: Option<i64>,
    pub title: String,
    /// Only populated in View.selected.
    pub body: String,
    pub summary: String,
    pub category: String,
    pub tags: Vec<String>,
    pub source: String,
    pub reference: String,
    pub review: bool,
    pub private: bool,
    pub favorite: bool,
    pub paused: bool,
    pub archived: bool,
    pub trashed: bool,
    /// Unix seconds.
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Version {
    pub version: i64,
    pub title: String,
    pub created_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Event {
    pub id: i64,
    pub version: i64,
    pub label: String,
    pub created_at: i64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SyncStats {
    pub added: usize,
    pub updated: usize,
    pub unchanged: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conversation {
    pub id: i64,
    pub title: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Chat {
    pub id: i64,
    pub summary: String,
    /// Latest three turns, oldest first.
    pub turns: Vec<Turn>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Turn {
    #[serde(default)]
    pub retired: bool,
    pub question: String,
    pub answer: String,
    pub citations: Vec<Citation>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Citation {
    pub id: i64,
    pub version: i64,
    pub title: String,
    pub excerpt: String,
}

impl Turn {
    pub fn visible_answer(&self) -> String {
        self.answer
            .lines()
            .filter(|line| !line.trim().starts_with("<!--CONFLICT:"))
            .collect::<Vec<_>>()
            .join("\n")
    }
    /// Model output may suggest a pair, never supply persistent IDs or mutate records.
    pub fn conflicts(&self) -> Vec<(usize, usize, String)> {
        let mut pairs = Vec::new();
        for line in self.answer.lines() {
            let Some((link, why)) = line
                .trim()
                .strip_prefix("<!--CONFLICT:")
                .and_then(|s| s.strip_suffix("-->"))
                .and_then(|s| s.split_once('|'))
            else {
                continue;
            };
            let Some((a, b)) = link.split_once("->") else {
                continue;
            };
            let pos = |s: &str| {
                s.trim()
                    .parse::<usize>()
                    .ok()?
                    .checked_sub(1)
                    .filter(|&i| i < self.citations.len())
            };
            let (Some(a), Some(b)) = (pos(a), pos(b)) else {
                continue;
            };
            if self.citations[a].id != self.citations[b].id
                && !pairs
                    .iter()
                    .any(|&(x, y, _)| (a, b) == (x, y) || (b, a) == (x, y))
            {
                pairs.push((a, b, why.chars().take(200).collect()));
            }
        }
        pairs
    }
}
#[test]
fn conflict_indices_are_checked() {
    let turn=Turn{
            retired: false,answer:"说明\n<!--CONFLICT:1->2|时间不同-->\n<!--CONFLICT:2->1|重复-->\n<!--CONFLICT:0->9|越界-->".into(),question:String::new(),created_at:0,citations:(1..=2).map(|id|Citation{id,version:1,title:String::new(),excerpt:String::new()}).collect()};
    assert_eq!(turn.visible_answer(), "说明");
    assert_eq!(turn.conflicts(), vec![(0, 1, "时间不同".into())]);
}

pub fn sensitive(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    // Match JSON, YAML, TOML and environment assignments without storing
    // the credential or depending on the surrounding file being well formed.
    let value: String = lower
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '\\'))
        .collect();
    if value.contains("privatekey-----")
        || value.split_inclusive([':', '=']).any(|field| {
            let Some(key) = field.strip_suffix([':', '=']) else {
                return false;
            };
            let suffix: String = key
                .chars()
                .rev()
                .take(32)
                .filter(|c| !matches!(c, '-' | '_'))
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            [
                "password",
                "passwd",
                "secretkey",
                "accesssecret",
                "apikey",
                "clientsecret",
                "authorization",
                "accesstoken",
                "refreshtoken",
                "authtoken",
                "token",
            ]
            .iter()
            .any(|k| suffix.ends_with(k))
        })
    {
        return true;
    }
    lower
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'))
        .any(|w| {
            (w.len() >= 20
                && ["sk-", "ghp_", "gho_", "akia", "xoxb-", "sk_live_"]
                    .iter()
                    .any(|p| w.starts_with(p)))
                || (w.bytes().all(|b| b.is_ascii_digit())
                    && (w.len() >= 16 || (w.len() == 11 && w.starts_with('1'))))
        })
}

mod markers;
pub use markers::locate;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EvidenceHit {
    pub id: i64,
    pub version: i64,
    /// Half-open UTF-8 byte offsets. Empty ranges are display-only.
    pub lo: usize,
    pub hi: usize,
    pub excerpt: String,
    pub label: String,
    pub terms: Vec<String>,
    pub lexical: Option<usize>,
    pub semantic: Option<usize>,
}
