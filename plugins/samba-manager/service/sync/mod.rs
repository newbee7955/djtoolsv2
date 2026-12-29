pub mod db;
pub mod engine;
#[cfg(test)]
mod tests;

use super::store;
use anyhow::{ensure, Context, Result};
use dj_studio::{
    samba::{
        ConflictResolution, Event as SmbEvent, SyncDetailView, SyncDryRunResult, SyncOverview,
        SyncProgress, SyncRuleDraft, SyncRuleView, SyncTaskState,
    },
    Server,
};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct ActiveJob {
    rule_id: String,
    cancel: Arc<AtomicBool>,
    abort: Arc<Mutex<Option<dj_smb2::SmbAbort>>>,
    progress: Option<SyncProgress>,
}

struct SyncRuntime {
    root: PathBuf,
    pipe: Mutex<Option<crate::progress::Pipe>>,
    active: Mutex<Option<ActiveJob>>,
    queue: Mutex<VecDeque<(String, &'static str)>>,
    shutdown: AtomicBool,
    wake: (Mutex<bool>, Condvar),
    scheduler: Mutex<Option<JoinHandle<()>>>,
}

impl SyncRuntime {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            pipe: Mutex::new(None),
            active: Mutex::new(None),
            queue: Mutex::new(VecDeque::new()),
            shutdown: AtomicBool::new(false),
            wake: (Mutex::new(false), Condvar::new()),
            scheduler: Mutex::new(None),
        }
    }

    fn notify_wake(&self) {
        if let Ok(mut flag) = self.wake.0.lock() {
            *flag = true;
            self.wake.1.notify_all();
        }
    }

    fn wait_wake(&self, timeout: Duration) {
        if let Ok(mut flag) = self.wake.0.lock() {
            if !*flag {
                let (mut g, _) = self
                    .wake
                    .1
                    .wait_timeout_while(flag, timeout, |w| !*w)
                    .unwrap_or_else(|e| e.into_inner());
                *g = false;
                return;
            }
            *flag = false;
        }
    }

    fn emit(&self, ev: SmbEvent) {
        let pipe = self.pipe.lock().ok().and_then(|g| g.clone());
        if let Some(p) = pipe {
            if let Ok(mut locked) = p.lock() {
                let _ = dj_studio::write(&mut *locked, &Server::SambaEvent(Box::new(ev)));
            }
        }
    }

    fn emit_updated(&self, selected_rule_id: Option<&str>, runs_limit: usize) {
        if let Ok(ov) = overview_with_runtime(self, selected_rule_id, runs_limit) {
            self.emit(SmbEvent::SyncUpdated(ov));
        }
    }
}

fn registry() -> &'static Mutex<HashMap<PathBuf, Arc<SyncRuntime>>> {
    static REG: OnceLock<Mutex<HashMap<PathBuf, Arc<SyncRuntime>>>> = OnceLock::new();
    REG.get_or_init(|| Mutex::new(HashMap::new()))
}

fn runtime_for(root: &Path) -> Arc<SyncRuntime> {
    let key = root.to_path_buf();
    let mut map = registry().lock().unwrap();
    map.entry(key.clone())
        .or_insert_with(|| Arc::new(SyncRuntime::new(key)))
        .clone()
}

pub(crate) fn has_background_sync(root: &Path) -> bool {
    db::has_enabled_rules_fast(root)
}

pub fn attach_pipe(root: &Path, pipe: crate::progress::Pipe) {
    let rt = runtime_for(root);
    if let Ok(mut g) = rt.pipe.lock() {
        *g = Some(pipe);
    };
}

pub fn detach_pipe(root: &Path, pipe: &crate::progress::Pipe) {
    if let Ok(map) = registry().lock() {
        if let Some(rt) = map.get(root) {
            if let Ok(mut g) = rt.pipe.lock() {
                if g.as_ref().is_some_and(|cur| Arc::ptr_eq(cur, pipe)) {
                    *g = None;
                }
            }
        }
    }
}

pub(crate) fn start_scheduler(root: PathBuf) {
    let rt = runtime_for(&root);
    let mut slot = rt.scheduler.lock().unwrap();
    if slot.is_some() {
        return;
    }
    rt.shutdown.store(false, Ordering::Release);
    let rt_bg = rt.clone();
    let handle = thread::Builder::new()
        .name("dj-smb-sync".into())
        .spawn(move || scheduler_loop(rt_bg));
    if let Ok(h) = handle {
        *slot = Some(h);
    }
}

