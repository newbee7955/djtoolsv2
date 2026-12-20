//! Profile-local document grants. The only external paths are names in an
//! explicitly chosen directory. No path from a client is used as a base path.
use super::*;
use crate::session::{local_file, pinned_local};
#[cfg(feature = "knowledge")]
use dj_knowledge::{Draft, Filter, Knowledge, Op as Note};
use serde_json::Value;
use std::io::{Read, Write};

pub(super) fn scoped(name: &str) -> bool {
    name.starts_with("markdown_") || name.starts_with("kb_")
}
pub(super) fn schema(name: &str) -> Value {
    let file = json!({"type":"string","minLength":4,"maxLength":240});
    let body = json!({"type":"string","minLength":1,"maxLength":524288});
    let ingest_body = json!({"type":"string","minLength":1,"maxLength":200000});
    let (required, properties) = match name {
        super::RECENT => (
            vec![],
            json!({"limit":{"type":"integer","minimum":1,"maximum":50}}),
        ),
        super::SEARCH => (
            vec!["query"],
            json!({"query":{"type":"string","minLength":1,"maxLength":200},"limit":{"type":"integer","minimum":1,"maximum":50}}),
        ),
        super::REGION => (
            vec!["x", "y", "width", "height"],
            json!({"x":{"type":"integer","minimum":0},"y":{"type":"integer","minimum":0},"width":{"type":"integer","minimum":1},"height":{"type":"integer","minimum":1}}),
        ),
        "markdown_list" | super::SCREEN => (vec![], json!({})),
        "markdown_read" | "kb_read" => (vec!["path"], json!({"path":file})),
        "markdown_create" => (vec!["path", "content"], json!({"path":file,"content":body})),
        "kb_ingest_text" => (
            vec!["text"],
            json!({
                "text": ingest_body,
                "title":{"type":"string","minLength":1,"maxLength":120},
                "category":{"type":"string","minLength":1,"maxLength":60}
            }),
        ),
        "kb_search" => (
            vec!["query"],
            json!({
                "query":{"type":"string","minLength":1,"maxLength":500},
                "limit":{"type":"integer","minimum":1,"maximum":20},
                "category":{"type":"string","minLength":1,"maxLength":60}
            }),
        ),
        _ => (
            vec!["input"],
            json!({"input":{"type":"string","maxLength":if name==OCR{4194304}else{262144}}}),
        ),
    };
    json!({"type":"object","additionalProperties":false,"required":required,"properties":properties})
}

pub(super) fn directory(root: &Path, raw: &str) -> Result<PathBuf> {
    let path = Path::new(raw);
    ensure!(raw.len() <= 4096, "目录名称过长");
    dj_workspace::external(path, root)?;
    let probe = path.join("folder-check");
    pinned_local(local_file(probe.to_str().context("无效目录")?)?, false)?;
    Ok(path.into())
}

fn child_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['.', ' '])
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '<', '>', '"', '|', '~'])
        && !name.chars().any(char::is_control)
}

fn nested_path(root: &Path, folder: &Path, relative: &str, recursive: bool) -> Result<PathBuf> {
    let parts: Vec<_> = relative.split('/').collect();
    ensure!(
        relative.chars().count() <= 240
            && parts.len() <= 17
            && (recursive || parts.len() == 1)
            && parts.iter().all(|s| child_name(s))
            && relative.to_ascii_lowercase().ends_with(".md"),
        "请使用授权范围内的相对 .md 路径，目录间使用 /"
    );
    let path = folder.join(relative);
    dj_workspace::external(&path, root)?;
    local_file(path.to_str().context("文件名无效")?)?;
    Ok(path)
}

