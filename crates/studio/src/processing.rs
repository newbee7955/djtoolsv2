//! A template never grants permission to call a model.
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Recipe {
    Legacy,
    Document,
    Project,
    Conversation,
}
impl Recipe {
    pub fn label(self) -> &'static str {
        match self {
            Self::Legacy => "原方式",
            Self::Document => "制度文档",
            Self::Project => "项目资料",
            Self::Conversation => "会话提炼",
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Trigger {
    Preview,
    Manual,
    Timer,
}
pub fn choose(space: Option<Recipe>, source: Option<Recipe>, once: Option<Recipe>) -> Recipe {
    once.or(source).or(space).unwrap_or(Recipe::Legacy)
}
pub fn may_send(trigger: Trigger, ask: bool, enabled: bool, consent: bool, blocked: bool) -> bool {
    trigger == Trigger::Manual && ask && enabled && consent && !blocked
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub rev: i64,
    pub recipe: Option<Recipe>,
    pub ask_ai: bool,
    pub remind_vector: bool,
}
impl Policy {
    /// Inherited legacy capture still permits asking for per-item consent.
    pub fn offers_capture_ai(self) -> bool {
        self.recipe.is_none() || self.ask_ai
    }
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            rev: 0,
            recipe: None,
            ask_ai: false,
            remind_vector: true,
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Text,
    Link,
    Empty,
    Limit,
    Unsupported,
    Failed,
    Blocked,
}
impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "可搜正文",
            Self::Link => "仅链接",
            Self::Empty => "无文字",
            Self::Limit => "超限",
            Self::Unsupported => "格式不支持",
            Self::Failed => "解析失败",
            Self::Blocked => "被阻止",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Preview {
    pub input: PreviewInput,
    pub settings: bool,
    pub from_confirmation: bool,
    pub archive: Option<bool>,
    pub index: usize,
    pub nonce: u64,
    pub category: String,
    pub private: bool,
    pub recipe: Recipe,
    pub status: Status,
    pub reason: String,
    pub count: usize,
    pub samples: Vec<(String, String)>,
}
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewInput {
    pub category: String,
    pub private: bool,
    pub once: Option<Recipe>,
}
#[test]
fn changed_preview_form_invalidates_consent() {
    let p = PreviewInput {
        category: "工作".into(),
        private: false,
        once: None,
    };
    assert_ne!(
        p,
        PreviewInput {
            private: true,
            ..p.clone()
        }
    );
    assert_ne!(
        p,
        PreviewInput {
            category: "生活".into(),
            ..p.clone()
        }
    );
    assert_ne!(
        p,
        PreviewInput {
            once: Some(Recipe::Document),
            ..p.clone()
        }
    );
}
#[test]
fn policy_stays_within_grants() {
    use Recipe::*;
    assert_eq!(choose(None, None, None), Legacy);
    assert_eq!(choose(Some(Document), Some(Project), None), Project);
    assert_eq!(choose(Some(Document), Some(Project), Some(Legacy)), Legacy);
    for trigger in [Trigger::Preview, Trigger::Timer] {
        assert!(!may_send(trigger, true, true, true, false));
    }
    assert!(!may_send(Trigger::Manual, true, true, true, true));
    assert!(!may_send(Trigger::Manual, true, true, false, false));
    assert!(!may_send(Trigger::Manual, false, true, true, false));
    assert!(may_send(Trigger::Manual, true, true, true, false));
}