pub(crate) fn stop_scheduler(root: &Path) {
    let rt_opt = registry()
        .lock()
        .ok()
        .and_then(|map| map.get(root).cloned());
    let Some(rt) = rt_opt else {
        return;
    };
    rt.shutdown.store(true, Ordering::Release);
    if let Ok(g) = rt.active.lock() {
        if let Some(job) = g.as_ref() {
            job.cancel.store(true, Ordering::Release);
            if let Ok(mut ab) = job.abort.lock() {
                if let Some(handle) = ab.take() {
                    handle.abort();
                }
            }
        }
    }
    rt.notify_wake();
    let handle = rt.scheduler.lock().ok().and_then(|mut g| g.take());
    if let Some(h) = handle {
        let _ = h.join();
    }
}

fn backoff_minutes(step: u32, interval_mins: u32) -> u32 {
    let base = match step {
        0 => 1,
        1 => 2,
        2 => 5,
        _ => 15,
    };
    base.min(interval_mins.max(15))
}

fn scheduler_loop(rt: Arc<SyncRuntime>) {
    // Give network stack and startup window a short grace period before first scheduled run.
    let grace = if cfg!(test) {
        Duration::from_millis(100)
    } else {
        Duration::from_secs(15)
    };
    let idle_wait = if cfg!(test) {
        Duration::from_millis(100)
    } else {
        Duration::from_secs(10)
    };
    let grace_end = Instant::now() + grace;
    while !rt.shutdown.load(Ordering::Acquire) && Instant::now() < grace_end {
        let has_manual = rt.queue.lock().is_ok_and(|q| !q.is_empty());
        if has_manual {
            break;
        }
        rt.wait_wake(Duration::from_millis(100));
    }

    while !rt.shutdown.load(Ordering::Acquire) {
        let next_job = rt.queue.lock().ok().and_then(|mut q| q.pop_front());
        let chosen = if let Some((rid, trigger)) = next_job {
            Some((rid, trigger))
        } else {
            find_due_rule(&rt.root).map(|rid| (rid, "定时后台"))
        };

        if let Some((rule_id, trigger)) = chosen {
            run_one_job(&rt, &rule_id, trigger);
            continue;
        }
        rt.wait_wake(idle_wait);
    }
}

fn find_due_rule(root: &Path) -> Option<String> {
    if !db::has_enabled_rules_fast(root) {
        return None;
    }
    let conn = db::open(root).ok()?;
    let rules = db::list_rules(&conn).ok()?;
    let now = engine::now_secs();
    rules.into_iter().find_map(|r| {
        if !r.enabled {
            return None;
        }
        if let Some(until) = r.backoff_until {
            if now < until {
                return None;
            }
        }
        let due = r.next_sync_at.unwrap_or(0);
        (now >= due).then_some(r.id)
    })
}

