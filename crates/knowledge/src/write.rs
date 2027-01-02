use super::*;
use anyhow::Context;
use rusqlite::{params, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub use dj_knowledge_model::sensitive;
fn label(s: &str, max: usize) -> Result<String> {
    let s = s.trim();
    ensure!(
        s.len() <= max && !s.chars().any(char::is_control),
        "标题、标签或来源过长或含有控制字符"
    );
    Ok(s.into())
}

fn auto_title(body: &str) -> String {
    let mut lines = body.lines().peekable();
    // Skip leading YAML frontmatter (`--- ... ---`).
    if lines.peek().is_some_and(|l| l.trim() == "---") {
        let saved = lines.clone();
        lines.next();
        let mut closed = false;
        for line in lines.by_ref() {
            if line.trim() == "---" {
                closed = true;
                break;
            }
        }
        if !closed {
            lines = saved;
        }
    }
    let candidate = lines
        .map(str::trim)
        .find(|line| {
            !line.is_empty()
                && !line.starts_with('>')
                && *line != "---"
                && !line.starts_with("<!--")
        })
        .map(|line| line.trim_start_matches('#').trim())
        .filter(|line| !line.is_empty())
        .unwrap_or_else(|| body.trim().lines().next().unwrap_or_default());
    short(candidate, 48).replace('\t', " ")
}

fn normalize(mut d: Draft) -> Result<Draft> {
    ensure!(
        d.body.len() <= MAX_BODY_BYTES && !d.body.contains('\0'),
        "正文须为 2 MiB 以内的文本"
    );
    ensure!(!d.body.trim().is_empty(), "正文不能为空");
    d.body = d.body.replace("\r\n", "\n");
    d.title = label(&d.title, 512)?;
    if d.title.is_empty() {
        d.title = auto_title(&d.body);
    }
    d.category = label(&d.category, 128)?;
    if d.category.is_empty() {
        d.category = "未分类".into()
    }
    ensure!(d.tags.len() <= 32, "每篇资料最多 32 个标签");
    let mut tags = Vec::new();
    for raw in &d.tags {
        let t = label(raw, 96)?;
        if !t.is_empty() && !tags.contains(&t) {
            tags.push(t);
        }
    }
    d.tags = tags;
    d.reference = label(&d.reference, 1024)?.replace('\\', "/");
    if !d.reference.is_empty() {
        ensure!(
            !d.reference.contains(':')
                && d.reference
                    .split('/')
                    .all(|s| !s.is_empty() && s != "." && s != ".."),
            "必须使用来源内的相对引用"
        );
    }
    Ok(d)
}

fn record(db: &Connection, id: i64, label: &str) -> Result<()> {
    db.execute("UPDATE entries SET updated_at=unixepoch() WHERE id=?", [id])?;
    db.execute(
        "INSERT INTO events(id,version,label) SELECT id,head,?2 FROM entries WHERE id=?1",
        params![id, label],
    )?;
    Ok(())
}

/// Strip volatile leading YAML frontmatter and sync-metadata blockquote headers
/// for cross-source deduplication without altering stored revision bodies.
fn normalized_dedup_body(body: &str) -> &str {
    let mut rest = body.trim_start();
    if let Some(after_open) = rest.strip_prefix("---\n") {
        if let Some(end) = after_open.find("\n---") {
            let tail = &after_open[end + 4..];
            let tail = tail.strip_prefix('\n').unwrap_or(tail);
            if !tail.trim().is_empty() {
                rest = tail.trim_start();
            }
        }
    }
    // Strip leading sync-metadata blockquotes (e.g. `> 空间：...`, `> 更新时间：...`)
    // only when followed by non-empty body text.
    let mut cursor = rest;
    let mut stripped_meta = false;
    while let Some(line_end) = cursor.find('\n') {
        let line = cursor[..line_end].trim();
        let is_meta_quote = line.starts_with('>') && {
            let inner = line.trim_start_matches('>').trim();
            ["空间", "来源", "更新时间", "创建时间", "同步时间", "状态", "类型", "工单", "负责人", "报告人", "作者", "链接", "URL"]
                .iter()
                .any(|k| {
                    inner
                        .strip_prefix(k)
                        .is_some_and(|t| t.trim_start().starts_with([':', '：']))
                })
        };
        if is_meta_quote || (stripped_meta && line.is_empty()) {
            stripped_meta = true;
            cursor = &cursor[line_end + 1..];
        } else {
            break;
        }
    }
    if stripped_meta && !cursor.trim().is_empty() {
        cursor.trim()
    } else {
        rest.trim()
    }
}

fn fingerprint(d: &Draft) -> Vec<u8> {
    Sha256::digest(normalized_dedup_body(&d.body).as_bytes()).to_vec()
}

fn legacy_fingerprint(d: &Draft) -> Vec<u8> {
    Sha256::digest(d.body.trim().as_bytes()).to_vec()
}

// Reference identity is normalized separately. A change to a title, label or
// privacy classification must trigger review even when the body is identical.
fn source_hash(d: &Draft) -> Result<Vec<u8>> {
    Ok(Sha256::digest(serde_json::to_vec(&(
        &d.title,
        &d.body,
        &d.category,
        &d.tags,
        d.private,
    ))?)
    .to_vec())
}

fn revision(db: &Connection, id: i64, d: &Draft, event: &str, info: &RevisionInfo) -> Result<()> {
    let version: i64 = db.query_row(
        "SELECT coalesce(max(version),0)+1 FROM revisions WHERE id=?",
        [id],
        |r| r.get(0),
    )?;
    let secret = [&d.title, &d.body, &d.category]
        .iter()
        .any(|s| sensitive(s))
        || d.tags.iter().any(|t| sensitive(t));
    db.execute("INSERT INTO revisions(id,version,title,body,category,tags,digest,sensitive) VALUES(?,?,?,?,?,?,?,?)",
        params![id,version,d.title,d.body,d.category,d.tags.join("\n"),fingerprint(d),secret])?;
    db.execute(
        "UPDATE entries SET head=?2,review=1,private=private OR ?3,
            paused=paused OR (?3 AND published IS NOT NULL) WHERE id=?1",
        params![id, version, d.private || secret],
    )?;
    info.save(db, id, version, &d.body)?;
    record(db, id, event)?;
    if d.private || secret {
        chat::revoke(db, id)?;
    }
    Ok(())
}

fn duplicate(db: &Connection, d: &Draft) -> Result<Option<i64>> {
    // Exclude trashed, archived, and private entries so re-capturing or syncing
    // never traps behind a deleted item or silently opens a private record.
    Ok(db
        .query_row(
            "SELECT e.id FROM entries e JOIN revisions r ON e.id=r.id AND e.head=r.version
             WHERE r.digest IN (?1,?2) AND NOT (e.trashed OR e.archived OR e.private) LIMIT 1",
            params![fingerprint(d), legacy_fingerprint(d)],
            |r| r.get(0),
        )
        .optional()?)
}

fn insert(
    db: &Connection,
    d: &Draft,
    source: &str,
    key: Option<&str>,
    info: &RevisionInfo,
) -> Result<i64> {
    let id = new_id(db)?;
    db.execute(
        "INSERT INTO entries(id,source,reference,source_key,source_hash,private) VALUES(?,?,?,?,?,?)",
        params![id,source,d.reference,key,source_hash(d)?,d.private],
    )?;
    revision(db, id, d, "收录待审", info)?;
    Ok(id)
}

pub fn capture(db: &Connection, d: Draft) -> Result<View> {
    capture_info(db, d, RevisionInfo::default())
}
fn capture_info(db: &Connection, d: Draft, info: RevisionInfo) -> Result<View> {
    let d = normalize(d)?;
    if let Some(id) = duplicate(db, &d)? {
        let mut v = store::detail(db, id, None)?;
        v.notice = "相同正文已存在，已打开原资料".into();
        return Ok(v);
    }
    let id = insert(db, &d, "手动收录", None, &info)?;
    store::detail(db, id, None)
}

pub fn sync(db: &Connection, source: &str, items: Vec<Draft>) -> Result<View> {
    sync_info(
        db,
        source,
        items
            .into_iter()
            .map(|d| (d, RevisionInfo::default()))
            .collect(),
    )
}
fn sync_info(db: &Connection, source: &str, items: Vec<(Draft, RevisionInfo)>) -> Result<View> {
    let source = label(source, 256)?;
    ensure!(!source.is_empty(), "请指定来源名称");
    ensure!(
        (1..=MAX_ITEMS).contains(&items.len())
            && items.iter().map(|(d, _)| d.body.len()).sum::<usize>() <= MAX_BATCH_BYTES,
        "请每次选择 1 至 200 项，正文总量不超过 3 MiB"
    );
    let mut stats = SyncStats::default();
    let mut seen = HashSet::new();
    for (d, mut info) in items {
        let mut d = normalize(d)?;
        if source == "本地引用" {
            info.source_kind = "link".into();
            info.raw_start = 0;
        }
        if issue::jira(&source) && info.issue_key.is_none() {
            info.issue_key = issue::legacy(&d.title, &d.category)
        }
        ensure!(!d.reference.is_empty(), "每个来源项目都需要相对引用");
        let key = format!("{source}\n{}", d.reference).to_lowercase();
        ensure!(seen.insert(key.clone()), "同一批次包含重复引用");
        let existing = db
            .query_row(
                "SELECT id,source_hash,modified,trashed,archived FROM entries WHERE source_key=?",
                [&key],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, bool>(4)?,
                    ))
                },
            )
            .optional()?;
        if let Some((id, hash, modified, trashed, archived)) = existing {
            let blocked = modified || trashed || archived;
            let incoming = source_hash(&d)?;
            let mut preserve = false;
            if blocked && modified && !trashed && !archived {
                let old = store::owner(db, id, None)?;
                // Only an append-only notes section may survive an automatic
                // refresh across any source. Reconstruct and verify the complete original input.
                if !old.trashed
                    && !old.archived
                    && !old.paused
                    && old.title == d.title
                    && old.category == d.category
                    && old.tags == d.tags
                    && old.private == d.private
                {
                    if let Some((head, notes)) = old.body.split_once("\n\n## 人工补充\n") {
                        let mut base = d.clone();
                        base.body = head.to_owned();
                        if source_hash(&base)? == hash && !d.body.contains("\n\n## 人工补充\n")
                        {
                            d.body.push_str("\n\n## 人工补充\n");
                            d.body.push_str(notes);
                            d = normalize(d)?;
                            preserve = true;
                        }
                    }
                }
            }
            if blocked && !preserve {
                // Keep manual changes without ignoring an explicit privacy escalation.
                if d.private {
                    db.execute(
                        "UPDATE entries SET private=1,paused=published IS NOT NULL WHERE id=?",
                        [id],
                    )?;
                    chat::revoke(db, id)?;
                }
                if trashed {
                    stats.skipped_trashed += 1;
                } else if archived {
                    stats.skipped_archived += 1;
                } else {
                    stats.skipped_modified += 1;
                }
                stats.skipped += 1;
                continue;
            }
            if hash == incoming {
                stats.unchanged += 1;
                continue;
            }
            revision(db, id, &d, "来源更新待审", &info)?;
            db.execute(
                "UPDATE entries SET source_hash=?2 WHERE id=?1",
                params![id, incoming],
            )?;
            stats.updated += 1;
        } else if duplicate(db, &d)?.is_some() {
            stats.skipped_duplicate += 1;
            stats.skipped += 1;
        } else {
            insert(db, &d, &source, Some(&key), &info)?;
            stats.added += 1;
        }
    }
    let mut view = store::list(db, Filter::All, "", 0)?;
    let mut reasons = Vec::new();
    if stats.skipped_duplicate > 0 {
        reasons.push(format!("重复 {}", stats.skipped_duplicate));
    }
    if stats.skipped_modified > 0 {
        reasons.push(format!("人工修改 {}", stats.skipped_modified));
    }
    if stats.skipped_archived > 0 {
        reasons.push(format!("已归档 {}", stats.skipped_archived));
    }
    if stats.skipped_trashed > 0 {
        reasons.push(format!("回收站 {}", stats.skipped_trashed));
    }
    view.notice = if reasons.is_empty() {
        format!(
            "新增 {}，更新待审 {}，未变 {}，跳过 {}",
            stats.added, stats.updated, stats.unchanged, stats.skipped
        )
    } else {
        format!(
            "新增 {}，更新待审 {}，未变 {}，跳过 {}（{}）",
            stats.added,
            stats.updated,
            stats.unchanged,
            stats.skipped,
            reasons.join(" / ")
        )
    };
    view.sync = Some(stats);
    Ok(view)
}

