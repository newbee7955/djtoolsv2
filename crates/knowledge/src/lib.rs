//! Single-profile service. Owner operations must only be dispatched by the trusted host.
mod evidence;
mod issue;
pub mod segments;
pub use vector::VectorCoverage;
pub use write::RevisionInfo;
mod chat;
mod native;
pub mod records;
mod scope;
use dj_knowledge_model::records::Facets;
mod search;
mod store;
mod vector;
mod write;

use anyhow::{ensure, Result};
pub use dj_knowledge_model::*;
use rusqlite::{Connection, TransactionBehavior};
use std::path::Path;

pub struct Knowledge {
    db: Connection,
}

impl Knowledge {
    pub fn open(profile: &Path) -> Result<Self> {
        std::fs::create_dir_all(profile)?;
        let db = Connection::open(profile.join("knowledge.sqlite3"))?;
        db.execute_batch(include_str!("schema.sql"))?;
        Ok(Self { db })
    }

    pub fn handle(&mut self, op: Op) -> Result<View> {
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let mut view = match op {
            Op::List {
                filter,
                query,
                offset,
            } => store::list(&tx, filter, &query, offset)?,
            Op::Open { id } => store::detail(&tx, id, None)?,
            Op::Version { id, version } => store::detail(&tx, id, Some(version))?,
            Op::Citation { id, version } => View {
                selected: Some(store::public(&tx, id, version, true)?),
                ..View::default()
            },
            Op::Capture(draft) => write::capture(&tx, draft)?,
            Op::Sync { source, items } => write::sync(&tx, &source, items)?,
            Op::Edit { id, draft } => write::owner_edit(&tx, id, draft)?,
            Op::Change { id, action } => write::change(&tx, id, action)?,
            Op::Ask {
                conversation,
                question,
            } => chat::ask(&tx, conversation, &question, None, None)?,
            Op::Chats => View {
                conversations: chat::list(&tx)?,
                ..View::default()
            },
            Op::Chat { id } => chat::view(&tx, id)?,
            Op::DeleteChat { id } => {
                ensure!(
                    tx.execute("DELETE FROM chats WHERE id=?", [id])? == 1,
                    "会话不存在"
                );
                View {
                    conversations: chat::list(&tx)?,
                    notice: "对话已删除".into(),
                    ..Default::default()
                }
            }
        };
        if view.selected.as_ref().is_some_and(|c| c.private) && view.notice.is_empty() {
            view.notice = "私密资料仅在本地管理，无法发布或参与问答".into();
        }
        checked(&view)?;
        tx.commit()?;
        Ok(view)
    }

    /// Called by the host only after explicit approval. The callback gets excerpts
    /// and the current question. It never receives a profile path or the database.
    pub fn answer_with<F: FnOnce(&str) -> Result<String>>(
        &mut self,
        conversation: Option<i64>,
        question: &str,
        model: F,
    ) -> Result<View> {
        self.answer(conversation, question, None, Some(Box::new(model)))
    }

    /// Return local cited passages with hybrid retrieval and no completion call.
    pub fn ask_with_vectors(
        &mut self,
        conversation: Option<i64>,
        question: &str,
        key: &str,
        embedding: &[f32],
    ) -> Result<View> {
        self.answer(conversation, question, Some((key, embedding)), None)
    }

    /// The host authorizes query embedding and completion independently.
    pub fn answer_with_vectors(
        &mut self,
        conversation: Option<i64>,
        question: &str,
        key: &str,
        embedding: &[f32],
        model: impl FnOnce(&str) -> Result<String>,
    ) -> Result<View> {
        self.answer(
            conversation,
            question,
            Some((key, embedding)),
            Some(Box::new(model)),
        )
    }

    fn answer(
        &mut self,
        conversation: Option<i64>,
        question: &str,
        vector: Option<(&str, &[f32])>,
        model: Option<chat::Model<'_>>,
    ) -> Result<View> {
        let scope = Facets::default();
        let want_model = model.is_some();
        // Phase 1: short read snapshot; release DB lock before calling remote model.
        let prepared = {
            let tx = self.db.unchecked_transaction()?;
            let p = chat::prepare_ask(&tx, conversation, question, vector, &scope, None, want_model)?;
            tx.commit()?;
            p
        };
        // Phase 2: invoke model outside any SQLite transaction.
        let (answer, generated) = chat::invoke_model(&prepared, None, model)?;
        // Phase 3: short IMMEDIATE write tx re-verifying eligibility & digests before commit.
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let view = chat::finalize_ask(&tx, conversation, prepared, answer, generated, &scope)?;
        checked(&view)?;
        tx.commit()?;
        Ok(view)
    }

    pub fn export_markdown(&self, id: i64, version: i64) -> Result<String> {
        let c = store::public(&self.db, id, version, true)?;
        Ok(format!("# {}\n\n{}\n", c.title, c.body))
    }
}

fn checked(view: &View) -> Result<()> {
    ensure!(
        serde_json::to_vec(view)?.len() < 10 * 1024 * 1024,
        "返回内容过大，请缩小范围"
    );
    Ok(())
}

fn short(s: &str, limit: usize) -> String {
    s.chars().take(limit).collect()
}

fn new_id(db: &Connection) -> Result<i64> {
    // Random IDs isolate references across independent profile databases.
    Ok(
        db.query_row("SELECT (random() & 4611686018427387903)+1", [], |r| {
            r.get(0)
        })?,
    )
}
