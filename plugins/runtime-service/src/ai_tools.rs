//! Local MCP. Document grants require an open native window and a live plugin.
use crate::vault;
use anyhow::{ensure, Context, Result};
use dj_studio::tools::{Call, Op, Tool, View};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroize;
mod history;
mod http;
pub(crate) mod ocr;
mod scoped;
#[cfg(all(test, feature = "knowledge"))]
mod tests;

const OCR: &str = "image_ocr";
pub(super) const SCREEN: &str = "screen_capture_fullscreen";
pub(super) const REGION: &str = "screen_capture_region";
pub(super) const RECENT: &str = "clipboard_get_recent";
pub(super) const SEARCH: &str = "clipboard_search";
fn window_only(name: &str) -> bool {
    scoped::scoped(name) || matches!(name, RECENT | SEARCH | REGION)
}
const CLIPBOARD_WRITE: &str = "clipboard_write";
const TOOLS: &[(&str, &str, &str)] = &[
    ("format-json", "JSON 格式化", "解析并缩进 JSON 文本"),
    ("minify-json", "JSON 压缩", "去掉 JSON 中多余的空白"),
    ("base64-encode", "Base64 编码", "将 UTF-8 文本编码成 Base64"),
    (
        "base64-decode",
        "Base64 解码",
        "将 Base64 还原为 UTF-8 文本",
    ),
    ("url-encode", "URL 编码", "对文本进行百分号编码"),
    ("url-decode", "URL 解码", "把百分号编码还原为文字"),
    ("sha256", "SHA-256 摘要", "计算输入文本的 SHA-256 摘要"),
    (
        OCR,
        "图片文字识别",
        "用 Windows OCR 识别本地图片或 Base64 图片中的文字",
    ),
    (
        SCREEN,
        "全屏截图",
        "截取当前主屏幕图像并返回 Base64 PNG（需显式授权）",
    ),
    (
        REGION,
        "区域截图",
        "截取主屏幕指定矩形，输入 x、y、width、height 的 JSON，仅本窗口有效",
    ),
    (
        RECENT,
        "最近剪贴板文本",
        "读取 Windows 剪贴板历史，默认 10 条，最多 50 条。仅本窗口有效",
    ),
    (
        SEARCH,
        "搜索剪贴板文本",
        "按关键词匹配 Windows 剪贴板历史，仅本窗口有效",
    ),
    (
        CLIPBOARD_WRITE,
        "写入剪贴板",
        "将文本写入系统剪贴板（需显式授权）",
    ),
    (
        "markdown_list",
        "列出 Markdown",
        "列出授权目录范围内的 Markdown 文件，最多 256 个",
    ),
    (
        "markdown_read",
        "读取 Markdown",
        "读取 AI 工具目录中指定的单个 Markdown 文件",
    ),
    (
        "markdown_create",
        "新建 Markdown",
        "只在 AI 工具目录新建 Markdown，不覆盖已有文件",
    ),
    (
        "kb_search",
        "检索知识库",
        "检索已发布、非私密的可用资料，返回标题、分类、摘要和引用",
    ),
    (
        "kb_read",
        "读取知识资料",
        "按检索引用读取当前仍有效的已发布正文",
    ),
    (
        "kb_ingest_text",
        "收录文本",
        "向知识库提交待审文本（可选分类），不自动发布",
    ),
];
const MAX_CALLS: usize = 200;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    enabled: bool,
    port: u16,
    #[serde(default)]
    folder: Option<String>,
    #[serde(default)]
    subdirectories: bool,
    token: String,
    allowed: BTreeSet<String>,
    #[serde(default)]
    ocr_language: String,
}
impl Drop for Config {
    fn drop(&mut self) {
        self.token.zeroize();
    }
}
impl Config {
    fn rotate(&mut self) -> Result<()> {
        let mut random = [0u8; 32];
        OsRng
            .try_fill_bytes(&mut random)
            .map_err(|_| anyhow::anyhow!("生成访问凭据失败"))?;
        self.token.zeroize();
        self.token = hex::encode(random);
        random.zeroize();
        Ok(())
    }
}

struct State {
    root: PathBuf,
    md: bool,
    kb: bool,
    config: Config,
    calls: VecDeque<Call>,
}
type Shared = Arc<Mutex<State>>;