pub(super) enum EditKind {
    Owner,
    Metadata,
    Classify(usize),
    Restore(i64),
    Append,
}

// Only a deliberate owner edit can recover an exact surviving portion of a
// legacy import. Metadata edits and restores may have copied the same body
// without the old classifier's prefix. Never infer that prefix from a heading.
fn confirmed_legacy_body(db: &Connection, base: &Card, edited: &str) -> Result<bool> {
    if edited.contains("## 图片说明（AI 生成，请复核）") {
        return Ok(false);
    }
    let offset = if db.table_exists(None, "record_generated")? {
        db.query_row(
            "SELECT g.prefix FROM record_generated g JOIN revisions r USING(id,version)
             WHERE g.id=?1 AND g.version<=?2 AND r.body=?3 ORDER BY g.version DESC LIMIT 1",
            params![base.id, base.version, base.body],
            |r| r.get::<_, usize>(0),
        )
        .optional()?
    } else {
        None
    };
    let Some(previous) = base.body.get(offset.unwrap_or(0)..) else {
        return Ok(false);
    };
    if base.source == "本地文件" {
        if let Some((ocr, _)) = previous.split_once("\n\n## 图片说明（AI 生成，请复核）\n")
        {
            return Ok(!ocr.trim().is_empty() && ocr.trim() == edited.trim());
        }
    }
    // Removing the heading alone still leaves the generated paragraph.
    Ok(previous
        .trim_start()
        .strip_prefix("## AI 摘要\n")
        .and_then(|body| body.strip_suffix(edited))
        .is_some_and(|removed| removed.ends_with("\n\n") && !removed.trim().is_empty()))
}

