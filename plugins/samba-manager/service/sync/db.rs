use anyhow::{Context, Result};
use dj_studio::samba::{
    IgnoredDeletionItem, SyncActionKind, SyncConflictItem, SyncDirection, SyncRunItem,
    SyncRunSummary,
};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

pub const MAX_RUN_ITEMS: usize = 300;
pub const MAX_RUNS_PER_RULE: usize = 100;

#[derive(Debug, Clone)]
pub struct RuleRow {
    pub id: String,
    pub name: String,
    pub profile_id: String,
    pub remote_path: String,
    pub local_path: String,
    pub direction: SyncDirection,
    pub interval_mins: u32,
    pub custom_ignore: String,
    pub enabled: bool,
    pub last_sync_at: Option<i64>,
    pub next_sync_at: Option<i64>,
    pub last_status: String,
    pub last_message: String,
    pub backoff_step: u32,
    pub backoff_until: Option<i64>,
    pub created_at: i64,
}

#[derive(Debug, Clone)]
pub struct EntryRow {
    pub rule_id: String,
    pub rel_path: String,
    pub local_size: u64,
    pub local_mtime_ms: i64,
    pub remote_size: u64,
    pub remote_mtime_ms: i64,
    pub remote_change_ms: i64,
    pub remote_file_id: u64,
    pub content_sha256: String,
    /// "synced" | "local_deleted_ignored" | "remote_deleted_ignored"
    pub state: String,
    pub state_reason: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone)]
pub struct ConflictRow {
    pub id: i64,
    pub rule_id: String,
    pub rel_path: String,
    pub conflict_copy_path: String,
    pub local_size: u64,
    pub local_mtime_ms: i64,
    pub remote_size: u64,
    pub remote_mtime_ms: i64,
    pub created_at: i64,
}

pub fn sync_dir(root: &Path) -> PathBuf {
    root.join("samba-sync")
}

pub fn db_path(root: &Path) -> PathBuf {
    sync_dir(root).join("state.sqlite3")
}

/// Fast check used on `--hidden` startup and `Event::Gone`.
/// Never creates directories or the SQLite file when no sync rules exist.
pub fn has_enabled_rules_fast(root: &Path) -> bool {
    let path = db_path(root);
    if !path.is_file() {
        return false;
    }
    let Ok(conn) = Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return false;
    };
    let _ = conn.busy_timeout(Duration::from_secs(2));
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sync_rules WHERE enabled = 1)",
        [],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(false)
}