pub struct Service {
    path: PathBuf,
    state: Shared,
    server: Option<http::Server>,
}

fn catalog() -> Vec<Tool> {
    let ocr_ready = ocr::available();
    TOOLS
        .iter()
        .map(|&(name, label, description)| Tool {
            name: name.into(),
            label: label.into(),
            description: description.into(),
            allowed: false,
            available: name != OCR || ocr_ready,
        })
        .collect()
}

impl State {
    fn available(&self, name: &str) -> bool {
        let active = |id: &str| cfg!(test) || crate::bridge::enabled(id);
        if name.starts_with("markdown_") {
            self.md && self.config.folder.is_some() && active("markdown-editor")
        } else if name.starts_with("kb_") {
            self.kb && active("knowledge-base")
        } else {
            matches!(
                name,
                OCR | SCREEN | REGION | RECENT | SEARCH | CLIPBOARD_WRITE
            ) || active("dev-toys")
        }
    }
    fn tools(&self) -> Vec<Tool> {
        let mut list = catalog();
        for tool in &mut list {
            tool.available &= self.available(&tool.name);
            tool.allowed = self.config.allowed.contains(&tool.name);
        }
        list
    }
    fn record(&mut self, name: &str, remote: bool, status: &str, started: Instant) {
        self.calls.push_front(Call {
            name: name.into(),
            remote,
            status: status.into(),
            time: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64,
            duration_ms: started.elapsed().as_millis() as u64,
        });
        self.calls.truncate(MAX_CALLS);
    }
}