fn run_one_job(rt: &Arc<SyncRuntime>, rule_id: &str, trigger: &str) {
    let Ok(conn) = db::open(&rt.root) else {
        return;
    };
    let Ok(Some(rule)) = db::get_rule(&conn, rule_id) else {
        return;
    };
    let profiles = store::load_profiles(&rt.root).unwrap_or_default();
    let Some(profile) = profiles.into_iter().find(|p| p.id == rule.profile_id) else {
        let _ = db::pause_rules_for_profile(
            &conn,
            &rule.profile_id,
            "关联的 Samba 连接已删除，同步任务已自动暂停",
        );
        rt.emit_updated(Some(rule_id), 20);
        return;
    };
    let cancel = Arc::new(AtomicBool::new(rt.shutdown.load(Ordering::Acquire)));
    let abort_slot = Arc::new(Mutex::new(None));
    {
        let mut active = rt.active.lock().unwrap();
        *active = Some(ActiveJob {
            rule_id: rule.id.clone(),
            cancel: cancel.clone(),
            abort: abort_slot.clone(),
            progress: Some(SyncProgress {
                rule_id: rule.id.clone(),
                stage: "准备连接".into(),
                current_file: String::new(),
                done_files: 0,
                total_files: 0,
                transferred_bytes: 0,
                total_bytes: 0,
                percent: 0,
                speed: "-".into(),
            }),
        });
    }
    rt.emit_updated(Some(rule_id), 20);

    let cfg = profile.to_smb_config();
    let outcome = engine::execute_rule_with_abort(
        &rt.root,
        &rule,
        &cfg,
        trigger,
        &cancel,
        Some(&abort_slot),
        |progress| {
            if let Ok(mut g) = rt.active.lock() {
                if let Some(job) = g.as_mut() {
                    job.progress = Some(progress.clone());
                }
            }
            rt.emit(SmbEvent::SyncProgress(progress));
        },
    );
    if let Ok(mut ab) = abort_slot.lock() {
        *ab = None;
    }

    let now = engine::now_secs();
    let next_normal = now + i64::from(rule.interval_mins.max(1)) * 60;
    match outcome {
        Ok(res) if res.offline => {
            let mins = backoff_minutes(rule.backoff_step, rule.interval_mins);
            let until = now + i64::from(mins) * 60;
            let msg = format!("{}，{} 分钟后自动重试", res.message, mins);
            let _ = db::update_rule_run_state(
                &conn,
                &rule.id,
                None,
                Some(until),
                "offline",
                &msg,
                rule.backoff_step.saturating_add(1),
                Some(until),
            );
        }
        Ok(res) if res.status == "cancelled" => {
            let _ = db::update_rule_run_state(
                &conn,
                &rule.id,
                None,
                Some(next_normal),
                "idle",
                &res.message,
                0,
                None,
            );
        }
        Ok(res) => {
            let _ = db::update_rule_run_state(
                &conn,
                &rule.id,
                Some(now),
                Some(next_normal),
                &res.status,
                &res.message,
                0,
                None,
            );
        }
        Err(e) => {
            let offline = engine::is_network_error(&e);
            if offline {
                let mins = backoff_minutes(rule.backoff_step, rule.interval_mins);
                let until = now + i64::from(mins) * 60;
                let _ = db::update_rule_run_state(
                    &conn,
                    &rule.id,
                    None,
                    Some(until),
                    "offline",
                    &format!("远端不可达：{e}，{mins} 分钟后重试"),
                    rule.backoff_step.saturating_add(1),
                    Some(until),
                );
            } else {
                let _ = db::update_rule_run_state(
                    &conn,
                    &rule.id,
                    None,
                    Some(next_normal),
                    "error",
                    &e.to_string(),
                    0,
                    None,
                );
            }
        }
    }

    if let Ok(mut active) = rt.active.lock() {
        *active = None;
    }
    rt.emit_updated(Some(rule_id), 20);
}

pub fn save_rule(root: &Path, draft: SyncRuleDraft) -> Result<String> {
    let name = draft.name.trim();
    ensure!(!name.is_empty(), "请输入同步任务名称");
    ensure!(name.chars().count() <= 80, "任务名称过长（最多 80 字）");
    let interval_mins = draft.interval_mins.clamp(1, 1440);
    let profiles = store::load_profiles(root)?;
    ensure!(
        profiles.iter().any(|p| p.id == draft.profile_id),
        "所选 Samba 连接档案不存在"
    );
    let local_dir = engine::validate_local_dir(root, &draft.local_path)?;
    let local_str = local_dir.display().to_string();
    let remote_norm = engine::normalize_remote_base(&draft.remote_path)?;
    let remote_display = if remote_norm.is_empty() {
        "/".into()
    } else {
        format!("/{remote_norm}")
    };

    let conn = db::open(root)?;
    let existing_rules = db::list_rules(&conn)?;
    engine::check_rule_overlap(
        &existing_rules,
        draft.id.as_deref(),
        &draft.profile_id,
        &remote_norm,
        &local_str,
    )?;

    let now = engine::now_secs();
    let (id, row) = if let Some(eid) = draft.id.filter(|s| !s.is_empty()) {
        let mut old = db::get_rule(&conn, &eid)?.context("原同步任务不存在")?;
        let path_changed = old.profile_id != draft.profile_id
            || old.remote_path != remote_display
            || !old.local_path.eq_ignore_ascii_case(&local_str);
        old.name = name.into();
        old.profile_id = draft.profile_id;
        old.remote_path = remote_display;
        old.local_path = local_str;
        old.direction = draft.direction;
        old.interval_mins = interval_mins;
        old.custom_ignore = draft.custom_ignore;
        old.enabled = draft.enabled;
        old.backoff_step = 0;
        old.backoff_until = None;
        old.next_sync_at = if draft.enabled {
            Some(now + i64::from(interval_mins) * 60)
        } else {
            None
        };
        old.last_status = if draft.enabled { "idle" } else { "paused" }.into();
        if path_changed {
            // Avoid stale baseline mismatches if the user pointed the rule at a different folder.
            let _ = conn.execute("DELETE FROM sync_entries WHERE rule_id = ?1", [&old.id]);
            old.last_message = "路径已调整，下次同步将重新建立基准快照".into();
        }
        (eid, old)
    } else {
        let new_id = format!("sync_{}_{:06x}", now, rand::random::<u32>() & 0xff_ffff);
        (
            new_id.clone(),
            db::RuleRow {
                id: new_id,
                name: name.into(),
                profile_id: draft.profile_id,
                remote_path: remote_display,
                local_path: local_str,
                direction: draft.direction,
                interval_mins,
                custom_ignore: draft.custom_ignore,
                enabled: draft.enabled,
                last_sync_at: None,
                next_sync_at: if draft.enabled {
                    Some(now + i64::from(interval_mins) * 60)
                } else {
                    None
                },
                last_status: if draft.enabled { "idle" } else { "paused" }.into(),
                last_message: String::new(),
                backoff_step: 0,
                backoff_until: None,
                created_at: now,
            },
        )
    };
    db::upsert_rule(&conn, &row)?;
    let rt = runtime_for(root);
    if row.enabled {
        start_scheduler(root.to_path_buf());
        rt.notify_wake();
    }
    Ok(id)
}

