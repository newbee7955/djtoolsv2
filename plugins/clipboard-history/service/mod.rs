//! Only our authenticated controller accesses the history. Text and PNG blobs
//! live in separately protected files, so a list page doesn't load every image.
use crate::vault;
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::clips::{Item, Op, View};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
#[path = "../../runtime-service/src/image_copy.rs"]
mod image_copy;
mod windows;

#[derive(Serialize, Deserialize, Clone)]
struct Entry {
    item: Item,
    hash: String,
}
#[derive(Serialize, Deserialize)]
struct Index {
    enabled: bool,
    paused_until: i64,
    days: u32,
    limit: usize,
    excluded: Vec<String>,
    records: Vec<Entry>,
}
impl Default for Index {
    fn default() -> Self {
        Self {
            enabled: false,
            paused_until: 0,
            days: 7,
            limit: 300,
            excluded: Vec::new(),
            records: Vec::new(),
        }
    }
}
fn now() -> i64 {
    chrono::Utc::now().timestamp()
}
fn dir(root: &Path) -> PathBuf {
    root.join("clipboard-history")
}
fn blob(root: &Path, id: u64) -> PathBuf {
    dir(root).join(format!("{id:016x}.dat"))
}
fn load(root: &Path) -> Result<Index> {
    vault::load(&dir(root).join("index.dat"))
}
fn recordable(s: &Index, t: i64) -> bool {
    s.enabled && s.paused_until <= t
}
fn key(name: &str) -> String {
    name.rsplit(['\\', '/'])
        .next()
        .unwrap_or_default()
        .trim()
        .to_lowercase()
        .trim_end_matches(".exe")
        .to_string()
}
fn permitted(idx: &Index, owner: &str, foreground: &str) -> bool {
    idx.excluded.is_empty()
        || (!foreground.is_empty()
            && !idx
                .excluded
                .iter()
                .any(|k| k == &key(owner) || k == &key(foreground)))
}
fn prune(state: &mut Index, t: i64, removed: &mut Vec<u64>) {
    let mut n = 0usize;
    state.records.retain(|e| {
        if e.item.pinned {
            return true;
        }
        let fresh =
            state.days == 0 || t.saturating_sub(e.item.when) < i64::from(state.days) * 86400;
        if fresh {
            n += 1;
        }
        if fresh && n <= state.limit {
            return true;
        }
        removed.push(e.item.id);
        false
    })
}
fn persist(root: &Path, state: &mut Index, mut removed: Vec<u64>) -> Result<()> {
    prune(state, now(), &mut removed);
    vault::save(&dir(root).join("index.dat"), state)?;
    for id in removed {
        let p = blob(root, id);
        if p.exists() {
            std::fs::remove_file(p).context("记录已移除，部分加密附件被占用")?;
        }
    }
    Ok(())
}
pub(crate) fn background(root: &Path) -> bool {
    load(root).is_ok_and(|idx| {
        idx.enabled || (idx.days != 0 && idx.records.iter().any(|item| !item.item.pinned))
    })
}
pub(crate) fn expire(root: &Path) -> Result<()> {
    let mut idx = load(root)?;
    crate::tray::record_changes(recordable(&idx, now()))?;
    let mut removed = vec![];
    prune(&mut idx, now(), &mut removed);
    if !removed.is_empty() {
        persist(root, &mut idx, removed)?;
    }
    Ok(())
}
pub(crate) fn capture(root: &Path, seq: u32, foreground: isize) -> Result<bool> {
    let mut idx = load(root)?;
    if !recordable(&idx, now()) {
        return Ok(false);
    }
    let Some((bytes, image, app)) = windows::read(&idx, seq, foreground)? else {
        return Ok(false);
    };
    add(root, &mut idx, bytes, image, app)
}
fn add(root: &Path, state: &mut Index, data: Vec<u8>, image: bool, app: String) -> Result<bool> {
    ensure!(data.len() <= 4 * 1024 * 1024, "内容超过 4 MiB");
    let hash = hex::encode(Sha256::digest(&data));
    let prev = state
        .records
        .iter()
        .position(|e| e.hash == hash && e.item.image == image);
    if prev == Some(0) {
        return Ok(false);
    }
    let entry = if let Some(i) = prev {
        let mut e = state.records.remove(i);
        e.item.when = now();
        e.item.app = app;
        e
    } else {
        ensure!(state.records.len() < 4000, "记录过多，请清理部分置顶记录");
        let id = rand::random();
        let size = data.len();
        let (preview, body) = if image {
            let (w, h) = image::ImageReader::new(std::io::Cursor::new(&data))
                .with_guessed_format()?
                .into_dimensions()?;
            ensure!(u64::from(w) * u64::from(h) <= 24_000_000, "图片尺寸过大");
            (format!("图片 · {w} × {h}"), STANDARD.encode(data))
        } else {
            let body = String::from_utf8(data)?;
            if body.trim().is_empty() {
                return Ok(false);
            }
            ensure!(size <= 1024 * 1024, "文字超过 1 MiB");
            (
                body.chars()
                    .take(180)
                    .collect::<String>()
                    .replace(['\r', '\n'], " "),
                body,
            )
        };
        vault::save(&blob(root, id), &body)?;
        Entry {
            item: Item {
                id,
                when: now(),
                app,
                image,
                preview,
                size,
                ..Default::default()
            },
            hash,
        }
    };
    state.records.insert(0, entry);
    persist(root, state, vec![])?;
    Ok(true)
}
fn body(root: &Path, id: u64) -> Result<String> {
    let t: String = vault::load(&blob(root, id))?;
    ensure!(!t.is_empty(), "记录已失效");
    Ok(t)
}
fn thumbnail(root: &Path, id: u64) -> Result<String> {
    let bytes = STANDARD.decode(body(root, id)?)?;
    let img = image::load_from_memory(&bytes)?.thumbnail(104, 70);
    let mut png = std::io::Cursor::new(vec![]);
    img.write_to(&mut png, image::ImageFormat::Png)?;
    Ok(STANDARD.encode(png.into_inner()))
}
pub(crate) struct Service {
    root: PathBuf,
    query: String,
    kind: u8,
    offset: usize,
    sequence: Vec<(u64, bool)>,
    text_matches: std::collections::HashMap<u64, bool>,
}
impl Service {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            root: root.to_owned(),
            query: String::new(),
            kind: 0,
            offset: 0,
            sequence: vec![],
            text_matches: Default::default(),
        })
    }
    pub(crate) fn handle(&mut self, op: Op) -> Result<View> {
        let root = &self.root;
        let mut idx = load(root)?;
        let old = recordable(&idx, now());
        let mut remove = vec![];
        let mut notice = String::new();
        let mut detail = None;
        let mut dirty = true;
        // A mutation can reorder or remove records in any earlier batch.
        if matches!(
            &op,
            Op::Refresh | Op::Pin(_) | Op::Remove(_) | Op::Clear | Op::Preferences { .. }
        ) {
            self.offset = 0;
        }
        match op {
            Op::Refresh => dirty = false,
            Op::Enable(on) => {
                idx.enabled = on;
                idx.paused_until = 0;
            }
            Op::Pause(n) => {
                ensure!(idx.enabled && matches!(n, 0 | 15 | 60), "无效暂停时长");
                idx.paused_until = if n == 0 { 0 } else { now() + i64::from(n) * 60 };
            }
            Op::Preferences {
                days,
                limit,
                excluded,
            } => {
                ensure!(
                    days <= 3650
                        && (1..=2000).contains(&limit)
                        && excluded.len() <= 128
                        && excluded.iter().all(|x| x.len() <= 260),
                    "请检查记录数、天数或排除名单"
                );
                idx.days = days;
                idx.limit = limit;
                idx.excluded = excluded
                    .iter()
                    .map(|a| key(a))
                    .filter(|k| !k.is_empty())
                    .collect();
                notice = "已更新记录规则".into();
            }
            Op::Search {
                query,
                kind,
                offset,
            } => {
                ensure!(query.len() <= 800 && kind <= 3, "无效筛选条件");
                let query = query.trim().to_lowercase();
                if self.query != query {
                    self.text_matches.clear();
                }
                self.query = query;
                self.kind = kind;
                self.offset = offset;
                dirty = false;
            }
            Op::Clear => idx.records.retain(|e| {
                if e.item.pinned {
                    return true;
                }
                remove.push(e.item.id);
                false
            }),
            Op::Remove(id) => {
                idx.records.retain(|e| e.item.id != id);
                remove.push(id);
            }
            Op::Pin(id) => {
                let item = &mut idx
                    .records
                    .iter_mut()
                    .find(|e| e.item.id == id)
                    .context("记录已不存在")?
                    .item;
                item.pinned = !item.pinned;
            }
            Op::Open(id) | Op::Copy(id) | Op::Ingest(id) => {
                dirty = false;
                let item = idx
                    .records
                    .iter()
                    .find(|e| e.item.id == id)
                    .context("记录已不存在")?
                    .item
                    .clone();
                let content = body(root, id)?;
                match op {
                    Op::Copy(_) => {
                        if item.image {
                            image_copy::original(&STANDARD.decode(content)?)?
                        } else {
                            windows::copy_text(&content)?
                        }
                        notice = "已复制到剪贴板".into();
                    }
                    Op::Ingest(_) => {
                        let link = if item.image {
                            crate::Link::ClipboardPng(content)
                        } else {
                            crate::Link::Proposal {
                                // An untitled proposal lets the knowledge controller derive a safe title.
                                title: String::new(),
                                text: content,
                            }
                        };
                        crate::route("knowledge-base", link)?;
                        notice = "已发送到知识库，请核对待收录内容".into();
                    }
                    _ => detail = Some((item, content)),
                }
            }
        }
        let on = recordable(&idx, now());
        crate::tray::record_changes(on)?;
        prune(&mut idx, now(), &mut remove);
        if dirty || !remove.is_empty() {
            if let Err(err) = persist(root, &mut idx, remove) {
                let _ = crate::tray::record_changes(old);
                return Err(err);
            }
        }
        // The clipboard can change while a list is scrolled. Never splice a new
        // ordering into an older batch; remember only match flags, not full text.
        let sequence: Vec<_> = idx
            .records
            .iter()
            .map(|e| (e.item.id, e.item.pinned))
            .collect();
        if self.sequence != sequence {
            if !self.sequence.is_empty() {
                self.offset = 0;
            }
            self.sequence = sequence;
            self.text_matches.clear();
        }
        let query = &self.query;
        let matches = &mut self.text_matches;
        let mut entries: Vec<_> = idx
            .records
            .into_iter()
            .map(|e| e.item)
            .filter(|item| {
                match self.kind {
                    1 if item.image => return false,
                    2 if !item.image => return false,
                    3 if !item.pinned => return false,
                    _ => {}
                }
                self.query.is_empty()
                    || item.preview.to_lowercase().contains(&self.query)
                    || item.app.to_lowercase().contains(&self.query)
                    || (!item.image
                        && *matches.entry(item.id).or_insert_with(|| {
                            body(root, item.id).is_ok_and(|b| b.to_lowercase().contains(query))
                        }))
            })
            .collect();
        entries.sort_by_key(|e| !e.pinned);
        let total = entries.len();
        self.offset = self.offset.min(total.saturating_sub(1) / 24 * 24);
        let mut entries: Vec<_> = entries.into_iter().skip(self.offset).take(24).collect();
        for e in &mut entries {
            if e.image {
                e.thumbnail = thumbnail(root, e.id).unwrap_or_default()
            }
        }
        Ok(View {
            enabled: idx.enabled,
            paused_until: if on { 0 } else { idx.paused_until },
            days: idx.days,
            limit: idx.limit,
            excluded: idx.excluded,
            entries,
            total,
            offset: self.offset,
            detail,
            notice,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn batch_offsets_reset_on_insertion() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let mut index = Index::default();
        let mut service = Service::new(root)?;
        for i in 0..49 {
            add(
                root,
                &mut index,
                format!("synthetic {i}").into_bytes(),
                false,
                "demo".into(),
            )?;
        }
        let search = |offset| Op::Search {
            query: "synthetic".into(),
            kind: 1,
            offset,
        };
        let first = service.handle(search(0))?;
        let next = service.handle(search(24))?;
        assert_eq!(
            (first.entries.len(), next.offset, next.entries.len()),
            (24, 24, 24)
        );
        assert!(next
            .entries
            .iter()
            .all(|b| !first.entries.iter().any(|a| a.id == b.id)));
        assert_eq!(service.handle(search(48))?.entries.len(), 1);
        add(
            root,
            &mut index,
            b"synthetic new".to_vec(),
            false,
            "demo".into(),
        )?;
        let reset = service.handle(search(24))?;
        assert_eq!((reset.offset, reset.total), (0, 50));
        Ok(())
    }
    #[test]
    fn opt_in_filter_retention_and_hiding() -> Result<()> {
        let t = tempfile::tempdir()?;
        let root = t.path();
        let mut i = Index::default();
        assert!(!recordable(&i, now()));
        i.enabled = true;
        i.paused_until = now() + 200;
        assert!(!recordable(&i, now()));
        i.excluded.push("private".into());
        assert!(!permitted(&i, "PRIVATE.EXE", "normal.exe"));
        assert!(!permitted(&i, "", ""));
        let mut svc = Service::new(root)?;
        add(root, &mut i, b"pinned".to_vec(), false, "demo".into())?;
        i.records[0].item.pinned = true;
        let keep = i.records[0].item.id;
        i.limit = 1;
        add(root, &mut i, b"expired".to_vec(), false, "demo".into())?;
        add(
            root,
            &mut i,
            format!("{}needle", "a".repeat(250)).into_bytes(),
            false,
            "demo".into(),
        )?;
        assert_eq!(i.records.len(), 2);
        assert_eq!(
            svc.handle(Op::Search {
                query: "needle".into(),
                kind: 1,
                offset: 0
            })?
            .total,
            1
        );
        svc.handle(Op::Clear)?;
        assert_eq!(load(root)?.records[0].item.id, keep);
        assert_eq!(body(root, keep)?, "pinned");
        assert!(!std::fs::read(blob(root, keep))?
            .windows(6)
            .any(|x| x == b"pinned"));
        svc.handle(Op::Remove(keep))?;
        assert!(!blob(root, keep).exists());
        Ok(())
    }
}