fn run(state: &Shared, name: &str, input: &str, remote: bool) -> Result<String> {
    let started = Instant::now();
    // Never record arbitrary strings supplied as tool names.
    ensure!(TOOLS.iter().any(|(id, _, _)| *id == name), "未知工具");
    {
        let mut state = state
            .lock()
            .map_err(|_| anyhow::anyhow!("工具服务不可用"))?;
        if !state.available(name)
            || !state.config.allowed.contains(name)
            || (remote && !state.config.enabled)
        {
            state.record(name, remote, "已拒绝", started);
            anyhow::bail!("请先允许该工具");
        }
        if scoped::scoped(name) {
            #[cfg(test)]
            let out = scoped::process(&state, name, input);
            #[cfg(not(test))]
            let out = crate::bridge::rpc(
                if name.starts_with("kb_") {
                    "knowledge-base"
                } else {
                    "markdown-editor"
                },
                name,
                input,
            );
            state.record(
                name,
                remote,
                if out.is_ok() { "成功" } else { "失败" },
                started,
            );
            return out;
        }
    }
    let ocr_lang = if name == OCR {
        state
            .lock()
            .ok()
            .map(|g| g.config.ocr_language.clone())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let output = if name == OCR {
        ocr::recognize_with_lang(input, ocr_lang.as_deref())
    } else if matches!(name, RECENT | SEARCH) {
        history::read(name, input)
    } else if matches!(name, SCREEN | REGION) {
        (if name == REGION {
            ocr::capture_region(input)
        } else {
            ocr::capture_primary_screen_png()
        })
        .map(|bytes| {
            use base64::{engine::general_purpose::STANDARD, Engine};
            STANDARD.encode(bytes)
        })
    } else if name == CLIPBOARD_WRITE {
        ocr::write_clipboard_text(input).map(|_| r#"{"ok":true}"#.to_owned())
    } else {
        #[cfg(test)]
        {
            dj_devtools_engine::run(name, input, "", None).map_err(anyhow::Error::msg)
        }
        #[cfg(not(test))]
        {
            crate::bridge::rpc("dev-toys", name, input)
        }
    };
    if let Ok(mut guard) = state.lock() {
        guard.record(
            name,
            remote,
            if output.is_ok() { "成功" } else { "失败" },
            started,
        );
    }
    output
}

impl Service {
    pub fn open(root: &Path) -> Result<Self> {
        let path = root.join("local-tools.dat");
        let mut config: Config = vault::load(&path)?;
        config.allowed.retain(|id| !window_only(id));
        let port = config.port;
        let enabled = config.enabled;
        ensure!(
            !enabled
                || (port != 0
                    && config.token.len() == 64
                    && config.token.bytes().all(|c| c.is_ascii_hexdigit())),
            "本地 MCP 配置无效"
        );
        let state = Arc::new(Mutex::new(State {
            root: root.to_owned(),
            md: false,
            kb: false,
            config,
            calls: VecDeque::new(),
        }));
        // Never advertise a replacement endpoint silently after a port conflict.
        let server = if enabled {
            http::Server::bind(port, state.clone()).ok()
        } else {
            None
        };
        Ok(Self {
            path,
            state,
            server,
        })
    }
    pub fn panels(&self, shelf: &dj_studio::Shelf) {
        if let Ok(mut state) = self.state.lock() {
            let md = shelf.md.installed && shelf.md.enabled;
            let kb = shelf.kb.installed && shelf.kb.enabled;
            state.md = md;
            state.kb = kb;
            state.config.allowed.retain(|name| {
                (!name.starts_with("markdown_") || md)
                    && (!name.starts_with("kb_") || kb)
                    && (!matches!(name.as_str(), RECENT | SEARCH | REGION)
                        || !shelf.profile.is_empty())
            });
        }
    }
    fn running(&self) -> bool {
        self.server.as_ref().is_some_and(http::Server::running)
    }
    pub fn view(&self) -> View {
        let Ok(state) = self.state.lock() else {
            return View {
                notice: "工具服务不可用".into(),
                ..Default::default()
            };
        };
        let running = self.running();
        let enabled = state.config.enabled;
        View {
            enabled,
            running,
            url: if running {
                format!("http://127.0.0.1:{}/mcp", state.config.port)
            } else {
                String::new()
            },
            directory: state.config.folder.clone(),
            subdirectories: state.config.subdirectories,
            tools: state.tools(),
            calls: state.calls.iter().cloned().collect(),
            notice: if enabled && !running {
                "无法监听已保存的端口，请关闭后重新启用服务".into()
            } else {
                String::new()
            },
            ocr_languages: ocr::available_languages(),
            ocr_language: state.config.ocr_language.clone(),
            ..Default::default()
        }
    }
    fn save(&self, next: Config) -> Result<()> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("工具服务不可用"))?;
        vault::save(&self.path, &next)?;
        state.config = next;
        Ok(())
    }
    pub fn handle(&mut self, op: Op) -> Result<View> {
        let mut next = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("工具服务不可用"))?
            .config
            .clone();
        let mut connection = None;
        let mut preview_connection = None;
        let mut output = None;
        let notice = match op {
            Op::Refresh => return Ok(self.view()),
            Op::Enable(on) => {
                if next.enabled == on {
                    return Ok(self.view());
                }
                next.enabled = on;
                if on {
                    next.rotate()?;
                    let server =
                        http::Server::bind(0, self.state.clone()).context("无法启动本地 MCP")?;
                    next.port = server.port;
                    self.save(next)?;
                    self.server = Some(server);
                    "本地 MCP 已启动，请复制新配置到受信任的客户端"
                } else {
                    next.token.zeroize();
                    next.port = 0;
                    self.save(next)?;
                    self.server = None;
                    "本地 MCP 已关闭，旧凭据已失效"
                }
            }
            Op::Allow { name, enabled } => {
                let tool = self
                    .view()
                    .tools
                    .into_iter()
                    .find(|t| t.name == name)
                    .context("未知工具")?;
                if enabled {
                    ensure!(tool.available, "请检查相关插件、文档目录或 OCR 语言包");
                    next.allowed.insert(name);
                } else {
                    next.allowed.remove(&name);
                }
                self.save(next)?;
                "权限已更新"
            }
            Op::CopyConnection | Op::ShowConnection => {
                ensure!(self.running(), "请先开启本地 MCP");
                let text = serde_json::to_string_pretty(&json!({
                    "transport":"streamable-http","url":self.view().url,
                    "headers":{"Authorization":format!("Bearer {}",next.token)}
                }))?;
                if matches!(op, Op::CopyConnection) {
                    connection = Some(text);
                    "已复制连接配置，含访问凭据，请妥善保管"
                } else {
                    preview_connection = Some(text);
                    "已展开完整连接配置（含访问凭据，请注意环境安全）"
                }
            }
            Op::Rotate => {
                ensure!(self.running(), "请先开启本地 MCP");
                next.rotate()?;
                self.save(next)?;
                "旧凭据已失效，请重新复制连接配置"
            }
            Op::Directory(folder) => {
                if let Some(ref p) = folder {
                    scoped::directory(self.path.parent().context("配置目录不可用")?, p)?;
                }
                next.folder = folder;
                next.subdirectories = false;
                next.allowed.retain(|name| !name.starts_with("markdown_"));
                self.save(next)?;
                "目录已更新，Markdown 工具需重新授权"
            }
            Op::Subdirectories(on) => {
                ensure!(next.folder.is_some(), "请先选择 Markdown 目录");
                next.subdirectories = on;
                next.allowed.retain(|name| !name.starts_with("markdown_"));
                self.save(next)?;
                "目录范围已更新，Markdown 工具需重新授权"
            }
            Op::SetOcrLanguage(lang) => {
                let lang = lang.trim().to_string();
                if !lang.is_empty() {
                    ensure!(
                        ocr::available_languages()
                            .iter()
                            .any(|t| t.eq_ignore_ascii_case(&lang)),
                        "未安装对应的 Windows OCR 语言包"
                    );
                }
                next.ocr_language = lang;
                self.save(next)?;
                "OCR 识别语言偏好已更新"
            }
            Op::CaptureScreen => {
                let bytes = ocr::capture_primary_screen_png()?;
                let lang = (!next.ocr_language.is_empty()).then_some(next.ocr_language.as_str());
                output = Some(ocr::recognize_bytes(&bytes, lang)?);
                "已完成全屏截图识别"
            }
            Op::Document { name, path, text } => {
                let args = match name.as_str() {
                    "markdown_list" => json!({}),
                    "markdown_create" => json!({"path":path,"content":text}),
                    "markdown_read" | "kb_read" => json!({"path":path}),
                    "kb_search" => json!({"query":path}),
                    "kb_ingest_text" => json!({"title":path,"text":text}),
                    _ => anyhow::bail!("无效文件工具"),
                };
                let result = run(&self.state, &name, &args.to_string(), false)?;
                if name == "markdown_create" {
                    "Markdown 文件已保存"
                } else {
                    output = Some(result);
                    "已处理"
                }
            }
            Op::RecognizeFile(path) => {
                ensure!(next.allowed.contains(OCR), "请先允许图片文字识别");
                let bytes = scoped::recognize_file_bytes(&path)?;
                let lang = (!next.ocr_language.is_empty()).then_some(next.ocr_language.as_str());
                output = Some(ocr::recognize_bytes(&bytes, lang)?);
                "本机识别完成"
            }
            Op::RecognizeFileWithLang { path, language } => {
                ensure!(next.allowed.contains(OCR), "请先允许图片文字识别");
                let bytes = scoped::recognize_file_bytes(&path)?;
                let lang = language
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        (!next.ocr_language.is_empty()).then_some(next.ocr_language.as_str())
                    });
                output = Some(ocr::recognize_bytes(&bytes, lang)?);
                "本机识别完成"
            }
            Op::ClearCalls => {
                self.state
                    .lock()
                    .map_err(|_| anyhow::anyhow!("工具服务不可用"))?
                    .calls
                    .clear();
                "调用记录已清空"
            }
            Op::Run { name, input } => {
                output = Some(run(&self.state, &name, &input, false)?);
                "本地处理完成"
            }
        };
        Ok(View {
            notice: notice.into(),
            connection,
            preview_connection,
            output,
            ..self.view()
        })
    }
}

#[cfg(any(feature = "knowledge", feature = "markdown"))]
pub fn extension(root: &Path, name: &str, input: &str) -> Result<String> {
    ensure!(
        cfg!(feature = "knowledge") && name.starts_with("kb_")
            || cfg!(feature = "markdown") && name.starts_with("markdown_"),
        "工具路由不匹配"
    );
    let state = State {
        root: root.to_owned(),
        config: vault::load(&root.join("local-tools.dat"))?,
        md: true,
        kb: true,
        calls: VecDeque::new(),
    };
    scoped::process(&state, name, input)
}
