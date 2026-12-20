//! Serialized values shared by the native desktop and the trusted core.
//! Paths are relative UTF-8 IDs using '/', with the empty string denoting
//! the root. Dialog selections are intentionally absent from Op.

use serde::{Deserialize, Serialize};

pub const MAX_TEXT_BYTES: usize = 512 * 1024;
pub const MAX_VIEW_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Home,
    List {
        dir: String,
    },
    Search {
        query: String,
    },
    Open {
        path: String,
    },
    Create {
        path: String,
        text: String,
    },
    Mkdir {
        path: String,
    },
    Save {
        path: String,
        version: String,
        text: String,
    },
    Draft {
        path: String,
        version: String,
        text: String,
    },
    DiscardDraft {
        path: String,
    },
    Move {
        path: String,
        to: String,
    },
    Copy {
        path: String,
        to: String,
    },
    Trash {
        path: String,
    },
    Restore {
        id: String,
    },
    Favorite {
        path: String,
    },
    History {
        path: String,
    },
    Diff {
        path: String,
        id: String,
    },
    Revert {
        path: String,
        id: String,
        version: String,
    },
    Probe {
        path: String,
        version: String,
    },
    Milestone {
        path: String,
        label: String,
        text: String,
    },
    DeleteSnapshot {
        path: String,
        id: String,
    },
    CopySnapshot {
        path: String,
        id: String,
    },
    Reveal {
        path: String,
    },
    RenameDocument {
        path: String,
        to: String,
        version: String,
    },
    Repository {
        path: String,
        action: GitAction,
    },
    Git {
        path: String,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum GitAction {
    Init,
    Status,
    Commit { message: String, version: String },
    Compare { id: String },
    Restore { id: String, version: String },
    Copy { id: String },
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct View {
    pub root: String,
    pub root_id: String,
    pub read_only: bool,
    pub dir: String,
    pub entries: Vec<FileEntry>,
    pub recent: Vec<String>,
    pub favorites: Vec<String>,
    pub drafts: Vec<String>,
    pub trash: Vec<Revision>,
    pub history: Vec<Revision>,
    pub doc: Option<Document>,
    pub external: Option<Document>,
    pub clipboard: Option<String>,
    pub diff: String,
    pub message: String,
    pub truncated: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub is_text: bool,
    pub size: u64,
    pub modified: u64,
    pub snippet: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Document {
    pub path: String,
    pub version: String,
    pub text: String,
    pub draft: Option<Draft>,
    pub read_only: bool,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Draft {
    pub version: String,
    pub text: String,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Revision {
    #[serde(default)]
    pub label: String,
    pub id: String,
    pub path: String,
    pub created: u64,
    pub size: u64,
}
