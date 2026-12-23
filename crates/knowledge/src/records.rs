//! The owner window uses a single SQLite transaction for each multi-record action.
//! Stable ids keep links intact when a category moves or the entry is retitled.
use crate::{
    chat, sensitive, store, write, Action, Card, Draft, Filter, Knowledge, MAX_ITEMS, PAGE_SIZE,
};
use anyhow::{bail, ensure, Context, Result};
pub use dj_knowledge_model::records::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::collections::{BTreeMap, HashMap, HashSet};

mod assist;
mod browse;
mod organize;
mod relations;

fn prepare(db: &Connection) -> Result<()> {
    db.execute_batch(include_str!("records/schema.sql"))?;
    Ok(())
}

fn checked(db: &Connection, selected: &[Revision]) -> Result<()> {
    ensure!(
        (1..=MAX_ITEMS).contains(&selected.len()),
        "请选择 1 至 200 篇资料"
    );
    let mut seen = HashSet::new();
    let mut s = db.prepare("SELECT 1 FROM entries WHERE id=? AND head=?")?;
    for &(id, v) in selected {
        ensure!(seen.insert(id), "请勿重复选择同一篇资料");
        ensure!(s.exists([id, v])?, "资料版本已有变化，请刷新后重试");
    }
    Ok(())
}

fn finish(v: View) -> Result<View> {
    ensure!(
        serde_json::to_vec(&v)?.len() < 4 * 1024 * 1024,
        "本次结果过大，请缩小范围"
    );
    Ok(v)
}

impl Knowledge {
    pub fn generated(&self, id: i64, version: i64) -> Result<bool> {
        if let Some(kind) = self
            .db
            .query_row(
                "SELECT source_kind FROM kb_revision_info WHERE id=? AND version=?",
                [id, version],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        {
            return Ok(matches!(kind.as_str(), "mixed" | "generated"));
        }
        if !self
            .db
            .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='record_generated'")?
            .exists([])?
        {
            return Ok(false);
        }
        Ok(self
            .db
            .prepare("SELECT 1 FROM record_generated WHERE id=? AND version=?")?
            .exists([id, version])?)
    }
    /// Exact source lookup for trusted synchronization code only.
    pub fn by_source(&self, source: &str, reference: &str) -> Result<Option<Card>> {
        let key =
            format!("{}\n{}", source.trim(), reference.trim().replace('\\', "/")).to_lowercase();
        let id: Option<i64> = self
            .db
            .query_row("SELECT id FROM entries WHERE source_key=?", [key], |r| {
                r.get(0)
            })
            .optional()?;
        id.map(|n| store::owner(&self.db, n, None)).transpose()
    }
    pub fn records(&mut self, query: Query) -> Result<View> {
        prepare(&self.db)?;
        let tx = self.db.transaction()?;
        let view = browse::list(&tx, query)?;
        tx.commit()?;
        finish(view)
    }
    pub fn record_edit(
        &mut self,
        query: Query,
        selected: Vec<Revision>,
        edit: Edit,
    ) -> Result<View> {
        prepare(&self.db)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if let Edit::Link(relation @ (Relation::Conflict | Relation::Replaces)) = &edit {
            checked(&tx, &selected)?;
            let pause = relations::pause_confirmation(&tx, &selected, *relation)?;
            let mut v = browse::list(&tx, query)?;
            v.pause = Some(pause);
            v.selection = selected;
            let checked = finish(v)?;
            tx.commit()?;
            return Ok(checked);
        }
        let notice = organize::apply(&tx, &selected, edit)?;
        let mut v = browse::list(&tx, query)?;
        v.notice = notice;
        let checked = finish(v)?;
        tx.commit()?;
        Ok(checked)
    }
    /// Host must pin the displayed AI selection and confirm each call independently.
    pub fn record_assist(
        &mut self,
        query: Query,
        selected: Vec<Revision>,
        model: impl FnOnce(&str) -> Result<String>,
    ) -> Result<View> {
        prepare(&self.db)?;
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            matches!(selected.len(), 1 | 2),
            "归类选一篇，关系判断选两篇"
        );
        checked(&tx, &selected)?;
        let mut v = browse::list(&tx, query)?;
        assist::suggest(&tx, &mut v, &selected, model)?;
        v.selection = selected;
        tx.commit()?;
        finish(v)
    }
    pub fn export_records(&mut self, selected: &[Revision]) -> Result<String> {
        let tx = self.db.transaction()?;
        ensure!(
            (1..=MAX_ITEMS).contains(&selected.len()),
            "请选择 1 至 200 篇资料"
        );
        let mut text = String::new();
        for &(id, version) in selected {
            let c = store::public(&tx, id, version, true)?;
            if !text.is_empty() {
                text.push_str("\n---\n\n");
            }
            text.push_str(&format!("# {}\n\n{}\n", c.title, c.body));
            ensure!(
                text.len() <= crate::MAX_BATCH_BYTES,
                "导出超过 3 MiB，请分批选择"
            );
        }
        tx.commit()?;
        Ok(text)
    }
}

