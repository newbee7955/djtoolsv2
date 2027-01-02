//! Local diagnostics only. Never persist requests, model grants, titles or bodies.
use super::*;
use sha2::{Digest, Sha256};

pub(super) fn prepare(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS kb_connector_run(
        seq INTEGER PRIMARY KEY AUTOINCREMENT, run INTEGER NOT NULL UNIQUE, connector INTEGER NOT NULL,
        source_rev INTEGER NOT NULL, policy_rev INTEGER NOT NULL,
        started INTEGER NOT NULL DEFAULT(unixepoch()), finished INTEGER,
        auth_blocked INTEGER NOT NULL DEFAULT 0);
        CREATE INDEX IF NOT EXISTS kb_connector_history ON kb_connector_run(connector,seq);
        CREATE TABLE IF NOT EXISTS kb_connector_item(
        run INTEGER NOT NULL, number INTEGER NOT NULL, external TEXT NOT NULL,
        digest BLOB NOT NULL, step TEXT NOT NULL,status TEXT NOT NULL,reason TEXT NOT NULL,
        entry INTEGER,version INTEGER,updated INTEGER NOT NULL DEFAULT(unixepoch()),
        PRIMARY KEY(run,number)) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS kb_connector_failures ON kb_connector_item(run,status,number);",
    )?;
    Ok(())
}
pub(super) fn remove(db: &Connection, id: u64) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute("DELETE FROM kb_connector_item WHERE run IN (SELECT run FROM kb_connector_run WHERE connector=?)",[id])?;
    tx.execute("DELETE FROM kb_connector_run WHERE connector=?", [id])?;
    tx.commit()?;
    Ok(())
}
pub(super) fn owner(db: &Connection, run: i64) -> Result<u64> {
    Ok(db.query_row(
        "SELECT connector FROM kb_connector_run WHERE run=?",
        [run],
        |r| r.get(0),
    )?)
}
pub(super) fn latest(db: &Connection, id: u64) -> Result<Option<i64>> {
    Ok(db.query_row(
        "SELECT (SELECT run FROM kb_connector_run WHERE connector=? ORDER BY seq DESC LIMIT 1)",
        [id],
        |r| r.get(0),
    )?)
}
pub(super) fn authorized(db: &Connection, c: &Connector) -> Result<bool> {
    Ok(!db
        .prepare(
            "SELECT 1 FROM kb_connector_run WHERE connector=? AND source_rev=? AND auth_blocked",
        )?
        .exists(params![c.config.id, c.revision])?)
}
pub(super) fn interrupt(db: &Connection, id: u64) -> Result<()> {
    db.execute(
        "UPDATE kb_connector_item SET status='已中断',updated=unixepoch() WHERE status='待处理'
        AND run IN (SELECT run FROM kb_connector_run WHERE connector=? AND finished IS NULL)",
        [id],
    )?;
    db.execute(
        "UPDATE kb_connector_run SET finished=unixepoch() WHERE connector=? AND finished IS NULL",
        [id],
    )?;
    Ok(())
}
pub(super) fn begin(db: &Connection, c: &Connector, rev: i64) -> Result<i64> {
    let tx = db.unchecked_transaction()?;
    // Registry permits one worker per connector. Unfinished older runs survived a crash.
    interrupt(&tx, c.config.id)?;
    // A stale command from a different library must not alias a local sequence.
    let run = rand::random::<i64>();
    tx.execute(
        "INSERT INTO kb_connector_run(connector,source_rev,policy_rev,run) VALUES(?,?,?,?)",
        params![c.config.id, c.revision, rev, run],
    )?;
    tx.commit()?;
    Ok(run)
}
pub(super) fn finish(db: &Connection, id: u64, run: i64, auth: bool) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    tx.execute(
        "UPDATE kb_connector_run SET finished=unixepoch(),auth_blocked=? WHERE run=?",
        params![auth, run],
    )?;
    tx.execute("DELETE FROM kb_connector_item WHERE run IN (SELECT run FROM kb_connector_run WHERE connector=? AND finished IS NOT NULL ORDER BY seq DESC LIMIT -1 OFFSET 30)",[id])?;
    tx.execute("DELETE FROM kb_connector_run WHERE run IN (SELECT run FROM kb_connector_run WHERE connector=? AND finished IS NOT NULL ORDER BY seq DESC LIMIT -1 OFFSET 30)",[id])?;
    tx.commit()?;
    Ok(())
}
pub(super) fn digest(id: &str, version: &str) -> Vec<u8> {
    Sha256::digest(format!("{id}\n{version}").as_bytes()).to_vec()
}
pub(super) fn pending(
    db: &Connection,
    run: i64,
    items: &[Summary],
    previous: &HashMap<String, Vec<u8>>,
) -> Result<()> {
    let tx = db.unchecked_transaction()?;
    {
        let mut stmt=tx.prepare("INSERT INTO kb_connector_item(run,number,external,digest,step,status,reason) VALUES(?,?,?,?,'清单','待处理','')")?;
        for (i, row) in items.iter().enumerate() {
            ensure!(numeric(&row.id), "外部编号无效");
            let input = previous
                .get(&row.id)
                .cloned()
                .unwrap_or_else(|| digest(&row.id, &row.version));
            stmt.execute(params![run, i + 1, row.id, input])?;
        }
    }
    tx.commit()?;
    Ok(())
}
pub(super) fn mark(
    db: &Connection,
    run: i64,
    n: usize,
    step: &str,
    status: &str,
    reason: &str,
) -> Result<()> {
    db.execute("UPDATE kb_connector_item AS t SET step=?3,status=?4,reason=?5,updated=unixepoch(),
        (entry,version)=(SELECT e.id,e.head FROM kb_connector_run r JOIN connector_items i ON i.connector=r.connector
        JOIN entries e ON e.id=i.entry WHERE r.run=t.run AND i.external=t.external)
        WHERE t.run=?1 AND t.number=?2",params![run,n,step,status,reason])?;
    Ok(())
}
pub(super) fn stop(db: &Connection, run: i64, status: &str) -> Result<()> {
    db.execute(
        "UPDATE kb_connector_item SET status=?,updated=unixepoch() WHERE run=? AND status='待处理'",
        params![status, run],
    )?;
    Ok(())
}
pub(super) fn failures(
    db: &Connection,
    c: &Connector,
    run: i64,
    rev: i64,
) -> Result<Vec<(String, Vec<u8>)>> {
    ensure!(latest(db,c.config.id)?==Some(run) && db.prepare("SELECT 1 FROM kb_connector_run WHERE run=? AND source_rev=? AND policy_rev=? AND finished IS NOT NULL AND NOT auth_blocked")?
        .exists(params![run,c.revision,rev])?,"来源或规则已变化，请重新增量预览");
    let mut stmt=db.prepare("SELECT external,digest FROM kb_connector_item WHERE run=? AND status IN ('失败','已阻止','整理未完成','已中断') ORDER BY number LIMIT 50001")?;
    let rows = stmt
        .query_map([run], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(
        !rows.is_empty()
            && rows.len() <= 50000
            && rows.iter().all(|(id, d)| numeric(id) && d.len() == 32),
        "没有可直接重试的失败项，请重新预览"
    );
    Ok(rows)
}
pub(super) fn details(
    db: &Connection,
    id: u64,
    run: i64,
    filter: String,
    offset: usize,
) -> Result<Details> {
    details_by_status(db, id, run, filter, String::new(), offset)
}

pub(super) fn details_by_status(
    db: &Connection,
    id: u64,
    run: i64,
    filter: String,
    status: String,
    offset: usize,
) -> Result<Details> {
    ensure!(
        matches!(
            filter.as_str(),
            "" | "清单" | "获取" | "入库" | "整理" | "核对"
        ),
        "无效阶段"
    );
    let mut exact = "";
    let status_sql = match status.as_str() {
        "" | "全部" => "1=1",
        "失败" => "status IN ('失败','已阻止','整理未完成','已中断')",
        "跳过" | "已跳过" => "status='已跳过'",
        "成功" => "status IN ('待审核','已保护')",
        s @ (
            "待审核" | "已保护" | "已阻止" | "整理未完成" | "已中断" | "待处理" | "需重新授权"
            | "已取消"
        ) => {
            exact = s;
            "status=?3"
        }
        _ => bail!("无效状态"),
    };
    let count_sql = format!(
        "SELECT count(*) FROM kb_connector_item WHERE run=?1 AND (?2='' OR step=?2) AND {status_sql} AND (?3='' OR status=?3)"
    );
    let total: usize = db.query_row(&count_sql, params![run, filter, exact], |r| r.get(0))?;
    let failures = db.query_row(
        "SELECT count(*) FROM kb_connector_item WHERE run=? AND status='失败'",
        [run],
        |r| r.get(0),
    )?;
    let list_sql = format!(
        "SELECT number,external,step,status,reason,entry,version FROM kb_connector_item WHERE run=?1 AND (?2='' OR step=?2) AND {status_sql} AND (?3='' OR status=?3) ORDER BY number LIMIT ?4 OFFSET ?5"
    );
    let mut stmt = db.prepare(&list_sql)?;
    let items = stmt
        .query_map(params![run, filter, exact, PAGE, offset], |r| {
            Ok(RunItem {
                number: r.get(0)?,
                external: r.get(1)?,
                step: r.get(2)?,
                status: r.get(3)?,
                reason: r.get(4)?,
                entry: r.get::<_, Option<i64>>(5)?.zip(r.get(6)?),
            })
        })?
        .collect::<rusqlite::Result<_>>()?;
    Ok(Details {
        run,
        connector: id,
        filter,
        offset,
        total,
        failures,
        items,
    })
}

#[cfg(test)]
mod unit_tests {
    use super::*;

    fn test_db() -> Result<(Connection, Connector, i64)> {
        let db = Connection::open_in_memory()?;
        prepare(&db)?;
        let c = Connector {
            config: Config {
                id: 7,
                ..Config::new(Provider::Jira)
            },
            secret: "tok".into(),
            revision: 1,
            scope: String::new(),
        };
        let run = begin(&db, &c, 1)?;
        let rows: Vec<Summary> = (1..=8)
            .map(|i| Summary {
                id: i.to_string(),
                version: "v1".into(),
                ..Default::default()
            })
            .collect();
        pending(&db, run, &rows, &HashMap::new())?;
        // Manually assign statuses via SQL since entries/connector_items tables are absent here.
        let statuses = [
            (1, "获取", "失败"),
            (2, "核对", "已阻止"),
            (3, "整理", "整理未完成"),
            (4, "获取", "已中断"),
            (5, "清单", "已跳过"),
            (6, "入库", "待审核"),
            (7, "核对", "已保护"),
            (8, "清单", "待处理"),
        ];
        for (n, step, st) in statuses {
            db.execute(
                "UPDATE kb_connector_item SET step=?1,status=?2 WHERE run=?3 AND number=?4",
                params![step, st, run, n],
            )?;
        }
        Ok((db, c, run))
    }

    #[test]
    fn details_by_status_filters_all_failure_skip_success_and_exact() -> Result<()> {
        let (db, c, run) = test_db()?;
        assert_eq!(
            details_by_status(&db, c.config.id, run, String::new(), "全部".into(), 0)?.total,
            8
        );
        let failed = details_by_status(&db, c.config.id, run, String::new(), "失败".into(), 0)?;
        assert_eq!(failed.total, 4);
        assert!(failed.items.iter().all(RunItem::is_failure));
        assert_eq!(
            failed.items.iter().map(|i| i.number).collect::<Vec<_>>(),
            vec![1, 2, 3, 4]
        );
        // Combined step + status filter
        let failed_fetch =
            details_by_status(&db, c.config.id, run, "获取".into(), "失败".into(), 0)?;
        assert_eq!(failed_fetch.total, 2);
        assert_eq!(
            failed_fetch
                .items
                .iter()
                .map(|i| i.number)
                .collect::<Vec<_>>(),
            vec![1, 4]
        );
        // Skip filter accepts both "跳过" and "已跳过"
        assert_eq!(
            details_by_status(&db, c.config.id, run, String::new(), "跳过".into(), 0)?.total,
            1
        );
        assert_eq!(
            details_by_status(&db, c.config.id, run, String::new(), "已跳过".into(), 0)?.total,
            1
        );
        // Success filter covers created/updated ("待审核") and protected ("已保护")
        let ok = details_by_status(&db, c.config.id, run, String::new(), "成功".into(), 0)?;
        assert_eq!(
            ok.items.iter().map(|i| i.number).collect::<Vec<_>>(),
            vec![6, 7]
        );
        // Exact status filter
        let blocked =
            details_by_status(&db, c.config.id, run, String::new(), "已阻止".into(), 0)?;
        assert_eq!(blocked.total, 1);
        assert_eq!(blocked.items[0].number, 2);
        // Invalid status is rejected
        assert!(details_by_status(&db, c.config.id, run, String::new(), "未知".into(), 0).is_err());
        Ok(())
    }
}
