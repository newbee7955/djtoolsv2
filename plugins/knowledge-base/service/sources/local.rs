//! Original file locations never become KB content. They are authenticated
//! Windows-vault metadata and must pass the same path policy on every use.
use super::*;
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read, os::windows::fs::MetadataExt};

const FILE_LIMIT: u64 = 100 << 20;
type Fingerprint = (u64, String);
#[derive(Serialize, Deserialize, Clone)]
struct Link {
    source: String,
    reference: String,
    path: PathBuf,
    digest: Fingerprint,
    #[serde(default)]
    archived: bool,
}
type Links = std::collections::BTreeMap<i64, Link>;
fn pathfile(root: &Path, db: &Connection) -> Result<PathBuf> {
    Ok(root.join(format!("source-paths-{}.dat", scope_id(db)?)))
}
fn pinned(path: &Path) -> Result<Vec<File>> {
    session::local_file(path.to_str().context("路径编码无效")?)?;
    session::pinned_local(path, true)
}
fn hash(f: &File) -> Result<Fingerprint> {
    let size = f.metadata()?.len();
    ensure!(size <= FILE_LIMIT, "原文件超过 100 MiB");
    let mut hasher = Sha256::new();
    let count = std::io::copy(&mut f.take(FILE_LIMIT + 1), &mut hasher)?;
    ensure!(count == size, "文件正在写入，请稍后重试");
    Ok((size, hex::encode(hasher.finalize())))
}
pub(super) fn fingerprint(path: &Path) -> Result<Fingerprint> {
    hash(pinned(path)?.last().context("文件不存在")?)
}
fn reference_fingerprint(path: &Path) -> Result<Fingerprint> {
    let hold = pinned(path)?;
    let f = hold.last().context("文件不存在")?;
    let meta = f.metadata()?;
    if meta.len() > FILE_LIMIT {
        Ok((
            meta.len(),
            format!(
                "metadata:{}:{}",
                meta.creation_time(),
                meta.last_write_time()
            ),
        ))
    } else {
        hash(f)
    }
}
fn absent(path: &Path) -> bool {
    if path.as_os_str().is_empty() {
        return true;
    }
    if session::local_file(&path.to_string_lossy()).is_err() {
        return false;
    }
    matches!(path.try_exists(), Ok(false))
}
fn valid_ext(p: &Path) -> bool {
    let ext = p
        .extension()
        .and_then(|x| x.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "markdown"
            | "json"
            | "jsonl"
            | "csv"
            | "tsv"
            | "pdf"
            | "xlsx"
            | "xls"
            | "xlsb"
            | "docx"
            | "pptx"
            | "html"
            | "htm"
            | "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "bmp"
            | "gif"
            | "rtf"
            | "odt"
            | "ods"
            | "odp"
            | "log"
    )
}
fn dir_pins(dir: &Path) -> Result<Vec<File>> {
    let marker = dir.join("source-scan");
    session::local_file(&marker.to_string_lossy())?;
    session::pinned_local(&marker, false)
}
pub(super) struct Matches {
    pub files: HashMap<Fingerprint, Vec<PathBuf>>,
    count: usize,
    cut: bool,
}
pub(super) fn scan(root: &Path, digests: &[Fingerprint]) -> Result<Matches> {
    let _pins = dir_pins(root)?;
    let targets = digests.iter().collect::<HashSet<_>>();
    let sizes = digests.iter().map(|i| i.0).collect::<HashSet<_>>();
    let mut entries = HashMap::<Fingerprint, Vec<PathBuf>>::new();
    let mut dirs = vec![root.to_owned()];
    let mut count = 0;
    while let Some(dir) = dirs.pop() {
        let Ok(_pins) = dir_pins(&dir) else { continue };
        if dir.join(".kb").exists() || dir.join(".doujiao2-library").exists() {
            continue;
        }
        let Ok(list) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in list.flatten() {
            count += 1;
            if count > 50000 {
                return Ok(Matches {
                    files: entries,
                    count: 50000,
                    cut: true,
                });
            }
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.starts_with('.')
                || matches!(
                    name.as_str(),
                    "node_modules" | "$recycle.bin" | "system volume information"
                )
            {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if m.file_attributes() & 0x400 != 0 {
                continue;
            }
            if m.is_dir() {
                dirs.push(e.path());
                continue;
            }
            if !m.is_file() || !sizes.contains(&m.len()) {
                continue;
            }
            if let Ok(hash) = fingerprint(&e.path()) {
                if targets.contains(&hash) {
                    entries.entry(hash).or_default().push(e.path());
                }
            }
        }
    }
    Ok(Matches {
        files: entries,
        count,
        cut: false,
    })
}
fn cloud(dir: &Path) -> bool {
    dir.ancestors().filter_map(|p| p.file_name()).any(|n| {
        let n = n.to_string_lossy().to_lowercase();
        [
            "onedrive",
            "dropbox",
            "icloud",
            "google drive",
            "百度网盘",
            "baidunetdisk",
            "坚果云",
            "我的坚果云",
            "nutstore",
            "syncthing",
            "owncloud",
            "nextcloud",
            "mega",
            "box sync",
        ]
        .iter()
        .any(|s| n.starts_with(s))
    })
}
fn open_external(value: &str, reveal: bool) -> Result<()> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        System::Com::*,
        UI::{Shell::*, WindowsAndMessaging::SW_SHOWNORMAL},
    };
    ensure!(!value.contains('\0'), "路径无效");
    let wide: Vec<u16> = value.encode_utf16().chain([0]).collect();
    // All paths are pinned until the shell accepts them. No command line
    // interpolation, and no shell use for untrusted file extensions.
    unsafe {
        ensure!(
            CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) >= 0,
            "无法初始化资源管理器"
        );
        let ok = if reveal {
            let item = ILCreateFromPathW(wide.as_ptr());
            let ok = !item.is_null() && SHOpenFolderAndSelectItems(item, 0, null(), 0) >= 0;
            CoTaskMemFree(item.cast());
            ok
        } else {
            let verb: Vec<u16> = "open".encode_utf16().chain([0]).collect();
            ShellExecuteW(
                null_mut(),
                verb.as_ptr(),
                wide.as_ptr(),
                null(),
                null(),
                SW_SHOWNORMAL,
            ) as isize
                > 32
        };
        CoUninitialize();
        ensure!(ok, "系统无法打开该来源，请检查关联应用");
    }
    Ok(())
}
fn origin(db: &Connection, id: i64, link: &Link) -> Result<Origin> {
    let (title,category,private)=db.query_row("SELECT r.title,r.category,e.private FROM entries e JOIN revisions r ON r.id=e.id AND r.version=e.head WHERE e.id=? AND e.source=? AND e.reference=? AND NOT e.trashed",
       params![id,link.source,link.reference],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,bool>(2)?))).context("资料已移除")?;
    let digest = if link.source == "本地引用" {
        reference_fingerprint(&link.path)
    } else {
        fingerprint(&link.path)
    };
    let status = match digest {
        Ok(data) if data == link.digest => "未变化",
        Ok(_) => "有更新",
        Err(_) if absent(&link.path) => "缺失",
        Err(_) => "无法读取",
    };
    Ok(Origin {
        id,
        title,
        private,
        category,
        archived: link.archived,
        bytes: link.digest.0,
        status: status.into(),
        path: link.path.to_string_lossy().into_owned(),
        reference: link.reference.clone(),
        ..Default::default()
    })
}
fn inventory_kind(i: &Origin) -> usize {
    match i.status.as_str() {
        "有更新" => 1,
        "缺失" | "无法读取" => 2,
        "未变化" => 3,
        _ => 4,
    }
}
pub(super) fn inventory_page(
    items: &[Origin],
    offset: usize,
    query: &str,
    filter: usize,
    v: &mut View,
) {
    let q = query.trim().to_lowercase();
    v.search = query.to_owned();
    v.filter = filter;
    v.local_offset = offset;
    let mut unlinked = 0usize;
    for item in items {
        if item.connector == 0 {
            unlinked += 1;
        }
        let k = inventory_kind(item);
        v.counts[0] += 1;
        v.counts[k] += 1;
        if k == 1 {
            v.updates.push(item.id);
        }
        if (filter != 0 && filter != k)
            || !q.is_empty()
                && ![&item.title, &item.path, &item.category]
                    .iter()
                    .any(|s| s.to_lowercase().contains(&q))
        {
            continue;
        }
        if v.local_total >= offset && v.local.len() < PAGE {
            v.local.push(item.clone());
        }
        v.local_total += 1;
    }
    v.local_unlinked_total = Some(unlinked);
}
pub(super) fn recovered(db: &Connection) -> Result<Vec<(i64, Fingerprint)>> {
    let mut stmt=db.prepare("SELECT h.entry,h.bytes,h.digest FROM source_hashes h JOIN entries e ON h.entry=e.id WHERE e.source IN ('本地文件','本地引用') AND NOT e.trashed")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}
