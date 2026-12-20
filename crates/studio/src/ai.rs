//! AI configuration for the trusted native window. Key material is write-only.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const LOCAL_MODELS: [&str; 3] = ["bge-base-zh-v1.5", "bge-m3", "qwen3-embedding-0.6b"];
pub const SCENES: [(&str, &str); 8] = [
    ("ask", "知识库问答"),
    ("chat-summary", "对话摘要"),
    ("rewrite", "问题改写"),
    ("classify", "归类总结"),
    ("relation", "关系判断"),
    ("vision-ingest", "图片收录"),
    ("video-analyzer", "视频分析"),
    ("assistant", "助手"),
];
pub fn needs_vision(scene: &str) -> bool {
    matches!(scene, "vision" | "vision-ingest" | "video-analyzer")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Provider {
    pub id: String,
    pub name: String,
    pub base_url: String,
    pub model: String,
    pub enabled: bool,
    pub vision: bool,
    pub timeout_secs: u64,
    pub temperature: Option<f32>,
    pub max_tokens: Option<u32>,
    pub top_p: Option<f32>,
    // Derived by the core. The epoch is random, never a key fingerprint.
    pub local: bool,
    pub has_key: bool,
    pub key_epoch: String,
}
impl Default for Provider {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            base_url: String::new(),
            model: String::new(),
            enabled: true,
            vision: false,
            timeout_secs: 60,
            temperature: None,
            top_p: None,
            max_tokens: None,
            local: false,
            has_key: false,
            key_epoch: String::new(),
        }
    }
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EmbeddingMode {
    #[default]
    Local,
    Ollama,
    Remote,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Roles {
    pub chat: String,
    pub vision: String,
    pub scenes: BTreeMap<String, String>,
    pub mode: EmbeddingMode,
    pub local_model: String,
    pub ollama_url: String,
    pub ollama_model: String,
    pub remote: String,
}
impl Default for Roles {
    fn default() -> Self {
        Self {
            chat: String::new(),
            vision: String::new(),
            scenes: BTreeMap::new(),
            mode: EmbeddingMode::Local,
            local_model: LOCAL_MODELS[0].into(),
            ollama_url: "http://127.0.0.1:11434".into(),
            ollama_model: String::new(),
            remote: String::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Draft {
    pub provider: Provider,
    /// None preserves an existing key, Some("") explicitly removes it.
    pub key: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Save(Draft),
    Delete(String),
    Enable(String, bool),
    Assign(Roles),
    Discover(Draft),
    TestChat(String),
    TestVision(String),
    ProbeOllama(String),
    ImportLocal { model: String, directory: String },
    DeleteLocalModel(String),
    TestEmbedding(Roles),
    ClearUsage,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    pub time: i64,
    pub scene: String,
    pub provider: String,
    pub model: String,
    pub latency_ms: u64,
    pub input: u64,
    pub output: u64,
    pub total: u64,
    pub error: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub vision: bool,
    pub detail: String,
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub providers: Vec<Provider>,
    pub roles: Roles,
    pub usage: Vec<Usage>,
    pub notice: String,
    pub failed: bool,
    pub models: Vec<Model>,
    pub ollama: Vec<Model>,
    pub saved: String,
    pub local_ready: [bool; 3],
    #[serde(default)]
    pub system_total_memory_bytes: u64,
}
impl View {
    pub fn provider(&self, id: &str) -> Option<&Provider> {
        self.providers.iter().find(|p| p.id == id)
    }
    pub fn chat(&self, scene: &str) -> Option<&Provider> {
        let vision = needs_vision(scene);
        let default = if vision && !self.roles.vision.is_empty() {
            &self.roles.vision
        } else {
            &self.roles.chat
        };
        let id = self.roles.scenes.get(scene).unwrap_or(default);
        self.provider(id)
            .filter(|p| p.enabled && (!vision || p.vision))
    }
    pub fn embedding_id(&self) -> String {
        let r = &self.roles;
        let parts = match r.mode {
            EmbeddingMode::Local => vec!["onnx", r.local_model.as_str()],
            EmbeddingMode::Ollama => vec!["ollama", &r.ollama_url, &r.ollama_model],
            EmbeddingMode::Remote => match self.provider(&r.remote) {
                Some(p) if p.enabled => vec!["remote", &p.id, &p.base_url, &p.model, &p.key_epoch],
                _ => return String::new(),
            },
        };
        parts.join("|")
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_follow_explicit_scene_then_default_and_require_vision() {
        let mut v = View {
            providers: ["a", "b"]
                .into_iter()
                .map(|id| Provider {
                    id: id.into(),
                    enabled: true,
                    ..Provider::default()
                })
                .collect(),
            ..View::default()
        };
        v.roles.chat = "a".into();
        v.roles.scenes.insert("ask".into(), "b".into());
        assert_eq!(v.chat("rewrite").map(|p| p.id.as_str()), Some("a"));
        assert_eq!(v.chat("ask").map(|p| p.id.as_str()), Some("b"));
        assert!(v.chat("vision-ingest").is_none());
        v.providers[0].vision = true;
        assert_eq!(v.chat("vision-ingest").map(|p| p.id.as_str()), Some("a"));
        v.providers[1].enabled = false;
        assert!(v.chat("ask").is_none());
    }
    #[test]
    fn embedding_identity_distinguishes_models() {
        let mut v = View::default();
        let a = v.embedding_id();
        v.roles.local_model = "bge-m3".into();
        assert_ne!(a, v.embedding_id());
    }
}
