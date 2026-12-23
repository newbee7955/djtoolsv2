//! Space defaults are optional. Reading a policy (including during a trial)
//! never opens a write transaction or installs schema.
use anyhow::{ensure, Context, Result};
use dj_studio::processing::Policy;
#[cfg(test)]
use dj_studio::processing::Recipe;
use rusqlite::{params, Connection, OptionalExtension};

pub(super) fn policy(db: &Connection, category: &str) -> Result<Policy> {
    let space = category.split('/').next().unwrap_or_default().trim();
    if space.is_empty() || !db.table_exists(None, "kb_policy")? {
        return Ok(Policy::default());
    }
    let row=db.query_row("SELECT rev,recipe,ask_ai,remind_vector FROM kb_policy WHERE owner='space' AND owner_key=?",[space],|r|Ok((r.get(0)?,r.get::<_,String>(1)?,r.get(2)?,r.get(3)?))).optional()?;
    let Some((rev, name, ask_ai, remind_vector)) = row else {
        return Ok(Policy::default());
    };
    Ok(Policy {
        rev,
        recipe: Some(serde_json::from_value(serde_json::Value::String(name))?),
        ask_ai,
        remind_vector,
    })
}

pub(super) fn list(db: &Connection) -> Result<Vec<(String, Policy)>> {
    let mut q = db.prepare("SELECT name FROM record_spaces ORDER BY name")?;
    let mut rows = vec![];
    for name in q.query_map([], |r| r.get::<_, String>(0))? {
        let name = name?;
        rows.push((name.clone(), policy(db, &name)?));
    }
    Ok(rows)
}

pub(super) fn private_space(db: &Connection, category: &str) -> Result<bool> {
    Ok(db
        .query_row(
            "SELECT private FROM record_spaces WHERE name=?",
            [category.split('/').next().unwrap_or_default().trim()],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

pub(super) fn save(db: &mut Connection, space: &str, p: Policy) -> Result<()> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS kb_policy(
        owner TEXT NOT NULL CHECK(owner IN ('space','connector')),owner_key TEXT NOT NULL,
        rev INTEGER NOT NULL CHECK(rev>0),
        recipe TEXT NOT NULL CHECK(recipe IN ('legacy','document','project','conversation')),
        ask_ai INTEGER NOT NULL CHECK(ask_ai IN (0,1)),
        remind_vector INTEGER NOT NULL CHECK(remind_vector IN (0,1)),
        PRIMARY KEY(owner,owner_key)) WITHOUT ROWID;
        CREATE TRIGGER IF NOT EXISTS kb_policy_space_removed AFTER DELETE ON record_spaces BEGIN
            DELETE FROM kb_policy WHERE owner='space' AND owner_key=OLD.name;
        END;",
    )?;
    tx.query_row("SELECT 1 FROM record_spaces WHERE name=?", [space], |_| {
        Ok(())
    })
    .context("空间已删除，请刷新")?;
    ensure!(policy(&tx, space)?.rev == p.rev, "策略已变化，请刷新后重试");
    if let Some(recipe) = p.recipe {
        // Fresh revisions also reject stale saves across remove/recreate.
        let rev = (rand::random::<u64>() >> 1) | 1;
        tx.execute(
            "INSERT OR REPLACE INTO kb_policy VALUES ('space',?,?,?,?,?)",
            params![
                space,
                rev,
                serde_json::to_value(recipe)?.as_str(),
                p.ask_ai,
                p.remind_vector
            ],
        )?;
    } else {
        tx.execute(
            "DELETE FROM kb_policy WHERE owner='space' AND owner_key=?",
            [space],
        )?;
    }
    tx.commit()?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn policy_revision_and_space_removal() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE record_spaces(name TEXT PRIMARY KEY,private INTEGER); INSERT INTO record_spaces VALUES ('工作',0);")?;
        assert_eq!(policy(&db, "工作")?, Policy::default());
        let mut p = Policy {
            recipe: Some(Recipe::Document),
            ..Default::default()
        };
        save(&mut db, "工作", p)?;
        assert!(save(&mut db, "工作", p).is_err());
        p = policy(&db, "工作/制度")?;
        assert_eq!(p.recipe, Some(Recipe::Document));
        let old = p;
        p.recipe = None;
        save(&mut db, "工作", p)?;
        assert_eq!(policy(&db, "工作")?.recipe, None);
        save(
            &mut db,
            "工作",
            Policy {
                recipe: Some(Recipe::Conversation),
                ..Default::default()
            },
        )?;
        assert!(save(&mut db, "工作", old).is_err());
        db.execute("DELETE FROM record_spaces", [])?;
        assert_eq!(policy(&db, "工作")?, Policy::default());
        Ok(())
    }
}