fn recover_links(db: &Connection, links: &mut Links) -> Result<()> {
    // A copied library can match its files by hash. Absolute file locations
    // are never trusted from a portable SQLite file.
    let mut stmt=db.prepare("SELECT e.source,e.reference,h.archived FROM source_hashes h JOIN entries e ON h.entry=e.id WHERE h.entry=?")?;
    for (id, digest) in recovered(db)? {
        if let std::collections::btree_map::Entry::Vacant(e) = links.entry(id) {
            let (source, reference, archived) =
                stmt.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            e.insert(Link {
                source,
                reference,
                archived,
                digest,
                path: PathBuf::new(),
            });
        }
    }
    Ok(())
}
fn save_digest(db: &Connection, id: i64, link: &Link) -> Result<()> {
    db.execute(
        "INSERT OR REPLACE INTO source_hashes(entry,bytes,digest,archived) VALUES(?,?,?,?)",
        params![id, link.digest.0, link.digest.1, link.archived],
    )?;
    Ok(())
}
pub(crate) struct Remap {
    nonce: u64,
    created: Instant,
    home: PathBuf,
    items: Vec<Origin>,
    warning: bool,
    summary: String,
}
impl Remap {
    fn validate(&self, n: u64, home: &Path) -> Result<()> {
        ensure!(
            self.nonce == n && self.home == home && self.created.elapsed().as_secs() <= 900,
            "映射预览已失效，请重新扫描"
        );
        Ok(())
    }
    fn page(&self, offset: usize, v: &mut View) {
        v.local_total = self.items.len();
        v.local_unlinked_total = Some(self.items.len());
        v.local_offset = offset;
        v.remap = Some(self.nonce);
        v.local = self.items.iter().skip(offset).take(PAGE).cloned().collect();
        v.matched = self
            .items
            .iter()
            .filter(|r| !r.replacement.is_empty())
            .map(|i| i.id)
            .collect();
        v.notice = format!(
            "{} · 共缺失 {} 项，{} 项有同内容候选。{}",
            self.summary,
            self.items.len(),
            self.items
                .iter()
                .filter(|r| !r.replacement.is_empty())
                .count(),
            if self.warning {
                "该目录可能使用云同步，原文件移动或按需下载可能影响访问。"
            } else {
                ""
            }
        );
    }
}
impl Studio {
    fn local_page(
        &mut self,
        db: &Connection,
        links: &Links,
        offset: usize,
        v: &mut View,
    ) -> Result<()> {
        let mut items = Vec::with_capacity(links.len());
        for (&id, l) in links {
            match origin(db, id, l) {
                Ok(o) => items.push(o),
                Err(e) => items.push(Origin {
                    id,
                    title: format!("关联失效（条目 {id}）"),
                    category: sanitize_error(&e.to_string(), 60),
                    path: l.path.to_string_lossy().into_owned(),
                    reference: l.reference.clone(),
                    bytes: l.digest.0,
                    status: "无法读取".into(),
                    ..Default::default()
                }),
            }
        }
        let mut stmt=db.prepare("SELECT e.id,r.title,i.url,i.connector,i.external,r.category,e.private,i.missing
            FROM connector_items i JOIN entries e ON i.entry=e.id JOIN revisions r ON e.id=r.id AND e.head=r.version
            WHERE e.reference=i.external AND NOT e.trashed")?;
        let remote = stmt.query_map([], |r| {
            Ok(Origin {
                id: r.get(0)?,
                title: r.get(1)?,
                path: r.get(2)?,
                connector: r.get(3)?,
                reference: r.get(4)?,
                category: r.get(5)?,
                private: r.get(6)?,
                status: if r.get::<_, bool>(7)? {
                    "远程缺失"
                } else {
                    "远程同步"
                }
                .into(),
                ..Default::default()
            })
        })?;
        items.extend(remote.collect::<rusqlite::Result<Vec<_>>>()?);
        items.sort_by_key(inventory_kind);
        inventory_page(&items, offset, "", 0, v);
        self.source_pending = Some(Pending::Inventory(items));
        Ok(())
    }
    pub(crate) fn track_sources(&self, items: &[(String, String, PathBuf)]) -> Result<()> {
        if items.is_empty() {
            return Ok(());
        }
        let home = self.kb_path();
        let db = connection(&home)?;
        let file = pathfile(&self.root, &db)?;
        let mut links: Links = vault::load(&file)?;
        let prefs = crate::studio::capture::prefs(&self.root)?;
        for (source, reference, path) in items {
            let id=db.query_row("SELECT id FROM entries WHERE source_key=? AND NOT (modified OR archived OR trashed)",
              [format!("{source}\n{reference}").to_lowercase()],|r|r.get::<_,i64>(0)).optional()?;
            if let Some(id) = id {
                let digest = if source == "本地引用" {
                    reference_fingerprint(path)?
                } else {
                    fingerprint(path)?
                };
                links.insert(
                    id,
                    Link {
                        archived: source != "本地引用"
                            && prefs.archive
                            && digest.0 <= u64::from(prefs.limit_mb) << 20,
                        source: source.clone(),
                        reference: reference.clone(),
                        digest,
                        path: path.to_owned(),
                    },
                );
                save_digest(&db, id, &links[&id])?;
            }
        }
        vault::save(&file, &links)
    }
    fn resync_file(
        &mut self,
        db: &Connection,
        id: i64,
        link: &mut Link,
        approved: Option<&str>,
        ai_failed: &mut usize,
        vision_dropped: &mut usize,
    ) -> Result<bool> {
        use std::io::{Seek, SeekFrom};
        crate::progress::check()?;
        ensure!(
            link.source != "本地引用",
            "仅链接资料请从收录中心重新选择原件"
        );
        let mut pins = pinned(&link.path)?;
        let mut f = pins.pop().context("原文件不存在")?;
        let before = hash(&f)?;
        if before == link.digest {
            return Ok(false);
        }
        f.seek(SeekFrom::Start(0))?;
        let ext = link
            .path
            .extension()
            .and_then(|e| e.to_str())
            .context("原文件后缀无效")?
            .to_ascii_lowercase();
        ensure!(ext.len() <= 12, "文件类型不受支持");
        let card = self
            .kb
            .handle(kb::Op::Open { id })?
            .selected
            .context("资料已移除")?;
        ensure!(
            card.source == link.source && card.reference == link.reference,
            "来源关联已变更"
        );
        let preferences = crate::studio::capture::prefs(&self.root)?;
        let image = matches!(
            ext.as_str(),
            "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif"
        );
        let archived = link.archived && before.0 <= u64::from(preferences.limit_mb) << 20;
        let mut bytes = vec![];
        if image || archived {
            Read::by_ref(&mut f)
                .take(FILE_LIMIT + 1)
                .read_to_end(&mut bytes)?;
            ensure!(
                hex::encode(Sha256::digest(&bytes)) == before.1,
                "原文已变化，请重新扫描"
            );
            f.rewind()?;
        }
        let rule = policy(db, &card.category)?;
        let document = rule.recipe == Some(Recipe::Document);
        let mut segments = Vec::new();
        let body = if image {
            let text = crate::studio::capture::ocr_image(&bytes)?;
            if card.body.contains("## 图片说明（AI 生成，请复核）") {
                *vision_dropped += 1;
            }
            text
        } else {
            let kind = match ext.as_str() {
                "docx" | "xlsx" | "xls" | "ods" | "pptx" | "pdf" | "html" | "htm" | "json"
                | "jsonl" => ext.as_str(),
                _ => "txt",
            };
            if document {
                let raw = self
                    .library
                    .run("extract", "", &format!("k2:{kind}"), Some(f))?;
                let (text, parts) = crate::studio::capture::structured(&raw)?;
                segments = parts;
                text
            } else {
                let result = self.library.run("extract", "", kind, Some(f));
                if result.is_err() && matches!(kind, "json" | "jsonl") {
                    self.library
                        .run("extract", "", "txt", pinned(&link.path)?.pop())?
                } else {
                    result?
                }
            }
        };
        crate::progress::check()?;
        ensure!(
            policy(db, &card.category)? == rule,
            "处理策略已变化，请重新确认"
        );
        ensure!(fingerprint(&link.path)? == before, "原文已变化，需重新扫描");
        if archived {
            crate::studio::capture::archive(&self.kb_path(), &before.1, &ext, &bytes)?;
        }
        let mut tags = card.tags;
        if self.kb.generated(id, card.version)?
            && tags.len() < 32
            && !tags.iter().any(|t| t == "ai:pending")
        {
            tags.push("ai:pending".into());
        }
        let private = card.private
            || self.options.private_first
            || private_space(db, &card.category)?
            || dj_knowledge::sensitive(&body);
        let mut draft = kb::Draft {
            title: card.title,
            category: card.category,
            body,
            tags,
            reference: link.reference.clone(),
            private,
        };
        let raw_len = draft.body.len();
        if let Some(selection) =
            approved.filter(|_| preferences.ai && !private && (rule.rev == 0 || rule.ask_ai))
        {
            let blocked: bool = db.query_row(
                "SELECT modified OR private OR paused OR trashed OR archived OR head<>?2 FROM entries WHERE id=?1",
                [id, card.version],
                |r| r.get(0),
            )?;
            if !blocked {
                if jobs::classify(&self.root, self.prefs.proxy()?, &mut draft, selection).is_err() {
                    *ai_failed += 1;
                } else if draft.body.len() > raw_len {
                    draft.tags.retain(|t| t != "ai:pending");
                }
            }
        }
        crate::progress::check()?;
        ensure!(
            policy(db, &draft.category)? == rule,
            "处理策略已变化，请重新确认"
        );
        ensure!(fingerprint(&link.path)? == before, "原文已变化，需重新扫描");
        let mut meta = jobs::info(
            &draft.body,
            &Summary::default(),
            draft.body.len() - raw_len,
            document && image,
        );
        if !segments.is_empty() {
            for part in &mut segments {
                part.range.start += meta.raw_start;
                part.range.end += meta.raw_start;
            }
            meta.segments = segments;
        }
        let stats = self
            .kb
            .sync_with_info(&link.source, vec![(draft, meta)])?
            .sync
            .context("无法更新来源")?;
        ensure!(stats.skipped == 0, "已手工编辑或移除，未覆盖本地资料");
        link.digest = before;
        link.archived = archived;
        save_digest(db, id, link)?;
        Ok(stats.updated > 0)
    }
    pub(super) fn local_sources(
        &mut self,
        op: Op,
        db: &Connection,
        store: &Store,
        v: &mut View,
    ) -> Result<()> {
        let home = self.kb_path();
        let file = pathfile(&self.root, db)?;
        let mut links: Links = vault::load(&file)?;
        recover_links(db, &mut links)?;
        match op {
            Op::Scan(offset) => {
                self.source_pending = None;
                self.local_page(db, &links, offset, v)?;
                v.notice = format!("共跟踪 {} 项，已核对本地文件 SHA-256", v.local_total);
            }
            Op::Find(offset, query, filter) => {
                let Some(Pending::Inventory(items)) = &self.source_pending else {
                    bail!("请重新检查来源")
                };
                inventory_page(items, offset, &query, filter, v);
            }
            Op::Inspect(id) | Op::Open(id, _) => {
                let item = if let Some(link) = links.get(&id) {
                    if let Op::Open(_, reveal) = op {
                        let _handles = pinned(&link.path)?;
                        ensure!(reveal || valid_ext(&link.path), "此文件只能在文件夹中定位");
                        open_external(&link.path.to_string_lossy(), reveal)?;
                    }
                    origin(db, id, link)?
                } else {
                    let mut item=db.query_row("SELECT r.title,i.url,i.external,i.connector,i.missing FROM connector_items i JOIN entries e ON i.entry=e.id JOIN revisions r ON r.id=e.id AND r.version=e.head WHERE i.entry=? AND e.reference=i.external",
                        [id],|r|Ok(Origin{id,title:r.get(0)?,path:r.get(1)?,reference:r.get(2)?,connector:r.get(3)?,status:if r.get::<_,bool>(4)?{"缺失"}else{"远程来源"}.into(),..Default::default()})).optional()?.context("该资料没有关联的原文件或连接器")?;
                    let conn = store.get(item.connector)?;
                    let base = Url::parse(&conn.config.base)?;
                    let url = Url::parse(&item.path)?;
                    ensure!(
                        matches!(url.scheme(), "http" | "https")
                            && url.username().is_empty()
                            && url.password().is_none()
                            && url.origin() == base.origin(),
                        "站点与来源不一致"
                    );
                    if matches!(op, Op::Open(..)) {
                        open_external(&item.path, false)?;
                    }
                    item.path = url.to_string();
                    item
                };
                v.inspected = true;
                v.local_total = 1;
                v.local_unlinked_total = Some(usize::from(item.connector == 0));
                v.local.push(item);
            }
            Op::Resync(ids, approved) => {
                ensure!(
                    !ids.is_empty()
                        && ids.len() <= links.len()
                        && ids.iter().collect::<HashSet<_>>().len() == ids.len(),
                    "请选择待更新的原文件"
                );
                let mut success = 0usize;
                let mut ai_failed = 0;
                let mut vision_dropped = 0usize;
                let mut errors = vec![];
                for (idx, id) in ids.iter().enumerate() {
                    crate::progress::report(&format!(
                        "正在重新同步本地来源 {}/{}…",
                        idx + 1,
                        ids.len()
                    ));
                    let Some(link) = links.get_mut(id) else {
                        errors.push(format!("条目 {id}：来源已移除"));
                        continue;
                    };
                    match self.resync_file(
                        db,
                        *id,
                        link,
                        approved.as_deref(),
                        &mut ai_failed,
                        &mut vision_dropped,
                    ) {
                        Ok(changed) => success += usize::from(changed),
                        Err(e) => {
                            errors.push(format!("条目 {id}：{}", sanitize_error(&e.to_string(), 80)))
                        }
                    }
                }
                vault::save(&file, &links)?;
                self.local_page(db, &links, 0, v)?;
                v.changed = success > 0;
                let err_detail = if errors.is_empty() {
                    String::new()
                } else {
                    let shown = errors.iter().take(10).cloned().collect::<Vec<_>>().join("；");
                    if errors.len() > 10 {
                        format!("{shown}（另有 {} 项错误）", errors.len() - 10)
                    } else {
                        shown
                    }
                };
                let vision_note = if vision_dropped > 0 {
                    format!(" · {vision_dropped} 张图片的旧 AI 说明已失效，请重新生成")
                } else {
                    String::new()
                };
                v.notice = format!(
                    "更新待审 {success} 项，未变 {} 项，失败或跳过 {} 项，AI 失败 {ai_failed} 项{vision_note}。{err_detail}",
                    ids.len() - success - errors.len(),
                    errors.len(),
                );
            }
            Op::Forget(ids) => {
                ensure!(ids.len() <= kb::MAX_ITEMS, "每批最多解除 200 项");
                for id in ids {
                    links.remove(&id);
                    db.execute("DELETE FROM source_hashes WHERE entry=?", [id])?;
                }
                vault::save(&file, &links)?;
                self.local_page(db, &links, 0, v)?;
                v.notice = "已解除原文件关联，保留知识库资料和原文件".into();
            }
            Op::Remap(dir) => {
                let missing = links
                    .iter()
                    .filter(|(_, l)| absent(&l.path))
                    .collect::<Vec<_>>();
                ensure!(!missing.is_empty(), "当前没有缺失的原文件");
                let candidates = scan(
                    Path::new(&dir),
                    &missing
                        .iter()
                        .map(|(_, l)| l.digest.clone())
                        .collect::<Vec<_>>(),
                )?;
                let mut rows = vec![];
                let mut ambiguous = 0usize;
                for (&id, link) in missing {
                    let Ok(mut row) = origin(db, id, link) else {
                        continue;
                    };
                    if let Some(list) = candidates.files.get(&link.digest) {
                        let best = list
                            .iter()
                            .min_by_key(|p| {
                                (
                                    p.file_name() != link.path.file_name(),
                                    p.as_os_str().len(),
                                    *p,
                                )
                            })
                            .unwrap();
                        row.replacement = best.to_string_lossy().into_owned();
                        if list.len() > 1 {
                            ambiguous += 1;
                            row.status = format!("缺失（{} 个同内容候选，已选最接近路径）", list.len());
                        }
                    }
                    rows.push(row);
                }
                let p = Remap {
                    nonce: rand::random(),
                    created: Instant::now(),
                    home,
                    items: rows,
                    warning: cloud(Path::new(&dir)),
                    summary: format!(
                        "{} · 已扫描 {} 项{}{}",
                        dir,
                        candidates.count,
                        if ambiguous > 0 {
                            format!(" · {ambiguous} 项存在多个同内容候选")
                        } else {
                            String::new()
                        },
                        if candidates.cut {
                            "，已达上限，结果可能不完整"
                        } else {
                            ""
                        }
                    ),
                };
                p.page(0, v);
                self.source_pending = Some(Pending::Local(p));
            }
            Op::RemapPage(n, offset) => {
                let Some(Pending::Local(p)) = &self.source_pending else {
                    bail!("请重新扫描")
                };
                p.validate(n, &home)?;
                p.page(offset, v);
            }
            Op::ApplyRemap(n, ids) => {
                let Some(Pending::Local(p)) = self.source_pending.take() else {
                    bail!("请重新扫描")
                };
                p.validate(n, &home)?;
                let ids = ids.into_iter().collect::<HashSet<_>>();
                let mut count = 0;
                for row in p
                    .items
                    .iter()
                    .filter(|r| ids.contains(&r.id) && !r.replacement.is_empty())
                {
                    let link = links.get_mut(&row.id).context("原关联已移除")?;
                    let new = Path::new(&row.replacement);
                    ensure!(
                        link.path == Path::new(&row.path)
                            && absent(&link.path)
                            && link.digest == fingerprint(new)?,
                        "原位置或目标内容发生变化，未修改任何关联"
                    );
                    link.path = new.to_owned();
                    count += 1;
                }
                ensure!(count > 0 && count == ids.len(), "请勾选已匹配项目");
                vault::save(&file, &links)?;
                v.notice = format!("已修复 {count} 项来源路径，未移动文件");
                self.local_page(db, &links, 0, v)?;
            }
            _ => bail!("未知来源请求"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    #[test]
    fn inventory_page_reports_total_unlinked_across_pages_and_filters() {
        let mut items: Vec<Origin> = (0..45)
            .map(|i| Origin {
                id: i,
                title: format!("remote-{i}"),
                connector: 42,
                status: "远程同步".into(),
                ..Default::default()
            })
            .collect();
        for i in 45..48 {
            items.push(Origin {
                id: i,
                title: format!("local-{i}"),
                connector: 0,
                status: "未变化".into(),
                ..Default::default()
            });
        }
        let mut v = View::default();
        inventory_page(&items, 0, "remote", 0, &mut v);
        // Page 1 filtered to "remote" contains zero local items, yet the real unlinked total is 3.
        assert!(v.local.iter().all(|i| i.connector != 0));
        assert_eq!(v.local_unlinked_total, Some(3));
        assert!(v.has_local_unlinked());
    }
}
