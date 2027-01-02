use super::*;
use serde_json::json;
use std::collections::HashSet;

fn hidden(v: &Value) -> bool {
    [
        "hidden",
        "synthetic",
        "thought",
        "isMeta",
        "isCompactSummary",
        "isVisibleInTranscriptOnly",
    ]
    .iter()
    .any(|&k| yes(&v[k]))
        || matches!(
            get(v, &["channel"]),
            "analysis" | "reasoning" | "commentary" | "tool"
        )
        || !v["tool_call"].is_null()
        || !v["function_call"].is_null()
}
fn final_answer(v: &Value) -> bool {
    matches!(get(v, &["phase"]), "" | "final" | "final_answer")
        && ["tool_calls", "toolCalls"]
            .iter()
            .all(|&s| !v[s].as_array().is_some_and(|a| !a.is_empty()))
}
fn text(v: &Value) -> String {
    let raw = if let Some(s) = v.as_str() {
        s.to_owned()
    } else {
        v.as_array()
            .into_iter()
            .flatten()
            .filter(|p| {
                matches!(get(p, &["type"]), "text" | "input_text" | "output_text") && !hidden(p)
            })
            .map(|p| get(p, &["text"]))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let t = if let Some((_, x)) = raw.split_once("<USER_REQUEST>") {
        // Keep text after an unclosed <USER_REQUEST> instead of erasing the message.
        x.split_once("</USER_REQUEST>").map_or(x, |p| p.0)
    } else {
        raw.as_str()
    };
    t.trim().to_owned()
}
fn message(role: &'static str, v: &Value, at: i64) -> Option<Event> {
    let value = ["content", "text", "message", "last_agent_message"]
        .iter()
        .map(|&k| text(&v[k]))
        .find(|s| !s.is_empty())?;
    Some(Event {
        role,
        text: value,
        at,
        failed: false,
    })
}
fn tool(v: &Value, at: i64) -> Option<Event> {
    let result = if v["result"].is_object() {
        &v["result"]
    } else {
        &v["tool_result"]
    };
    let exit = number(&v["exit_code"])
        .or_else(|| number(&v["exitCode"]))
        .or_else(|| number(&v["metadata"]["exit"]))
        .or_else(|| number(&result["exit_code"]));
    let status = get(v, &["status"]);
    let output = get(
        v,
        &[
            "aggregatedOutput",
            "aggregated_output",
            "output",
            "stdout",
            "content",
        ],
    );
    let raw = if output.is_empty() {
        get(result, &["output"])
    } else {
        output
    };
    let mut counts=rx!(r"(?i)\b(?:\d{1,7}\s+(?:tests?\s+)?(?:passed|failed|skipped|passing|failing|errors?)|(?:pass|fail|passed|failed|skipped|cancelled)\s*:?\s*\d{1,7})\b").find_iter(raw).take(12).map(|m|m.as_str().to_owned()).collect::<Vec<_>>();
    let failed = matches!(
        status,
        "failed"
            | "failed_execution"
            | "failure"
            | "error"
            | "cancelled"
            | "canceled"
            | "aborted"
            | "rejected"
            | "denied"
    ) || exit.is_some_and(|n| n != 0.)
        || rx!(r"(?i)\b([1-9]\d*\s+(tests?\s+)?failed|fail(ed)?\s*:?\s*[1-9]\d*|rolled\s+back|rollback\s+failed|transaction\s+rollback)\b|已回滚|执行回滚|发生回滚")
            .is_match(raw);
    if !failed
        && !matches!(
            status,
            "completed" | "success" | "succeeded" | "ok" | "done" | "finished"
        )
    {
        return None;
    }
    if counts.is_empty() && !failed {
        return None;
    }
    if let Some(code) = exit {
        counts.push(format!("退出码 {code}"))
    }
    if counts.is_empty() {
        counts.push("工具返回失败".into())
    }
    Some(Event {
        role: "tool",
        text: counts.join("，"),
        at,
        failed,
    })
}
fn append(events: &mut Vec<Event>, event: Option<Event>) {
    if let Some(e) = event {
        events.push(e)
    }
}
fn codex_event(item: &Value, kind: &str, at: i64) -> Option<Event> {
    if hidden(item) || !final_answer(item) {
        return None;
    }
    match kind {
        "userMessage" | "user_message" => message("user", item, at),
        "agentMessage" | "agent_message" => message("assistant", item, at),
        "message" if item["role"] == "user" => message("user", item, at),
        "message" if item["role"] == "assistant" => message("assistant", item, at),
        "commandExecution" | "exec_command_end" | "command_execution" => tool(item, at),
        _ => None,
    }
}
fn newest(root: &Path, name: &str) -> Result<Option<PathBuf>> {
    Ok(
        files(root, 0, |s| s.starts_with(name) && s.ends_with(".sqlite"))?
            .into_iter()
            .filter_map(|p| {
                let ver = p
                    .file_stem()?
                    .to_str()?
                    .strip_prefix(name)?
                    .parse::<usize>()
                    .ok()?;
                Some((ver, p))
            })
            .max()
            .map(|pair| pair.1),
    )
}
fn codex_markers(db: &Connection, id: Option<&str>) -> Result<HashMap<String, String>> {
    let mut all = markers(db, "thread_items", id)?;
    for table in ["thread_turns", "thread_history_projection_state"] {
        for (key, extra) in markers(db, table, id)? {
            if let Some(v) = all.get_mut(&key) {
                v.push('\n');
                v.push_str(&extra)
            }
        }
    }
    Ok(all)
}
fn trim_trailing_pending(events: &mut Vec<Event>) -> bool {
    if events
        .iter()
        .rev()
        .find(|e| e.role != "tool")
        .is_some_and(|e| e.role == "assistant")
    {
        return false;
    }
    if !events.iter().any(|e| e.role == "assistant") {
        return false;
    }
    while let Some(last) = events.last() {
        if last.role == "assistant" {
            break;
        }
        events.pop();
    }
    true
}
pub(super) fn scan_codex(root: &Path) -> Result<(Vec<Source>, Vec<String>)> {
    let mut warnings = vec![];
    let state = newest(root, "state_")?;
    let history = newest(root, "thread_history_")?;
    let mut known = match state.as_deref() {
        Some(p) => match with_db(p, |db| {
            let records=list(db,"threads","id title cwd created_at updated_at created_at_ms updated_at_ms archived source parent_id parent_thread_id rollout_path deleted deleted_at archived_at attached_thread_parent_id","",&[])?;
            let mut known = by_id(records, &["id"]);
            for table in ["thread_spawn_edges", "thread_spawn"] {
                if let Ok(edges) = list(db, table, "child_thread_id parent_thread_id", "", &[]) {
                    for edge in edges {
                        if let Some(v) = known.get_mut(get(&edge, &["child_thread_id"])) {
                            v["parent_thread_id"] = edge["parent_thread_id"].clone()
                        }
                    }
                }
            }
            Ok(known)
        }) {
            Ok(k) => k,
            Err(e) => {
                warnings.push(format!("Codex 状态库读取失败（{e}），将仅扫描会话文件"));
                HashMap::new()
            }
        },
        None => HashMap::new(),
    };
    let indexed = !known.is_empty();
    let marks = match history.as_deref() {
        Some(p) => match with_db(p, |db| codex_markers(db, None)) {
            Ok(m) => m,
            Err(e) => {
                warnings.push(format!("Codex 历史库读取失败（{e}），将仅扫描会话文件"));
                HashMap::new()
            }
        },
        None => HashMap::new(),
    };
    let explicit = known
        .iter()
        .filter_map(|(id, v)| {
            Some((
                basename(v["rollout_path"].as_str()?).to_lowercase(),
                id.clone(),
            ))
        })
        .collect::<HashMap<_, _>>();
    let mut paths = HashMap::new();
    for folder in ["archived_sessions", "sessions"] {
        for path in files(&root.join(folder), 4, |s| {
            s.ends_with(".jsonl") || s.ends_with(".jsonl.zst") || s.ends_with(".jsonl.zstd")
        })? {
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let base = name.split(".jsonl").next().unwrap_or("");
            let id = explicit
                .get(&name)
                .map(String::as_str)
                .or_else(|| {
                    rx!(r"(?i)[a-f\d]{8}(-[a-f\d]{4}){3}-[a-f\d]{12}$")
                        .find(base)
                        .map(|m| m.as_str())
                })
                .unwrap_or_else(|| base.trim_start_matches("rollout-"));
            if !valid_id(id) || (!indexed && !base.starts_with("rollout-") && id.len() != 36) {
                continue;
            }
            let v = known.entry(id.into()).or_insert_with(|| json!({}));
            let archived = folder == "archived_sessions";
            if !paths.contains_key(id) || archived == yes(&v["archived"]) {
                paths.insert(id.to_owned(), (path, archived));
            }
        }
    }
    if !indexed {
        for id in marks.keys().filter(|id| valid_id(id)) {
            known.entry(id.clone()).or_insert_with(|| json!({}));
        }
    }
    let mut found = vec![];
    for (id, mut v) in known {
        if removed(&v) {
            continue;
        }
        if let Ok(src) = serde_json::from_str::<Value>(get(&v, &["source"])) {
            for sub in ["subagent", "subAgent"] {
                for spawn in ["thread_spawn", "threadSpawn"] {
                    let parent = get(&src[sub][spawn], &["parent_thread_id", "parentThreadId"]);
                    if valid_id(parent) {
                        v["parent_thread_id"] = json!(parent)
                    }
                }
            }
        }
        let mut row = Source::from_row(Kind::Codex, root, &id, &v);
        let mut prefer_db = true;
        if let Some((p, archived)) = paths.get(&id) {
            row.add(p);
            row.task.archived |= archived;
            if let Some(mark) = marks.get(&id) {
                prefer_db = mark.contains("started_at")
                    || mark.contains("completed_at")
                    || mark.lines().count() > 1;
                let offset = mark
                    .lines()
                    .filter_map(|line| {
                        serde_json::from_str::<Value>(line)
                            .ok()?
                            .get("next_rollout_byte_offset")?
                            .as_u64()
                    })
                    .next();
                if let Some(offset) = offset {
                    if extension(p) == "jsonl"
                        && row
                            .signatures
                            .first()
                            .is_none_or(|v| !v.starts_with(&format!("{offset}-")))
                    {
                        prefer_db = false;
                    }
                }
            }
        }
        if let Some(mark) = marks.get(&id) {
            row.marker = mark.clone();
            if prefer_db || row.paths.is_empty() {
                row.db = history.clone()
            }
        }
        found.push(row);
    }
    Ok((found, warnings))
}
pub(super) fn read_history(row: &Source) -> Result<Vec<Event>> {
    with_db(row.db.as_deref().context(INDEX_ONLY)?, |db| {
        let id = &row.native;
        ensure!(
            codex_markers(db, Some(id))?.get(id) == Some(&row.marker),
            CHANGED
        );
        if columns(db, "thread_turns")?.iter().any(|k| k == "status") {
            let turns = list(db, "thread_turns", "status", "WHERE thread_id=?", &[id])?;
            ensure!(
                !turns.iter().any(|t| flagged(get(t, &["status"]))),
                INCOMPLETE
            );
        }
        let mut events = vec![];
        for r in sorted_records(db, "thread_items", "item_json", id)? {
            let v: Value = serde_json::from_str(get(&r, &["item_json"]))?;
            let kind = v["type"]
                .as_str()
                .unwrap_or_else(|| get(&r, &["item_type"]));
            append(
                &mut events,
                codex_event(&v, kind, time(&r, &["created_at_ms"])),
            );
        }
        if !events
            .iter()
            .rev()
            .find(|e| e.role != "tool")
            .is_some_and(|e| e.role == "assistant")
        {
            ensure!(trim_trailing_pending(&mut events), INCOMPLETE);
        }
        Ok(events)
    })
}
pub(super) fn rollout(row: &Source) -> Result<Vec<Event>> {
    let mut active = false;
    let mut seen = false;
    let mut events = vec![];
    let mut turn = vec![];
    let finish = |turn: &mut Vec<(bool, Event)>, events: &mut Vec<Event>| {
        let user = turn.iter().any(|(direct, e)| *direct && e.role == "user");
        let agent = turn
            .iter()
            .any(|(direct, e)| !*direct && e.role == "assistant");
        for (direct, e) in turn.drain(..) {
            if (e.role == "user" && !direct && user) || (e.role == "assistant" && direct && agent) {
                continue;
            }
            events.push(e)
        }
    };
    lines(row.paths.first().context(INDEX_ONLY)?, false, |r| {
        let item = &r["payload"];
        let kind = get(item, &["type"]);
        if r["type"] == "session_meta" {
            ensure!(item["id"] == row.native, INVALID);
            seen = true;
        } else if r["type"] == "event_msg" || r["type"] == "response_item" {
            let at = time(&r, &["timestamp"]);
            if matches!(kind, "task_started" | "turn_started") {
                finish(&mut turn, &mut events);
                active = true
            }
            if matches!(kind, "task_complete" | "turn_completed" | "turn_aborted") {
                if !turn.iter().any(|(_, e)| e.role == "assistant") {
                    if let Some(e) = message("assistant", item, at) {
                        turn.push((true, e))
                    }
                }
                finish(&mut turn, &mut events);
                active = false
            } else if let Some(e) = codex_event(item, kind, at) {
                turn.push((r["type"] == "event_msg", e))
            }
        }
        Ok(())
    })?;
    finish(&mut turn, &mut events);
    ensure!(seen, INCOMPLETE);
    if active
        || !events
            .iter()
            .rev()
            .find(|e| e.role != "tool")
            .is_some_and(|e| e.role == "assistant")
    {
        ensure!(trim_trailing_pending(&mut events), INCOMPLETE);
    }
    Ok(events)
}
pub(super) fn scan_claude(root: &Path) -> Result<Vec<Source>> {
    let dir = if root.ends_with("projects") {
        root.to_owned()
    } else {
        root.join("projects")
    };
    let mut found = vec![];
    for path in files(&dir, 4, |s| s.ends_with(".jsonl"))? {
        let id = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or_default();
        let child = path.parent().is_some_and(|d| d.ends_with("subagents"));
        if !valid_id(id) || child && !id.starts_with("agent-") {
            continue;
        }
        let mut meta = json!({});
        if child {
            meta["parent_id"] = json!(path
                .ancestors()
                .nth(2)
                .and_then(Path::file_name)
                .and_then(|s| s.to_str()));
        }
        let result = lines(&path, true, |v| {
            if !child && v["sessionId"].is_string() {
                ensure!(v["sessionId"] == id, INVALID)
            }
            for k in ["timestamp", "cwd"] {
                if meta[k].is_null() {
                    meta[k] = v[k].clone()
                }
            }
            if v["customTitle"].is_string() {
                meta["title"] = v["customTitle"].clone()
            }
            if !child
                && meta["title"].is_null()
                && v["type"] == "user"
                && !hidden(&v)
                && !yes(&v["isSidechain"])
            {
                let s = text(&v["message"]["content"]);
                if !s.is_empty() {
                    meta["title"] = json!(s)
                }
            }
            Ok(())
        });
        let mut row = Source::from_row(Kind::Claude, root, id, &meta);
        row.add(&path);
        if result.is_err() {
            row.task.reason = INCOMPLETE.into()
        }
        found.push(row)
    }
    Ok(found)
}
pub(super) fn read_claude(row: &Source) -> Result<Vec<Event>> {
    let child = !row.task.parent.is_empty();
    let mut records = vec![];
    let mut ids = HashMap::new();
    let mut leaf = None;
    lines(&row.paths[0], false, |v| {
        if !child && yes(&v["isSidechain"]) {
            return Ok(());
        }
        if v["sessionId"].is_string() {
            ensure!(
                if child {
                    row.paths[0]
                        .ancestors()
                        .nth(2)
                        .and_then(Path::file_name)
                        .and_then(|s| s.to_str())
                        == v["sessionId"].as_str()
                } else {
                    v["sessionId"] == row.native
                },
                INVALID
            );
        }
        if matches!(get(&v, &["type"]), "user" | "assistant") {
            leaf = Some(records.len())
        }
        if let Some(id) = v["uuid"].as_str() {
            ids.insert(id.to_string(), records.len());
        }
        records.push(v);
        Ok(())
    })?;
    let mut i = leaf.context(INCOMPLETE)?;
    let mut chain = vec![];
    if records[i].get("parentUuid").is_some() {
        let mut seen = HashSet::new();
        loop {
            ensure!(seen.insert(i), INVALID);
            chain.push(&records[i]);
            let Some(parent) = records[i]["parentUuid"].as_str() else {
                break;
            };
            if child && !ids.contains_key(parent) {
                break;
            }
            i = *ids.get(parent).context(INCOMPLETE)?;
        }
        chain.reverse();
    } else {
        chain.extend(records.iter())
    }
    let mut events = vec![];
    let mut awaiting = false;
    for v in chain {
        let m = &v["message"];
        if hidden(v) || hidden(m) || (m["role"].is_string() && m["role"] != v["type"]) {
            continue;
        }
        let at = time(v, &["timestamp"]);
        let parts = m["content"].as_array().into_iter().flatten();
        if v["type"] == "user" {
            if !child {
                if let Some(e) = message("user", m, at) {
                    events.push(e);
                    awaiting = true;
                }
            }
            for part in parts.filter(|p| p["type"] == "tool_result") {
                let result = &v["toolUseResult"];
                let failed = yes(&part["is_error"]) || yes(&result["interrupted"]);
                append(
                    &mut events,
                    tool(
                        &json!({"output":text(&part["content"]),"exitCode":result["exitCode"],"status":if failed{"failed"}else{"unknown"}}),
                        at,
                    ),
                );
            }
        } else if v["type"] == "assistant" {
            ensure!(
                !matches!(
                    get(m, &["stop_reason"]),
                    "max_tokens"
                        | "context_window_exceeded"
                        | "model_context_window_exceeded"
                        | "incomplete"
                ),
                INCOMPLETE
            );
            if yes(&v["isApiErrorMessage"]) || !m["error"].is_null() {
                append(&mut events, tool(&json!({"status":"failed"}), at));
                continue;
            }
            if m["stop_reason"] == "tool_use"
                || parts
                    .into_iter()
                    .any(|p| matches!(get(p, &["type"]), "tool_use" | "server_tool_use"))
                || flagged(get(m, &["status"]))
                || flagged(get(v, &["status"]))
            {
                awaiting = true;
                continue;
            }
            if final_answer(v) && final_answer(m) {
                if let Some(e) = message("assistant", m, at) {
                    events.push(e);
                    awaiting = false
                } else if m["stop_reason"] == "end_turn" {
                    awaiting = false
                }
            }
        }
    }
    if awaiting {
        ensure!(trim_trailing_pending(&mut events), INCOMPLETE);
    }
    ensure!(!events.is_empty(), INCOMPLETE);
    Ok(events)
}

fn zmarkers(db: &Connection, id: Option<&str>) -> Result<HashMap<String, String>> {
    let mut rows = markers(db, "message", id)?;
    for (id, s) in markers(db, "part", id)? {
        rows.entry(id).or_default().push_str(&s)
    }
    Ok(rows)
}
pub(super) fn scan_zcode(root: &Path) -> Result<(Vec<Source>, Vec<String>)> {
    let mut warnings = vec![];
    let index_path = root.join("v2/tasks-index.sqlite");
    let dbpath = root.join("cli/db/db.sqlite");
    let mut tasks = if index_path.exists() {
        match with_db(&index_path, |db| {
            Ok(by_id(list(db,"tasks","task_id id title name path cwd directory workspace_path created_at time_created updated_at time_updated deleted is_deleted deleted_at time_deleted archived is_archived archived_at time_archived parent_id status","",&[])?,&["task_id","id"]))
        }) {
            Ok(t) => t,
            Err(e) => {
                warnings.push(format!("ZCode 任务索引读取失败：{e}"));
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };
    let (mut sessions, marks) = if dbpath.exists() {
        match with_db(&dbpath, |db| {
            Ok((by_id(list(db,"session","id parent_id title directory project_id time_created time_updated version task_type time_archived time_deleted deleted deleted_at archived","",&[])?,&["id"]),zmarkers(db,None)?))
        }) {
            Ok(s) => s,
            Err(e) => {
                warnings.push(format!("ZCode 会话数据库读取失败：{e}"));
                (HashMap::new(), HashMap::new())
            }
        }
    } else {
        (HashMap::new(), HashMap::new())
    };
    let keys = tasks
        .keys()
        .chain(sessions.keys())
        .cloned()
        .collect::<HashSet<_>>();
    let mut found = vec![];
    for id in keys {
        let mut t = tasks.remove(&id).unwrap_or_else(|| json!({}));
        let s = sessions.remove(&id);
        if removed(&t) || s.as_ref().is_some_and(removed) {
            continue;
        }
        if let Some(v) = s.as_ref() {
            for k in [
                "parent_id",
                "title",
                "directory",
                "time_created",
                "time_updated",
                "time_archived",
                "archived",
            ] {
                if !v[k].is_null() && (k != "title" || t["title"].is_null()) {
                    t[k] = v[k].clone()
                }
            }
            if v["directory"].is_string() {
                t["cwd"] = v["directory"].clone()
            }
            if v["time_updated"].is_number() {
                t["updated_at"] = v["time_updated"].clone()
            }
        }
        let mut row = Source::from_row(Kind::ZCode, root, &id, &t);
        if let Some(s) = s {
            row.marker = digest(&(
                &s["time_updated"],
                &s["version"],
                &s["task_type"],
                marks.get(&id),
            ));
            row.db = Some(dbpath.clone());
            row.workflow = matches!(get(&s, &["task_type"]), "workflow_child" | "subagent_child");
        }
        found.push(row)
    }
    Ok((found, warnings))
}
fn visible(v: &Value) -> bool {
    let s = &v["semantics"];
    let origin = get(s, &["origin"]);
    let visibility = get(s, &["transcriptVisibility", "transcript_visibility"]);
    !hidden(v)
        && !matches!(origin, "system" | "developer")
        && !matches!(visibility, "hidden" | "private")
        && !matches!(
            get(s, &["kind"]),
            "todo_reminder" | "background_notification" | "compact_summary" | "context_summary"
        )
        && (origin != "agent_runtime"
            || (v["role"] == "assistant"
                && s["kind"] == "assistant_response"
                && visibility == "visible"))
}
pub(super) fn read_zcode(row: &Source) -> Result<Vec<Event>> {
    with_db(row.db.as_deref().context(INDEX_ONLY)?, |db| {
        let id = &row.native;
        let meta = list(
            db,
            "session",
            "id version task_type time_updated time_deleted deleted deleted_at",
            "WHERE id=?",
            &[id],
        )?;
        let s = meta.first().context(CHANGED)?;
        ensure!(
            !removed(s)
                && digest(&(
                    &s["time_updated"],
                    &s["version"],
                    &s["task_type"],
                    zmarkers(db, Some(id))?.get(id)
                )) == row.marker,
            CHANGED
        );
        let mut parts = HashMap::<String, Vec<(Value, i64)>>::new();
        for p in sorted_records(db, "part", "data", id)? {
            let v: Value = serde_json::from_str(get(&p, &["data"]))?;
            if visible(&v) {
                parts
                    .entry(get(&p, &["message_id"]).into())
                    .or_default()
                    .push((v, time(&p, &["time_created"])))
            }
        }
        let mut events = vec![];
        let mut awaiting = false;
        for m in sorted_records(db, "message", "data", id)? {
            let v: Value = serde_json::from_str(get(&m, &["data"]))?;
            if !visible(&v) {
                continue;
            }
            let role = match get(&v, &["role"]) {
                "user" if !row.workflow => "user",
                "assistant" => "assistant",
                _ => continue,
            };
            let segments = parts.remove(get(&m, &["id"])).unwrap_or_default();
            let called =
                segments.iter().any(|(p, _)| p["type"] == "tool") || v["finish"] == "tool-calls";
            if role == "assistant"
                && v["time"]["completed"].is_null()
                && v["finish"].is_null()
                && v["error"].is_null()
                && !segments.iter().any(|(p, _)| p["type"] == "step-finish")
            {
                ensure!(segments.is_empty(), INCOMPLETE);
                awaiting = true;
                continue;
            }
            let done = role == "assistant" && !called && final_answer(&v) && v["error"].is_null();
            if role == "user" {
                awaiting = true
            }
            if done {
                awaiting = false
            }
            let mut collected = vec![];
            let mut at = time(&m, &["time_created"]);
            for (p, t) in segments {
                if t != 0 {
                    at = t
                }
                if p["type"] == "text" && (role == "user" || done) {
                    collected.push(text(&p["text"]))
                }
                if p["type"] == "tool" {
                    ensure!(!flagged(get(&p["state"], &["status"])), INCOMPLETE);
                    append(&mut events, tool(&p["state"], at));
                }
            }
            if !collected.is_empty() {
                events.push(Event {
                    role,
                    text: collected.join("\n"),
                    at,
                    failed: false,
                })
            }
        }
        if awaiting {
            ensure!(trim_trailing_pending(&mut events), INCOMPLETE);
        }
        ensure!(!events.is_empty(), INCOMPLETE);
        Ok(events)
    })
}
fn truncated(v: &Value) -> bool {
    yes(&v["truncated"])
        || yes(&v["is_truncated"])
        || yes(&v["content_truncated"])
        || yes(&v["metadata"]["truncated"])
        || ["truncated_fields", "truncatedFields"]
            .iter()
            .any(|&f| v[f].to_string().contains("content") || v[f].to_string().contains("text"))
        || ["type", "step_type", "status"]
            .iter()
            .any(|&k| v[k] == "truncated")
        || rx!(r"(?im)(?:^|\n)\s*(?:\[truncated(?:\s+for\s+length)?\]|<truncated\s*/?>|…\s*\(truncated\))\s*$")
            .is_match(get(v, &["content", "text", "output"]))
}
pub(super) fn scan_antigravity(root: &Path) -> Result<(Vec<Source>, Vec<String>)> {
    let mut warnings = vec![];
    let summaries_db = root.join("conversation_summaries.db");
    let mut known = if summaries_db.exists() {
        match with_db(&summaries_db, |db| {
            Ok(by_id(list(db,"conversation_summaries","conversation_id cascade_id id title name preview parent_conversation_id parent_cascade_id parent_id created_at start_time started_at updated_at last_modified last_modified_at last_modified_time last_user_input_time modified_at step_count num_steps cwd workspace_path project project_name deleted deleted_at archived is_archived workspace_uris project_id not_fully_idle status killed","",&[])?,&["conversation_id","cascade_id","id"]))
        }) {
            Ok(k) => k,
            Err(e) => {
                warnings.push(format!("Antigravity 摘要库读取失败（{e}），将仅扫描目录"));
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };
    let brain = root.join("brain");
    if let Ok(_hold) = valid_dir(&brain) {
        for (i, e) in fs::read_dir(&brain)?.enumerate() {
            ensure!(i < 50000, OVERSIZE);
            let e = e?;
            let id = e.file_name().to_string_lossy().to_string();
            if e.file_type()?.is_dir() && valid_id(&id) {
                known.entry(id).or_insert_with(|| json!({}));
            }
        }
    }
    let mut projects: HashMap<String, HashSet<String>> = HashMap::new();
    for v in known.values().filter(|v| !removed(v)) {
        if let Some(id) = v["project_id"].as_str() {
            projects
                .entry(id.into())
                .or_default()
                .extend(project_paths(v));
        }
    }
    let mut found = vec![];
    for (id, mut v) in known {
        if removed(&v) {
            continue;
        }
        if let Some(paths) = projects.get(get(&v, &["project_id"])) {
            if paths.len() == 1 && project_paths(&v).is_empty() {
                v["cwd"] = json!(paths.iter().next())
            }
        }
        let mut row = Source::from_row(Kind::Antigravity, root, &id, &v);
        let folder = brain.join(&id).join(".system_generated/logs");
        row.add(&folder.join("transcript.jsonl"));
        row.add(&folder.join("transcript_full.jsonl"));
        if row.paths.is_empty() && v == json!({}) {
            continue;
        }
        if yes(&v["not_fully_idle"]) || flagged(get(&v, &["status"])) {
            row.task.reason = INCOMPLETE.into()
        }
        row.marker = digest(&(&v["step_count"], &v["num_steps"]));
        for p in &row.paths {
            if row.title_rank > 0 {
                break;
            }
            let _ = lines(p, true, |item| {
                if row.title_rank == 0
                    && !hidden(&item)
                    && !truncated(&item)
                    && matches!(
                        get(&item, &["step_type", "type", "role"]),
                        "user" | "user_input"
                    )
                    && matches!(
                        get(&item, &["source"]),
                        "" | "user" | "operator" | "user_explicit"
                    )
                {
                    if let Some(e) = message("user", &item, 0) {
                        let (title, secret) = privacy::metadata(&e.text);
                        row.task.title = title;
                        row.restricted |= secret;
                        row.title_rank = 1;
                    }
                }
                Ok(())
            });
        }
        found.push(row);
    }
    Ok((found, warnings))
}
fn transcript(path: &Path) -> Result<Vec<Event>> {
    let mut steps = vec![];
    lines(path, false, |v| {
        if !hidden(&v) {
            steps.push((v["step_index"].as_i64().unwrap_or(steps.len() as i64), v))
        }
        Ok(())
    })?;
    steps.sort_by_key(|(i, _)| *i);
    let mut events = vec![];
    let mut awaiting = false;
    for (_, v) in steps {
        let at = time(&v, &["created_at", "timestamp"]);
        let source = get(&v, &["source"]);
        let status = get(&v, &["status"]).to_ascii_lowercase();
        let ok = matches!(
            status.as_str(),
            "" | "completed" | "success" | "succeeded" | "ok" | "done" | "finished"
        );
        let kind = get(&v, &["step_type", "type", "role"]).to_ascii_lowercase();
        if matches!(
            kind.as_str(),
            "generic" | "tool" | "tool_result" | "run_command"
        ) {
            if matches!(source, "" | "tool" | "model") {
                if let Some(mut e) = tool(&v, at) {
                    if truncated(&v) {
                        if !e.failed {
                            continue;
                        }
                        e.text = "工具返回失败".into()
                    }
                    events.push(e)
                }
            }
            continue;
        }
        ensure!(!truncated(&v), INCOMPLETE);
        let role = match kind.as_str() {
            "user" | "user_input"
                if matches!(source, "" | "user_explicit" | "user" | "operator") && ok =>
            {
                "user"
            }
            "planner_response" | "agent_response" | "assistant"
                if matches!(source, "" | "model" | "assistant" | "agent") && final_answer(&v) =>
            {
                if !ok {
                    awaiting |= flagged(&status);
                    continue;
                }
                "assistant"
            }
            _ => continue,
        };
        if let Some(e) = message(role, &v, at) {
            awaiting = role == "user";
            events.push(e)
        }
    }
    if awaiting {
        trim_trailing_pending(&mut events);
    }
    ensure!(
        !events.is_empty(),
        "正文缺少最后一轮的最终答复，请补齐后重新扫描"
    );
    Ok(events)
}
pub(super) fn read_antigravity(row: &Source) -> Result<Vec<Event>> {
    let mut last = anyhow::anyhow!(INCOMPLETE);
    for path in &row.paths {
        match transcript(path) {
            Ok(v) => return Ok(v),
            Err(e) => last = e,
        }
    }
    Err(last)
}
