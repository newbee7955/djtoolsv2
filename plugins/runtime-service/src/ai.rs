//! Global model settings are owned by the core, separate from KB data and worker IPC.
use crate::vault;
use anyhow::{anyhow, ensure, Context, Result};
use dj_studio::ai::{
    Draft, EmbeddingMode, Model, Op, Provider, Roles, Usage, View, LOCAL_MODELS, SCENES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use url::Url;

pub(crate) mod http;
mod offline;
#[cfg(test)]
mod tests;

const LIMIT: usize = 200;
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    provider: Provider,
    key: String,
}
impl Drop for Entry {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.key.zeroize();
    }
}
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    providers: Vec<Entry>,
    roles: Roles,
}
pub struct Service {
    root: PathBuf,
    config: Config,
    recent: Vec<Usage>,
    proxy: Option<String>,
    last_embed_truncated: usize,
}

fn endpoint(raw: &str, ollama: bool) -> Result<(String, bool)> {
    let raw = raw.trim();
    ensure!(
        raw.len() <= 2048 && !raw.contains(['\\', '|']) && !raw.contains(char::is_control),
        "服务地址无效"
    );
    let url = Url::parse(raw).map_err(|_| anyhow!("请填写完整的服务地址"))?;
    let local = matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"));
    ensure!(
        url.has_host()
            && (url.scheme() == "https" || local && url.scheme() == "http")
            && url.username().is_empty()
            && url.password().is_none()
            && url.query().is_none()
            && url.fragment().is_none(),
        "请使用 HTTPS 或本机 HTTP，地址中不能包含凭据、查询参数或锚点"
    );
    ensure!(
        !ollama || local,
        "Ollama 仅允许 127.0.0.1、localhost 或 [::1]"
    );
    let clean = url.as_str().trim_end_matches('/');
    let base = if ollama {
        clean
            .strip_suffix("/v1")
            .unwrap_or(clean)
            .trim_end_matches('/')
    } else {
        clean
    };
    ensure!(base.len() <= 2048, "服务地址过长");
    Ok((base.into(), local))
}
fn resolve_key(old: Option<(&str, &str)>, base: &str, key: Option<&str>) -> Result<String> {
    let next = match (old, key) {
        (_, Some(value)) => value.trim(),
        (Some((old_base, previous)), None) => {
            ensure!(
                previous.is_empty() || old_base == base,
                "地址已更改，请重新填写或清除密钥"
            );
            previous
        }
        _ => "",
    };
    ensure!(
        next.len() <= 4096 && next.bytes().all(|c| c.is_ascii_graphic()),
        "密钥包含无效字符或长度超过 4096"
    );
    Ok(next.into())
}
fn valid_model(id: &str) -> bool {
    !id.is_empty()
        && id.chars().count() <= 160
        && !id.contains(char::is_control)
        && !id.contains('|')
}
fn nonce() -> String {
    format!("{:032x}", rand::random::<u128>())
}
fn valid_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|c| c.is_ascii_hexdigit())
}