fn draft(c: Card) -> Draft {
    Draft {
        title: c.title,
        body: c.body,
        category: c.category,
        tags: c.tags,
        private: c.private,
        reference: c.reference,
    }
}
fn log(db: &Connection, id: i64, label: &str) -> Result<()> {
    db.execute("UPDATE entries SET updated_at=unixepoch() WHERE id=?", [id])?;
    db.execute(
        "INSERT INTO events(id,version,label) SELECT id,head,?2 FROM entries WHERE id=?1",
        params![id, label],
    )?;
    Ok(())
}
fn path(c: &str) -> &str {
    match c {
        "" | "未分类" => "收件箱",
        _ => c,
    }
}
fn space(c: &str) -> &str {
    path(c).split('/').next().unwrap_or_default()
}
fn below(c: &str, base: &str) -> bool {
    c == base || c.strip_prefix(base).is_some_and(|s| s.starts_with('/'))
}
fn kind(tags: &[String]) -> String {
    tags.iter()
        .find_map(|t| t.strip_prefix("类型:"))
        .filter(|s| !s.is_empty())
        .unwrap_or("knowledge")
        .to_owned()
}
fn set_type(tags: &mut Vec<String>, kind: &str) {
    tags.retain(|s| !s.starts_with("类型:"));
    tags.insert(0, format!("类型:{kind}"));
}

impl Knowledge {
    /// Configuration only. Built-ins ship with this version and cannot be imported.
    pub fn portable_library(&self) -> Result<Library> {
        prepare(&self.db)?;
        let mut library = organize::library(&self.db)?;
        library.templates.retain(|t| !t.builtin());
        Ok(library)
    }

    /// Validate through the same checks as interactive editing. An uncommitted
    /// preview rolls back and cannot modify the current taxonomy.
    pub fn restore_library(
        &self,
        library: &Library,
        merge: bool,
        preview: bool,
        persist: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        ensure!(
            (1..=100).contains(&library.spaces.len()) && library.templates.len() <= 25,
            "备份中的空间或模板数量无效"
        );
        prepare(&self.db)?;
        let tx = rusqlite::Transaction::new_unchecked(&self.db, TransactionBehavior::Immediate)?;
        let original = organize::library(&tx)?;
        if !merge {
            tx.execute("DELETE FROM record_types", [])?;
            // Policies are local to the library. Replacing the taxonomy must
            // only fire the policy cleanup trigger for spaces really removed.
            for name in original.spaces.keys() {
                if !library.spaces.contains_key(name) {
                    tx.execute("DELETE FROM record_spaces WHERE name=?", [name])?;
                }
            }
        }
        for (name, private) in &library.spaces {
            let private = *private || (merge && original.spaces.get(name) == Some(&true));
            organize::configure(&tx, Edit::Space(name.clone(), Some(private)))?;
        }
        let mut seen = HashSet::new();
        for template in &library.templates {
            ensure!(seen.insert(&template.id), "模板标识重复");
            organize::save_template(&tx, template)?;
        }
        if preview {
            tx.rollback()?;
        } else {
            persist()?;
            tx.commit()?;
        }
        Ok(())
    }
}