pub fn open(root: &Path) -> Result<Connection> {
    let dir = sync_dir(root);
    fs::create_dir_all(&dir).context("无法创建同步状态目录")?;
    let path = dir.join("state.sqlite3");
    let conn = Connection::open(&path).context("无法打开同步状态数据库")?;
    conn.busy_timeout(Duration::from_secs(5))?;
    conn.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA foreign_keys = ON;
        CREATE TABLE IF NOT EXISTS sync_rules (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            profile_id TEXT NOT NULL,
            remote_path TEXT NOT NULL,
            local_path TEXT NOT NULL,
            direction TEXT NOT NULL DEFAULT 'bidi',
            interval_mins INTEGER NOT NULL DEFAULT 15,
            custom_ignore TEXT NOT NULL DEFAULT '',
            enabled INTEGER NOT NULL DEFAULT 1,
            last_sync_at INTEGER,
            next_sync_at INTEGER,
            last_status TEXT NOT NULL DEFAULT 'idle',
            last_message TEXT NOT NULL DEFAULT '',
            backoff_step INTEGER NOT NULL DEFAULT 0,
            backoff_until INTEGER,
            created_at INTEGER NOT NULL
        );
        CREATE TABLE IF NOT EXISTS sync_entries (
            rule_id TEXT NOT NULL,
            rel_path TEXT NOT NULL,
            local_size INTEGER NOT NULL DEFAULT 0,
            local_mtime_ms INTEGER NOT NULL DEFAULT 0,
            remote_size INTEGER NOT NULL DEFAULT 0,
            remote_mtime_ms INTEGER NOT NULL DEFAULT 0,
            remote_change_ms INTEGER NOT NULL DEFAULT 0,
            remote_file_id INTEGER NOT NULL DEFAULT 0,
            content_sha256 TEXT NOT NULL DEFAULT '',
            state TEXT NOT NULL DEFAULT 'synced',
            state_reason TEXT NOT NULL DEFAULT '',
            updated_at INTEGER NOT NULL,
            PRIMARY KEY (rule_id, rel_path),
            FOREIGN KEY (rule_id) REFERENCES sync_rules(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS sync_conflicts (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            rule_id TEXT NOT NULL,
            rel_path TEXT NOT NULL,
            conflict_copy_path TEXT NOT NULL,
            local_size INTEGER NOT NULL DEFAULT 0,
            local_mtime_ms INTEGER NOT NULL DEFAULT 0,
            remote_size INTEGER NOT NULL DEFAULT 0,
            remote_mtime_ms INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            resolved INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (rule_id) REFERENCES sync_rules(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS sync_runs (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            rule_id TEXT NOT NULL,
            trigger TEXT NOT NULL,
            started_at INTEGER NOT NULL,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL,
            uploaded INTEGER NOT NULL DEFAULT 0,
            downloaded INTEGER NOT NULL DEFAULT 0,
            ignored INTEGER NOT NULL DEFAULT 0,
            conflicts INTEGER NOT NULL DEFAULT 0,
            skipped INTEGER NOT NULL DEFAULT 0,
            errors INTEGER NOT NULL DEFAULT 0,
            FOREIGN KEY (rule_id) REFERENCES sync_rules(id) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS sync_run_items (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            run_id INTEGER NOT NULL,
            action TEXT NOT NULL,
            rel_path TEXT NOT NULL,
            detail TEXT NOT NULL,
            FOREIGN KEY (run_id) REFERENCES sync_runs(id) ON DELETE CASCADE
        );
        CREATE INDEX IF NOT EXISTS idx_sync_entries_state ON sync_entries(rule_id, state);
        CREATE INDEX IF NOT EXISTS idx_sync_conflicts_open ON sync_conflicts(rule_id, resolved);
        CREATE INDEX IF NOT EXISTS idx_sync_runs_rule ON sync_runs(rule_id, id DESC);
        CREATE INDEX IF NOT EXISTS idx_sync_run_items_run ON sync_run_items(run_id, id ASC);
        ",
    )
    .context("初始化同步状态表失败")?;
    Ok(conn)
}

fn map_rule(r: &rusqlite::Row<'_>) -> rusqlite::Result<RuleRow> {
    let dir_str: String = r.get(5)?;
    let fid_backoff: i64 = r.get(13)?;
    Ok(RuleRow {
        id: r.get(0)?,
        name: r.get(1)?,
        profile_id: r.get(2)?,
        remote_path: r.get(3)?,
        local_path: r.get(4)?,
        direction: SyncDirection::from_db(&dir_str),
        interval_mins: (r.get::<_, i64>(6)?).max(1) as u32,
        custom_ignore: r.get(7)?,
        enabled: r.get::<_, i64>(8)? != 0,
        last_sync_at: r.get(9)?,
        next_sync_at: r.get(10)?,
        last_status: r.get(11)?,
        last_message: r.get(12)?,
        backoff_step: fid_backoff.max(0) as u32,
        backoff_until: r.get(14)?,
        created_at: r.get(15)?,
    })
}

pub fn list_rules(conn: &Connection) -> Result<Vec<RuleRow>> {
    let mut stmt = conn.prepare(
        "SELECT id, name, profile_id, remote_path, local_path, direction, interval_mins,
                custom_ignore, enabled, last_sync_at, next_sync_at, last_status, last_message,
                backoff_step, backoff_until, created_at
         FROM sync_rules
         ORDER BY created_at DESC, id ASC",
    )?;
    let rows = stmt
        .query_map([], map_rule)?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_rule(conn: &Connection, id: &str) -> Result<Option<RuleRow>> {
    let row = conn
        .query_row(
            "SELECT id, name, profile_id, remote_path, local_path, direction, interval_mins,
                    custom_ignore, enabled, last_sync_at, next_sync_at, last_status, last_message,
                    backoff_step, backoff_until, created_at
             FROM sync_rules WHERE id = ?1",
            [id],
            map_rule,
        )
        .optional()?;
    Ok(row)
}

pub fn upsert_rule(conn: &Connection, rule: &RuleRow) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_rules (
            id, name, profile_id, remote_path, local_path, direction, interval_mins,
            custom_ignore, enabled, last_sync_at, next_sync_at, last_status, last_message,
            backoff_step, backoff_until, created_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
        ON CONFLICT(id) DO UPDATE SET
            name = excluded.name,
            profile_id = excluded.profile_id,
            remote_path = excluded.remote_path,
            local_path = excluded.local_path,
            direction = excluded.direction,
            interval_mins = excluded.interval_mins,
            custom_ignore = excluded.custom_ignore,
            enabled = excluded.enabled,
            next_sync_at = excluded.next_sync_at,
            last_status = excluded.last_status,
            last_message = excluded.last_message,
            backoff_step = excluded.backoff_step,
            backoff_until = excluded.backoff_until",
        params![
            rule.id,
            rule.name,
            rule.profile_id,
            rule.remote_path,
            rule.local_path,
            rule.direction.as_str(),
            i64::from(rule.interval_mins.max(1)),
            rule.custom_ignore,
            i64::from(rule.enabled),
            rule.last_sync_at,
            rule.next_sync_at,
            rule.last_status,
            rule.last_message,
            i64::from(rule.backoff_step),
            rule.backoff_until,
            rule.created_at,
        ],
    )?;
    Ok(())
}

pub fn delete_rule(conn: &Connection, rule_id: &str) -> Result<bool> {
    let n = conn.execute("DELETE FROM sync_rules WHERE id = ?1", [rule_id])?;
    Ok(n > 0)
}

pub fn set_rule_enabled(
    conn: &Connection,
    rule_id: &str,
    enabled: bool,
    now_sec: i64,
) -> Result<bool> {
    let Some(rule) = get_rule(conn, rule_id)? else {
        return Ok(false);
    };
    let next_at = if enabled {
        Some(now_sec + i64::from(rule.interval_mins.max(1)) * 60)
    } else {
        None
    };
    let status = if enabled { "idle" } else { "paused" };
    let msg = if enabled { "" } else { "已暂停" };
    conn.execute(
        "UPDATE sync_rules
         SET enabled = ?2, next_sync_at = ?3, backoff_step = 0, backoff_until = NULL,
             last_status = ?4, last_message = ?5
         WHERE id = ?1",
        params![rule_id, i64::from(enabled), next_at, status, msg],
    )?;
    Ok(true)
}

pub fn pause_rules_for_profile(conn: &Connection, profile_id: &str, reason: &str) -> Result<usize> {
    let n = conn.execute(
        "UPDATE sync_rules
         SET enabled = 0, next_sync_at = NULL, backoff_step = 0, backoff_until = NULL,
             last_status = 'paused', last_message = ?2
         WHERE profile_id = ?1 AND enabled = 1",
        params![profile_id, reason],
    )?;
    Ok(n)
}

#[allow(clippy::too_many_arguments)]
pub fn update_rule_run_state(
    conn: &Connection,
    rule_id: &str,
    last_sync_at: Option<i64>,
    next_sync_at: Option<i64>,
    last_status: &str,
    last_message: &str,
    backoff_step: u32,
    backoff_until: Option<i64>,
) -> Result<()> {
    conn.execute(
        "UPDATE sync_rules
         SET last_sync_at = COALESCE(?2, last_sync_at),
             next_sync_at = ?3,
             last_status = ?4,
             last_message = ?5,
             backoff_step = ?6,
             backoff_until = ?7
         WHERE id = ?1",
        params![
            rule_id,
            last_sync_at,
            next_sync_at,
            last_status,
            last_message,
            i64::from(backoff_step),
            backoff_until,
        ],
    )?;
    Ok(())
}

pub fn load_entries(conn: &Connection, rule_id: &str) -> Result<HashMap<String, EntryRow>> {
    let mut stmt = conn.prepare(
        "SELECT rule_id, rel_path, local_size, local_mtime_ms, remote_size, remote_mtime_ms,
                remote_change_ms, remote_file_id, content_sha256, state, state_reason, updated_at
         FROM sync_entries WHERE rule_id = ?1",
    )?;
    let mut map = HashMap::new();
    let rows = stmt.query_map([rule_id], |r| {
        Ok(EntryRow {
            rule_id: r.get(0)?,
            rel_path: r.get(1)?,
            local_size: r.get::<_, i64>(2)?.max(0) as u64,
            local_mtime_ms: r.get(3)?,
            remote_size: r.get::<_, i64>(4)?.max(0) as u64,
            remote_mtime_ms: r.get(5)?,
            remote_change_ms: r.get(6)?,
            remote_file_id: r.get::<_, i64>(7)? as u64,
            content_sha256: r.get(8)?,
            state: r.get(9)?,
            state_reason: r.get(10)?,
            updated_at: r.get(11)?,
        })
    })?;
    for row in rows {
        let e = row?;
        map.insert(e.rel_path.clone(), e);
    }
    Ok(map)
}

pub fn upsert_entry(conn: &Connection, e: &EntryRow) -> Result<()> {
    conn.execute(
        "INSERT INTO sync_entries (
            rule_id, rel_path, local_size, local_mtime_ms, remote_size, remote_mtime_ms,
            remote_change_ms, remote_file_id, content_sha256, state, state_reason, updated_at
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
        ON CONFLICT(rule_id, rel_path) DO UPDATE SET
            local_size = excluded.local_size,
            local_mtime_ms = excluded.local_mtime_ms,
            remote_size = excluded.remote_size,
            remote_mtime_ms = excluded.remote_mtime_ms,
            remote_change_ms = excluded.remote_change_ms,
            remote_file_id = excluded.remote_file_id,
            content_sha256 = excluded.content_sha256,
            state = excluded.state,
            state_reason = excluded.state_reason,
            updated_at = excluded.updated_at",
        params![
            e.rule_id,
            e.rel_path,
            e.local_size.min(i64::MAX as u64) as i64,
            e.local_mtime_ms,
            e.remote_size.min(i64::MAX as u64) as i64,
            e.remote_mtime_ms,
            e.remote_change_ms,
            e.remote_file_id as i64,
            e.content_sha256,
            e.state,
            e.state_reason,
            e.updated_at,
        ],
    )?;
    Ok(())
}

pub fn delete_entry(conn: &Connection, rule_id: &str, rel_path: &str) -> Result<()> {
    conn.execute(
        "DELETE FROM sync_entries WHERE rule_id = ?1 AND rel_path = ?2",
        params![rule_id, rel_path],
    )?;
    Ok(())
}

pub fn count_rule_stats(conn: &Connection, rule_id: &str) -> Result<(u64, usize, usize)> {
    let tracked: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sync_entries WHERE rule_id = ?1 AND state = 'synced'",
        [rule_id],
        |r| r.get(0),
    )?;
    let ignored: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sync_entries
         WHERE rule_id = ?1 AND state IN ('local_deleted_ignored', 'remote_deleted_ignored')",
        [rule_id],
        |r| r.get(0),
    )?;
    let conflicts: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sync_conflicts WHERE rule_id = ?1 AND resolved = 0",
        [rule_id],
        |r| r.get(0),
    )?;
    Ok((
        tracked.max(0) as u64,
        ignored.max(0) as usize,
        conflicts.max(0) as usize,
    ))
}

pub fn list_ignored(conn: &Connection, rule_id: &str) -> Result<Vec<IgnoredDeletionItem>> {
    let mut stmt = conn.prepare(
        "SELECT rel_path, state, local_size, remote_size, updated_at, state_reason
         FROM sync_entries
         WHERE rule_id = ?1 AND state IN ('local_deleted_ignored', 'remote_deleted_ignored')
         ORDER BY updated_at DESC, rel_path ASC",
    )?;
    let rows = stmt
        .query_map([rule_id], |r| {
            let state: String = r.get(1)?;
            let local_size = r.get::<_, i64>(2)?.max(0) as u64;
            let remote_size = r.get::<_, i64>(3)?.max(0) as u64;
            let (side, size) = if state == "local_deleted_ignored" {
                ("local".to_string(), remote_size)
            } else {
                ("remote".to_string(), local_size)
            };
            Ok(IgnoredDeletionItem {
                rel_path: r.get(0)?,
                side,
                size,
                detected_at: r.get(4)?,
                reason: r.get(5)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn list_conflicts(conn: &Connection, rule_id: &str) -> Result<Vec<SyncConflictItem>> {
    let mut stmt = conn.prepare(
        "SELECT id, rel_path, conflict_copy_path, local_size, local_mtime_ms,
                remote_size, remote_mtime_ms, created_at
         FROM sync_conflicts
         WHERE rule_id = ?1 AND resolved = 0
         ORDER BY created_at DESC, id DESC",
    )?;
    let rows = stmt
        .query_map([rule_id], |r| {
            Ok(SyncConflictItem {
                id: r.get(0)?,
                rel_path: r.get(1)?,
                conflict_copy_path: r.get(2)?,
                local_size: r.get::<_, i64>(3)?.max(0) as u64,
                local_mtime_ms: r.get(4)?,
                remote_size: r.get::<_, i64>(5)?.max(0) as u64,
                remote_mtime_ms: r.get(6)?,
                created_at: r.get(7)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_conflict(
    conn: &Connection,
    rule_id: &str,
    conflict_id: i64,
) -> Result<Option<ConflictRow>> {
    let row = conn
        .query_row(
            "SELECT id, rule_id, rel_path, conflict_copy_path, local_size, local_mtime_ms,
                    remote_size, remote_mtime_ms, created_at
             FROM sync_conflicts
             WHERE rule_id = ?1 AND id = ?2 AND resolved = 0",
            params![rule_id, conflict_id],
            |r| {
                Ok(ConflictRow {
                    id: r.get(0)?,
                    rule_id: r.get(1)?,
                    rel_path: r.get(2)?,
                    conflict_copy_path: r.get(3)?,
                    local_size: r.get::<_, i64>(4)?.max(0) as u64,
                    local_mtime_ms: r.get(5)?,
                    remote_size: r.get::<_, i64>(6)?.max(0) as u64,
                    remote_mtime_ms: r.get(7)?,
                    created_at: r.get(8)?,
                })
            },
        )
        .optional()?;
    Ok(row)
}

pub fn insert_conflict(conn: &Connection, c: &ConflictRow) -> Result<i64> {
    conn.execute(
        "INSERT INTO sync_conflicts (
            rule_id, rel_path, conflict_copy_path, local_size, local_mtime_ms,
            remote_size, remote_mtime_ms, created_at, resolved
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0)",
        params![
            c.rule_id,
            c.rel_path,
            c.conflict_copy_path,
            c.local_size.min(i64::MAX as u64) as i64,
            c.local_mtime_ms,
            c.remote_size.min(i64::MAX as u64) as i64,
            c.remote_mtime_ms,
            c.created_at,
        ],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn resolve_conflict(conn: &Connection, rule_id: &str, conflict_id: i64) -> Result<bool> {
    let n = conn.execute(
        "UPDATE sync_conflicts SET resolved = 1 WHERE rule_id = ?1 AND id = ?2",
        params![rule_id, conflict_id],
    )?;
    Ok(n > 0)
}

#[allow(clippy::too_many_arguments)]
pub fn insert_run_with_items(
    conn: &Connection,
    rule_id: &str,
    trigger: &str,
    started_at: i64,
    duration_ms: u64,
    status: &str,
    uploaded: u32,
    downloaded: u32,
    ignored: u32,
    conflicts: u32,
    skipped: u32,
    errors: u32,
    items: &[SyncRunItem],
) -> Result<i64> {
    conn.execute(
        "INSERT INTO sync_runs (
            rule_id, trigger, started_at, duration_ms, status,
            uploaded, downloaded, ignored, conflicts, skipped, errors
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            rule_id,
            trigger,
            started_at,
            duration_ms.min(i64::MAX as u64) as i64,
            status,
            i64::from(uploaded),
            i64::from(downloaded),
            i64::from(ignored),
            i64::from(conflicts),
            i64::from(skipped),
            i64::from(errors),
        ],
    )?;
    let run_id = conn.last_insert_rowid();
    {
        let mut stmt = conn.prepare(
            "INSERT INTO sync_run_items (run_id, action, rel_path, detail)
             VALUES (?1, ?2, ?3, ?4)",
        )?;
        for item in items.iter().take(MAX_RUN_ITEMS) {
            stmt.execute(params![
                run_id,
                item.action.as_str(),
                item.rel_path,
                item.detail,
            ])?;
        }
    }
    conn.execute(
        "DELETE FROM sync_runs
         WHERE rule_id = ?1 AND id NOT IN (
             SELECT id FROM sync_runs WHERE rule_id = ?1 ORDER BY id DESC LIMIT ?2
         )",
        params![rule_id, MAX_RUNS_PER_RULE as i64],
    )?;
    Ok(run_id)
}

pub fn list_runs(
    conn: &Connection,
    rule_id: &str,
    limit: usize,
) -> Result<(Vec<SyncRunSummary>, usize)> {
    let total: i64 = conn.query_row(
        "SELECT COUNT(*) FROM sync_runs WHERE rule_id = ?1",
        [rule_id],
        |r| r.get(0),
    )?;
    let cap = limit.clamp(1, MAX_RUNS_PER_RULE) as i64;
    let mut stmt = conn.prepare(
        "SELECT id, rule_id, trigger, started_at, duration_ms, status,
                uploaded, downloaded, ignored, conflicts, skipped, errors
         FROM sync_runs
         WHERE rule_id = ?1
         ORDER BY id DESC
         LIMIT ?2",
    )?;
    let mut runs = stmt
        .query_map(params![rule_id, cap], |r| {
            Ok(SyncRunSummary {
                id: r.get(0)?,
                rule_id: r.get(1)?,
                trigger: r.get(2)?,
                started_at: r.get(3)?,
                duration_ms: r.get::<_, i64>(4)?.max(0) as u64,
                status: r.get(5)?,
                uploaded: r.get::<_, i64>(6)?.max(0) as u32,
                downloaded: r.get::<_, i64>(7)?.max(0) as u32,
                ignored: r.get::<_, i64>(8)?.max(0) as u32,
                conflicts: r.get::<_, i64>(9)?.max(0) as u32,
                skipped: r.get::<_, i64>(10)?.max(0) as u32,
                errors: r.get::<_, i64>(11)?.max(0) as u32,
                items: Vec::new(),
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if !runs.is_empty() {
        let mut item_stmt = conn.prepare(
            "SELECT action, rel_path, detail
             FROM sync_run_items WHERE run_id = ?1 ORDER BY id ASC",
        )?;
        for run in &mut runs {
            run.items = item_stmt
                .query_map([run.id], |r| {
                    let act: String = r.get(0)?;
                    Ok(SyncRunItem {
                        action: SyncActionKind::from_db(&act),
                        rel_path: r.get(1)?,
                        detail: r.get(2)?,
                    })
                })?
                .collect::<std::result::Result<Vec<_>, _>>()?;
        }
    }
    Ok((runs, total.max(0) as usize))
}