impl Config {
    fn get(&self, id: &str) -> Result<&Entry> {
        self.providers
            .iter()
            .find(|v| v.provider.id == id)
            .context("未找到模型配置")
    }
    fn active(&self, id: &str) -> Result<&Entry> {
        let item = self.get(id)?;
        ensure!(item.provider.enabled, "该模型已停用");
        Ok(item)
    }
    fn assign_first_enabled(&mut self, id: &str, enabled: bool) {
        if enabled
            && self.roles.chat.is_empty()
            && !self.providers.iter().any(|p| p.provider.enabled)
        {
            self.roles.chat = id.to_owned();
        }
    }
    fn prepare(&self, draft: Draft, list: bool) -> Result<Entry> {
        let mut p = draft.provider;
        let old = if p.id.is_empty() {
            p.id = nonce();
            None
        } else {
            Some(self.get(&p.id)?)
        };
        (p.base_url, p.local) = endpoint(&p.base_url, false)?;
        let key = resolve_key(
            old.map(|v| (v.provider.base_url.as_str(), v.key.as_str())),
            &p.base_url,
            draft.key.as_deref(),
        )?;
        p.has_key = !key.is_empty();
        p.key_epoch = old
            .filter(|v| v.key == key)
            .map(|v| v.provider.key_epoch.clone())
            .unwrap_or_else(nonce);
        if !p.local && !p.has_key {
            ensure!(
                !list && (old.is_some() && draft.key.is_some() || !p.enabled),
                "请填写远程服务密钥"
            );
            p.enabled = false;
        }
        p.name = p.name.trim().into();
        p.model = p.model.trim().into();
        ensure!(
            (list || !p.name.is_empty())
                && p.name.chars().count() <= 100
                && !p.name.contains(char::is_control),
            "配置名称应为 1 至 100 字"
        );
        ensure!(
            list && p.model.is_empty() || valid_model(&p.model),
            "模型 ID 应为 1 至 160 字，且不能包含竖线或控制字符"
        );
        ensure!((5..=300).contains(&p.timeout_secs), "超时应为 5 至 300 秒");
        ensure!(
            p.temperature.is_none_or(|x| (0.0..=2.0).contains(&x))
                && p.top_p.is_none_or(|x| (0.0..=1.0).contains(&x))
                && p.max_tokens.is_none_or(|x| (1..=1_048_576).contains(&x)),
            "请检查温度、Top P 或最大输出长度"
        );
        ensure!(
            key.len() < 6
                || ![&p.name, &p.model, &p.base_url]
                    .iter()
                    .any(|s| s.contains(key.as_str())),
            "请勿将密钥填入其他字段"
        );
        Ok(Entry { provider: p, key })
    }
    fn check_roles(&self, roles: &mut Roles) -> Result<()> {
        for (id, vision) in [
            (&roles.chat, false),
            (&roles.vision, true),
            (&roles.remote, false),
        ] {
            if !id.is_empty() {
                let p = &self.get(id)?.provider;
                ensure!(!vision || p.vision, "请选择支持图片的模型");
            }
        }
        for (scene, id) in &roles.scenes {
            ensure!(
                SCENES.iter().any(|(name, _)| *name == scene),
                "未知的 AI 使用场景"
            );
            let p = &self.get(id)?.provider;
            ensure!(
                !dj_studio::ai::needs_vision(scene) || p.vision,
                "请选择支持图片的模型"
            );
        }
        ensure!(
            LOCAL_MODELS.contains(&roles.local_model.as_str()),
            "请选择受支持的本地向量模型"
        );
        roles.ollama_url = endpoint(&roles.ollama_url, true)?.0;
        roles.ollama_model = roles.ollama_model.trim().into();
        ensure!(
            (roles.mode != EmbeddingMode::Ollama && roles.ollama_model.is_empty())
                || valid_model(&roles.ollama_model),
            "请填写本机 Ollama 向量模型名"
        );
        ensure!(
            roles.mode != EmbeddingMode::Remote || !roles.remote.is_empty(),
            "请选择远程向量模型"
        );
        Ok(())
    }
    fn validate(mut self) -> Result<Self> {
        ensure!(self.providers.len() <= 64, "最多可保存 64 个模型配置");
        let mut ids = std::collections::HashSet::new();
        for item in &self.providers {
            let p = &item.provider;
            ensure!(
                valid_id(&p.id) && valid_id(&p.key_epoch) && ids.insert(&p.id),
                "模型标识无效或重复"
            );
            let normalized = self.prepare(
                Draft {
                    provider: p.clone(),
                    key: None,
                },
                false,
            )?;
            let n = &normalized.provider;
            ensure!(
                p.base_url == n.base_url
                    && p.name == n.name
                    && p.model == n.model
                    && p.local == n.local
                    && p.has_key == n.has_key
                    && item.key == normalized.key,
                "模型配置格式无效"
            );
        }
        let mut roles = self.roles.clone();
        self.check_roles(&mut roles)?;
        self.roles = roles;
        Ok(self)
    }
    fn unassign(&mut self, id: &str, vision_only: bool) {
        let r = &mut self.roles;
        if r.vision == id {
            r.vision.clear()
        }
        r.scenes
            .retain(|scene, v| v != id || vision_only && !dj_studio::ai::needs_vision(scene));
        if !vision_only {
            if r.chat == id {
                r.chat.clear()
            }
            if r.remote == id {
                r.remote.clear();
                if r.mode == EmbeddingMode::Remote {
                    r.mode = EmbeddingMode::Local
                }
            }
        }
    }
}

