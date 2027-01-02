//! The scanner only retains source locators in this process. Paths in transcripts
//! cannot select source files, including Codex's absolute rollout_path column.
use super::*;
use crate::session::{local_file, pinned_local};
use rusqlite::{Connection, OpenFlags};
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    time::UNIX_EPOCH,
};
mod exports;
mod transcripts;
use exports::*;
use transcripts::*;

const MIB: u64 = 1024 * 1024;
const INCOMPLETE: &str = "会话正文不完整或仍在写入，请稍后刷新";
const CHANGED: &str = "会话来源已变化，请重新扫描";
const OVERSIZE: &str = "会话来源超过读取上限";
const INDEX_ONLY: &str = "仅索引，找不到可读取的会话正文";
const INVALID: &str = "会话来源格式不受支持或已损坏";

#[derive(Clone, Default)]
pub(super) struct Source {
    pub task: Task,
    pub hint: String,
    pub restricted: bool,
    native: String,
    paths: Vec<PathBuf>,
    signatures: Vec<String>,
    db: Option<PathBuf>,
    marker: String,
    export_hash: String,
    workflow: bool,
    title_rank: usize,
}
#[derive(Default)]
pub(super) struct Event {
    pub role: &'static str,
    pub text: String,
    pub at: i64,
    pub failed: bool,
}
pub(super) fn valid_dir(path: &Path) -> Result<Vec<File>> {
    let dummy = path.join("session");
    local_file(dummy.to_str().context(INVALID)?)?;
    pinned_local(&dummy, false)
}
fn checked(path: &Path) -> Result<Vec<File>> {
    local_file(path.to_str().context(INVALID)?)?;
    let handles = pinned_local(path, true)?;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION,
    };
    let mut meta = BY_HANDLE_FILE_INFORMATION::default();
    let file = handles.last().context(INVALID)?;
    // Reject hard links too. A design note must not alias an unrelated file.
    ensure!(
        unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut meta) } != 0
            && meta.nNumberOfLinks == 1,
        INVALID
    );
    Ok(handles)
}
pub(super) fn validate_root(kind: Kind, path: &Path) -> Result<()> {
    if kind == Kind::ChatGpt
        && matches!(extension(path).as_str(), "zip" | "json")
        && checked(path).is_ok()
    {
        return Ok(());
    }
    valid_dir(path)?;
    Ok(())
}
fn extension(p: &Path) -> String {
    p.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}