fn check_visible(f: &std::fs::File) -> Result<()> {
    use std::os::windows::fs::MetadataExt;
    ensure!(
        f.metadata()?.file_attributes() & (2 | 4) == 0,
        "不允许访问隐藏或系统文件"
    );
    Ok(())
}
fn hold_parents(path: &Path, folder: &Path) -> Result<Vec<std::fs::File>> {
    let pins = pinned_local(path, false)?;
    let depth = path
        .strip_prefix(folder)?
        .components()
        .count()
        .saturating_sub(1);
    ensure!(pins.len() > depth, "无效目录层级");
    for f in pins.iter().rev().take(depth) {
        check_visible(f)?;
    }
    Ok(pins)
}

fn list_markdown(root: &Path, folder: &Path, recursive: bool) -> Result<Vec<String>> {
    let mut files = Vec::new();
    let mut pending = vec![String::new()];
    let mut remaining = 4096;
    while let Some(prefix) = pending.pop() {
        let dir = folder.join(&prefix);
        let probe = dir.join("folder-check");
        let Ok(_hold) = hold_parents(&probe, folder) else {
            continue;
        };
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.take(remaining) {
            remaining -= 1;
            let Ok(e) = e else { continue };
            let Ok(name) = e.file_name().into_string() else {
                continue;
            };
            if !child_name(&name) {
                continue;
            }
            let relative = format!("{prefix}{name}");
            if recursive
                && prefix.matches('/').count() < 16
                && e.file_type().is_ok_and(|t| t.is_dir())
            {
                if relative.chars().count() <= 235
                    && directory(root, e.path().to_str().unwrap_or("")).is_ok()
                {
                    pending.push(format!("{relative}/"));
                }
            } else if nested_path(root, folder, &relative, recursive)
                .and_then(|p| existing(&p))
                .and_then(|f| check_visible(&f))
                .is_ok()
            {
                files.push(relative);
            }
            if files.len() == 256 {
                break;
            }
        }
        if files.len() == 256 || remaining == 0 {
            break;
        }
    }
    files.sort();
    Ok(files)
}

fn existing(file: &Path) -> Result<std::fs::File> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let f = pinned_local(file, true)?.pop().context("文件不可用")?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    ensure!(
        unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } != 0
            && info.nNumberOfLinks == 1,
        "不能读取硬链接"
    );
    Ok(f)
}