impl Service {
    // A photo only needs a public binding for the consent dialog.
    // Credentials are loaded when the user confirms the request.
    pub fn public_view(root: &Path) -> Result<View> {
        #[derive(Default, Deserialize)]
        struct Public {
            providers: Vec<PublicEntry>,
            roles: Roles,
        }
        #[derive(Deserialize)]
        struct PublicEntry {
            provider: Provider,
        }
        let data: Public = vault::load(&root.join(dj_profile::MODELS))?;
        Ok(View {
            providers: data.providers.into_iter().map(|p| p.provider).collect(),
            roles: data.roles,
            ..Default::default()
        })
    }
    pub fn inactive(root: &Path) -> Self {
        Self {
            root: root.into(),
            config: Config::default(),
            recent: Vec::new(),
            proxy: None,
            last_embed_truncated: 0,
        }
    }
    pub fn open(root: &Path) -> Result<Self> {
        let config: Config = vault::load(&root.join(dj_profile::MODELS))?;
        let mut recent: Vec<Usage> = vault::load(&root.join(dj_profile::USAGE)).unwrap_or_default();
        recent.truncate(LIMIT);
        Ok(Self {
            root: root.into(),
            config: config.validate()?,
            recent,
            proxy: None,
            last_embed_truncated: 0,
        })
    }
    /// Number of inputs truncated at the local model's max token length on the most recent embed call.
    #[allow(dead_code)]
    pub fn last_embed_truncated(&self) -> usize {
        self.last_embed_truncated
    }
    pub fn set_proxy(&mut self, proxy: Option<String>) {
        self.proxy = proxy
    }
    fn commit(&mut self, config: Config) -> Result<()> {
        let next = config.validate()?;
        vault::save(&self.root.join(dj_profile::MODELS), &next)?;
        self.config = next;
        Ok(())
    }
    pub fn view(&self) -> View {
        View {
            providers: self
                .config
                .providers
                .iter()
                .map(|v| v.provider.clone())
                .collect(),
            roles: self.config.roles.clone(),
            usage: self.recent.clone(),
            local_ready: LOCAL_MODELS.map(|id| dj_embeddings::is_ready(&self.root, id)),
            system_total_memory_bytes: system_total_memory_bytes(),
            ..View::default()
        }
    }
    /// Only the encrypted portable-backup path may call this. Never send it over UI IPC.
    pub fn export(&self) -> Result<Value> {
        Ok(serde_json::to_value(&self.config)?)
    }
    fn decode(value: Value) -> Result<Config> {
        serde_json::from_value::<Config>(value)
            .map_err(|_| anyhow!("AI 备份格式无效"))?
            .validate()
    }
    pub fn validate_import(&self, json: &Value) -> Result<()> {
        Self::decode(json.clone()).map(|_| ())
    }
    pub fn import(&mut self, json: Value) -> Result<()> {
        self.import_with_mode(json, dj_studio::RestoreMode::Overwrite)
    }
    pub fn import_with_mode(&mut self, json: Value, mode: dj_studio::RestoreMode) -> Result<()> {
        let incoming = Self::decode(json)?;
        let next = match mode {
            dj_studio::RestoreMode::Overwrite => incoming,
            dj_studio::RestoreMode::Merge => {
                let mut merged = self.config.clone();
                for entry in incoming.providers {
                    if let Some(slot) = merged
                        .providers
                        .iter_mut()
                        .find(|v| v.provider.id == entry.provider.id)
                    {
                        *slot = entry;
                    } else {
                        ensure!(merged.providers.len() < 64, "合并后模型数量超过 64 个上限");
                        merged.providers.push(entry);
                    }
                }
                if merged.roles.chat.is_empty() && !incoming.roles.chat.is_empty() {
                    merged.roles.chat = incoming.roles.chat;
                }
                if merged.roles.vision.is_empty() && !incoming.roles.vision.is_empty() {
                    merged.roles.vision = incoming.roles.vision;
                }
                for (scene, pid) in incoming.roles.scenes {
                    merged.roles.scenes.entry(scene).or_insert(pid);
                }
                if merged.roles.ollama_model.is_empty() && !incoming.roles.ollama_model.is_empty() {
                    merged.roles.ollama_url = incoming.roles.ollama_url;
                    merged.roles.ollama_model = incoming.roles.ollama_model;
                }
                if merged.roles.remote.is_empty() && !incoming.roles.remote.is_empty() {
                    merged.roles.remote = incoming.roles.remote;
                }
                merged
            }
        };
        self.commit(next)
    }

