use super::*;
use rusqlite::Connection;
mod preview;
impl Scan {
    pub(in crate::studio) fn scope_token(&self) -> u64 {
        self.token
    }
}
pub(in crate::studio) use preview::structured;
mod scan;
use dj_studio::processing::{may_send, Recipe, Status, Trigger};
pub(super) mod storage;
pub(super) use scan::Scan;
use storage::select;
fn database(home: &Path) -> Result<Connection> {
    let db = Connection::open(home.join("knowledge.sqlite3"))?;
    db.execute_batch("PRAGMA busy_timeout=3000; CREATE TABLE IF NOT EXISTS capture_log(id INTEGER PRIMARY KEY,entry INTEGER,version INTEGER NOT NULL DEFAULT 0,title TEXT NOT NULL,hash TEXT NOT NULL,path TEXT NOT NULL,state TEXT NOT NULL,done INTEGER NOT NULL,undo INTEGER NOT NULL DEFAULT 0,created INTEGER NOT NULL DEFAULT(unixepoch()));CREATE INDEX IF NOT EXISTS captured_by_hash ON capture_log(hash);")?;
    Ok(db)
}
#[cfg(test)]
mod tests;

use crate::{shell, tray, vault};
use dj_studio::capture::{self as api, Job, Metadata, Prefs, View};

struct Receipt {
    job: i64,
    entry: Option<i64>,
    version: i64,
    status: String,
    undo: bool,
}

fn log_capture(
    db: &Connection,
    entry: Option<i64>,
    title: &str,
    file: Option<&scan::Entry>,
    status: String,
    undo: bool,
) -> Result<Receipt> {
    let (hash, path) = file
        .map(|e| (e.hash.as_str(), e.card.name.as_str()))
        .unwrap_or_default();
    let (job, version) = db.query_row(
        "INSERT INTO capture_log(entry,version,title,hash,path,state,done,undo)
         VALUES(?1,coalesce((SELECT head FROM entries WHERE id=?1),0),?2,?3,?4,?5,?6,?7)
         RETURNING id,version",
        params![entry, title, hash, path, status, entry.is_some(), undo],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    Ok(Receipt {
        job,
        entry,
        version,
        status,
        undo,
    })
}

fn apply_metadata(draft: &mut kb::Draft, meta: &Metadata) -> Result<()> {
    let category = meta.category.trim();
    ensure!(
        category.is_empty()
            || (category.len() <= 128
                && category.split('/').all(|s| !s.trim().is_empty()
                    && !matches!(s, "." | "..")
                    && !s.contains(['\\', ':'])
                    && !s.chars().any(char::is_control))),
        "分类路径无效"
    );
    if !category.is_empty() {
        draft.category = category.into();
    }
    if !meta.kind.is_empty() {
        ensure!(
            (2..=32).contains(&meta.kind.len())
                && meta.kind.starts_with(|c: char| c.is_ascii_lowercase())
                && meta.kind.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'-' | b'_')),
            "类型标识无效"
        );
        draft.tags.push(format!("类型:{}", meta.kind));
    }
    draft.tags.extend(
        meta.tags
            .iter()
            .filter(|t| !t.starts_with("类型:"))
            .cloned(),
    );
    Ok(())
}