pub fn delete_rule(root: &Path, rule_id: &str) -> Result<()> {
    cancel_rule(root, rule_id);
    if !db::db_path(root).is_file() {
        return Ok(());
    }
    let conn = db::open(root)?;
    db::delete_rule(&conn, rule_id)?;
    Ok(())
}

pub fn toggle_rule(root: &Path, rule_id: &str, enabled: bool) -> Result<()> {
    if !enabled {
        cancel_rule(root, rule_id);
    }
    let conn = db::open(root)?;
    ensure!(
        db::set_rule_enabled(&conn, rule_id, enabled, engine::now_secs())?,
        "未找到指定同步任务"
    );
    if enabled {
        start_scheduler(root.to_path_buf());
        runtime_for(root).notify_wake();
    }
    Ok(())
}

pub fn trigger_now(root: &Path, rule_id: &str) -> Result<()> {
    let conn = db::open(root)?;
    ensure!(
        db::get_rule(&conn, rule_id)?.is_some(),
        "未找到指定同步任务"
    );
    let rt = runtime_for(root);
    if rt
        .active
        .lock()
        .is_ok_and(|g| g.as_ref().is_some_and(|j| j.rule_id == rule_id))
    {
        return Ok(());
    }
    if let Ok(mut q) = rt.queue.lock() {
        if !q.iter().any(|(id, _)| id == rule_id) {
            q.push_back((rule_id.to_string(), "手动触发"));
        }
    }
    start_scheduler(root.to_path_buf());
    rt.notify_wake();
    Ok(())
}

pub fn cancel_rule(root: &Path, rule_id: &str) {
    let rt = runtime_for(root);
    if let Ok(mut q) = rt.queue.lock() {
        q.retain(|(id, _)| id != rule_id);
    }
    if let Ok(g) = rt.active.lock() {
        if let Some(job) = g.as_ref().filter(|j| j.rule_id == rule_id) {
            job.cancel.store(true, Ordering::Release);
            if let Ok(mut ab) = job.abort.lock() {
                if let Some(handle) = ab.take() {
                    handle.abort();
                }
            }
        }
    };
}

pub fn pause_rules_for_profile(root: &Path, profile_id: &str, reason: &str) -> usize {
    if !db::db_path(root).is_file() {
        return 0;
    }
    let Ok(conn) = db::open(root) else {
        return 0;
    };
    if let Ok(rules) = db::list_rules(&conn) {
        for r in rules.into_iter().filter(|r| r.profile_id == profile_id) {
            cancel_rule(root, &r.id);
        }
    }
    db::pause_rules_for_profile(&conn, profile_id, reason).unwrap_or(0)
}

pub fn dry_run(root: &Path, draft: SyncRuleDraft) -> Result<SyncDryRunResult> {
    let profiles = store::load_profiles(root)?;
    let prof = profiles
        .into_iter()
        .find(|p| p.id == draft.profile_id)
        .context("所选 Samba 连接档案不存在")?;
    let cancel = AtomicBool::new(false);
    engine::dry_run(
        root,
        &prof.to_smb_config(),
        if draft.name.trim().is_empty() {
            "新建同步任务".into()
        } else {
            draft.name.trim().into()
        },
        draft.id,
        draft.direction,
        &draft.local_path,
        &draft.remote_path,
        &draft.custom_ignore,
        &cancel,
    )
}

pub fn recover_ignored(root: &Path, rule_id: &str, rel_path: &str) -> Result<String> {
    let conn = db::open(root)?;
    let rule = db::get_rule(&conn, rule_id)?.context("未找到指定同步任务")?;
    let profiles = store::load_profiles(root)?;
    let prof = profiles
        .into_iter()
        .find(|p| p.id == rule.profile_id)
        .context("关联的 Samba 连接已删除，无法恢复")?;
    engine::recover_ignored(root, &rule, &prof.to_smb_config(), rel_path)
}