pub(super) fn recognize_file_bytes(raw: &str) -> Result<Vec<u8>> {
    let p = local_file(raw)?;
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    ensure!(
        matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
        ),
        "请选择 PNG / JPG / WebP / BMP / GIF 图片"
    );
    let mut buf = Vec::new();
    existing(p)?.take((8 << 20) + 1).read_to_end(&mut buf)?;
    ensure!(buf.len() <= 8 << 20, "图片文件不能大于 8 MiB");
    Ok(buf)
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct Arguments {
    path: String,
    content: String,
    query: String,
    limit: Option<usize>,
    text: String,
    title: String,
    category: String,
}
fn markdown(state: &State, name: &str, a: Arguments) -> Result<Value> {
    let folder = directory(
        &state.root,
        state
            .config
            .folder
            .as_deref()
            .context("请先选择 Markdown 目录")?,
    )?;
    let _dir = pinned_local(&folder.join("folder-check"), false)?;
    if name == "markdown_list" {
        let files = list_markdown(&state.root, &folder, state.config.subdirectories)?;
        return Ok(json!({"files":files}));
    }
    let p = nested_path(&state.root, &folder, &a.path, state.config.subdirectories)?;
    let _hold = hold_parents(&p, &folder)?;
    if name == "markdown_read" {
        let mut content = String::new();
        let file = existing(&p)?;
        check_visible(&file)?;
        file.take(524289).read_to_string(&mut content)?;
        ensure!(!content.contains('\0'), "文档不是纯文本");
        ensure!(content.len() <= 524288, "文档大于 512 KiB");
        return Ok(json!({"path":a.path,"content":content}));
    }
    ensure!(
        name == "markdown_create"
            && !a.content.trim().is_empty()
            && a.content.len() <= 524288
            && !a.content.contains('\0'),
        "正文为空或超过 512 KiB"
    );
    let mut tmp = tempfile::NamedTempFile::new_in(p.parent().context("缺少目录")?)?;
    tmp.write_all(a.content.as_bytes())?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(p)
        .context("无法新建文件，可能已重名")?;
    Ok(json!({"path":a.path,"created":true}))
}
#[cfg(feature = "knowledge")]
fn knowledge(state: &State, name: &str, a: Arguments) -> Result<Value> {
    let mut kb = Knowledge::open(&crate::studio::kb_home(&state.root)?)?;
    match name {
        "kb_search" => {
            let limit = a.limit.unwrap_or(10);
            ensure!(
                (1..=20).contains(&limit)
                    && !a.query.trim().is_empty()
                    && a.query.chars().count() <= 500
                    && a.category.chars().count() <= 60,
                "检索条件无效"
            );
            let cat = a.category.trim().to_string();
            let list = kb.handle(Note::List {
                filter: Filter::Search,
                query: a.query,
                offset: 0,
            })?;
            let items = list
                .cards
                .into_iter()
                .filter(|c| cat.is_empty() || c.category == cat)
                .take(limit)
                .map(|c| {
                    json!({
                        "path":format!("kb/{}/{}",c.id,c.version),"title":c.title,"category":c.category,"summary":c.summary
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"items":items}))
        }
        "kb_read" => {
            let (id, version) = a
                .path
                .strip_prefix("kb/")
                .and_then(|s| s.split_once('/'))
                .context("需要检索结果中的 path")?;
            let card = kb
                .handle(Note::Citation {
                    id: id.parse()?,
                    version: version.parse()?,
                })?
                .selected
                .context("该资料已失效")?;
            Ok(json!({"path":a.path,"title":card.title,"content":card.body}))
        }
        "kb_ingest_text" => {
            ensure!(
                a.title.chars().count() <= 120
                    && a.category.chars().count() <= 60
                    && !a.text.trim().is_empty()
                    && a.text.chars().count() <= 200000,
                "标题、分类或正文无效"
            );
            let opts: dj_studio::Options = vault::load(&state.root.join("general.dat"))?;
            // Do not disclose existing private or duplicate records in the reply.
            kb.handle(Note::Capture(Draft {
                title: if a.title.is_empty() {
                    "AI 工具收录".into()
                } else {
                    a.title
                },
                private: opts.private_first,
                body: a.text,
                category: if a.category.trim().is_empty() {
                    "AI 工具".into()
                } else {
                    a.category.trim().into()
                },
                tags: vec!["来源:MCP".into()],
                ..Default::default()
            }))?;
            Ok(json!({"received":true,"notice":"新增资料仅进入待审，重复正文不另建资料"}))
        }
        _ => anyhow::bail!("未知工具"),
    }
}
pub(super) fn process(state: &State, name: &str, input: &str) -> Result<String> {
    ensure!(
        state.available(name) && state.config.allowed.contains(name) && input.len() <= 1 << 20,
        "工具不可用或输入过长"
    );
    let value: Value = serde_json::from_str(input).context("请输入 JSON 对象")?;
    let args = value.as_object().context("请输入 JSON 对象")?;
    let schema = schema(name);
    ensure!(
        args.keys().all(|k| schema["properties"].get(k).is_some())
            && schema["required"]
                .as_array()
                .unwrap()
                .iter()
                .all(|k| args.contains_key(k.as_str().unwrap())),
        "工具参数无效"
    );
    let args = serde_json::from_value(value)?;
    let response = if name.starts_with("markdown_") {
        markdown(state, name, args)?
    } else {
        #[cfg(feature = "knowledge")]
        {
            knowledge(state, name, args)?
        }
        #[cfg(not(feature = "knowledge"))]
        anyhow::bail!("需启用知识库插件")
    };
    Ok(serde_json::to_string_pretty(&response)?)
}