use rusqlite::{params, OptionalExtension};
use std::{
    fs,
    io::{Read, Write},
};
pub fn prefs(root: &Path) -> Result<Prefs> {
    vault::load(&root.join("capture.dat"))
}
pub(super) fn disable(root: &Path, profile: &str) -> Result<()> {
    let mut p = prefs(root)?;
    if p.enabled || shell::installed(profile) {
        shell::install(profile, false)?
    }
    tray::capture_keys("", "")?;
    p.enabled = false;
    p.clipboard.clear();
    p.screenshot.clear();
    vault::save(&root.join("capture.dat"), &p)
}
fn save(root: &Path, profile: &str, p: &Prefs) -> Result<()> {
    ensure!((1..=1024).contains(&p.limit_mb), "附件阈值为 1 至 1024 MiB");
    let old = prefs(root)?;
    tray::capture_keys(&p.clipboard, &p.screenshot)?;
    let changed = p.enabled != old.enabled || p.enabled != shell::installed(profile);
    let result = (|| {
        if changed {
            shell::install(profile, p.enabled)?
        }
        vault::save(&root.join("capture.dat"), p)
    })();
    if result.is_err() {
        let _ = tray::capture_keys(&old.clipboard, &old.screenshot);
        if changed {
            let _ = shell::install(profile, old.enabled);
        }
    }
    result
}
fn jobs(db: &Connection) -> Result<Vec<Job>> {
    let mut q=db.prepare("SELECT l.id,l.title,CASE
         WHEN NOT l.undo OR l.entry IS NULL THEN l.state
         WHEN e.id IS NULL THEN '资料不存在'
         WHEN e.trashed THEN '已移至回收站'
         WHEN e.archived THEN '资料已归档'
         WHEN e.head<>l.version THEN '版本已变化'
         WHEN e.paused THEN '已暂停'
         WHEN e.review THEN l.state
         WHEN e.private THEN '私密'
         WHEN e.published=l.version THEN '已发布'
         ELSE '已撤回' END,l.entry,l.version,l.created,length(l.path)>0,l.undo AND e.review AND e.head=l.version AND NOT (e.trashed OR e.archived) AND l.created>=unixepoch()-86400,
         CASE WHEN length(l.path)>0 THEN '文件'
              WHEN instr(char(10)||r.tags||char(10),char(10)||'来源:截图'||char(10))>0 THEN '截图'
              ELSE '剪贴板' END
         FROM capture_log l LEFT JOIN entries e ON e.id=l.entry
         LEFT JOIN revisions r ON r.id=l.entry AND r.version=l.version ORDER BY l.id DESC LIMIT 200")?;
    let mut v: Vec<Job> = q
        .query_map([], |r| {
            Ok(Job {
                source: r.get(8)?,
                id: r.get(0)?,
                title: r.get(1)?,
                state: r.get(2)?,
                entry: r.get(3)?,
                version: r.get(4)?,
                time: r.get(5)?,
                path: r.get(6)?,
                undo: r.get::<_, Option<bool>>(7)?.unwrap_or(false),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    // A read-only projection, kept separate from reversible capture jobs.
    let mut recent = db.prepare(
        "SELECT e.id,e.published,r.title,r.created_at,
        CASE WHEN e.source='AI 会话' THEN 'AI 会话' ELSE '连接器' END
        FROM eligible e JOIN revisions r ON r.id=e.id AND r.version=e.published
        WHERE e.source='AI 会话' OR e.source GLOB 'Jira-*' OR e.source GLOB 'Confluence-*'
        ORDER BY r.created_at DESC LIMIT 200",
    )?;
    for row in recent.query_map([], |r| {
        Ok(Job {
            id: r.get(0)?,
            entry: r.get(0)?,
            version: r.get(1)?,
            title: r.get(2)?,
            time: r.get(3)?,
            source: r.get(4)?,
            state: "已发布".into(),
            ..Default::default()
        })
    })? {
        v.push(row?);
    }
    v.sort_by_key(|j| std::cmp::Reverse(j.time));
    Ok(v)
}
fn check_capture_model(
    root: &Path,
    home: &Path,
    models: &dj_studio::ai::View,
    scene: &str,
    binding: &str,
) -> Result<()> {
    crate::progress::check()?;
    ensure!(
        kb_home(root)? == home && prefs(root)?.ai && !dj_profile::options(root)?.private_first,
        "知识库、AI 或私密设置已变化，请重新确认"
    );
    let current = crate::ai::Service::public_view(root)?;
    ensure!(
        [models, &current].into_iter().all(|view| view
            .chat(scene)
            .map(dj_studio::selection)
            .as_deref()
            == Some(binding)),
        "模型授权失效"
    );
    crate::progress::check()
}

fn allow_image(db: &Connection, key: &str, text: &str, private: bool, enabled: bool) -> Result<()> {
    let restricted:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM entries WHERE source_key=? AND (private OR paused OR archived OR trashed))",[key],|r|r.get(0))?;
    ensure!(enabled, "知识库 AI 已停用");
    ensure!(
        !restricted && !private && !dj_knowledge::sensitive(text),
        "私密、受限或含敏感信息的图片不可发送给模型"
    );
    Ok(())
}
fn decode_image(bytes: &[u8]) -> Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(12000);
    limits.max_image_height = Some(12000);
    limits.max_alloc = Some(192 << 20);
    reader.limits(limits);
    reader.decode().context("无法解码图片")
}
// Windows clipboard bitmaps need conversion before being stored as .png.
fn clipboard_png(raw: Vec<u8>) -> Result<Vec<u8>> {
    ensure!(raw.len() <= 8 << 20, "剪贴板图片超过 8 MiB");
    let format = image::guess_format(&raw)?;
    ensure!(
        matches!(
            format,
            image::ImageFormat::Png
                | image::ImageFormat::Bmp
                | image::ImageFormat::Jpeg
                | image::ImageFormat::WebP
        ),
        "不支持这种剪贴板图像格式"
    );
    let pic = decode_image(&raw)?;
    if format == image::ImageFormat::Png {
        return Ok(raw);
    }
    let mut buf = std::io::Cursor::new(Vec::new());
    pic.write_to(&mut buf, image::ImageFormat::Png)?;
    ensure!(
        buf.get_ref().len() <= 8 << 20,
        "转换后的 PNG 图片超过 8 MiB"
    );
    Ok(buf.into_inner())
}
pub(super) fn ocr_image(bytes: &[u8]) -> Result<String> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    let img = decode_image(bytes)?;
    for side in [3200, 2048, 1400] {
        let mut data = std::io::Cursor::new(Vec::new());
        img.thumbnail(side, side)
            .to_luma8()
            .write_to(&mut data, image::ImageFormat::Png)?;
        if data.get_ref().len() <= 3 << 20 {
            let text = crate::ai_tools::ocr::recognize(&STANDARD.encode(data.get_ref()))?;
            ensure!(!text.trim().is_empty(), "图片没有可识别的文字");
            return Ok(text);
        }
    }
    bail!("请裁剪图片后重试")
}
pub(super) fn archive(home: &Path, hash: &str, ext: &str, bytes: &[u8]) -> Result<()> {
    let dir = home.join("assets");
    fs::create_dir_all(&dir)?;
    let p = dir.join(format!("{hash}.{ext}"));
    let _hold = session::pinned_local(&p, false)?;
    if !p.exists() {
        let mut f = tempfile::NamedTempFile::new_in(dir)?;
        f.write_all(bytes)?;
        f.as_file().sync_all()?;
        f.persist_noclobber(&p)?;
    } else {
        let mut f = session::pinned_local(&p, true)?
            .pop()
            .context("附件不可用")?;
        let mut h = Sha256::new();
        std::io::copy(&mut f, &mut h)?;
        ensure!(hex::encode(h.finalize()) == hash, "已有附件校验不符");
    }
    Ok(())
}
impl Studio {
    pub(super) fn cap_view(
        &self,
        notice: String,
        switched: bool,
        queued: Option<api::Queued>,
    ) -> Result<Update> {
        // Trials must not initialize or repair tables, even while refreshing the UI.
        let db = if self.scan.preview.is_some() {
            Connection::open_with_flags(
                self.home.join("knowledge.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?
        } else {
            database(&self.home)?
        };
        let templates = if self.scan.preview.is_some() {
            let mut q = db.prepare("SELECT template FROM record_types ORDER BY id")?;
            let mut result = vec![];
            for row in q.query_map([], |r| r.get::<_, String>(0))? {
                let t: dj_knowledge::records::Template = serde_json::from_str(&row?)?;
                if !t.builtin() {
                    result.push((t.id, t.label))
                }
            }
            result
        } else {
            self.kb
                .portable_library()?
                .templates
                .into_iter()
                .map(|t| (t.id, t.label))
                .collect()
        };
        let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, usize>(0));
        let mut p = prefs(&self.root)?;
        p.paused = count("SELECT paused FROM native_settings WHERE id=1")? != 0;
        let history = jobs(&db)?;
        let files = self
            .scan
            .files
            .iter()
            .map(|e| {
                let mut card = e.card.clone();
                if let Some(id) = e.job {
                    card.status = history
                        .iter()
                        .find(|j| j.path && j.id == id)
                        .map_or_else(|| "已处理".to_owned(), |j| j.state.clone());
                }
                card
            })
            .collect();
        let mut notice = notice;
        if self.scan.skipped > 0 {
            let detail = self.scan.skip_reasons.summary();
            if !detail.is_empty() {
                if !notice.is_empty() {
                    notice.push_str(" · ");
                }
                notice.push_str(&format!("已跳过 {} 项（{detail}）", self.scan.skipped));
            }
        }
        Ok(Update::Capture(Box::new(View{
            installed:shell::installed(&self.profile),registered:tray::keys_match(&p),prefs:p,
            home:self.home.to_string_lossy().into(),custom:self.home!=self.root,
            published:count("SELECT count(*) FROM eligible")?,
            reviews:count("SELECT count(*) FROM entries WHERE review AND NOT(archived OR trashed)")?,
            total:count("SELECT count(*) FROM entries WHERE NOT trashed")?,
            indexed:count("SELECT count(DISTINCT entry) FROM chunks JOIN eligible ON entry=id AND version=published")?,
            chunks:count("SELECT count(*) FROM chunks JOIN eligible ON entry=id AND version=published")?,
            vector_bytes:db.query_row("SELECT coalesce(sum(length(embedding)),0) FROM vectors",[],|r|r.get(0))?,
            vectors:self.kb.vector_count(&self.ai.view().embedding_id()).unwrap_or_default(),
            templates,
            policies:processing::list(&db)?,preview:self.scan.preview.as_ref().map(|t|t.view.clone()),
            jobs:history,files,queued,token:self.scan.token,skipped:self.scan.skipped,notice,switched
        })))
    }
    fn read_document(
        &mut self,
        index: usize,
        archive_this: Option<bool>,
        vision: Option<&str>,
        destination: Option<(String, bool)>,
        meta: &Metadata,
        trial: Option<(&preview::Trial, bool)>,
    ) -> Result<Option<Receipt>> {
        let e = self.scan.files.get(index).context("文件没有预览")?;
        ensure!(!e.card.blocked, "文件不可收录");
        let p = prefs(&self.root)?;
        let img = !e.link_only && scan::image(&e.ext);
        let (category, private) = destination.unwrap_or_default();
        let category = if !meta.category.trim().is_empty() {
            meta.category.trim()
        } else if !category.trim().is_empty() {
            category.trim()
        } else if img {
            "图片"
        } else {
            "本地资料"
        };
        let db = database(&self.home)?;
        let policy = processing::policy(&db, category)?;
        let requested_private = private;
        let private = private
            || self.options.private_first
            || processing::private_space(&db, category)?
            || kb::sensitive(category)
            || meta.tags.iter().any(|t| kb::sensitive(t));
        let recipe = trial.map(|(t, _)| t.view.recipe).unwrap_or_else(|| {
            if policy.recipe == Some(Recipe::Document) {
                Recipe::Document
            } else {
                Recipe::Legacy
            }
        });
        ensure!(
            trial.is_some() || recipe != Recipe::Document,
            "请先预览制度文档并确认"
        );
        let mut parsed = preview::parse(e, recipe, |ext, file| {
            self.library.run("extract", "", ext, Some(file))
        })?;
        let reference_only = trial.is_some_and(|(_, link)| link);
        if let Some((t, _)) = trial {
            ensure!(
                t.rev == policy.rev && t.hash == parsed.hash()? && t.view.private == private,
                "策略、权限或文件已变化，请重新预览"
            );
        }
        ensure!(parsed.status != Status::Blocked, "文件不可收录");
        let body_is_empty = img && vision.is_some() && parsed.status == Status::Empty;
        if trial.is_none() && parsed.status != Status::Text && !body_is_empty {
            // Discovery can require the actual parser (e.g. an encrypted PDF).
            // Keep the result and pause the batch without recording a failure.
            self.preview_file(
                self.scan.token,
                index,
                dj_studio::processing::PreviewInput {
                    category: category.to_owned(),
                    private: requested_private,
                    once: None,
                },
                false,
                Some((meta, archive_this)),
                Some((parsed, policy)),
            )?;
            return Ok(None);
        }
        let mut body = if reference_only {
            ensure!(parsed.status != Status::Text, "可解析的文件请按正文收录");
            format!(
                "{}（{} 字节）\n仅保留链接，请从来源定位原文件。",
                clean_title(&e.card.name),
                e.card.size
            )
        } else if body_is_empty {
            format!("图片附件 {}", clean_title(&e.card.name))
        } else {
            ensure!(
                parsed.status == Status::Text,
                "{} · {}，请预览后明确选择是否仅保存链接",
                parsed.status.label(),
                parsed.reason
            );
            std::mem::take(&mut parsed.text)
        };
        let archive_pref = archive_this.unwrap_or(p.archive);
        let copied = !reference_only && archive_pref && e.card.size <= u64::from(p.limit_mb) << 20;
        let mut bytes = Vec::new();
        let file = e.check()?;
        if copied || vision.is_some() {
            file.take(104857601).read_to_end(&mut bytes)?;
            ensure!(hex::encode(Sha256::digest(&bytes)) == e.hash, "文件已变化");
        }
        if vision.is_some() || meta.classify.is_some() {
            ensure!(
                may_send(
                    Trigger::Manual,
                    policy.offers_capture_ai(),
                    p.ai,
                    true,
                    private
                        || reference_only
                        || kb::sensitive(&body)
                        || kb::sensitive(&clean_title(&e.card.name))
                ),
                "策略、私密或敏感限制禁止调用模型"
            );
            crate::progress::check()?;
        }
        let path = e.path.to_string_lossy().to_string();
        let reference = hex::encode(Sha256::digest(path.to_lowercase()));
        let source = if reference_only {
            "本地引用"
        } else {
            "本地文件"
        }
        .to_owned();
        let mut vision_prefix_len = 0usize;
        if let Some(binding) = vision {
            ensure!(img, "仅支持图像");
            allow_image(
                &database(&self.home)?,
                &format!("{source}\n{reference}"),
                &body,
                private,
                p.ai,
            )?;
            let mut png = std::io::Cursor::new(Vec::new());
            decode_image(&bytes)?
                .thumbnail(1280, 1280)
                .write_to(&mut png, image::ImageFormat::Png)?;
            ensure!(
                !processing::private_space(&db, category)?
                    && processing::policy(&db, category)? == policy,
                "空间或处理策略已变化，请重新确认"
            );
            check_capture_model(
                &self.root,
                &self.home,
                &self.ai.view(),
                "vision-ingest",
                binding,
            )?;
            let description = self.ai.describe_document(binding, png.get_ref())?;
            e.check()?;
            if body_is_empty {
                body = format!("{body}\n\n## 图片说明（AI 生成，请复核）\n{description}");
            } else {
                // Place AI description before OCR original text so raw_start marks the trusted suffix.
                let prefix = format!("## 图片说明（AI 生成，请复核）\n{description}\n\n")
                    .replace("\r\n", "\n");
                vision_prefix_len = prefix.len();
                body = format!("{prefix}{body}");
            }
        }

        ensure!(
            category.is_empty()
                || (category.len() <= 128
                    && category.split('/').all(|s| !s.trim().is_empty()
                        && !matches!(s, "." | "..")
                        && !s.contains(['\\', ':'])
                        && !s.chars().any(char::is_control))),
            "空间或分类无效"
        );
        let mut draft = kb::Draft {
            title: clean_title(&path),
            body,
            reference: reference.clone(),
            category: if !category.is_empty() {
                category
            } else if img {
                "图片"
            } else {
                "本地资料"
            }
            .into(),
            private: private || self.options.private_first,
            ..Default::default()
        };
        apply_metadata(&mut draft, meta)?;
        if copied {
            archive(&self.home, &e.hash, &e.ext, &bytes)?;
        }
        e.check()?;
        crate::progress::check()?;
        ensure!(
            processing::policy(&db, category)? == policy,
            "处理策略已变化，请重新预览"
        );
        let mut info = dj_knowledge::RevisionInfo::default();
        if reference_only {
            info.source_kind = "link".into()
        } else if vision_prefix_len > 0 {
            info.source_kind = "mixed".into();
            info.raw_start = vision_prefix_len;
            if recipe == Recipe::Document {
                info.segments = parsed
                    .segments
                    .into_iter()
                    .map(|mut s| {
                        s.range.start += vision_prefix_len;
                        s.range.end += vision_prefix_len;
                        s
                    })
                    .collect();
            }
        } else if vision.is_some() {
            info.source_kind = "generated".into()
        } else if recipe == Recipe::Document {
            info.segments = parsed.segments
        }
        let (mut receipt, skipped) =
            self.kb
                .ingest_with_receipt(Some(&source), draft, info, |db, view| {
                    let result = view.sync.context("收录结果缺失")?;
                    let id: Option<i64> = db
                        .query_row(
                            "SELECT id FROM entries WHERE source_key=?",
                            [format!("{source}\n{reference}").to_lowercase()],
                            |r| r.get(0),
                        )
                        .optional()?;
                    let undo = result.added + result.updated > 0;
                    let status = if result.skipped > 0 {
                        "已跳过重复或手动修改"
                    } else if result.unchanged > 0 {
                        "无变化"
                    } else if reference_only {
                        "仅链接 · 待审核"
                    } else if copied {
                        "已归档 · 待审核"
                    } else if archive_pref {
                        "超过归档阈值 · 引用待审"
                    } else {
                        "引用待审"
                    }
                    .to_owned();
                    crate::progress::check()?;
                    let receipt =
                        log_capture(db, id, &clean_title(&e.card.name), Some(e), status, undo)?;
                    Ok((receipt, result.skipped > 0))
                })?;
        if receipt.entry.is_some()
            && !skipped
            && self
                .track_sources(&[(source, reference, e.path.clone())])
                .is_err()
        {
            receipt.status.push_str(" · 来源追踪失败");
            let _ = db.execute(
                "UPDATE capture_log SET state=? WHERE id=?",
                params![receipt.status, receipt.job],
            );
        }
        Ok(Some(receipt))
    }
    fn process(
        &mut self,
        index: usize,
        archive: Option<bool>,
        vision: Option<&str>,
        destination: Option<(String, bool)>,
        meta: &Metadata,
    ) -> Result<String> {
        let entry = self.scan.files.get(index).context("请重新扫描")?;
        // An unrelated trial must not pause the batch or retain its grant.
        let previewed = self
            .scan
            .preview
            .take()
            .is_some_and(|t| t.view.index == index);
        let (category, private) = destination.clone().unwrap_or_default();
        let category = if !meta.category.trim().is_empty() {
            meta.category.trim()
        } else if !category.trim().is_empty() {
            category.trim()
        } else if scan::image(&entry.ext) {
            "图片"
        } else {
            "本地资料"
        };
        let policy = processing::policy(&database(&self.home)?, category)?;
        if preview::needs_confirmation(policy.recipe.unwrap_or(Recipe::Legacy), entry.link_only)
            || previewed
        {
            self.preview_file(
                self.scan.token,
                index,
                dj_studio::processing::PreviewInput {
                    category: category.to_owned(),
                    private,
                    once: None,
                },
                false,
                Some((meta, archive)),
                None,
            )?;
            return Ok("请核对解析结果后逐项确认，未发送给模型".into());
        }
        let Some(outcome) = self
            .read_document(index, archive, vision, destination, meta, None)
            .transpose()
        else {
            return Ok("未提取到正文，请核对后仅保存链接或跳过".into());
        };
        self.record_outcome(index, meta, outcome)
    }
    fn record_outcome(
        &mut self,
        index: usize,
        meta: &Metadata,
        outcome: Result<Receipt>,
    ) -> Result<String> {
        let mut receipt = match outcome {
            Ok(item) => item,
            Err(err) => {
                crate::progress::check()?;
                let e = self.scan.files.get(index).context("记录不存在")?;
                let status = format!(
                    "失败 · {}",
                    err.to_string().chars().take(134).collect::<String>()
                );
                log_capture(
                    &database(&self.home)?,
                    None,
                    &clean_title(&e.card.name),
                    Some(e),
                    status,
                    false,
                )?
            }
        };
        self.classify_capture(&mut receipt, meta);
        let e = self.scan.files.get_mut(index).context("记录不存在")?;
        e.job = Some(receipt.job);
        e.card.status = receipt.status.clone();
        e.card.blocked = true;
        Ok(receipt.status)
    }
    // A per-item or per-batch confirmation binds the provider. Never run for
    // background imports, duplicates, or items that failed local ingestion.
    fn classify_capture(&mut self, receipt: &mut Receipt, meta: &Metadata) {
        let (Some(id), Some(binding)) = (receipt.entry.filter(|_| receipt.undo), &meta.classify)
        else {
            return;
        };
        let result = (|| -> Result<()> {
            let c = self
                .kb
                .handle(Note::Open { id })?
                .selected
                .context("资料不存在")?;
            ensure!(
                c.version == receipt.version && c.review && !c.private,
                "仅本次普通待审资料可归类"
            );
            let db = database(&self.home)?;
            let policy = processing::policy(&db, &c.category)?;
            ensure!(policy.offers_capture_ai(), "当前空间不允许 AI 整理");
            crate::progress::check()?;
            let selected = vec![(id, c.version)];
            let v = self
                .kb
                .record_assist(Default::default(), selected.clone(), |p| {
                    ensure!(
                        !processing::private_space(&db, &c.category)?
                            && processing::policy(&db, &c.category)? == policy,
                        "空间或处理策略已变化，请重新确认"
                    );
                    check_capture_model(
                        &self.root,
                        &self.home,
                        &self.ai.view(),
                        "classify",
                        binding,
                    )?;
                    self.ai.chat("classify", p)
                })?;
            let suggestion = v.suggestion.context("归类失败")?;
            self.kb.record_edit(
                Default::default(),
                selected,
                dj_studio::records::Edit::Accept(suggestion, false),
            )?;
            Ok(())
        })();
        let classify_note = match &result {
            Ok(()) => " · AI 已归类并生成摘要，待复核".to_owned(),
            Err(e) => {
                let reason: String = e
                    .to_string()
                    .chars()
                    .map(|c| if c.is_control() { ' ' } else { c })
                    .take(100)
                    .collect();
                format!(" · 未能归类（{}），原文保留待审", reason.trim())
            }
        };
        receipt.status.push_str(&classify_note);
        // Accept creates exactly one revision. Never bind undo to a later user edit.
        let updated = database(&self.home).and_then(|db| {
            Ok(db.execute(
                "UPDATE capture_log SET state=?1,version=version+?2
             WHERE id=?3 AND entry=?4 AND version=?5 AND undo AND done",
                params![
                    receipt.status,
                    result.is_ok(),
                    receipt.job,
                    id,
                    receipt.version
                ],
            )?)
        });
        if !matches!(updated, Ok(1)) {
            receipt.status.push_str(" · 收录已保存，归类记录更新失败");
        }
    }
    fn record_text(
        &mut self,
        title: String,
        body: String,
        private: bool,
        kind: &str,
        meta: &Metadata,
    ) -> Result<String> {
        let mut draft = kb::Draft {
            title,
            body,
            category: "快速收录".into(),
            tags: vec![format!("来源:{kind}")],
            private: private || self.options.private_first,
            ..Default::default()
        };
        apply_metadata(&mut draft, meta)?;
        database(&self.home)?;
        let mut receipt =
            self.kb
                .ingest_with_receipt(None, draft, Default::default(), |db, view| {
                    let c = view.selected.context("未生成资料")?;
                    let new = !view.notice.contains("相同正文");
                    let status = if !new {
                        "已跳过重复"
                    } else if c.private {
                        "私密 · 待审"
                    } else {
                        "已收录待审"
                    };
                    crate::progress::check()?;
                    log_capture(db, Some(c.id), &c.title, None, status.into(), new)
                })?;
        self.classify_capture(&mut receipt, meta);
        Ok(receipt.status)
    }
    fn receive_queue(&mut self) -> Result<Update> {
        let mut inbox = shell::pending(&self.root)?;
        if inbox.paths.is_empty() {
            return self.cap_view("右键队列为空".into(), false, None);
        }
        let (batch, selection) = self
            .scan
            .prepare(&self.home, std::mem::take(&mut inbox.paths))?;
        let notice = match selection {
            api::Queued::Batch { start } if start == batch.files.len() => {
                "本次没有新增候选文件，请检查目录、文件权限或已有预览"
            }
            api::Queued::Batch { .. } => "请核对文件，点击“收录所选”后进入待审核",
            api::Queued::File(i) if batch.files[i].card.duplicate => "相同内容已经收录",
            api::Queued::File(i) if batch.files[i].card.blocked => "空文件不可收录",
            api::Queued::File(_) => "已读取右键选择，核对后收录",
        };
        let previous = std::mem::replace(&mut self.scan, batch);
        let response = self
            .cap_view(notice.into(), false, Some(selection))
            .and_then(|v| {
                crate::progress::check()?;
                Ok(v)
            });
        let mut response = match response {
            Ok(v) => v,
            Err(err) => {
                self.scan = previous;
                return Err(err);
            }
        };
        if inbox.acknowledge().is_err() {
            if let Update::Capture(v) = &mut response {
                v.notice
                    .push_str("。部分队列记录未能清理，重试时请核对重复项");
            }
        }
        Ok(response)
    }
    pub(super) fn capture_action(&mut self, action: api::Op) -> Result<Update> {
        use api::Op::*;
        self.library.ensure_ready()?;
        let mut switched = false;
        let (action, metadata) = match action {
            Confirm(action, meta) => (*action, meta),
            other => (other, Metadata::default()),
        };
        let meta = &metadata;
        if matches!(action, Queue | Scan(_) | Retry(_)) {
            ensure!(
                !self.scan.preview.as_ref().is_some_and(|t| !t.view.settings),
                "请先确认或跳过当前文件，再读取下一批"
            );
        }
        let notice = match action {
            Confirm(..) => bail!("重复的确认指令"),
            Refresh => String::new(),
            Preview {
                settings,
                token,
                index,
                category,
                private,
                once,
            } => {
                let input = dj_studio::processing::PreviewInput {
                    category,
                    private,
                    once,
                };
                self.preview_file(token, index, input, settings, None, None)?;
                "解析试跑完成，未入库、未调用模型".into()
            }
            ApplyPreview {
                input,
                vision,
                token,
                index,
                nonce,
                archive,
                link,
            } => {
                ensure!(self.scan.token == token && token != 0, "请重新扫描");
                let trial = self
                    .scan
                    .preview
                    .take()
                    .filter(|t| {
                        t.view.index == index
                            && t.view.nonce == nonce
                            && !t.view.settings
                            && t.view.input == input
                    })
                    .context("请重新预览")?;
                let destination = Some((trial.view.category.clone(), trial.view.private));
                let metadata = Metadata {
                    classify: meta.classify.clone(),
                    tags: trial.metadata.tags.clone(),
                    kind: trial.metadata.kind.clone(),
                    ..Default::default()
                };
                ensure!(
                    vision.is_none()
                        || (!link
                            && metadata.classify.is_none()
                            && self
                                .ai
                                .view()
                                .chat("vision-ingest")
                                .map(dj_studio::selection)
                                == vision),
                    "请重新确认视觉模型"
                );
                let result = self
                    .read_document(
                        index,
                        trial.view.archive.or(archive),
                        vision.as_deref(),
                        destination,
                        &metadata,
                        Some((&trial, link)),
                    )?
                    .context("请重新预览")?;
                self.record_outcome(index, &metadata, Ok(result))?
            }
            DismissPreview { token, nonce } => {
                ensure!(
                    self.scan.token == token
                        && self
                            .scan
                            .preview
                            .as_ref()
                            .is_some_and(|t| t.view.nonce == nonce),
                    "试跑已失效"
                );
                self.scan.preview = None;
                "已跳过本次试跑".into()
            }
            SavePolicy {
                token,
                space,
                policy,
            } => {
                ensure!(
                    self.scan.matches(token),
                    "知识库或文件选择已变化，请刷新后重新保存"
                );
                processing::save(&mut database(&self.home)?, &space, policy)?;
                self.scan.preview = None;
                "空间处理策略已更新".into()
            }
            Save(p) => {
                let paused: bool = database(&self.home)?.query_row(
                    "SELECT paused FROM native_settings WHERE id=1",
                    [],
                    |r| r.get(0),
                )?;
                save(&self.root, &self.profile, &p)?;
                if paused != p.paused {
                    self.kb.pause_index(p.paused)?;
                }
                if !p.ai && (self.options.semantic || self.options.model_first) {
                    self.change_options(Options {
                        semantic: false,
                        model_first: false,
                        ..self.options
                    })?;
                }
                "收录设置已保存".into()
            }
            Switch {
                directory,
                existing,
                migrate,
            } => {
                let dest = select(
                    &self.root,
                    &self.home,
                    directory.as_deref(),
                    existing,
                    migrate,
                )?;
                let next = Knowledge::open(&dest)?;
                vault::save(&self.root.join("kb-location.dat"), &directory)?;
                sources::cancel_all();
                self.source_pending = None;
                self.stop();
                self.scan = Default::default();
                self.agent_runtime = Default::default();
                self.kb = next;
                self.home = dest;
                switched = true;
                "已切换知识库。原库保留在原位置".into()
            }
            OpenHome => {
                crate::prefs::platform::show(&self.home)?;
                String::new()
            }
            Snapshot(target) => format!(
                "已导出 {} 篇已发布资料",
                storage::snapshot(&self.root, &database(&self.home)?, &target)?
            ),
            Queue => return self.receive_queue(),
            Scan(paths) => {
                let mut batch = scan::Scan::default();
                batch.collect(&self.home, paths)?;
                self.scan = batch;
                "扫描完成，请核对后收录".into()
            }
            Process {
                token,
                index,
                archive,
                vision,
            } => {
                ensure!(
                    token != 0
                        && self.scan.token == token
                        && self.scan.files.get(index).is_some_and(|e| !e.card.blocked),
                    "预览已失效"
                );
                self.process(index, archive, vision.as_deref(), None, meta)?
            }
            ProcessTo {
                token,
                index,
                archive,
                category,
                private,
            } => {
                ensure!(
                    token != 0
                        && self.scan.token == token
                        && self.scan.files.get(index).is_some_and(|e| !e.card.blocked),
                    "预览已失效"
                );
                self.process(index, archive, None, Some((category, private)), meta)?
            }
            DropScan => {
                self.scan = Default::default();
                "已清空预览".into()
            }
            Text {
                title,
                body,
                private,
            } => self.record_text(title, body, private, "剪贴板", meta)?,
            Image(data) => {
                use base64::{engine::general_purpose::STANDARD, Engine};
                let bytes = clipboard_png(STANDARD.decode(data)?)?;
                let hash = hex::encode(Sha256::digest(&bytes));
                let mut body = match ocr_image(&bytes) {
                    Ok(text) => text,
                    Err(e) => {
                        decode_image(&bytes)?;
                        let reason: String = e
                            .to_string()
                            .chars()
                            .map(|c| if c.is_control() { ' ' } else { c })
                            .take(100)
                            .collect();
                        format!("截图（未识别文字：{}，请手动补充）", reason.trim())
                    }
                };
                body.push_str(&format!("\n\n本地附件 assets/{hash}.png"));
                archive(&self.home, &hash, "png", &bytes)?;
                self.record_text(
                    format!("截图 {}", chrono::Local::now().format("%Y%m%d-%H%M%S")),
                    body,
                    false,
                    "截图",
                    meta,
                )?
            }
            Retry(job) => {
                let path: String = database(&self.home)?.query_row(
                    "SELECT path FROM capture_log WHERE id=? AND length(path)>0",
                    [job],
                    |r| r.get(0),
                )?;
                let mut batch = scan::Scan::default();
                batch.collect(&self.home, vec![path])?;
                self.scan = batch;
                "已重新读取原路径，请确认".into()
            }
            Undo(job) => {
                let db = database(&self.home)?;
                let (id,action)=db.query_row("SELECT e.id,e.published IS NOT NULL FROM capture_log l JOIN entries e ON l.entry=e.id WHERE l.id=? AND e.head=l.version AND e.review AND l.undo AND NOT (e.archived OR e.trashed) AND l.created>=unixepoch()-86400",[job],|r|Ok((r.get(0)?,r.get::<_,bool>(1)?))).context("该任务已变化或超出撤销期限")?;
                self.kb.handle(Note::Change {
                    id,
                    action: if action {
                        kb::Action::Reject
                    } else {
                        kb::Action::Trash
                    },
                })?;
                db.execute(
                    "UPDATE capture_log SET undo=0,done=0,state='已撤销' WHERE id=?",
                    [job],
                )?;
                "已撤销本次收录".into()
            }
            Reindex => format!("全文索引已重建，共 {} 篇", self.kb.pause_index(false)?),
            ClearHistory => {
                database(&self.home)?.execute("DELETE FROM capture_log", [])?;
                for item in &mut self.scan.files {
                    if item.job.take().is_some() {
                        item.card.status = "已处理".into();
                    }
                }
                "收录历史已清空，资料保留".into()
            }
        };
        self.cap_view(notice, switched, None)
    }
}