/// Only a direct owner edit may confirm replacement of an unmarked legacy
/// prefix. Metadata operations and restores must not implicitly confirm it.
pub fn owner_edit(db: &Connection, id: i64, d: Draft) -> Result<View> {
    revise(db, id, d, EditKind::Owner)
}
pub(super) fn revise(db: &Connection, id: i64, d: Draft, kind: EditKind) -> Result<View> {
    let mut d = normalize(d)?;
    let current = store::owner(db, id, None)?;
    ensure!(!current.archived && !current.trashed, "请先恢复资料");
    d.private |= current.private;
    let base = match kind {
        EditKind::Restore(v) => store::owner(db, id, Some(v))?,
        _ => current,
    };
    let mut info = RevisionInfo::for_edit(db, &base)?;
    match kind {
        EditKind::Metadata | EditKind::Restore(_) => {
            ensure!(base.body == d.body, "资料原文已变化");
        }
        EditKind::Classify(offset) => {
            let old = evidence::raw_start(db, &base)?.context("无法核对归类原文")?;
            ensure!(
                offset > 0 && d.body.get(offset..) == base.body.get(old..),
                "归类原文已变化"
            );
            ensure!(
                info.segments
                    .iter()
                    .all(|s| base.body.get(s.range.clone()).is_some()),
                "原分段已失效"
            );
            // The old template may be replaced by a different length prefix.
            // Only carry coordinates still inside the verified raw suffix.
            info.segments.retain_mut(|s| {
                if s.range.end <= old {
                    return false;
                }
                s.range = offset + s.range.start.saturating_sub(old)..offset + (s.range.end - old);
                true
            });
            info.source_kind = "mixed".into();
            info.raw_start = offset;
        }
        EditKind::Append => {
            ensure!(
                d.body.starts_with(&base.body) && evidence::raw_start(db, &base)?.is_some(),
                "合并目标缺少可核对的原文"
            );
            if !info.segments.is_empty() {
                let start = base.body.len();
                info.segments.extend(segments::blocks(
                    &d.body,
                    vec![segments::Segment {
                        range: start..d.body.len(),
                        label: "合并更新".into(),
                    }],
                ));
            }
        }
        EditKind::Owner if base.body != d.body => {
            info.segments.clear();
            if info.source_kind != "original" {
                let original = base.source != "本地引用"
                    && !d.body.trim_start().starts_with("## AI 摘要")
                    && match info.source_kind.as_str() {
                        "mixed" => base.body.get(info.raw_start..) == Some(d.body.as_str()),
                        "unknown" | "generated" => confirmed_legacy_body(db, &base, &d.body)?,
                        _ => false,
                    };
                info.source_kind = if original { "original" } else { "unknown" }.into();
                info.raw_start = 0;
            }
        }
        EditKind::Owner => (),
    }
    revision(db, id, &d, "编辑待审", &info)?;
    // The fallback reader in older versions understands this marker. Never
    // copy a stale offset over the authoritative source kind of the new version.
    if info.source_kind == "mixed" && db.table_exists(None, "record_generated")? {
        db.execute(
            "INSERT INTO record_generated SELECT id,head,?2 FROM entries WHERE id=?1",
            params![id, info.raw_start],
        )?;
    }
    if !matches!(kind, EditKind::Metadata | EditKind::Classify(_)) {
        db.execute("UPDATE entries SET modified=1 WHERE id=?", [id])?;
    }
    store::detail(db, id, None)
}

