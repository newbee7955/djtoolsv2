use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

pub const API: u32 = 1;
pub const MAX: usize = 12 * 1024 * 1024;
pub fn read<T: serde::de::DeserializeOwned>(r: &mut impl Read) -> Result<T> {
    let mut len = [0; 4];
    r.read_exact(&mut len)?;
    let n = u32::from_le_bytes(len) as usize;
    ensure!((1..=MAX).contains(&n), "无效消息大小");
    let mut data = vec![0; n];
    r.read_exact(&mut data)?;
    Ok(serde_json::from_slice(&data)?)
}
pub fn write<T: Serialize>(w: &mut impl Write, v: &T) -> Result<()> {
    let data = serde_json::to_vec(v)?;
    ensure!(data.len() <= MAX, "窗口数据过大");
    w.write_all(&(data.len() as u32).to_le_bytes())?;
    w.write_all(&data)?;
    w.flush()?;
    Ok(())
}
#[derive(Debug, Default, Serialize, Deserialize, Clone)]
pub struct Button {
    pub id: String,
    pub label: String,
    pub primary: bool,
    pub confirm: Option<String>,
    pub pick: Option<String>,
    pub filter: String,
}
pub fn btn(id: impl Into<String>, label: impl Into<String>) -> Button {
    Button {
        id: id.into(),
        label: label.into(),
        ..Default::default()
    }
}
impl Button {
    pub fn active(mut self, on: bool) -> Self {
        self.primary = on;
        self
    }
    pub fn ask(mut self, msg: impl Into<String>) -> Self {
        self.confirm = Some(msg.into());
        self
    }
    pub fn pick(mut self, mode: impl Into<String>) -> Self {
        self.pick = Some(mode.into());
        self
    }
    pub fn filter(mut self, terms: String) -> Self {
        self.filter = terms.to_lowercase();
        self
    }
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub label: String,
    pub detail: String,
    pub badge: String,
    pub meta: String,
    pub active: bool,
    pub actions: Vec<Button>,
    pub right: Option<Button>,
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Field {
    pub id: String,
    pub hint: String,
    pub enter: String,
    pub set: Option<String>,
    pub focus: bool,
}
/// Optional line semantics. A legacy surface still receives the fallback RGB
/// alongside each line and ignores the additional role vector.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ink {
    Positive,
    Negative,
    Emphasis,
    Muted,
}
impl Ink {
    pub fn legacy_rgb(self) -> u32 {
        match self {
            Self::Positive => 0x138459,
            Self::Negative => 0xb6402a,
            Self::Emphasis => 0x4185c9,
            Self::Muted => 0x637571,
        }
    }
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Editor {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ink: Vec<Ink>,
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub periodic: bool,
    #[serde(default)]
    pub colored: Vec<(String, u32)>,
    #[serde(default)]
    pub swatch: Option<u32>,
    pub hint: String,
    pub extra: String,
    /// Optional short parameter with two to four choices. Older renderers use the plain extra field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_choices: Option<(String, Vec<String>)>,
    pub reset: Option<(String, String)>,
    pub result: Option<String>,
    pub commands: Vec<Button>,
    pub output: Vec<Button>,
    pub footer: Vec<Button>,
    pub run: String,
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Screen {
    /// Inline PNG, never a filesystem path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    #[serde(default)]
    pub image_copy: bool,
    /// Named editor states prepared by the plugin. Selection is local.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub presets: BTreeMap<String, Preset>,
    pub title: String,
    pub heading: String,
    pub subtitle: String,
    pub notice: String,
    pub warning: bool,
    pub downloads: String,
    pub nav: Vec<Button>,
    pub search: bool,
    pub toolbar: Vec<Button>,
    pub filters: Vec<(Field, Vec<Button>)>,
    pub menu: Vec<Button>,
    pub rows: Vec<Entry>,
    /// A stable list epoch with a bounded replacement span. Absent on legacy views.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<RowCursor>,
    pub editor: Option<Editor>,
    pub note: String,
    pub clipboard: Option<String>,
    #[serde(default)]
    pub clipboard_png: Option<String>,
    pub dark: bool,
    #[serde(default)]
    pub blue: bool,
    #[serde(default)]
    pub theme_only: bool,
    #[serde(default)]
    pub idle: bool,
}
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct RowCursor {
    /// Absolute index, independent of the slice being appended or refreshed.
    #[serde(default)]
    pub selected: Option<usize>,
    pub epoch: u64,
    pub offset: usize,
    pub total: usize,
    pub next: String,
}
impl Screen {
    pub fn download_dir(&self) -> &str {
        &self.downloads
    }
}
#[derive(Debug, Serialize, Deserialize)]
pub enum Message {
    View {
        api: u32,
        seq: u64,
        screen: Box<Screen>,
    },
    Focus,
    Quit,
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Event {
    pub seq: u64,
    pub id: String,
    pub values: BTreeMap<String, String>,
    pub path: Option<String>,
}
impl Event {
    pub fn value(&self, id: &str) -> String {
        self.values.get(id).cloned().unwrap_or_default()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reject_oversized_truncated_and_wrong_version() {
        assert!(read::<Event>(&mut &u32::MAX.to_le_bytes()[..]).is_err());
        assert!(read::<Event>(&mut &[24, 0, 0, 0, 1, 2][..]).is_err());
        let m = Message::View {
            api: 22,
            seq: 1,
            screen: Box::default(),
        };
        assert!(!m.supported());
    }
    #[test]
    fn optional_editor_choices_preserve_plain_parameters() {
        let legacy = serde_json::to_value(Editor::default()).unwrap();
        assert!(legacy.get("extra_choices").is_none());
        let mut rich = legacy.clone();
        rich["extra_choices"] = serde_json::json!(["缩进", ["2", "4", "tab"]]);
        let decoded: Editor = serde_json::from_value(rich.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), rich);
        assert!(serde_json::from_value::<Editor>(legacy).is_ok());
    }

    #[test]
    fn editor_ink_is_backward_compatible() {
        let mut editor = Editor::default();
        editor
            .colored
            .push(("一行".into(), Ink::Positive.legacy_rgb()));
        let old = serde_json::to_value(&editor).unwrap();
        assert!(old.get("ink").is_none());
        assert!(serde_json::from_value::<Editor>(old.clone())
            .unwrap()
            .ink
            .is_empty());
        editor.ink.push(Ink::Positive);
        let new = serde_json::to_value(&editor).unwrap();
        assert_eq!(new["colored"], old["colored"]);
        assert_eq!(
            serde_json::from_value::<Editor>(new).unwrap().ink,
            [Ink::Positive]
        );
    }
    #[test]
    fn round_trip_preserves_localized_control_and_revision() {
        let e = Event {
            seq: 5,
            id: "打开".into(),
            ..Default::default()
        };
        let mut b = vec![];
        write(&mut b, &e).unwrap();
        let got = read::<Event>(&mut b.as_slice()).unwrap();
        assert_eq!((got.seq, got.id), (5, e.id));
    }
}

impl Message {
    pub fn supported(&self) -> bool {
        matches!(self, Self::View { api: API, .. } | Self::Quit | Self::Focus)
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct Preset {
    pub heading: String,
    pub subtitle: String,
    pub hint: String,
    pub extra: String,
    pub sample: (String, String),
    pub commands: Vec<Button>,
}