fn stamp(file: &File) -> Result<String> {
    let m = file.metadata()?;
    Ok(format!(
        "{}-{:?}-{:?}",
        m.len(),
        m.modified()?,
        m.created()?
    ))
}
fn file_mark(path: &Path) -> Option<String> {
    stamp(checked(path).ok()?.last()?).ok()
}
fn mtime(f: &File) -> i64 {
    f.metadata()
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64)
}
fn files(root: &Path, depth: usize, accept: impl Fn(&str) -> bool) -> Result<Vec<PathBuf>> {
    let mut found = vec![];
    let mut pending = vec![(root.to_owned(), depth)];
    let mut count = 0;
    while let Some((dir, left)) = pending.pop() {
        let Ok(_handles) = valid_dir(&dir) else {
            continue;
        };
        for entry in fs::read_dir(&dir)? {
            count += 1;
            ensure!(count <= 60_000, OVERSIZE);
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
            let t = entry.file_type()?;
            if t.is_dir()
                && left > 0
                && !name.starts_with('.')
                && !matches!(
                    name.as_str(),
                    "media"
                        | "attachments"
                        | "memory"
                        | "backup"
                        | "backups"
                        | "archives"
                        | "archive"
                )
            {
                pending.push((entry.path(), left - 1));
            } else if t.is_file() && accept(&name) {
                found.push(entry.path())
            }
        }
    }
    found.sort();
    Ok(found)
}
fn lines(path: &Path, prefix: bool, mut consume: impl FnMut(Value) -> Result<()>) -> Result<()> {
    let h = checked(path)?;
    let file = h.last().context(INVALID)?;
    ensure!(file.metadata()?.len() <= 160 * MIB, OVERSIZE);
    let stream: Box<dyn Read> = if matches!(extension(path).as_str(), "zst" | "zstd") {
        Box::new(
            ruzstd::decoding::StreamingDecoder::new(file).map_err(|_| anyhow::anyhow!(INVALID))?,
        )
    } else {
        Box::new(file)
    };
    let limit = if prefix { 128 * 1024 } else { 160 * MIB };
    let mut reader = BufReader::new(stream.take(limit + 1));
    let mut bytes = 0;
    let mut count = 0;
    let start = std::time::Instant::now();
    loop {
        let mut line = String::new();
        let n = (&mut reader).take(12 * MIB + 1).read_line(&mut line)?;
        if n == 0 {
            break;
        }
        bytes += n as u64;
        if prefix && bytes > limit {
            break;
        }
        count += 1;
        ensure!(
            start.elapsed().as_secs() < 60
                && n as u64 <= 12 * MIB
                && bytes <= limit
                && count <= 150_000,
            OVERSIZE
        );
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = serde_json::from_str(line.trim_start_matches('\u{feff}'))
            .map_err(|_| anyhow::anyhow!(INCOMPLETE))?;
        ensure!(value.is_object(), INVALID);
        consume(value)?;
    }
    Ok(())
}
fn get<'a>(v: &'a Value, fields: &[&str]) -> &'a str {
    fields
        .iter()
        .find_map(|&k| v[k].as_str().filter(|s| !s.is_empty()))
        .unwrap_or("")
}
fn yes(v: &Value) -> bool {
    v == true || v == 1 || v == "1" || v == "true"
}
fn number(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}
fn time(v: &Value, fields: &[&str]) -> i64 {
    fields
        .iter()
        .find_map(|&k| {
            let t = &v[k];
            if let Some(n) = number(t) {
                Some(if n > 100_000_000_000. {
                    (n / 1000.) as i64
                } else {
                    n as i64
                })
            } else {
                chrono::DateTime::parse_from_rfc3339(t.as_str()?)
                    .ok()
                    .map(|x| x.timestamp())
            }
        })
        .unwrap_or_default()
}
fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}
fn removed(v: &Value) -> bool {
    yes(&v["deleted"])
        || yes(&v["is_deleted"])
        || ["deleted_at", "time_deleted"]
            .iter()
            .any(|&k| !v[k].is_null() && v[k] != 0 && v[k] != "")
        || matches!(get(v, &["status"]), "deleted" | "removed")
}
fn absolute(value: &str) -> Option<String> {
    if value
        .chars()
        .any(|c| c.is_control() || ('\u{202a}'..='\u{202e}').contains(&c))
    {
        return None;
    }
    let path = if value.starts_with("file:") {
        url::Url::parse(value)
            .ok()?
            .to_file_path()
            .ok()?
            .to_string_lossy()
            .to_string()
    } else {
        value.trim_start_matches(r"\\?\").to_owned()
    };
    if path.len() > 2048 || !(Path::new(&path).is_absolute() || path.starts_with('/')) {
        return None;
    }
    Some(path)
}
fn basename(s: &str) -> &str {
    s.trim_end_matches(['\\', '/'])
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
}
fn project_paths(v: &Value) -> Vec<String> {
    let raw = get(v, &["workspace_uris"]);
    let mut values =
        serde_json::from_str::<Vec<String>>(raw).unwrap_or_else(|_| vec![raw.to_string()]);
    let fallback = get(v, &["cwd", "directory", "workspace_path", "path"]);
    if !values.iter().any(|p| absolute(p).is_some()) {
        values.push(fallback.into());
    }
    let mut paths = Vec::new();
    for p in values.iter().filter_map(|p| absolute(p)).take(32) {
        if !paths.contains(&p) {
            paths.push(p)
        }
    }
    paths
}
impl Source {
    fn from_row(kind: Kind, root: &Path, id: &str, v: &Value) -> Self {
        let scope = if matches!(kind, Kind::ChatGpt | Kind::Antigravity) {
            String::new()
        } else {
            root.to_string_lossy().to_lowercase()
        };
        let hash_id = |item: &str| digest(&(kind, &scope, item));
        let key = hash_id(id);
        let paths = project_paths(v);
        let name = paths.first().map(String::as_str).unwrap_or_else(|| {
            get(
                v,
                &[
                    "project_name",
                    "project",
                    "cwd",
                    "directory",
                    "workspace_path",
                    "path",
                ],
            )
        });
        let parent = get(
            v,
            &[
                "parent_id",
                "parent_conversation_id",
                "parent_cascade_id",
                "parent_thread_id",
                "attached_thread_parent_id",
            ],
        );
        let mut title = get(v, &["title", "name", "customTitle"]);
        let mut rank = 3;
        if title.is_empty() || title == id {
            title = get(v, &["preview"]);
            rank = 2;
        }
        if title.is_empty() || title == id {
            rank = 0;
            title = if kind == Kind::Antigravity {
                "未命名会话"
            } else {
                id
            };
        }
        let (title, secret) = privacy::metadata(title);
        let (project, p_secret) = privacy::metadata(basename(name));
        let task = Task {
            id: Ref { key, revision: 1 },
            kind,
            title,
            project,
            paths,
            uuid: if kind == Kind::Antigravity && id.len() == 36 {
                id.into()
            } else {
                String::new()
            },
            parent: if valid_id(parent) {
                hash_id(parent)
            } else {
                String::new()
            },
            started: time(
                v,
                &[
                    "created_at_ms",
                    "created_at",
                    "time_created",
                    "started_at",
                    "start_time",
                    "create_time",
                    "timestamp",
                ],
            ),
            updated: time(
                v,
                &[
                    "updated_at_ms",
                    "updated_at",
                    "time_updated",
                    "update_time",
                    "last_modified_at",
                    "last_modified_time",
                    "last_modified",
                    "modified_at",
                    "last_user_input_time",
                ],
            ),
            archived: yes(&v["archived"])
                || yes(&v["is_archived"])
                || time(v, &["archived_at", "time_archived"]) != 0
                || v["status"] == "archived",
            ..Default::default()
        };
        Self {
            task,
            native: id.into(),
            restricted: secret || p_secret,
            title_rank: rank,
            ..Default::default()
        }
    }
    fn add(&mut self, p: &Path) {
        if let Some(mark) = file_mark(p) {
            self.paths.push(p.to_path_buf());
            self.signatures.push(mark)
        }
    }
    fn finish(&mut self) {
        if self.paths.is_empty() && self.db.is_none() {
            self.task.reason = INDEX_ONLY.into()
        }
        if !self.task.reason.is_empty() {
            self.task.state = State::Unavailable;
        }
        self.hint = if !self.export_hash.is_empty() {
            self.export_hash.clone()
        } else {
            digest(&(
                &self.signatures,
                &self.marker,
                self.task.updated,
                &self.task.reason,
                &self.task.paths,
                self.restricted,
            ))
        };
    }
    pub(super) fn merge(&mut self, mut other: Self) {
        let best = |s: &Self| {
            (
                s.task.state != State::Unavailable,
                s.task.updated,
                s.paths.len(),
            )
        };
        if best(&other) > best(self) {
            std::mem::swap(self, &mut other)
        }
        if self.task.kind == Kind::Antigravity {
            if other.title_rank > self.title_rank {
                self.task.title = other.task.title;
                self.title_rank = other.title_rank;
            }
            if self.task.paths.is_empty() {
                self.task.paths = other.task.paths;
                self.task.project = other.task.project;
            }
            if self.task.parent.is_empty() {
                self.task.parent = other.task.parent;
            }
            self.restricted |= other.restricted;
            self.finish()
        }
    }
    pub(super) fn read(&self) -> Result<Vec<Event>> {
        let check = || -> Result<()> {
            for (p, mark) in self.paths.iter().zip(&self.signatures) {
                ensure!(file_mark(p).as_ref() == Some(mark), CHANGED);
            }
            Ok(())
        };
        check()?;
        let events = match self.task.kind {
            Kind::ChatGpt => read_export(self)?,
            Kind::Codex if self.db.is_some() => read_history(self)?,
            Kind::Codex => rollout(self)?,
            Kind::ZCode => read_zcode(self)?,
            Kind::Claude => read_claude(self)?,
            Kind::Antigravity => read_antigravity(self)?,
        };
        check()?;
        ensure!(!events.is_empty(), INCOMPLETE);
        ensure!(
            events.len() <= 50_000
                && events.iter().all(|e| e.text.len() <= 2_000_000)
                && events.iter().map(|e| e.text.chars().count()).sum::<usize>() <= 8 * 1024 * 1024,
            OVERSIZE
        );
        Ok(events)
    }
}
pub(super) fn scan(kind: Kind, root: &Path) -> Result<(Vec<Source>, Vec<String>)> {
    validate_root(kind, root)?;
    let (mut rows, warnings) = match kind {
        Kind::Codex => scan_codex(root)?,
        Kind::ZCode => scan_zcode(root)?,
        Kind::Claude => (scan_claude(root)?, vec![]),
        Kind::Antigravity => scan_antigravity(root)?,
        Kind::ChatGpt => scan_export(root)?,
    };
    for row in &mut rows {
        row.finish()
    }
    Ok((rows, warnings))
}
// Every possible SQLite sidecar is held in place before a connection is opened.
// immutable=1 prevents read-only SQLite from creating a shared-memory file.
fn with_db<T>(path: &Path, run: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let files = checked(path)?;
    let file = files.last().context(INVALID)?;
    let original = stamp(file)?;
    ensure!(file.metadata()?.len() <= 8192 * MIB, OVERSIZE);
    let mut sides = vec![];
    for suffix in ["-wal", "-shm", "-journal"] {
        let p = PathBuf::from(format!("{}{suffix}", path.display()));
        if !p.try_exists()? {
            sides.push(None);
            continue;
        }
        let held = checked(&p)?;
        ensure!(
            held.last().context(INVALID)?.metadata()?.len() <= 1024 * MIB,
            OVERSIZE
        );
        sides.push(Some(held));
    }
    ensure!(
        sides[0].is_some() == sides[1].is_some() && sides[2].is_none(),
        INCOMPLETE
    );
    let mut uri = url::Url::from_file_path(path).map_err(|_| anyhow::anyhow!(INVALID))?;
    if sides[0].is_none() {
        uri.set_query(Some("immutable=1"))
    }
    let conn = Connection::open_with_flags(
        uri.as_str(),
        OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_URI
            | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA busy_timeout=1000; PRAGMA temp_store=MEMORY; BEGIN")?;
    let result = run(&conn)?;
    if sides[0].is_none() {
        ensure!(stamp(file)? == original, CHANGED)
    }
    Ok(result)
}
fn columns(db: &Connection, table: &str) -> Result<Vec<String>> {
    let mut q = db.prepare("SELECT name FROM pragma_table_info(?)")?;
    let names = q
        .query_map([table], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(names)
}
fn query(db: &Connection, sql: &str, params: &[&str]) -> Result<Vec<Value>> {
    use rusqlite::types::ValueRef;
    let mut stmt = db.prepare(sql)?;
    let names = stmt
        .column_names()
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>();
    let mut result = vec![];
    let mut size = 0u64;
    let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
    while let Some(row) = rows.next()? {
        let mut obj = serde_json::Map::new();
        for (i, k) in names.iter().enumerate() {
            let v = match row.get_ref(i)? {
                ValueRef::Integer(n) => Value::from(n),
                ValueRef::Real(n) => Value::from(n),
                ValueRef::Text(s) => {
                    size += s.len() as u64;
                    ensure!(s.len() as u64 <= 12 * MIB && size <= 160 * MIB, OVERSIZE);
                    Value::from(std::str::from_utf8(s)?)
                }
                _ => continue,
            };
            obj.insert(k.clone(), v);
        }
        ensure!(result.len() < 100_000, OVERSIZE);
        result.push(Value::Object(obj));
    }
    Ok(result)
}
// SQL identifiers are exclusively literal allowlists below. No source string
// becomes an SQL identifier, ordering clause or expression.
fn list(
    db: &Connection,
    table: &str,
    allowed: &str,
    where_clause: &str,
    args: &[&str],
) -> Result<Vec<Value>> {
    let cols = columns(db, table)?;
    let sel = allowed
        .split_ascii_whitespace()
        .filter(|k| cols.iter().any(|c| c == k))
        .map(|k| format!("\"{k}\""))
        .collect::<Vec<_>>()
        .join(",");
    ensure!(!sel.is_empty(), INVALID);
    query(
        db,
        &format!("SELECT {sel} FROM {table} {where_clause} LIMIT 50000"),
        args,
    )
}
fn sorted_records(db: &Connection, table: &str, field: &str, id: &str) -> Result<Vec<Value>> {
    let cols = columns(db, table)?;
    let (fields, order, key) = if table == "thread_items" {
        (
            "item_id item_type item_json created_at_ms rollout_ordinal",
            "rollout_ordinal created_at_ms item_id",
            "thread_id",
        )
    } else {
        (
            "id message_id data time_created sequence",
            "sequence time_created id",
            "session_id",
        )
    };
    let pick = |s: &str| {
        s.split_ascii_whitespace()
            .filter(|k| cols.iter().any(|c| c == k))
            .map(|k| format!("\"{k}\""))
            .collect::<Vec<_>>()
            .join(",")
    };
    let sort = pick(order);
    let order = if sort.is_empty() {
        String::new()
    } else {
        format!("ORDER BY {sort}")
    };
    let summary=query(db,&format!("SELECT COUNT(*) AS count, SUM(length({field})) AS size, MAX(length({field})) AS biggest FROM {table} WHERE {key}=?"),&[id])?;
    ensure!(
        summary[0]["count"].as_u64().unwrap_or_default() <= 100_000
            && summary[0]["size"].as_u64().unwrap_or_default() <= 160 * MIB
            && summary[0]["biggest"].as_u64().unwrap_or_default() <= 12 * MIB,
        OVERSIZE
    );
    query(
        db,
        &format!("SELECT {} FROM {table} WHERE {key}=? {order}", pick(fields)),
        &[id],
    )
}
fn markers(db: &Connection, table: &str, id: Option<&str>) -> Result<HashMap<String, String>> {
    let fields = columns(db, table)?;
    let key = if table.starts_with("thread_") {
        "thread_id"
    } else {
        "session_id"
    };
    if !fields.iter().any(|f| f == key) {
        return Ok(HashMap::new());
    }
    let agg = [
        "updated_at_ordinal",
        "rollout_ordinal",
        "completed_at",
        "started_at",
        "time_updated",
        "time_created",
        "sequence",
        "next_rollout_byte_offset",
        "next_rollout_ordinal",
    ]
    .iter()
    .filter(|s| fields.iter().any(|f| f == **s))
    .map(|s| format!(",MAX({s}) AS {s}"))
    .collect::<String>();
    let expr = if id.is_some() {
        format!("WHERE {key}=?")
    } else {
        String::new()
    };
    let sql =
        format!("SELECT {key},COUNT(*) AS n{agg} FROM {table} {expr} GROUP BY {key} LIMIT 50000");
    Ok(query(db, &sql, &id.into_iter().collect::<Vec<_>>())?
        .into_iter()
        .map(|row| (get(&row, &[key]).into(), row.to_string()))
        .collect())
}
fn by_id(values: Vec<Value>, fields: &[&str]) -> HashMap<String, Value> {
    values
        .into_iter()
        .filter_map(|v| {
            let id = get(&v, fields).to_owned();
            valid_id(&id).then_some((id, v))
        })
        .collect()
}
fn flagged(s: &str) -> bool {
    matches!(
        s,
        "running" | "in_progress" | "pending" | "active" | "streaming"
    )
}

pub(super) fn document(path: &Path) -> Result<Event> {
    let held = checked(path)?;
    let file = held.last().context(INVALID)?;
    let mark = stamp(file)?;
    ensure!(file.metadata()?.len() <= MIB, OVERSIZE);
    let mut raw = String::new();
    file.take(MIB + 1).read_to_string(&mut raw)?;
    ensure!(
        raw.len() as u64 <= MIB && !raw.contains('\0') && stamp(file)? == mark,
        CHANGED
    );
    Ok(Event {
        role: "document",
        text: format!("{}\n{}", basename(&path.to_string_lossy()), raw),
        at: mtime(file),
        failed: false,
    })
}