pub fn change(db: &Connection, id: i64, action: Action) -> Result<View> {
    use Action::*;
    let mut c = store::owner(db, id, None)?;
    ensure!(
        !(c.trashed || c.archived) || matches!(action, Restore | Trash),
        "请先恢复资料"
    );
    let label = match action {
        Submit => {
            ensure!(
                c.published != Some(c.version) && !c.review,
                "没有可提交的草稿"
            );
            c.review = true;
            "提交审核"
        }
        Withdraw => {
            ensure!(c.review, "当前版本未在审核");
            c.review = false;
            "撤回草稿"
        }
        Reject => {
            ensure!(c.review, "当前版本未在审核");
            c.review = false;
            c.version = c.published.unwrap_or(c.version);
            "驳回修订"
        }
        Publish => {
            ensure!(c.review && !c.private, "仅可发布非私密的待审版本");
            search::index(db, &c)?;
            c.published = Some(c.version);
            c.review = false;
            "审核发布"
        }
        Pause => {
            ensure!(c.published.is_some(), "尚未发布");
            c.paused = true;
            "暂停使用"
        }
        Resume => {
            ensure!(c.published.is_some() && !c.private, "没有可恢复的发布版");
            c.paused = false;
            "恢复使用"
        }
        Private(value) => {
            if !value {
                let secret: bool = db.query_row(
                    "SELECT sensitive FROM revisions WHERE id=? AND version=?",
                    params![id, c.version],
                    |r| r.get(0),
                )?;
                ensure!(!secret, "请先移除敏感信息");
            } else {
                c.paused |= c.published.is_some();
            }
            c.private = value;
            if value {
                "设为私密"
            } else {
                "取消私密"
            }
        }
        Favorite(value) => {
            c.favorite = value;
            if value {
                "收藏"
            } else {
                "取消收藏"
            }
        }
        Archive => {
            c.archived = true;
            c.paused |= c.published.is_some();
            "归档"
        }
        Trash => {
            c.trashed = true;
            c.archived = false;
            c.paused |= c.published.is_some();
            "移入回收站"
        }
        Restore => {
            ensure!(c.trashed || c.archived, "资料未移除");
            c.trashed = false;
            c.archived = false;
            "恢复资料"
        }
    };
    db.execute("UPDATE entries SET head=?,published=?,review=?,private=?,favorite=?,paused=?,archived=?,trashed=? WHERE id=?",
        params![c.version,c.published,c.review,c.private,c.favorite,c.paused,c.archived,c.trashed,id])?;
    if c.private || c.paused || c.archived || c.trashed {
        db.execute("DELETE FROM chunks WHERE entry=?", [id])?;
        db.execute("DELETE FROM kb_chunks WHERE id=?", [id])?;
    } else if matches!(action, Resume) && c.published == Some(c.version) {
        search::index(db, &c)?;
    }
    record(db, id, label)?;
    chat::revoke(db, id)?;
    let mut v = store::detail(db, id, None)?;
    v.notice = label.into();
    Ok(v)
}

