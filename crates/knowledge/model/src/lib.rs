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
    #[serde(default)]
    pub skipped_duplicate: usize,
    #[serde(default)]
    pub skipped_modified: usize,
    #[serde(default)]
    pub skipped_archived: usize,
    #[serde(default)]
    pub skipped_trashed: usize,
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

fn strip_conflict_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(start) = rest.find("<!--") {
        let after = &rest[start + 4..];
        let trimmed = after.trim_start();
        let is_conflict = trimmed
            .get(..8)
            .is_some_and(|p| p.eq_ignore_ascii_case("conflict"))
            && trimmed
                .get(8..)
                .is_some_and(|tail| tail.trim_start().starts_with(':'));
        if is_conflict {
            if let Some(end) = after.find("-->") {
                out.push_str(&rest[..start]);
                rest = &after[end + 3..];
                continue;
            }
        }
        out.push_str(&rest[..start + 4]);
        rest = after;
    }
    out.push_str(rest);
    out
}

fn parse_conflict_tag(tag: &str) -> Option<(usize, usize, String)> {
    let inner = tag.trim_start();
    let tail = inner
        .get(..8)
        .filter(|p| p.eq_ignore_ascii_case("conflict"))
        .and_then(|_| inner.get(8..))?
        .trim_start()
        .strip_prefix(':')?;
    let (link, why) = tail
        .split_once('|')
        .or_else(|| tail.split_once('｜'))?;
    let why = why.trim();
    if why.is_empty() {
        return None;
    }
    let arrow = ["->", "→", "=>", "－＞"]
        .into_iter()
        .find_map(|sep| link.split_once(sep))?;
    let parse_num = |s: &str| -> Option<usize> {
        let s = s
            .trim()
            .trim_start_matches(['[', '【'])
            .trim_end_matches([']', '】'])
            .trim();
        let s = ["来源", "引用", "参考", "资料"]
            .into_iter()
            .find_map(|p| s.strip_prefix(p))
            .unwrap_or(s)
            .trim();
        if s.is_empty() || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        s.parse::<usize>().ok()?.checked_sub(1)
    };
    Some((
        parse_num(arrow.0)?,
        parse_num(arrow.1)?,
        why.chars().take(200).collect(),
    ))
}

impl Turn {
    pub fn visible_answer(&self) -> String {
        let stripped = strip_conflict_tags(&self.answer);
        stripped
            .lines()
            .filter(|line| {
                // Drop lines that were purely whitespace left over from a removed tag.
                !line.trim().is_empty()
                    || self
                        .answer
                        .lines()
                        .any(|orig| orig.trim().is_empty())
            })
            .collect::<Vec<_>>()
            .join("\n")
            .trim_end()
            .to_owned()
    }
    /// Model output may suggest a pair, never supply persistent IDs or mutate records.
    pub fn conflicts(&self) -> Vec<(usize, usize, String)> {
        self.conflicts_with_dates(&[])
    }
    /// Same as `conflicts`, orienting `(old, new)` using authoritative dates when both are known.
    pub fn conflicts_with_dates(&self, dates: &[Option<i64>]) -> Vec<(usize, usize, String)> {
        let mut pairs = Vec::new();
        let mut rest = self.answer.as_str();
        while let Some(start) = rest.find("<!--") {
            let after = &rest[start + 4..];
            let Some(end) = after.find("-->") else {
                break;
            };
            let tag = &after[..end];
            rest = &after[end + 3..];
            let Some((mut a, mut b, why)) = parse_conflict_tag(tag) else {
                continue;
            };
            if a >= self.citations.len() || b >= self.citations.len() {
                continue;
            }
            if let (Some(Some(da)), Some(Some(db))) = (dates.get(a), dates.get(b)) {
                if da > db {
                    std::mem::swap(&mut a, &mut b);
                }
            }
            if self.citations[a].id != self.citations[b].id
                && !pairs
                    .iter()
                    .any(|&(x, y, _)| (a, b) == (x, y) || (b, a) == (x, y))
            {
                pairs.push((a, b, why));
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
pub use markers::{locate, remap_answer_indices};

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
