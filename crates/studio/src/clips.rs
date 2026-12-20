//! Local, explicitly enabled clipboard recorder.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Enable(bool),
    Pause(u32),
    Preferences {
        days: u32,
        limit: usize,
        excluded: Vec<String>,
    },
    Search {
        query: String,
        kind: u8,
        offset: usize,
    },
    Open(u64),
    Copy(u64),
    Ingest(u64),
    Pin(u64),
    Remove(u64),
    Clear,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub pinned: bool,
    pub when: i64,
    pub app: String,
    pub preview: String,
    pub image: bool,
    pub size: usize,
    pub thumbnail: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub enabled: bool,
    pub paused_until: i64,
    pub days: u32,
    pub limit: usize,
    pub excluded: Vec<String>,
    pub entries: Vec<Item>,
    pub total: usize,
    pub offset: usize,
    pub detail: Option<(Item, String)>,
    pub notice: String,
}