/// Trusted ingestion metadata. All offsets refer to the normalized revision.
#[derive(Debug, Clone)]
pub struct RevisionInfo {
    pub issue_key: Option<String>,
    pub raw_start: usize,
    pub source_kind: String,
    pub segments: Vec<segments::Segment>,
}
impl Default for RevisionInfo {
    fn default() -> Self {
        Self {
            issue_key: None,
            raw_start: 0,
            source_kind: "original".into(),
            segments: vec![],
        }
    }
}
impl RevisionInfo {
    fn for_edit(db: &Connection, c: &Card) -> Result<Self> {
        let mut info=db.query_row("SELECT issue_key,raw_start,source_kind FROM kb_revision_info WHERE id=? AND version=?",[c.id,c.version],|r|Ok(Self{issue_key:r.get(0)?,raw_start:r.get(1)?,source_kind:r.get(2)?,segments:vec![]})).optional()?.unwrap_or_default();
        if info.issue_key.is_none() && issue::jira(&c.source) {
            info.issue_key = issue::legacy(&c.title, &c.category);
        }
        if info.source_kind == "original" {
            match evidence::raw_start(db, c)? {
                None => info.source_kind = "unknown".into(),
                Some(0) => (),
                Some(n) => {
                    info.raw_start = n;
                    info.source_kind = "mixed".into();
                }
            }
        }
        info.segments = search::stored_segments(db, c)?;
        Ok(info)
    }
    fn save(&self, db: &Connection, id: i64, v: i64, body: &str) -> Result<()> {
        ensure!(
            body.is_char_boundary(self.raw_start)
                && (self.source_kind == "mixed") == (self.raw_start > 0),
            "原文位置无效"
        );
        let issue = self.issue_key.as_deref().map(str::to_ascii_uppercase);
        if let Some(key) = &issue {
            ensure!(issue::valid(key), "工单号无效");
        }
        db.execute("INSERT INTO kb_revision_info(id,version,issue_key,raw_start,source_kind) VALUES(?,?,?,?,?)",params![id,v,issue,self.raw_start,self.source_kind])?;
        let mut stmt=db.prepare("INSERT INTO kb_segments(id,version,rule_rev,ordinal,lo,hi,label) VALUES(?,?,1,?,?,?,?)")?;
        for (i, s) in self.segments.iter().enumerate() {
            ensure!(
                !s.range.is_empty() && body.get(s.range.clone()).is_some(),
                "分段位置无效"
            );
            stmt.execute(params![
                id,
                v,
                i,
                s.range.start,
                s.range.end,
                short(&s.label, 80)
            ])?;
        }
        Ok(())
    }
}
impl Knowledge {
    /// Ingest one item and its controller-owned receipt in one commit. The
    /// callback only writes local metadata. Run optional model work afterwards.
    pub fn ingest_with_receipt<T>(
        &mut self,
        source: Option<&str>,
        draft: Draft,
        info: RevisionInfo,
        receipt: impl FnOnce(&Connection, View) -> Result<T>,
    ) -> Result<T> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let view = match source {
            Some(source) => sync_info(&tx, source, vec![(draft, info)])?,
            None => capture_info(&tx, draft, info)?,
        };
        checked(&view)?;
        let result = receipt(&tx, view)?;
        tx.commit()?;
        Ok(result)
    }

    pub fn sync_with_info(
        &mut self,
        source: &str,
        items: Vec<(Draft, RevisionInfo)>,
    ) -> Result<View> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let v = sync_info(&tx, source, items)?;
        checked(&v)?;
        tx.commit()?;
        Ok(v)
    }
    pub fn capture_with_info(&mut self, draft: Draft, info: RevisionInfo) -> Result<View> {
        self.ingest_with_receipt(None, draft, info, |_, view| Ok(view))
    }
}
