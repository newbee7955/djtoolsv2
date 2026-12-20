//! Local staging shelf. File names originate from an explicit drop or file picker.
use serde::{Deserialize, Serialize};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Add(Vec<String>, bool),
    Text(String),
    Png(String),
    Duplicate(u64),
    Open(u64),
    Locate(u64),
    Remove(u64),
    Clear,
    Export(String),
    Preferences {
        hotkey: String,
        delay: u32,
        copy: bool,
    },
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Item {
    pub id: u64,
    pub title: String,
    pub path: String,
    pub bytes: u64,
    pub kind: String,
    pub owned: bool,
    pub created: i64,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub items: Vec<Item>,
    pub bytes: u64,
    pub notice: String,
    pub hotkey: String,
    pub delay: u32,
    pub copy: bool,
}