    pub fn handle(&mut self, op: Op) -> Result<View> {
        let mut saved = String::new();
        let mut models = Vec::new();
        let mut ollama = Vec::new();
        let mut failed = false;
        let notice = match op {
            Op::Refresh => String::new(),
            Op::Save(draft) => {
                let item = self.config.prepare(draft, false)?;
                let mut next = self.config.clone();
                saved = item.provider.id.clone();
                if !item.provider.vision {
                    next.unassign(&saved, true)
                }
                let missing = !item.provider.local && !item.provider.has_key;
                next.assign_first_enabled(&saved, item.provider.enabled);
                if let Some(old) = next.providers.iter_mut().find(|v| v.provider.id == saved) {
                    *old = item
                } else {
                    next.providers.push(item)
                }
                self.commit(next)?;
                if missing {
                    "已移除密钥并停用远程配置".into()
                } else {
                    "模型配置已保存".into()
                }
            }
            Op::Delete(id) => {
                self.config.get(&id)?;
                let mut next = self.config.clone();
                next.providers.retain(|v| v.provider.id != id);
                next.unassign(&id, false);
                self.commit(next)?;
                "模型及其角色分配已移除".into()
            }
            Op::Enable(id, on) => {
                let mut next = self.config.clone();
                next.assign_first_enabled(&id, on);
                let item = next
                    .providers
                    .iter_mut()
                    .find(|v| v.provider.id == id)
                    .context("未找到模型配置")?;
                ensure!(
                    !on || item.provider.local || item.provider.has_key,
                    "请先为远程服务填写密钥"
                );
                item.provider.enabled = on;
                self.commit(next)?;
                if on {
                    "已启用模型".into()
                } else {
                    "已停用模型，已分配的场景暂停调用".into()
                }
            }
            Op::Assign(roles) => {
                let config = Config {
                    roles,
                    ..self.config.clone()
                };
                self.commit(config)?;
                "角色与向量设置已保存".into()
            }
            Op::Discover(draft) => {
                let item = self.config.prepare(draft, true)?;
                models = self.discover(&item)?;
                format!("已获取 {} 个模型，可点击选择", models.len())
            }
            Op::ProbeOllama(raw) => {
                let url = endpoint(&raw, true)?.0;
                ollama = self.probe(&url)?;
                format!("本机 Ollama 在线，发现 {} 个模型", ollama.len())
            }
            Op::ImportLocal { model, directory } => {
                ensure!(LOCAL_MODELS.contains(&model.as_str()), "本地模型无效");
                let source = PathBuf::from(directory)
                    .canonicalize()
                    .context("导入目录无效")?;
                if source.is_file() {
                    crate::studio::safe_source(&source)?;
                    offline::install(&self.root, &source, &model)?;
                } else {
                    crate::studio::safe_source(&source.join("config.json"))?;
                    crate::progress::report(&format!("正在校验并导入本地模型 {model}…"));
                    dj_embeddings::import_model(&self.root, &model, &source)?;
                }
                format!("{model} 已校验并导入")
            }
            Op::DeleteLocalModel(model) => {
                ensure!(LOCAL_MODELS.contains(&model.as_str()), "本地模型无效");
                dj_embeddings::remove_model(&self.root, &model)?;
                format!("已删除本地模型 {model}")
            }
            Op::ClearUsage => {
                vault::save(&self.root.join(dj_profile::USAGE), &Vec::<Usage>::new())?;
                self.recent.clear();
                "已清空 AI 调用记录".into()
            }
            test => {
                let start = Instant::now();
                let result = match test {
                    Op::TestChat(id) => self
                        .run_chat(&id, "test-chat", "仅回答 OK")
                        .map(|_| "对话接口已返回有效回答".into()),
                    Op::TestVision(id) => self
                        .run_chat(&id, "test-vision", "请用中文说出图片中的颜色。")
                        .map(|reply| {
                            if reply.contains('红') || reply.to_lowercase().contains("red") {
                                "图片接口已正确识别红色".into()
                            } else {
                                "图片请求已响应，未能确认颜色".into()
                            }
                        }),
                    Op::TestEmbedding(mut roles) => {
                        self.config.check_roles(&mut roles)?;
                        self.run_embed(&roles, &["豆角向量测试".into()], true, "test-embedding")
                            .map(|v| {
                                let gpu = if roles.mode == EmbeddingMode::Ollama {
                                    self.gpu_status(&roles.ollama_url, &roles.ollama_model)
                                } else {
                                    String::new()
                                };
                                let trunc = if self.last_embed_truncated > 0 {
                                    format!(" · {} 条输入超出最大分词长度已截断", self.last_embed_truncated)
                                } else {
                                    String::new()
                                };
                                format!("向量测试通过 · {} 维 {gpu}{trunc}", v[0].len())
                            })
                    }
                    _ => unreachable!(),
                };
                failed = result.is_err();
                let message = result.unwrap_or_else(|e| e.to_string());
                format!("{message} · {} ms", start.elapsed().as_millis())
            }
        };
        Ok(View {
            notice,
            failed,
            models,
            ollama,
            saved,
            ..self.view()
        })
    }