pub fn clear_ignored(root: &Path, rule_id: &str, rel_path: &str) -> Result<()> {
    let conn = db::open(root)?;
    db::delete_entry(&conn, rule_id, rel_path)
}

pub fn resolve_conflict(
    root: &Path,
    rule_id: &str,
    conflict_id: i64,
    resolution: ConflictResolution,
) -> Result<String> {
    let conn = db::open(root)?;
    let rule = db::get_rule(&conn, rule_id)?.context("未找到指定同步任务")?;
    engine::resolve_conflict(root, &rule, conflict_id, resolution)
}

pub fn rule_local_dir(root: &Path, rule_id: &str) -> Result<PathBuf> {
    let conn = db::open(root)?;
    let rule = db::get_rule(&conn, rule_id)?.context("未找到指定同步任务")?;
    Ok(PathBuf::from(rule.local_path))
}

pub fn overview(
    root: &Path,
    selected_rule_id: Option<&str>,
    runs_limit: usize,
) -> Result<SyncOverview> {
    let rt = runtime_for(root);
    overview_with_runtime(&rt, selected_rule_id, runs_limit)
}

fn overview_with_runtime(
    rt: &SyncRuntime,
    selected_rule_id: Option<&str>,
    runs_limit: usize,
) -> Result<SyncOverview> {
    if !db::db_path(&rt.root).is_file() {
        return Ok(SyncOverview {
            rules: Vec::new(),
            active_progress: None,
            background_active: false,
            detail: None,
            dry_run: None,
        });
    }
    let conn = db::open(&rt.root)?;
    let rows = db::list_rules(&conn)?;
    let profiles = store::load_profiles(&rt.root).unwrap_or_default();
    let prof_names: HashMap<String, String> =
        profiles.into_iter().map(|p| (p.id, p.name)).collect();

    let (active_id, active_progress) = rt
        .active
        .lock()
        .ok()
        .and_then(|g| {
            g.as_ref()
                .map(|j| (Some(j.rule_id.clone()), j.progress.clone()))
        })
        .unwrap_or((None, None));

    let mut rules = Vec::with_capacity(rows.len());
    let mut background_active = false;
    for r in rows {
        if r.enabled {
            background_active = true;
        }
        let (tracked_files, ignored_count, conflict_count) =
            db::count_rule_stats(&conn, &r.id).unwrap_or((0, 0, 0));
        let state = if active_id.as_deref() == Some(r.id.as_str()) {
            SyncTaskState::Syncing
        } else if !r.enabled {
            SyncTaskState::Paused
        } else if r.last_status == "offline" {
            SyncTaskState::OfflineBackoff
        } else if r.last_status == "error" || r.last_status == "partial_error" {
            SyncTaskState::Error
        } else {
            SyncTaskState::Idle
        };
        let profile_name = prof_names
            .get(&r.profile_id)
            .cloned()
            .unwrap_or_else(|| "已删连接".into());
        rules.push(SyncRuleView {
            id: r.id,
            name: r.name,
            profile_id: r.profile_id,
            profile_name,
            remote_path: r.remote_path,
            local_path: r.local_path,
            direction: r.direction,
            interval_mins: r.interval_mins,
            custom_ignore: r.custom_ignore,
            enabled: r.enabled,
            state,
            status_message: r.last_message,
            last_sync_at: r.last_sync_at,
            next_sync_at: r.next_sync_at,
            backoff_until: r.backoff_until,
            backoff_step: r.backoff_step,
            tracked_files,
            ignored_count,
            conflict_count,
        });
    }

    let detail_id = selected_rule_id
        .filter(|id| rules.iter().any(|r| r.id == *id))
        .map(str::to_string)
        .or_else(|| rules.first().map(|r| r.id.clone()));

    let detail = if let Some(rid) = detail_id {
        let ignored = db::list_ignored(&conn, &rid).unwrap_or_default();
        let conflicts = db::list_conflicts(&conn, &rid).unwrap_or_default();
        let (runs, runs_total) = db::list_runs(&conn, &rid, runs_limit.max(10)).unwrap_or_default();
        let runs_more = runs.len() < runs_total;
        Some(SyncDetailView {
            rule_id: rid,
            ignored,
            conflicts,
            runs,
            runs_total,
            runs_more,
        })
    } else {
        None
    };

    Ok(SyncOverview {
        rules,
        active_progress,
        background_active,
        detail,
        dry_run: None,
    })
}
