use super::{ai, prefs};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Appearance {
    #[default]
    Light,
    Dark,
    Blue,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Home {
    #[default]
    Files,
    Library,
    Ask,
    Plugins,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum Shortcut {
    #[default]
    Off,
    AltSpace,
    CtrlAltD,
    CtrlShiftSpace,
}
impl Shortcut {
    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "关闭",
            Self::AltSpace => "Alt + Space",
            Self::CtrlAltD => "Ctrl + Alt + D",
            Self::CtrlShiftSpace => "Ctrl + Shift + Space",
        }
    }
}
#[derive(Clone, Copy, Default, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Options {
    pub appearance: Appearance,
    pub home: Home,
    pub shortcut: Shortcut,
    pub source_only: bool,
    pub model_first: bool,
    pub semantic: bool,
    pub private_first: bool,
}
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub enum RestoreMode {
    #[default]
    Overwrite,
    Merge,
}
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default)]
pub struct Parts {
    pub general: bool,
    pub ai: bool,
    pub prefs: bool,
    // Older clients only send the combined prefs flag.
    pub proxy: Option<bool>,
    pub directories: Option<bool>,
    pub updates: Option<bool>,
    pub samba: bool,
    pub object_storage: bool,
    #[serde(default)]
    pub lan: bool,
}
impl Default for Parts {
    fn default() -> Self {
        Self {
            general: true,
            ai: true,
            prefs: true,
            proxy: None,
            directories: None,
            updates: None,
            samba: true,
            object_storage: true,
            lan: true,
        }
    }
}
impl Parts {
    pub fn preference_groups(self) -> [bool; 3] {
        [self.proxy, self.directories, self.updates].map(|v| v.unwrap_or(self.prefs))
    }
}
#[derive(Default, Serialize, Deserialize)]
pub struct Configuration {
    pub options: Options,
    pub ai: ai::View,
    pub prefs: prefs::View,
    pub count: usize,
    pub notice: String,
}
/// A public binding, never a credential. A provider edit invalidates an
/// earlier approval, even when the visible display name remains the same.
pub fn selection(p: &ai::Provider) -> String {
    serde_json::to_string(&(
        p.id.as_str(),
        p.base_url.as_str(),
        p.model.as_str(),
        p.key_epoch.as_str(),
    ))
    .expect("strings")
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn model_confirmation_is_bound_to_the_configuration() {
        let p = ai::Provider::default();
        let mut changed = p.clone();
        changed.base_url = "http://localhost:11434".into();
        assert_ne!(selection(&p), selection(&changed));
        changed = p.clone();
        changed.key_epoch = "2".into();
        assert_ne!(selection(&p), selection(&changed));
        let old = r#"{"AskModel":{"settings":{"provider":"Model","endpoint":"https://example.org","token":"test","account":"","query":"gpt"},"conversation":null,"question":"hello"}}"#;
        let result = serde_json::from_str::<crate::Op>(old);
        assert!(result.is_err());
    }
}