    fn record<T>(&mut self, mut log: Usage, start: Instant, result: Result<T>) -> Result<T> {
        log.time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        log.latency_ms = start.elapsed().as_millis() as u64;
        if let Err(error) = &result {
            log.error = error
                .downcast_ref::<http::RequestFailure>()
                .map(ToString::to_string)
                .unwrap_or_else(|| "调用失败".into());
        }
        // Several independent windows may append usage at the same time.
        let guard = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join("usage.lock"))
            .ok()
            .filter(|f| f.lock().is_ok());
        if guard.is_some() {
            if let Ok(recent) = vault::load::<Vec<Usage>>(&self.root.join(dj_profile::USAGE)) {
                self.recent = recent;
            }
        }
        self.recent.insert(0, log);
        self.recent.truncate(LIMIT);
        // A logging problem must never retry or discard a paid API response.
        let _ = vault::save(&self.root.join(dj_profile::USAGE), &self.recent);
        result
    }
    pub fn chat(&mut self, scene: &str, prompt: &str) -> Result<String> {
        ensure!(
            SCENES.iter().any(|(id, _)| *id == scene) || matches!(scene, "chat" | "vision"),
            "不支持的 AI 场景"
        );
        let view = self.view();
        let p = view
            .chat(scene)
            .context("请在全局 AI 服务中配置并启用该场景的模型")?;
        self.run_chat(&p.id, scene, prompt)
    }
    fn run_chat(&mut self, id: &str, scene: &str, prompt: &str) -> Result<String> {
        let item = self.config.active(id)?;
        let mut log = Usage {
            scene: scene.into(),
            provider: id.into(),
            model: item.provider.model.clone(),
            ..Usage::default()
        };
        let start = Instant::now();
        let result = self.request_chat(item, scene, prompt, &mut log);
        self.record(log, start, result)
    }
    pub fn embed(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        self.run_embed(&self.config.roles.clone(), texts, false, "embedding")
    }
    pub fn embed_query(&mut self, text: &str) -> Result<Vec<f32>> {
        self.run_embed(
            &self.config.roles.clone(),
            &[text.into()],
            true,
            "embedding",
        )?
        .pop()
        .context("缺少查询向量")
    }
    fn run_embed(
        &mut self,
        r: &Roles,
        texts: &[String],
        query: bool,
        scene: &str,
    ) -> Result<Vec<Vec<f32>>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        let (id, model) = match r.mode {
            EmbeddingMode::Local => ("onnx", r.local_model.as_str()),
            EmbeddingMode::Ollama => ("ollama", r.ollama_model.as_str()),
            EmbeddingMode::Remote => (
                r.remote.as_str(),
                self.config.active(&r.remote)?.provider.model.as_str(),
            ),
        };
        let mut log = Usage {
            scene: scene.into(),
            provider: id.into(),
            model: model.into(),
            ..Usage::default()
        };
        let start = Instant::now();
        let prepared: Vec<_>;
        let input = if query {
            prepared = texts.iter().map(|t| query_text(model, t)).collect();
            &prepared[..]
        } else {
            texts
        };
        self.last_embed_truncated = 0;
        let result = match r.mode {
            EmbeddingMode::Local => {
                dj_embeddings::embed_with_meta(&self.root, model, input).map(|meta| {
                    self.last_embed_truncated = meta.truncated_count;
                    if meta.truncated_count > 0 {
                        eprintln!(
                            "本地向量模型截断了 {}/{} 条输入（超出最大分词长度）",
                            meta.truncated_count,
                            input.len()
                        );
                    }
                    meta.vectors
                })
            }
            _ => self.request_embeddings(r, input, &mut log),
        }
        .and_then(|v| {
            ensure!(
                v.len() == texts.len()
                    && !v[0].is_empty()
                    && v.iter()
                        .all(|vec| vec.len() == v[0].len() && vec.iter().all(|x| x.is_finite())),
                "返回的向量数量或维度无效"
            );
            Ok(v)
        });
        self.record(log, start, result)
    }
}
fn query_text(model: &str, s: &str) -> String {
    let model = model.to_ascii_lowercase();
    if model.contains("qwen3-embedding") {
        format!("Instruct: Given a web search query, retrieve relevant passages that answer the query\nQuery:{s}")
    } else if ["bge-small-zh", "bge-base-zh", "bge-large-zh"]
        .iter()
        .any(|&n| model.contains(n))
    {
        format!("为这个句子生成表示以用于检索相关文章：{s}")
    } else {
        s.into()
    }
}

fn system_total_memory_bytes() -> u64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
        let mut status = MEMORYSTATUSEX {
            dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        // SAFETY: `dwLength` matches `MEMORYSTATUSEX` size and `status` is stack-allocated.
        if unsafe { GlobalMemoryStatusEx(&mut status) } != 0 {
            return status.ullTotalPhys;
        }
    }
    0
}
