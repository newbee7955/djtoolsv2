use super::*;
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

fn normalize(mut d: Draft) -> Result<Draft> {
    ensure!(
        d.body.len() <= MAX_BODY_BYTES && !d.body.contains('\0'),
        "正文须为 2 MiB 以内的文本"
    );
    ensure!(!d.body.trim().is_empty(), "正文不能为空");
    d.body = d.body.replace("\r\n", "\n");
    d.title = label(&d.title, 512)?;
    if d.title.is_empty() {
        d.title = short(d.body.trim().lines().next().unwrap_or_default(), 48).replace('\t', " ");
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

fn fingerprint(d: &Draft) -> Vec<u8> {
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

fn revision(db: &Connection, id: i64, d: &Draft, event: &str) -> Result<()> {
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
    record(db, id, event)?;
    if d.private || secret {
        chat::revoke(db, id)?;
    }
    Ok(())
}

fn duplicate(db: &Connection, d: &Draft) -> Result<Option<i64>> {
    Ok(db.query_row("SELECT e.id FROM entries e JOIN revisions r ON e.id=r.id AND e.head=r.version WHERE r.digest=? LIMIT 1",
        [fingerprint(d)],|r|r.get(0)).optional()?)
}

fn insert(db: &Connection, d: &Draft, source: &str, key: Option<&str>) -> Result<i64> {
    let id = new_id(db)?;
    db.execute(
        "INSERT INTO entries(id,source,reference,source_key,source_hash,private) VALUES(?,?,?,?,?,?)",
        params![id,source,d.reference,key,source_hash(d)?,d.private],
    )?;
    revision(db, id, d, "收录待审")?;
    Ok(id)
}

pub fn capture(db: &Connection, d: Draft) -> Result<View> {
    let d = normalize(d)?;
    if let Some(id) = duplicate(db, &d)? {
        let mut v = store::detail(db, id, None)?;
        v.notice = "相同正文已存在，已打开原资料".into();
        return Ok(v);
    }
    let id = insert(db, &d, "手动收录", None)?;
    store::detail(db, id, None)
}

pub fn sync(db: &Connection, source: &str, items: Vec<Draft>) -> Result<View> {
    let source = label(source, 256)?;
    ensure!(!source.is_empty(), "请指定来源名称");
    ensure!(
        (1..=MAX_ITEMS).contains(&items.len())
            && items.iter().map(|d| d.body.len()).sum::<usize>() <= MAX_BATCH_BYTES,
        "请每次选择 1 至 200 项，正文总量不超过 3 MiB"
    );
    let mut stats = SyncStats::default();
    let mut seen = HashSet::new();
    for d in items {
        let mut d = normalize(d)?;
        ensure!(!d.reference.is_empty(), "每个来源项目都需要相对引用");
        let key = format!("{source}\n{}", d.reference).to_lowercase();
        ensure!(seen.insert(key.clone()), "同一批次包含重复引用");
        let existing=db.query_row(
            "SELECT id,source_hash,modified OR trashed OR archived FROM entries WHERE source_key=?",
            [&key],
            |r| Ok((r.get::<_,i64>(0)?,r.get::<_,Vec<u8>>(1)?,r.get::<_,bool>(2)?)),
        ).optional()?;
        if let Some((id, hash, blocked)) = existing {
            let incoming = source_hash(&d)?;
            let mut preserve = false;
            if blocked && source == "本地文件" {
                let old = store::owner(db, id, None)?;
                // Only an append-only notes section may survive an automatic
                // refresh. Reconstruct and verify the complete original input.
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
                stats.skipped += 1;
                continue;
            }
            if hash == incoming {
                stats.unchanged += 1;
                continue;
            }
            revision(db, id, &d, "来源更新待审")?;
            db.execute(
                "UPDATE entries SET source_hash=?2 WHERE id=?1",
                params![id, incoming],
            )?;
            stats.updated += 1;
        } else if duplicate(db, &d)?.is_some() {
            stats.skipped += 1;
        } else {
            insert(db, &d, &source, Some(&key))?;
            stats.added += 1;
        }
    }
    let mut view = store::list(db, Filter::All, "", 0)?;
    view.notice = format!(
        "新增 {}，更新待审 {}，未变 {}，跳过重复、人工修改或已移除项 {}",
        stats.added, stats.updated, stats.unchanged, stats.skipped
    );
    view.sync = Some(stats);
    Ok(view)
}

pub fn edit(db: &Connection, id: i64, d: Draft) -> Result<View> {
    let mut d = normalize(d)?;
    let current = store::owner(db, id, None)?;
    ensure!(!current.archived && !current.trashed, "请先恢复资料");
    d.private |= current.private;
    revision(db, id, &d, "编辑待审")?;
    db.execute("UPDATE entries SET modified=1 WHERE id=?", [id])?;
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
    record(db, id, label)?;
    chat::revoke(db, id)?;
    let mut v = store::detail(db, id, None)?;
    v.notice = label.into();
    Ok(v)
}
