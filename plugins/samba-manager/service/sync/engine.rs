use super::db::{self, ConflictRow, EntryRow, RuleRow};
use anyhow::{bail, ensure, Context, Result};
use dj_smb2::{guard::samba_relative_path, SmbClient, SmbConfig, SmbError};
use dj_studio::samba::{
    ConflictResolution, SyncActionKind, SyncDirection, SyncDryRunResult, SyncProgress, SyncRunItem,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const MTIME_TOLERANCE_MS: i64 = 2_000;
const MAX_DRY_RUN_ITEMS: usize = 300;
const CHUNK_SIZE: usize = 65_536;
const UPLOAD_CHUNK_SIZE: usize = 1024 * 1024;
const UPLOAD_IN_FLIGHT_BYTES: usize = 8 * 1024 * 1024;
const DOWNLOAD_CHUNK_SIZE: usize = 1024 * 1024;
const DOWNLOAD_IN_FLIGHT_BYTES: usize = 4 * 1024 * 1024;
const RETRY_CHUNK_SIZE: usize = 256 * 1024;
const RETRY_IN_FLIGHT_BYTES: usize = 2 * 1024 * 1024;

struct SpeedTracker {
    last_time: Instant,
    last_bytes: u64,
    ema_bps: f64,
}

impl SpeedTracker {
    fn new(initial_bytes: u64) -> Self {
        Self {
            last_time: Instant::now(),
            last_bytes: initial_bytes,
            ema_bps: 0.0,
        }
    }

    fn reset(&mut self, bytes: u64) {
        self.last_time = Instant::now();
        self.last_bytes = bytes;
        self.ema_bps = 0.0;
    }

    fn sample(&mut self, cur_bytes: u64) -> Option<String> {
        let elapsed = self.last_time.elapsed();
        if elapsed < Duration::from_millis(350) {
            return None;
        }
        let dt = elapsed.as_secs_f64().max(0.05);
        let delta = cur_bytes.saturating_sub(self.last_bytes) as f64;
        let inst = delta / dt;
        self.ema_bps = if self.ema_bps <= 1.0 {
            inst
        } else {
            self.ema_bps * 0.4 + inst * 0.6
        };
        self.last_time = Instant::now();
        self.last_bytes = cur_bytes;
        Some(format_speed(self.ema_bps))
    }
}

struct AbortGuard<'a>(Option<&'a Mutex<Option<dj_smb2::SmbAbort>>>);

impl Drop for AbortGuard<'_> {
    fn drop(&mut self) {
        clear_abort(self.0);
    }
}

fn install_abort(slot: Option<&Mutex<Option<dj_smb2::SmbAbort>>>, client: &SmbClient) {
    if let Some(s) = slot {
        if let Ok(mut g) = s.lock() {
            *g = client.abort_handle();
        }
    }
}

fn clear_abort(slot: Option<&Mutex<Option<dj_smb2::SmbAbort>>>) {
    if let Some(s) = slot {
        if let Ok(mut g) = s.lock() {
            *g = None;
        }
    }
}

fn insert_dir_prefixes(set: &mut HashSet<String>, smb_dir: &str) {
    if smb_dir.is_empty() {
        return;
    }
    let mut acc = String::new();
    for seg in smb_dir.split('\\').filter(|s| !s.is_empty()) {
        if !acc.is_empty() {
            acc.push('\\');
        }
        acc.push_str(seg);
        set.insert(acc.clone());
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut iter = s.chars();
    let head: String = iter.by_ref().take(max_chars).collect();
    if iter.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

pub const REASON_UNIDIR_DELETE_IGNORED: &str = "单向同步时，源目录删除文件不同步到目标目录";
pub const REASON_BIDI_LOCAL_DELETED: &str =
    "双向同步时，本机已删除且远端未变，已忽略删除（不删远端，也不重新拉回）";
pub const REASON_BIDI_REMOTE_DELETED: &str =
    "双向同步时，远端已删除且本机未变，已忽略删除（不删本机，也不重新上传）";

#[derive(Debug, Clone)]
pub struct LocalMeta {
    pub size: u64,
    pub mtime_ms: i64,
}

#[derive(Debug, Clone)]
pub struct RemoteMeta {
    pub size: u64,
    pub mtime_ms: i64,
    pub change_time_ms: i64,
    pub file_id: u64,
}

#[derive(Debug, Clone)]
pub enum PlanAction {
    Upload,
    Download,
    RecordSynced { sha256: String },
    IgnoredDeleteLocal { reason: &'static str },
    IgnoredDeleteRemote { reason: &'static str },
    ConflictCopy,
    RemoveBaseline,
}

#[derive(Debug, Clone)]
pub struct RunOutcome {
    pub status: String,
    pub message: String,
    pub uploaded: u32,
    pub downloaded: u32,
    pub ignored: u32,
    pub conflicts: u32,
    pub skipped: u32,
    pub errors: u32,
    pub items: Vec<SyncRunItem>,
    pub offline: bool,
}

pub fn now_secs() -> i64 {
    dj_catalog::now() as i64
}

pub fn system_time_to_ms(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn validate_local_dir(root: &Path, path_str: &str) -> Result<PathBuf> {
    let trimmed = path_str.trim();
    ensure!(!trimmed.is_empty(), "请选择本机同步目录");
    ensure!(trimmed.len() <= 4096, "本机同步目录路径过长");
    let dir = Path::new(trimmed);
    dj_workspace::external(dir, root)?;
    crate::studio::safe_source(&dir.join("folder-check"))?;
    ensure!(dir.is_dir(), "本机同步目录不存在或不是文件夹");
    let _pin = crate::session::pinned_local(&dir.join("folder-check"), false)
        .context("同步目录无法访问，或包含符号链接、映射盘")?;
    Ok(dir.to_path_buf())
}

pub fn normalize_remote_base(remote: &str) -> Result<String> {
    let norm = samba_relative_path(remote)?;
    Ok(norm.replace('\\', "/"))
}

pub fn remote_join(base_fwd: &str, rel_fwd: &str) -> Result<String> {
    let combined = if base_fwd.is_empty() {
        rel_fwd.to_string()
    } else if rel_fwd.is_empty() {
        base_fwd.to_string()
    } else {
        format!("{base_fwd}/{rel_fwd}")
    };
    samba_relative_path(&combined)
}

pub fn safe_join_local(base: &Path, rel_fwd: &str) -> Result<PathBuf> {
    ensure!(!rel_fwd.is_empty(), "同步相对路径为空");
    let mut out = base.to_path_buf();
    for seg in rel_fwd.split('/') {
        ensure!(
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && !seg.chars().any(|c| matches!(
                    c,
                    '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
                ) || c.is_control()),
            "非法同步相对路径：{rel_fwd}"
        );
        out.push(seg);
    }
    Ok(out)
}

fn norm_cmp_path(p: &str) -> String {
    let s = p.trim().replace('/', "\\").to_lowercase();
    let trimmed = s.trim_end_matches('\\');
    format!("{trimmed}\\")
}

pub fn check_rule_overlap(
    rules: &[RuleRow],
    editing_id: Option<&str>,
    profile_id: &str,
    remote_fwd: &str,
    local_dir: &str,
) -> Result<()> {
    let loc_new = norm_cmp_path(local_dir);
    let rem_new = norm_cmp_path(remote_fwd);
    for r in rules {
        if editing_id == Some(r.id.as_str()) {
            continue;
        }
        let loc_old = norm_cmp_path(&r.local_path);
        let loc_overlap = loc_new.starts_with(&loc_old) || loc_old.starts_with(&loc_new);
        if r.profile_id == profile_id && loc_overlap {
            let rem_old = norm_cmp_path(&r.remote_path);
            let rem_overlap = rem_new.starts_with(&rem_old) || rem_old.starts_with(&rem_new);
            if rem_overlap {
                bail!(
                    "与现有同步任务「{}」的目录范围重叠，请调整本机目录或远端路径",
                    r.name
                );
            }
        }
    }
    Ok(())
}

/// Simple glob matcher supporting `*` and `?` (case-insensitive for Windows semantics).
fn glob_match_ci(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None::<usize>, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

pub struct IgnoreMatcher {
    file_patterns: Vec<String>,
    dir_patterns: Vec<String>,
}

impl IgnoreMatcher {
    pub fn new(custom: &str) -> Self {
        let mut file_patterns = vec![
            "~$*".to_string(),
            "*.tmp".to_string(),
            "*.swp".to_string(),
            ".dj-sync-*.part".to_string(),
            "thumbs.db".to_string(),
            "desktop.ini".to_string(),
            ".ds_store".to_string(),
            "*.sync-conflict-*".to_string(),
        ];
        let mut dir_patterns = Vec::new();
        for raw in custom.lines() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(dir) = line.strip_suffix('/').or_else(|| line.strip_suffix('\\')) {
                let d = dir.trim().replace('\\', "/");
                if !d.is_empty() {
                    dir_patterns.push(d);
                }
            } else {
                file_patterns.push(line.replace('\\', "/"));
            }
        }
        Self {
            file_patterns,
            dir_patterns,
        }
    }

    pub fn is_ignored(&self, rel_fwd: &str, is_dir: bool) -> bool {
        let name = rel_fwd.rsplit('/').next().unwrap_or(rel_fwd);
        if is_dir {
            for pat in &self.dir_patterns {
                if glob_match_ci(pat, name) || glob_match_ci(pat, rel_fwd) {
                    return true;
                }
            }
            return false;
        }
        // Check ancestor directory segments against dir patterns
        if let Some((parent, _)) = rel_fwd.rsplit_once('/') {
            for seg in parent.split('/') {
                if self.dir_patterns.iter().any(|p| glob_match_ci(p, seg)) {
                    return true;
                }
            }
        }
        for pat in &self.file_patterns {
            if pat.contains('/') {
                if glob_match_ci(pat, rel_fwd) {
                    return true;
                }
            } else if glob_match_ci(pat, name) {
                return true;
            }
        }
        false
    }
}

pub fn scan_local(
    root_dir: &Path,
    matcher: &IgnoreMatcher,
    cancel: &AtomicBool,
) -> Result<(HashMap<String, LocalMeta>, Vec<SyncRunItem>)> {
    let mut files = HashMap::new();
    let mut skipped = Vec::new();
    let mut stack = vec![String::new()];
    while let Some(rel_dir) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            bail!("用户已取消同步");
        }
        let disk_dir = if rel_dir.is_empty() {
            root_dir.to_path_buf()
        } else {
            safe_join_local(root_dir, &rel_dir)?
        };
        let rd = match fs::read_dir(&disk_dir) {
            Ok(rd) => rd,
            Err(e) => {
                skipped.push(SyncRunItem {
                    action: SyncActionKind::Skipped,
                    rel_path: if rel_dir.is_empty() {
                        ".".into()
                    } else {
                        rel_dir
                    },
                    detail: format!("无法读取本机目录：{e}"),
                });
                continue;
            }
        };
        for entry in rd.flatten() {
            if cancel.load(Ordering::Acquire) {
                bail!("用户已取消同步");
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.is_empty() {
                continue;
            }
            let rel = if rel_dir.is_empty() {
                name.clone()
            } else {
                format!("{rel_dir}/{name}")
            };
            let meta = match fs::symlink_metadata(entry.path()) {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
                skipped.push(SyncRunItem {
                    action: SyncActionKind::Skipped,
                    rel_path: rel,
                    detail: "跳过符号链接 / Junction".into(),
                });
                continue;
            }
            if meta.is_dir() {
                if matcher.is_ignored(&rel, true) {
                    continue;
                }
                stack.push(rel);
            } else if meta.is_file() {
                if matcher.is_ignored(&rel, false) {
                    continue;
                }
                let mtime_ms = system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH));
                files.insert(
                    rel,
                    LocalMeta {
                        size: meta.len(),
                        mtime_ms,
                    },
                );
            }
        }
    }
    Ok((files, skipped))
}

pub fn scan_remote(
    client: &mut SmbClient,
    remote_base_fwd: &str,
    matcher: &IgnoreMatcher,
    cancel: &AtomicBool,
) -> Result<(
    HashMap<String, RemoteMeta>,
    Vec<SyncRunItem>,
    HashSet<String>,
)> {
    let mut files = HashMap::new();
    let mut skipped = Vec::new();
    let mut existing_dirs = HashSet::new();
    let mut seen_lower: HashMap<String, String> = HashMap::new();
    let mut stack = vec![String::new()];
    while let Some(rel_dir) = stack.pop() {
        if cancel.load(Ordering::Acquire) {
            bail!("用户已取消同步");
        }
        let smb_dir = remote_join(remote_base_fwd, &rel_dir)?;
        let entries = match client.list_directory(&smb_dir) {
            Ok(e) => {
                insert_dir_prefixes(&mut existing_dirs, &smb_dir);
                e
            }
            Err(SmbError::NotFound(_)) if rel_dir.is_empty() && !remote_base_fwd.is_empty() => {
                // Remote sync target directory may not exist yet for LocalToRemote.
                return Ok((files, skipped, existing_dirs));
            }
            Err(e) => return Err(anyhow::anyhow!("{e}")),
        };
        for ent in entries {
            if cancel.load(Ordering::Acquire) {
                bail!("用户已取消同步");
            }
            let rel = if rel_dir.is_empty() {
                ent.name.clone()
            } else {
                format!("{rel_dir}/{}", ent.name)
            };
            if ent.is_dir {
                if matcher.is_ignored(&rel, true) {
                    continue;
                }
                stack.push(rel);
            } else {
                if matcher.is_ignored(&rel, false) {
                    continue;
                }
                let key = rel.to_lowercase();
                if let Some(prev) = seen_lower.get(&key) {
                    if prev != &rel {
                        skipped.push(SyncRunItem {
                            action: SyncActionKind::Skipped,
                            rel_path: rel,
                            detail: format!(
                                "与远端文件「{prev}」仅大小写不同，Windows 下跳过以避免冲突"
                            ),
                        });
                        continue;
                    }
                } else {
                    seen_lower.insert(key, rel.clone());
                }
                files.insert(
                    rel,
                    RemoteMeta {
                        size: ent.size,
                        mtime_ms: ent.mtime_ms,
                        change_time_ms: ent.change_time_ms,
                        file_id: ent.file_id,
                    },
                );
            }
        }
    }
    Ok((files, skipped, existing_dirs))
}

fn local_changed(base: &EntryRow, cur: &LocalMeta) -> bool {
    base.local_size != cur.size || (base.local_mtime_ms - cur.mtime_ms).abs() > MTIME_TOLERANCE_MS
}

fn remote_changed(base: &EntryRow, cur: &RemoteMeta) -> bool {
    if base.remote_size != cur.size {
        return true;
    }
    if (base.remote_mtime_ms - cur.mtime_ms).abs() > MTIME_TOLERANCE_MS {
        return true;
    }
    if base.remote_change_ms > 0
        && cur.change_time_ms > 0
        && (base.remote_change_ms - cur.change_time_ms).abs() > MTIME_TOLERANCE_MS
    {
        return true;
    }
    if base.remote_file_id != 0 && cur.file_id != 0 && base.remote_file_id != cur.file_id {
        return true;
    }
    false
}

fn sha256_local(path: &Path, cancel: &AtomicBool) -> Result<String> {
    let mut f = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; CHUNK_SIZE];
    loop {
        if cancel.load(Ordering::Acquire) {
            bail!("用户已取消同步");
        }
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn sha256_remote(client: &mut SmbClient, smb_path: &str, cancel: &AtomicBool) -> Result<String> {
    let (fid, total) = client
        .open_read(smb_path)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut hasher = Sha256::new();
    let mut pos = 0u64;
    let res = (|| -> Result<()> {
        while pos < total {
            if cancel.load(Ordering::Acquire) {
                bail!("用户已取消同步");
            }
            let len = (total - pos).min(client.max_read_size.min(CHUNK_SIZE as u32) as u64) as u32;
            let chunk = client
                .read_at(fid, pos, len)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            if chunk.is_empty() {
                break;
            }
            hasher.update(&chunk);
            pos += chunk.len() as u64;
        }
        Ok(())
    })();
    let _ = client.close_file(fid);
    res?;
    Ok(hex::encode(hasher.finalize()))
}

fn hashes_equal(
    local_root: &Path,
    remote_base_fwd: &str,
    rel: &str,
    local: &LocalMeta,
    remote: &RemoteMeta,
    client: &mut SmbClient,
    cancel: &AtomicBool,
) -> Option<String> {
    if local.size != remote.size {
        return None;
    }
    let lp = safe_join_local(local_root, rel).ok()?;
    let rp = remote_join(remote_base_fwd, rel).ok()?;
    let lh = sha256_local(&lp, cancel).ok()?;
    let rh = sha256_remote(client, &rp, cancel).ok()?;
    (lh == rh).then_some(lh)
}

pub fn plan_entry(
    direction: SyncDirection,
    base: Option<&EntryRow>,
    local: Option<&LocalMeta>,
    remote: Option<&RemoteMeta>,
    same_hash: impl FnOnce() -> Option<String>,
) -> Option<PlanAction> {
    match direction {
        SyncDirection::Bidirectional => match (base, local, remote) {
            (None, Some(_), None) => Some(PlanAction::Upload),
            (None, None, Some(_)) => Some(PlanAction::Download),
            (None, Some(_), Some(_)) => match same_hash() {
                Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                None => Some(PlanAction::ConflictCopy),
            },
            (None, None, None) => None,
            (Some(b), Some(l), Some(r)) => match b.state.as_str() {
                "local_deleted_ignored" | "remote_deleted_ignored" => {
                    let lc = local_changed(b, l);
                    let rc = remote_changed(b, r);
                    if !lc && !rc {
                        match same_hash() {
                            Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                            None => Some(PlanAction::ConflictCopy),
                        }
                    } else if lc && !rc {
                        Some(PlanAction::Upload)
                    } else if !lc && rc {
                        Some(PlanAction::Download)
                    } else {
                        match same_hash() {
                            Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                            None => Some(PlanAction::ConflictCopy),
                        }
                    }
                }
                _ => {
                    let lc = local_changed(b, l);
                    let rc = remote_changed(b, r);
                    match (lc, rc) {
                        (false, false) => None,
                        (true, false) => Some(PlanAction::Upload),
                        (false, true) => Some(PlanAction::Download),
                        (true, true) => match same_hash() {
                            Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                            None => Some(PlanAction::ConflictCopy),
                        },
                    }
                }
            },
            (Some(b), None, Some(r)) => match b.state.as_str() {
                "local_deleted_ignored" => {
                    if remote_changed(b, r) {
                        Some(PlanAction::Download)
                    } else {
                        None
                    }
                }
                "remote_deleted_ignored" => {
                    if remote_changed(b, r) {
                        Some(PlanAction::Download)
                    } else {
                        None
                    }
                }
                _ => {
                    if remote_changed(b, r) {
                        Some(PlanAction::Download)
                    } else {
                        Some(PlanAction::IgnoredDeleteLocal {
                            reason: REASON_BIDI_LOCAL_DELETED,
                        })
                    }
                }
            },
            (Some(b), Some(l), None) => match b.state.as_str() {
                "remote_deleted_ignored" => {
                    if local_changed(b, l) {
                        Some(PlanAction::Upload)
                    } else {
                        None
                    }
                }
                "local_deleted_ignored" => {
                    if local_changed(b, l) {
                        Some(PlanAction::Upload)
                    } else {
                        None
                    }
                }
                _ => {
                    if local_changed(b, l) {
                        Some(PlanAction::Upload)
                    } else {
                        Some(PlanAction::IgnoredDeleteRemote {
                            reason: REASON_BIDI_REMOTE_DELETED,
                        })
                    }
                }
            },
            (Some(_), None, None) => Some(PlanAction::RemoveBaseline),
        },
        SyncDirection::LocalToRemote => match (base, local, remote) {
            (None, Some(_), None) => Some(PlanAction::Upload),
            (None, Some(_), Some(_)) => match same_hash() {
                Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                None => Some(PlanAction::ConflictCopy),
            },
            (None, None, _) => None,
            (Some(b), Some(l), None) => {
                if b.state == "remote_deleted_ignored" && !local_changed(b, l) {
                    None
                } else {
                    Some(PlanAction::Upload)
                }
            }
            (Some(b), Some(l), Some(r)) => {
                let lc = local_changed(b, l);
                let rc = remote_changed(b, r);
                if b.state != "synced" {
                    if lc {
                        if rc {
                            match same_hash() {
                                Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                                None => Some(PlanAction::ConflictCopy),
                            }
                        } else {
                            Some(PlanAction::Upload)
                        }
                    } else {
                        None
                    }
                } else {
                    match (lc, rc) {
                        (false, _) => None,
                        (true, false) => Some(PlanAction::Upload),
                        (true, true) => match same_hash() {
                            Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                            None => Some(PlanAction::ConflictCopy),
                        },
                    }
                }
            }
            (Some(b), None, Some(_)) => {
                if b.state == "synced" {
                    Some(PlanAction::IgnoredDeleteLocal {
                        reason: REASON_UNIDIR_DELETE_IGNORED,
                    })
                } else {
                    None
                }
            }
            (Some(_), None, None) => Some(PlanAction::RemoveBaseline),
        },
        SyncDirection::RemoteToLocal => match (base, local, remote) {
            (None, None, Some(_)) => Some(PlanAction::Download),
            (None, Some(_), Some(_)) => match same_hash() {
                Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                None => Some(PlanAction::ConflictCopy),
            },
            (None, _, None) => None,
            (Some(b), None, Some(r)) => {
                if b.state == "local_deleted_ignored" && !remote_changed(b, r) {
                    None
                } else {
                    Some(PlanAction::Download)
                }
            }
            (Some(b), Some(l), Some(r)) => {
                let lc = local_changed(b, l);
                let rc = remote_changed(b, r);
                if b.state != "synced" {
                    if rc {
                        if lc {
                            match same_hash() {
                                Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                                None => Some(PlanAction::ConflictCopy),
                            }
                        } else {
                            Some(PlanAction::Download)
                        }
                    } else {
                        None
                    }
                } else {
                    match (lc, rc) {
                        (_, false) => None,
                        (false, true) => Some(PlanAction::Download),
                        (true, true) => match same_hash() {
                            Some(h) => Some(PlanAction::RecordSynced { sha256: h }),
                            None => Some(PlanAction::ConflictCopy),
                        },
                    }
                }
            }
            (Some(b), Some(_), None) => {
                if b.state == "synced" {
                    Some(PlanAction::IgnoredDeleteRemote {
                        reason: REASON_UNIDIR_DELETE_IGNORED,
                    })
                } else {
                    None
                }
            }
            (Some(_), None, None) => Some(PlanAction::RemoveBaseline),
        },
    }
}

fn format_speed(bps: f64) -> String {
    if bps > 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB/s", bps / 1024.0)
    }
}

fn conflict_copy_rel(rel_fwd: &str, stamp: &str, suffix_num: u32) -> String {
    let (dir, name) = match rel_fwd.rsplit_once('/') {
        Some((d, n)) => (Some(d), n),
        None => (None, rel_fwd),
    };
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    let copy_name = if suffix_num <= 1 {
        format!("{stem}.sync-conflict-{stamp}-remote{ext}")
    } else {
        format!("{stem}.sync-conflict-{stamp}-remote-{suffix_num}{ext}")
    };
    match dir {
        Some(d) => format!("{d}/{copy_name}"),
        None => copy_name,
    }
}

fn conflict_stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

fn is_transient_lock_err(e: &std::io::Error) -> bool {
    matches!(e.raw_os_error(), Some(5) | Some(32) | Some(33))
}

fn replace_local_file_with_retry(
    src: &Path,
    dst: &Path,
) -> std::result::Result<(), std::io::Error> {
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(src, dst) {
            Ok(()) => return Ok(()),
            Err(e) if is_transient_lock_err(&e) && attempt < 4 => {
                last_err = Some(e);
                thread::sleep(Duration::from_millis(80 * (attempt + 1)));
            }
            Err(e) => {
                if attempt == 0 && dst.exists() {
                    // Fallback on Windows when rename cannot overwrite an existing file cleanly.
                    match fs::copy(src, dst) {
                        Ok(_) => {
                            let _ = fs::remove_file(src);
                            return Ok(());
                        }
                        Err(ce) if is_transient_lock_err(&ce) => {
                            last_err = Some(ce);
                            thread::sleep(Duration::from_millis(80));
                            continue;
                        }
                        Err(ce) => return Err(ce),
                    }
                }
                return Err(e);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::other("目标文件被占用")))
}

fn upload_atomic(
    client: &mut SmbClient,
    local_path: &Path,
    remote_full_smb: &str,
    local_meta: &LocalMeta,
    ensured_dirs: &mut HashSet<String>,
    max_chunk: usize,
    max_in_flight: usize,
    cancel: &AtomicBool,
    mut on_bytes: impl FnMut(u64, u64),
) -> std::result::Result<(String, RemoteMeta), (anyhow::Error, Option<String>)> {
    let mut f = File::open(local_path)
        .context("无法打开本机文件")
        .map_err(|e| (e, None))?;
    let parent_smb = remote_full_smb
        .rsplit_once('\\')
        .map(|(p, _)| p)
        .unwrap_or("");
    if !parent_smb.is_empty() && !ensured_dirs.contains(parent_smb) {
        if let Err(e) = client.ensure_directory_all(parent_smb) {
            return Err((anyhow::anyhow!("[创建远端目录 {parent_smb}] {e}"), None));
        }
        insert_dir_prefixes(ensured_dirs, parent_smb);
    }
    let tmp_name = format!(".dj-sync-{:08x}.part", rand::random::<u32>());
    let tmp_smb = if parent_smb.is_empty() {
        tmp_name
    } else {
        format!("{parent_smb}\\{tmp_name}")
    };
    let fid = client
        .open_write(&tmp_smb, true)
        .map_err(|e| (anyhow::anyhow!("[创建临时文件] {e}"), None))?;
    let total_size = local_meta.size;
    if total_size > 0 {
        match client.set_end_of_file(fid, total_size) {
            Ok(()) => {}
            Err(SmbError::Network(m)) => {
                if !client.is_broken() {
                    let _ = client.close_file(fid);
                }
                return Err((anyhow::anyhow!("[预分配文件大小] {m}"), Some(tmp_smb)));
            }
            Err(_) => {}
        }
    }
    let diag = client.session_diagnostics();
    let mut hasher = Sha256::new();
    let write_res = client.write_stream(
        fid,
        max_chunk,
        max_in_flight,
        |buf| -> Result<usize> {
            if cancel.load(Ordering::Acquire) {
                bail!("用户已取消同步");
            }
            let n = f.read(buf).context("读取本机文件失败")?;
            if n > 0 {
                hasher.update(&buf[..n]);
            }
            Ok(n)
        },
        |acked| -> Result<()> {
            if cancel.load(Ordering::Acquire) {
                bail!("用户已取消同步");
            }
            on_bytes(acked, total_size);
            Ok(())
        },
        |e, acked| anyhow::anyhow!("[写入数据 已写 {acked}/{total_size} 字节 · {diag}] {e}"),
    );
    if !client.is_broken() {
        let _ = client.close_file(fid);
    }
    if let Err(e) = write_res {
        if !client.is_broken() {
            let _ = client.delete_if_exists(&tmp_smb);
            return Err((e, None));
        }
        return Err((e, Some(tmp_smb)));
    }
    if cancel.load(Ordering::Acquire) {
        if !client.is_broken() {
            let _ = client.delete_if_exists(&tmp_smb);
            return Err((anyhow::anyhow!("用户已取消同步"), None));
        }
        return Err((anyhow::anyhow!("用户已取消同步"), Some(tmp_smb)));
    }
    if let Err(e) = client.rename_replace(&tmp_smb, remote_full_smb, true) {
        if !client.is_broken() {
            let _ = client.delete_if_exists(&tmp_smb);
            return Err((anyhow::anyhow!("[重命名替换] {e}"), None));
        }
        return Err((anyhow::anyhow!("[重命名替换] {e}"), Some(tmp_smb)));
    }
    match client.set_mtime(remote_full_smb, local_meta.mtime_ms) {
        Ok(()) => {}
        Err(SmbError::Network(m)) => {
            return Err((anyhow::anyhow!("[设置修改时间] {m}"), None));
        }
        Err(_) => {}
    }
    let st = client
        .stat(remote_full_smb)
        .map_err(|e| (anyhow::anyhow!("[读取远端属性] {e}"), None))?;
    Ok((
        hex::encode(hasher.finalize()),
        RemoteMeta {
            size: st.size,
            mtime_ms: st.mtime_ms,
            change_time_ms: st.change_time_ms,
            file_id: 0,
        },
    ))
}

enum DownloadOutcome {
    Done { sha256: String, local: LocalMeta },
    Locked(String),
}

fn download_atomic(
    client: &mut SmbClient,
    remote_full_smb: &str,
    local_target: &Path,
    remote_meta: &RemoteMeta,
    noclobber: bool,
    max_chunk: usize,
    max_in_flight: usize,
    cancel: &AtomicBool,
    mut on_bytes: impl FnMut(u64, u64),
) -> Result<DownloadOutcome> {
    let parent = local_target.parent().context("本机目标路径缺少父目录")?;
    fs::create_dir_all(parent).context("无法创建本机目标目录")?;
    let (fid, total) = client
        .open_read(remote_full_smb)
        .map_err(|e| anyhow::anyhow!("[打开远端文件] {e}"))?;
    let mut temp = tempfile::Builder::new()
        .prefix(".dj-sync-")
        .suffix(".part")
        .tempfile_in(parent)
        .context("无法创建本地临时文件")?;
    let mut hasher = Sha256::new();
    let read_res = client.read_stream(
        fid,
        total,
        max_chunk,
        max_in_flight,
        |chunk, pos| -> Result<()> {
            if cancel.load(Ordering::Acquire) {
                bail!("用户已取消同步");
            }
            temp.as_file_mut()
                .write_all(chunk)
                .context("写入本地临时文件失败")?;
            hasher.update(chunk);
            on_bytes(pos, total);
            Ok(())
        },
        |e, pos| anyhow::anyhow!("[读取数据 已读 {pos}/{total} 字节] {e}"),
    );
    if !client.is_broken() {
        let _ = client.close_file(fid);
    }
    let read_total = read_res?;
    ensure!(
        read_total == total,
        "远端文件读取不完整（{read_total}/{total}），已放弃覆盖"
    );
    temp.as_file_mut().flush()?;
    if cancel.load(Ordering::Acquire) {
        bail!("用户已取消同步");
    }
    if noclobber {
        temp.persist_noclobber(local_target)
            .map_err(|e| e.error)
            .context("保存冲突副本失败")?;
    } else {
        let temp_path = temp.into_temp_path();
        if let Err(e) = replace_local_file_with_retry(&temp_path, local_target) {
            if is_transient_lock_err(&e) {
                drop(temp_path);
                return Ok(DownloadOutcome::Locked(
                    "本机文件正被其他程序占用，已跳过（下轮重试）".into(),
                ));
            }
            return Err(e.into());
        }
    }
    if remote_meta.mtime_ms > 0 {
        if let Ok(f) = fs::File::options().write(true).open(local_target) {
            let target_time = UNIX_EPOCH + Duration::from_millis(remote_meta.mtime_ms as u64);
            let _ = f.set_modified(target_time);
        }
    }
    let meta = fs::metadata(local_target)?;
    Ok(DownloadOutcome::Done {
        sha256: hex::encode(hasher.finalize()),
        local: LocalMeta {
            size: meta.len(),
            mtime_ms: system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH)),
        },
    })
}

pub fn is_network_error(err: &anyhow::Error) -> bool {
    let msg = err.to_string();
    msg.contains("无法连接")
        || msg.contains("无法解析")
        || msg.contains("SMB 接收失败")
        || msg.contains("SMB 发送失败")
        || msg.contains("SMB 接收报文体失败")
        || msg.contains("SMB 连接已断开")
        || msg.contains("SMB 帧类型异常")
        || msg.contains("SMB 响应序号失步")
        || msg.contains("timed out")
        || msg.contains("connection reset")
        || msg.contains("broken pipe")
        || msg.contains("forcibly closed")
        || msg.contains("10060")
        || msg.contains("10061")
        || msg.contains("10054")
        || msg.contains("10051")
        || msg.contains("10065")
}

pub fn dry_run(
    root: &Path,
    cfg: &SmbConfig,
    name: String,
    rule_id: Option<String>,
    direction: SyncDirection,
    local_dir_str: &str,
    remote_dir_str: &str,
    custom_ignore: &str,
    cancel: &AtomicBool,
) -> Result<SyncDryRunResult> {
    let local_root = validate_local_dir(root, local_dir_str)?;
    let remote_base = normalize_remote_base(remote_dir_str)?;
    let matcher = IgnoreMatcher::new(custom_ignore);
    let baseline = if let Some(ref rid) = rule_id {
        let conn = db::open(root)?;
        db::load_entries(&conn, rid)?
    } else {
        HashMap::new()
    };

    let (local_files, mut items) = scan_local(&local_root, &matcher, cancel)?;
    let mut client = SmbClient::connect(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let (remote_files, remote_skipped, _) =
        scan_remote(&mut client, &remote_base, &matcher, cancel)?;
    items.extend(remote_skipped);

    let mut all_paths = BTreeSet::new();
    all_paths.extend(baseline.keys().cloned());
    all_paths.extend(local_files.keys().cloned());
    all_paths.extend(remote_files.keys().cloned());

    let mut uploaded = 0u32;
    let mut downloaded = 0u32;
    let mut ignored = 0u32;
    let mut conflicts = 0u32;
    let skipped = items.len() as u32;
    let mut truncated = items.len() >= MAX_DRY_RUN_ITEMS;

    for rel in all_paths {
        if cancel.load(Ordering::Acquire) {
            bail!("用户已取消试跑");
        }
        let b = baseline.get(&rel);
        let l = local_files.get(&rel);
        let r = remote_files.get(&rel);
        let action = plan_entry(direction, b, l, r, || match (l, r) {
            (Some(lm), Some(rm)) => {
                hashes_equal(&local_root, &remote_base, &rel, lm, rm, &mut client, cancel)
            }
            _ => None,
        });
        match action {
            Some(PlanAction::Upload) => {
                uploaded += 1;
                if items.len() < MAX_DRY_RUN_ITEMS {
                    items.push(SyncRunItem {
                        action: SyncActionKind::Upload,
                        rel_path: rel,
                        detail: "将上传到远端（先写临时 .part 再原子替换）".into(),
                    });
                } else {
                    truncated = true;
                }
            }
            Some(PlanAction::Download) => {
                downloaded += 1;
                if items.len() < MAX_DRY_RUN_ITEMS {
                    items.push(SyncRunItem {
                        action: SyncActionKind::Download,
                        rel_path: rel,
                        detail: "将下载到本机（先写临时 .part 再原子替换）".into(),
                    });
                } else {
                    truncated = true;
                }
            }
            Some(PlanAction::IgnoredDeleteLocal { reason })
            | Some(PlanAction::IgnoredDeleteRemote { reason }) => {
                ignored += 1;
                if items.len() < MAX_DRY_RUN_ITEMS {
                    items.push(SyncRunItem {
                        action: SyncActionKind::IgnoredDelete,
                        rel_path: rel,
                        detail: reason.into(),
                    });
                } else {
                    truncated = true;
                }
            }
            Some(PlanAction::ConflictCopy) => {
                conflicts += 1;
                if items.len() < MAX_DRY_RUN_ITEMS {
                    let detail = if direction == SyncDirection::Bidirectional {
                        "双端均修改且内容不同，将保留本机并将远端另存为 *.sync-conflict-* 副本"
                    } else {
                        "目标目录文件与源目录不一致，将生成 *.sync-conflict-* 副本保留双方"
                    };
                    items.push(SyncRunItem {
                        action: SyncActionKind::ConflictCopy,
                        rel_path: rel,
                        detail: detail.into(),
                    });
                } else {
                    truncated = true;
                }
            }
            Some(PlanAction::RecordSynced { .. }) | Some(PlanAction::RemoveBaseline) | None => {}
        }
    }
    Ok(SyncDryRunResult {
        rule_id,
        name,
        direction,
        local_path: local_root.display().to_string(),
        remote_path: if remote_base.is_empty() {
            "/".into()
        } else {
            format!("/{remote_base}")
        },
        uploaded,
        downloaded,
        ignored,
        conflicts,
        skipped,
        truncated,
        items,
    })
}

pub fn execute_rule(
    root: &Path,
    rule: &RuleRow,
    cfg: &SmbConfig,
    trigger: &str,
    cancel: &AtomicBool,
    on_progress: impl FnMut(SyncProgress),
) -> Result<RunOutcome> {
    execute_rule_with_abort(root, rule, cfg, trigger, cancel, None, on_progress)
}

pub fn execute_rule_with_abort(
    root: &Path,
    rule: &RuleRow,
    cfg: &SmbConfig,
    trigger: &str,
    cancel: &AtomicBool,
    abort_slot: Option<&Mutex<Option<dj_smb2::SmbAbort>>>,
    mut on_progress: impl FnMut(SyncProgress),
) -> Result<RunOutcome> {
    let _abort_guard = AbortGuard(abort_slot);
    let started = Instant::now();
    let started_at = now_secs();
    let local_root = validate_local_dir(root, &rule.local_path)?;
    let remote_base = normalize_remote_base(&rule.remote_path)?;
    let matcher = IgnoreMatcher::new(&rule.custom_ignore);
    let conn = db::open(root)?;
    let baseline = db::load_entries(&conn, &rule.id)?;

    let emit = |cb: &mut dyn FnMut(SyncProgress),
                stage: &str,
                file: &str,
                done: u32,
                total: u32,
                bytes: u64,
                total_bytes: u64,
                pct: u8,
                speed: &str| {
        cb(SyncProgress {
            rule_id: rule.id.clone(),
            stage: stage.into(),
            current_file: file.into(),
            done_files: done,
            total_files: total,
            transferred_bytes: bytes,
            total_bytes,
            percent: pct,
            speed: speed.into(),
        });
    };

    emit(
        &mut on_progress,
        "连接校验",
        "正在连接 Samba 共享目录…",
        0,
        0,
        0,
        0,
        5,
        "-",
    );
    let mut client = match SmbClient::connect(cfg) {
        Ok(c) => c,
        Err(e) => {
            let err = anyhow::anyhow!("{e}");
            let offline = is_network_error(&err);
            let msg = if offline {
                format!("远端不可达：{e}")
            } else {
                format!("连接失败：{e}")
            };
            let _ = db::insert_run_with_items(
                &conn,
                &rule.id,
                trigger,
                started_at,
                started.elapsed().as_millis() as u64,
                if offline { "offline" } else { "error" },
                0,
                0,
                0,
                0,
                0,
                1,
                &[SyncRunItem {
                    action: if offline {
                        SyncActionKind::Skipped
                    } else {
                        SyncActionKind::Error
                    },
                    rel_path: "SMB 连接".into(),
                    detail: msg.clone(),
                }],
            );
            return Ok(RunOutcome {
                status: if offline { "offline" } else { "error" }.into(),
                message: msg,
                uploaded: 0,
                downloaded: 0,
                ignored: 0,
                conflicts: 0,
                skipped: 0,
                errors: 1,
                items: Vec::new(),
                offline,
            });
        }
    };
    install_abort(abort_slot, &client);

    emit(
        &mut on_progress,
        "扫描两端目录",
        "正在扫描本机目录与远端目录…",
        0,
        0,
        0,
        0,
        18,
        "-",
    );
    let (local_files, mut items) = match scan_local(&local_root, &matcher, cancel) {
        Ok(res) => res,
        Err(e) if cancel.load(Ordering::Acquire) => {
            let msg = "已取消同步，原有文件保持完整".to_string();
            let _ = db::insert_run_with_items(
                &conn,
                &rule.id,
                trigger,
                started_at,
                started.elapsed().as_millis() as u64,
                "cancelled",
                0,
                0,
                0,
                0,
                0,
                0,
                &[SyncRunItem {
                    action: SyncActionKind::Skipped,
                    rel_path: "本机目录扫描".into(),
                    detail: msg.clone(),
                }],
            );
            return Ok(RunOutcome {
                status: "cancelled".into(),
                message: msg,
                uploaded: 0,
                downloaded: 0,
                ignored: 0,
                conflicts: 0,
                skipped: 0,
                errors: 0,
                items: Vec::new(),
                offline: false,
            });
        }
        Err(e) => return Err(e),
    };
    let (remote_files, remote_skipped, mut ensured_dirs) =
        match scan_remote(&mut client, &remote_base, &matcher, cancel) {
            Ok(res) => res,
            Err(e) => {
                let offline = is_network_error(&e);
                let status = if cancel.load(Ordering::Acquire) {
                    "cancelled"
                } else if offline {
                    "offline"
                } else {
                    "error"
                };
                let msg = e.to_string();
                let _ = db::insert_run_with_items(
                    &conn,
                    &rule.id,
                    trigger,
                    started_at,
                    started.elapsed().as_millis() as u64,
                    status,
                    0,
                    0,
                    0,
                    0,
                    0,
                    u32::from(status == "error"),
                    &[SyncRunItem {
                        action: if status == "error" {
                            SyncActionKind::Error
                        } else {
                            SyncActionKind::Skipped
                        },
                        rel_path: "远端目录".into(),
                        detail: msg.clone(),
                    }],
                );
                return Ok(RunOutcome {
                    status: status.into(),
                    message: msg,
                    uploaded: 0,
                    downloaded: 0,
                    ignored: 0,
                    conflicts: 0,
                    skipped: 0,
                    errors: u32::from(status == "error"),
                    items: Vec::new(),
                    offline,
                });
            }
        };
    items.extend(remote_skipped);
    let mut skipped = items.len() as u32;

    emit(
        &mut on_progress,
        "比对基准快照",
        "正在分析增量变更与删除忽略项…",
        0,
        0,
        0,
        0,
        35,
        "-",
    );
    let mut all_paths = BTreeSet::new();
    all_paths.extend(baseline.keys().cloned());
    all_paths.extend(local_files.keys().cloned());
    all_paths.extend(remote_files.keys().cloned());

    let mut plan = Vec::new();
    for rel in all_paths {
        if cancel.load(Ordering::Acquire) {
            let _ = db::insert_run_with_items(
                &conn,
                &rule.id,
                trigger,
                started_at,
                started.elapsed().as_millis() as u64,
                "cancelled",
                0,
                0,
                0,
                0,
                skipped,
                0,
                &items,
            );
            return Ok(RunOutcome {
                status: "cancelled".into(),
                message: "已取消同步，原有文件保持完整".into(),
                uploaded: 0,
                downloaded: 0,
                ignored: 0,
                conflicts: 0,
                skipped,
                errors: 0,
                items,
                offline: false,
            });
        }
        let b = baseline.get(&rel);
        let l = local_files.get(&rel);
        let r = remote_files.get(&rel);
        if let Some(act) = plan_entry(rule.direction, b, l, r, || match (l, r) {
            (Some(lm), Some(rm)) => {
                hashes_equal(&local_root, &remote_base, &rel, lm, rm, &mut client, cancel)
            }
            _ => None,
        }) {
            plan.push((rel, act));
        }
    }

    let total_ops = plan
        .iter()
        .filter(|(_, a)| {
            matches!(
                a,
                PlanAction::Upload | PlanAction::Download | PlanAction::ConflictCopy
            )
        })
        .count() as u32;
    let total_bytes: u64 = plan
        .iter()
        .map(|(rel, a)| match a {
            PlanAction::Upload => local_files.get(rel).map(|m| m.size).unwrap_or(0),
            PlanAction::Download | PlanAction::ConflictCopy => {
                remote_files.get(rel).map(|m| m.size).unwrap_or(0)
            }
            _ => 0,
        })
        .sum();

    let mut done_ops = 0u32;
    let mut done_bytes = 0u64;
    let mut uploaded = 0u32;
    let mut downloaded = 0u32;
    let mut ignored = 0u32;
    let mut conflicts = 0u32;
    let mut errors = 0u32;
    let mut consecutive_net_failures = 0u32;
    let mut net_aborted = false;
    let stamp = conflict_stamp();
    let total_plan = plan.len();

    let reconnect = |client: &mut SmbClient| -> Result<()> {
        clear_abort(abort_slot);
        let fresh = SmbClient::connect(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
        install_abort(abort_slot, &fresh);
        *client = fresh;
        Ok(())
    };

    for (plan_idx, (rel, act)) in plan.into_iter().enumerate() {
        let remaining_after = total_plan.saturating_sub(plan_idx + 1);
        if cancel.load(Ordering::Acquire) {
            items.push(SyncRunItem {
                action: SyncActionKind::Skipped,
                rel_path: rel,
                detail: "用户取消，已停止后续传输并保留已完成项".into(),
            });
            let _ = db::insert_run_with_items(
                &conn,
                &rule.id,
                trigger,
                started_at,
                started.elapsed().as_millis() as u64,
                "cancelled",
                uploaded,
                downloaded,
                ignored,
                conflicts,
                skipped,
                errors,
                &items,
            );
            return Ok(RunOutcome {
                status: "cancelled".into(),
                message: "已取消同步，已清理临时文件且原文件完整".into(),
                uploaded,
                downloaded,
                ignored,
                conflicts,
                skipped,
                errors,
                items,
                offline: false,
            });
        }
        let ts = now_secs();
        match act {
            PlanAction::RemoveBaseline => {
                let _ = db::delete_entry(&conn, &rule.id, &rel);
            }
            PlanAction::RecordSynced { sha256 } => {
                if let (Some(lm), Some(rm)) = (local_files.get(&rel), remote_files.get(&rel)) {
                    let _ = db::upsert_entry(
                        &conn,
                        &EntryRow {
                            rule_id: rule.id.clone(),
                            rel_path: rel,
                            local_size: lm.size,
                            local_mtime_ms: lm.mtime_ms,
                            remote_size: rm.size,
                            remote_mtime_ms: rm.mtime_ms,
                            remote_change_ms: rm.change_time_ms,
                            remote_file_id: rm.file_id,
                            content_sha256: sha256,
                            state: "synced".into(),
                            state_reason: String::new(),
                            updated_at: ts,
                        },
                    );
                }
            }
            PlanAction::IgnoredDeleteLocal { reason } => {
                if let Some(rm) = remote_files.get(&rel) {
                    let _ = db::upsert_entry(
                        &conn,
                        &EntryRow {
                            rule_id: rule.id.clone(),
                            rel_path: rel.clone(),
                            local_size: 0,
                            local_mtime_ms: 0,
                            remote_size: rm.size,
                            remote_mtime_ms: rm.mtime_ms,
                            remote_change_ms: rm.change_time_ms,
                            remote_file_id: rm.file_id,
                            content_sha256: baseline
                                .get(&rel)
                                .map(|b| b.content_sha256.clone())
                                .unwrap_or_default(),
                            state: "local_deleted_ignored".into(),
                            state_reason: reason.into(),
                            updated_at: ts,
                        },
                    );
                    ignored += 1;
                    items.push(SyncRunItem {
                        action: SyncActionKind::IgnoredDelete,
                        rel_path: rel,
                        detail: reason.into(),
                    });
                }
            }
            PlanAction::IgnoredDeleteRemote { reason } => {
                if let Some(lm) = local_files.get(&rel) {
                    let _ = db::upsert_entry(
                        &conn,
                        &EntryRow {
                            rule_id: rule.id.clone(),
                            rel_path: rel.clone(),
                            local_size: lm.size,
                            local_mtime_ms: lm.mtime_ms,
                            remote_size: 0,
                            remote_mtime_ms: 0,
                            remote_change_ms: 0,
                            remote_file_id: 0,
                            content_sha256: baseline
                                .get(&rel)
                                .map(|b| b.content_sha256.clone())
                                .unwrap_or_default(),
                            state: "remote_deleted_ignored".into(),
                            state_reason: reason.into(),
                            updated_at: ts,
                        },
                    );
                    ignored += 1;
                    items.push(SyncRunItem {
                        action: SyncActionKind::IgnoredDelete,
                        rel_path: rel,
                        detail: reason.into(),
                    });
                }
            }
            PlanAction::Upload => {
                let Some(lm) = local_files.get(&rel) else {
                    continue;
                };
                let lp = safe_join_local(&local_root, &rel)?;
                let rp = remote_join(&remote_base, &rel)?;
                let pct_base = if total_ops > 0 {
                    35 + ((done_ops * 60) / total_ops) as u8
                } else {
                    50
                };
                emit(
                    &mut on_progress,
                    &format!("正在上传 ({}/{})", done_ops + 1, total_ops.max(1)),
                    &rel,
                    done_ops,
                    total_ops,
                    done_bytes,
                    total_bytes,
                    pct_base.min(95),
                    "-",
                );
                let mut speed = SpeedTracker::new(done_bytes);
                let file_started = Instant::now();
                let first_res = upload_atomic(
                    &mut client,
                    &lp,
                    &rp,
                    lm,
                    &mut ensured_dirs,
                    UPLOAD_CHUNK_SIZE,
                    UPLOAD_IN_FLIGHT_BYTES,
                    cancel,
                    |pos, _total| {
                        let cur = done_bytes + pos;
                        if let Some(spd) = speed.sample(cur) {
                            let pct = if total_bytes > 0 {
                                (35 + (cur * 60) / total_bytes).min(95) as u8
                            } else {
                                pct_base
                            };
                            emit(
                                &mut on_progress,
                                &format!("正在上传 ({}/{})", done_ops + 1, total_ops.max(1)),
                                &rel,
                                done_ops,
                                total_ops,
                                cur,
                                total_bytes,
                                pct,
                                &spd,
                            );
                        }
                    },
                );
                let final_res = match first_res {
                    Ok(ok) => Ok(ok),
                    Err((e, _)) if cancel.load(Ordering::Acquire) => Err((e, false)),
                    Err((err, leftover_tmp)) if client.is_broken() || is_network_error(&err) => {
                        emit(
                            &mut on_progress,
                            "连接中断，正在重连并重试…",
                            &rel,
                            done_ops,
                            total_ops,
                            done_bytes,
                            total_bytes,
                            pct_base.min(95),
                            "-",
                        );
                        match reconnect(&mut client) {
                            Ok(()) => {
                                if let Some(tmp) = leftover_tmp {
                                    let _ = client.delete_if_exists(&tmp);
                                }
                                speed.reset(done_bytes);
                                match upload_atomic(
                                    &mut client,
                                    &lp,
                                    &rp,
                                    lm,
                                    &mut ensured_dirs,
                                    RETRY_CHUNK_SIZE,
                                    RETRY_IN_FLIGHT_BYTES,
                                    cancel,
                                    |pos, _total| {
                                        let cur = done_bytes + pos;
                                        if let Some(spd) = speed.sample(cur) {
                                            let pct = if total_bytes > 0 {
                                                (35 + (cur * 60) / total_bytes).min(95) as u8
                                            } else {
                                                pct_base
                                            };
                                            emit(
                                                &mut on_progress,
                                                &format!(
                                                    "正在上传 ({}/{})",
                                                    done_ops + 1,
                                                    total_ops.max(1)
                                                ),
                                                &rel,
                                                done_ops,
                                                total_ops,
                                                cur,
                                                total_bytes,
                                                pct,
                                                &spd,
                                            );
                                        }
                                    },
                                ) {
                                    Ok(ok) => Ok(ok),
                                    Err((e, _)) if cancel.load(Ordering::Acquire) => {
                                        Err((e, false))
                                    }
                                    Err((retry_err, retry_tmp)) => {
                                        if let Some(tmp2) = retry_tmp {
                                            if reconnect(&mut client).is_ok() {
                                                let _ = client.delete_if_exists(&tmp2);
                                            }
                                        }
                                        let is_net =
                                            client.is_broken() || is_network_error(&retry_err);
                                        Err((
                                            anyhow::anyhow!("已重连重试仍失败：{retry_err}"),
                                            is_net,
                                        ))
                                    }
                                }
                            }
                            Err(re) => {
                                errors += 1;
                                items.push(SyncRunItem {
                                    action: SyncActionKind::Error,
                                    rel_path: rel,
                                    detail: format!("上传失败：{err}"),
                                });
                                if remaining_after > 0 {
                                    skipped += remaining_after as u32;
                                }
                                items.push(SyncRunItem {
                                    action: SyncActionKind::Skipped,
                                    rel_path: "后续文件".into(),
                                    detail: format!(
                                        "远端重连失败（{re}），已中止剩余 {remaining_after} 项并进入离线重试"
                                    ),
                                });
                                net_aborted = true;
                                break;
                            }
                        }
                    }
                    Err((e, _)) => Err((e, false)),
                };
                match final_res {
                    Ok((sha256, rm)) => {
                        consecutive_net_failures = 0;
                        done_ops += 1;
                        done_bytes += lm.size;
                        uploaded += 1;
                        let _ = db::upsert_entry(
                            &conn,
                            &EntryRow {
                                rule_id: rule.id.clone(),
                                rel_path: rel.clone(),
                                local_size: lm.size,
                                local_mtime_ms: lm.mtime_ms,
                                remote_size: rm.size,
                                remote_mtime_ms: rm.mtime_ms,
                                remote_change_ms: rm.change_time_ms,
                                remote_file_id: rm.file_id,
                                content_sha256: sha256,
                                state: "synced".into(),
                                state_reason: String::new(),
                                updated_at: ts,
                            },
                        );
                        items.push(SyncRunItem {
                            action: SyncActionKind::Upload,
                            rel_path: rel,
                            detail: format!(
                                "已通过临时 .part 原子上传（{} 字节 · {}）",
                                lm.size,
                                format_speed(
                                    lm.size as f64 / file_started.elapsed().as_secs_f64().max(0.05)
                                )
                            ),
                        });
                    }
                    Err(_) if cancel.load(Ordering::Acquire) => {
                        items.push(SyncRunItem {
                            action: SyncActionKind::Skipped,
                            rel_path: rel,
                            detail: "用户取消上传，已清理远端 .part 临时文件".into(),
                        });
                        let _ = db::insert_run_with_items(
                            &conn,
                            &rule.id,
                            trigger,
                            started_at,
                            started.elapsed().as_millis() as u64,
                            "cancelled",
                            uploaded,
                            downloaded,
                            ignored,
                            conflicts,
                            skipped,
                            errors,
                            &items,
                        );
                        return Ok(RunOutcome {
                            status: "cancelled".into(),
                            message: "已取消同步，已清理临时文件且原文件完整".into(),
                            uploaded,
                            downloaded,
                            ignored,
                            conflicts,
                            skipped,
                            errors,
                            items,
                            offline: false,
                        });
                    }
                    Err((e, is_net)) => {
                        errors += 1;
                        items.push(SyncRunItem {
                            action: SyncActionKind::Error,
                            rel_path: rel,
                            detail: format!("上传失败：{e}"),
                        });
                        if is_net {
                            consecutive_net_failures += 1;
                            if consecutive_net_failures >= 2 {
                                if remaining_after > 0 {
                                    skipped += remaining_after as u32;
                                    items.push(SyncRunItem {
                                        action: SyncActionKind::Skipped,
                                        rel_path: "后续文件".into(),
                                        detail: format!(
                                            "连续出现网络传输失败，已中止剩余 {remaining_after} 项并进入离线重试"
                                        ),
                                    });
                                }
                                net_aborted = true;
                                break;
                            }
                        } else {
                            consecutive_net_failures = 0;
                        }
                    }
                }
            }
            PlanAction::Download => {
                let Some(rm) = remote_files.get(&rel) else {
                    continue;
                };
                let lp = safe_join_local(&local_root, &rel)?;
                let rp = remote_join(&remote_base, &rel)?;
                let pct_base = if total_ops > 0 {
                    35 + ((done_ops * 60) / total_ops) as u8
                } else {
                    50
                };
                emit(
                    &mut on_progress,
                    &format!("正在下载 ({}/{})", done_ops + 1, total_ops.max(1)),
                    &rel,
                    done_ops,
                    total_ops,
                    done_bytes,
                    total_bytes,
                    pct_base.min(95),
                    "-",
                );
                let mut speed = SpeedTracker::new(done_bytes);
                let first_res = download_atomic(
                    &mut client,
                    &rp,
                    &lp,
                    rm,
                    false,
                    DOWNLOAD_CHUNK_SIZE,
                    DOWNLOAD_IN_FLIGHT_BYTES,
                    cancel,
                    |pos, _total| {
                        let cur = done_bytes + pos;
                        if let Some(spd) = speed.sample(cur) {
                            let pct = if total_bytes > 0 {
                                (35 + (cur * 60) / total_bytes).min(95) as u8
                            } else {
                                pct_base
                            };
                            emit(
                                &mut on_progress,
                                &format!("正在下载 ({}/{})", done_ops + 1, total_ops.max(1)),
                                &rel,
                                done_ops,
                                total_ops,
                                cur,
                                total_bytes,
                                pct,
                                &spd,
                            );
                        }
                    },
                );
                let final_res = match first_res {
                    Ok(ok) => Ok(ok),
                    Err(e) if cancel.load(Ordering::Acquire) => Err((e, false)),
                    Err(err) if client.is_broken() || is_network_error(&err) => {
                        emit(
                            &mut on_progress,
                            "连接中断，正在重连并重试…",
                            &rel,
                            done_ops,
                            total_ops,
                            done_bytes,
                            total_bytes,
                            pct_base.min(95),
                            "-",
                        );
                        match reconnect(&mut client) {
                            Ok(()) => {
                                speed.reset(done_bytes);
                                match download_atomic(
                                    &mut client,
                                    &rp,
                                    &lp,
                                    rm,
                                    false,
                                    RETRY_CHUNK_SIZE,
                                    RETRY_IN_FLIGHT_BYTES,
                                    cancel,
                                    |pos, _total| {
                                        let cur = done_bytes + pos;
                                        if let Some(spd) = speed.sample(cur) {
                                            let pct = if total_bytes > 0 {
                                                (35 + (cur * 60) / total_bytes).min(95) as u8
                                            } else {
                                                pct_base
                                            };
                                            emit(
                                                &mut on_progress,
                                                &format!(
                                                    "正在下载 ({}/{})",
                                                    done_ops + 1,
                                                    total_ops.max(1)
                                                ),
                                                &rel,
                                                done_ops,
                                                total_ops,
                                                cur,
                                                total_bytes,
                                                pct,
                                                &spd,
                                            );
                                        }
                                    },
                                ) {
                                    Ok(ok) => Ok(ok),
                                    Err(e) if cancel.load(Ordering::Acquire) => Err((e, false)),
                                    Err(retry_err) => {
                                        let is_net =
                                            client.is_broken() || is_network_error(&retry_err);
                                        Err((
                                            anyhow::anyhow!("已重连重试仍失败：{retry_err}"),
                                            is_net,
                                        ))
                                    }
                                }
                            }
                            Err(re) => {
                                errors += 1;
                                items.push(SyncRunItem {
                                    action: SyncActionKind::Error,
                                    rel_path: rel,
                                    detail: format!("下载失败：{err}"),
                                });
                                if remaining_after > 0 {
                                    skipped += remaining_after as u32;
                                }
                                items.push(SyncRunItem {
                                    action: SyncActionKind::Skipped,
                                    rel_path: "后续文件".into(),
                                    detail: format!(
                                        "远端重连失败（{re}），已中止剩余 {remaining_after} 项并进入离线重试"
                                    ),
                                });
                                net_aborted = true;
                                break;
                            }
                        }
                    }
                    Err(e) => Err((e, false)),
                };
                match final_res {
                    Ok(DownloadOutcome::Done { sha256, local: lm }) => {
                        consecutive_net_failures = 0;
                        done_ops += 1;
                        done_bytes += rm.size;
                        downloaded += 1;
                        let _ = db::upsert_entry(
                            &conn,
                            &EntryRow {
                                rule_id: rule.id.clone(),
                                rel_path: rel.clone(),
                                local_size: lm.size,
                                local_mtime_ms: lm.mtime_ms,
                                remote_size: rm.size,
                                remote_mtime_ms: rm.mtime_ms,
                                remote_change_ms: rm.change_time_ms,
                                remote_file_id: rm.file_id,
                                content_sha256: sha256,
                                state: "synced".into(),
                                state_reason: String::new(),
                                updated_at: ts,
                            },
                        );
                        items.push(SyncRunItem {
                            action: SyncActionKind::Download,
                            rel_path: rel,
                            detail: format!("已原子下载至本机（{} 字节）", rm.size),
                        });
                    }
                    Ok(DownloadOutcome::Locked(reason)) => {
                        consecutive_net_failures = 0;
                        done_ops += 1;
                        skipped += 1;
                        items.push(SyncRunItem {
                            action: SyncActionKind::Skipped,
                            rel_path: rel,
                            detail: reason,
                        });
                    }
                    Err(_) if cancel.load(Ordering::Acquire) => {
                        items.push(SyncRunItem {
                            action: SyncActionKind::Skipped,
                            rel_path: rel,
                            detail: "用户取消下载，已清理本地 .part 临时文件".into(),
                        });
                        let _ = db::insert_run_with_items(
                            &conn,
                            &rule.id,
                            trigger,
                            started_at,
                            started.elapsed().as_millis() as u64,
                            "cancelled",
                            uploaded,
                            downloaded,
                            ignored,
                            conflicts,
                            skipped,
                            errors,
                            &items,
                        );
                        return Ok(RunOutcome {
                            status: "cancelled".into(),
                            message: "已取消同步，已清理临时文件且原文件完整".into(),
                            uploaded,
                            downloaded,
                            ignored,
                            conflicts,
                            skipped,
                            errors,
                            items,
                            offline: false,
                        });
                    }
                    Err((e, is_net)) => {
                        errors += 1;
                        items.push(SyncRunItem {
                            action: SyncActionKind::Error,
                            rel_path: rel,
                            detail: format!("下载失败：{e}"),
                        });
                        if is_net {
                            consecutive_net_failures += 1;
                            if consecutive_net_failures >= 2 {
                                if remaining_after > 0 {
                                    skipped += remaining_after as u32;
                                    items.push(SyncRunItem {
                                        action: SyncActionKind::Skipped,
                                        rel_path: "后续文件".into(),
                                        detail: format!(
                                            "连续出现网络传输失败，已中止剩余 {remaining_after} 项并进入离线重试"
                                        ),
                                    });
                                }
                                net_aborted = true;
                                break;
                            }
                        } else {
                            consecutive_net_failures = 0;
                        }
                    }
                }
            }
            PlanAction::ConflictCopy => {
                let (Some(lm), Some(rm)) = (local_files.get(&rel), remote_files.get(&rel)) else {
                    continue;
                };
                let rp = remote_join(&remote_base, &rel)?;
                let mut copy_rel = conflict_copy_rel(&rel, &stamp, 1);
                let mut copy_local = safe_join_local(&local_root, &copy_rel)?;
                for n in 2..=99u32 {
                    if !copy_local.exists() {
                        break;
                    }
                    copy_rel = conflict_copy_rel(&rel, &stamp, n);
                    copy_local = safe_join_local(&local_root, &copy_rel)?;
                }
                let pct_base = if total_ops > 0 {
                    (35 + (done_ops * 60) / total_ops).min(95) as u8
                } else {
                    70
                };
                emit(
                    &mut on_progress,
                    &format!("生成冲突副本 ({}/{})", done_ops + 1, total_ops.max(1)),
                    &rel,
                    done_ops,
                    total_ops,
                    done_bytes,
                    total_bytes,
                    pct_base,
                    "-",
                );
                let first_res = download_atomic(
                    &mut client,
                    &rp,
                    &copy_local,
                    rm,
                    true,
                    DOWNLOAD_CHUNK_SIZE,
                    DOWNLOAD_IN_FLIGHT_BYTES,
                    cancel,
                    |_, _| {},
                );
                let final_res = match first_res {
                    Ok(ok) => Ok(ok),
                    Err(e) if cancel.load(Ordering::Acquire) => Err((e, false)),
                    Err(err) if client.is_broken() || is_network_error(&err) => {
                        emit(
                            &mut on_progress,
                            "连接中断，正在重连并重试…",
                            &rel,
                            done_ops,
                            total_ops,
                            done_bytes,
                            total_bytes,
                            pct_base,
                            "-",
                        );
                        match reconnect(&mut client) {
                            Ok(()) => match download_atomic(
                                &mut client,
                                &rp,
                                &copy_local,
                                rm,
                                true,
                                RETRY_CHUNK_SIZE,
                                RETRY_IN_FLIGHT_BYTES,
                                cancel,
                                |_, _| {},
                            ) {
                                Ok(ok) => Ok(ok),
                                Err(e) if cancel.load(Ordering::Acquire) => Err((e, false)),
                                Err(retry_err) => {
                                    let is_net = client.is_broken() || is_network_error(&retry_err);
                                    Err((anyhow::anyhow!("已重连重试仍失败：{retry_err}"), is_net))
                                }
                            },
                            Err(re) => {
                                errors += 1;
                                items.push(SyncRunItem {
                                    action: SyncActionKind::Error,
                                    rel_path: rel,
                                    detail: format!("保存冲突副本失败：{err}"),
                                });
                                if remaining_after > 0 {
                                    skipped += remaining_after as u32;
                                }
                                items.push(SyncRunItem {
                                    action: SyncActionKind::Skipped,
                                    rel_path: "后续文件".into(),
                                    detail: format!(
                                        "远端重连失败（{re}），已中止剩余 {remaining_after} 项并进入离线重试"
                                    ),
                                });
                                net_aborted = true;
                                break;
                            }
                        }
                    }
                    Err(e) => Err((e, false)),
                };
                match final_res {
                    Ok(DownloadOutcome::Done { .. }) => {
                        consecutive_net_failures = 0;
                        done_ops += 1;
                        done_bytes += rm.size;
                        conflicts += 1;
                        let _ = db::insert_conflict(
                            &conn,
                            &ConflictRow {
                                id: 0,
                                rule_id: rule.id.clone(),
                                rel_path: rel.clone(),
                                conflict_copy_path: copy_rel.clone(),
                                local_size: lm.size,
                                local_mtime_ms: lm.mtime_ms,
                                remote_size: rm.size,
                                remote_mtime_ms: rm.mtime_ms,
                                created_at: ts,
                            },
                        );
                        // Advance baseline to current versions so subsequent runs do not re-create the same conflict copy.
                        let _ = db::upsert_entry(
                            &conn,
                            &EntryRow {
                                rule_id: rule.id.clone(),
                                rel_path: rel.clone(),
                                local_size: lm.size,
                                local_mtime_ms: lm.mtime_ms,
                                remote_size: rm.size,
                                remote_mtime_ms: rm.mtime_ms,
                                remote_change_ms: rm.change_time_ms,
                                remote_file_id: rm.file_id,
                                content_sha256: String::new(),
                                state: "synced".into(),
                                state_reason: String::new(),
                                updated_at: ts,
                            },
                        );
                        items.push(SyncRunItem {
                            action: SyncActionKind::ConflictCopy,
                            rel_path: rel,
                            detail: format!("两端内容不一致，已保留本机并将远端另存为 {copy_rel}"),
                        });
                    }
                    Ok(DownloadOutcome::Locked(reason)) => {
                        consecutive_net_failures = 0;
                        done_ops += 1;
                        skipped += 1;
                        items.push(SyncRunItem {
                            action: SyncActionKind::Skipped,
                            rel_path: rel,
                            detail: reason,
                        });
                    }
                    Err(_) if cancel.load(Ordering::Acquire) => {
                        items.push(SyncRunItem {
                            action: SyncActionKind::Skipped,
                            rel_path: rel,
                            detail: "用户取消保存冲突副本，已清理本地 .part 临时文件".into(),
                        });
                        let _ = db::insert_run_with_items(
                            &conn,
                            &rule.id,
                            trigger,
                            started_at,
                            started.elapsed().as_millis() as u64,
                            "cancelled",
                            uploaded,
                            downloaded,
                            ignored,
                            conflicts,
                            skipped,
                            errors,
                            &items,
                        );
                        return Ok(RunOutcome {
                            status: "cancelled".into(),
                            message: "已取消同步，已清理临时文件且原文件完整".into(),
                            uploaded,
                            downloaded,
                            ignored,
                            conflicts,
                            skipped,
                            errors,
                            items,
                            offline: false,
                        });
                    }
                    Err((e, is_net)) => {
                        errors += 1;
                        items.push(SyncRunItem {
                            action: SyncActionKind::Error,
                            rel_path: rel,
                            detail: format!("保存冲突副本失败：{e}"),
                        });
                        if is_net {
                            consecutive_net_failures += 1;
                            if consecutive_net_failures >= 2 {
                                if remaining_after > 0 {
                                    skipped += remaining_after as u32;
                                    items.push(SyncRunItem {
                                        action: SyncActionKind::Skipped,
                                        rel_path: "后续文件".into(),
                                        detail: format!(
                                            "连续出现网络传输失败，已中止剩余 {remaining_after} 项并进入离线重试"
                                        ),
                                    });
                                }
                                net_aborted = true;
                                break;
                            }
                        } else {
                            consecutive_net_failures = 0;
                        }
                    }
                }
            }
        }
    }

    emit(
        &mut on_progress,
        "更新基准快照",
        "同步收尾完成",
        done_ops,
        total_ops,
        done_bytes,
        total_bytes,
        100,
        "完成",
    );

    let first_err = items
        .iter()
        .find(|i| i.action == SyncActionKind::Error)
        .map(|i| truncate_chars(&format!("{}: {}", i.rel_path, i.detail), 120));

    let status = if net_aborted {
        if uploaded == 0 && downloaded == 0 {
            "offline"
        } else {
            "partial_error"
        }
    } else if errors > 0 {
        "partial_error"
    } else if conflicts > 0 {
        "partial"
    } else {
        "ok"
    };
    let message = if net_aborted {
        if uploaded == 0 && downloaded == 0 {
            format!("远端连接中断（{}）", first_err.unwrap_or_default())
        } else {
            format!(
                "上传 {uploaded} · 下载 {downloaded} · 失败 {errors}（{}）",
                first_err.unwrap_or_default()
            )
        }
    } else if errors > 0 {
        format!(
            "上传 {uploaded} · 下载 {downloaded} · 忽略删除 {ignored} · 冲突 {conflicts} · 失败 {errors}（{}）",
            first_err.unwrap_or_default()
        )
    } else {
        format!("上传 {uploaded} · 下载 {downloaded} · 忽略删除 {ignored} · 冲突 {conflicts}")
    };
    let _ = db::insert_run_with_items(
        &conn,
        &rule.id,
        trigger,
        started_at,
        started.elapsed().as_millis() as u64,
        status,
        uploaded,
        downloaded,
        ignored,
        conflicts,
        skipped,
        errors,
        &items,
    );
    Ok(RunOutcome {
        status: status.into(),
        message,
        uploaded,
        downloaded,
        ignored,
        conflicts,
        skipped,
        errors,
        items,
        offline: net_aborted,
    })
}

pub fn recover_ignored(
    root: &Path,
    rule: &RuleRow,
    cfg: &SmbConfig,
    rel_path: &str,
) -> Result<String> {
    let local_root = validate_local_dir(root, &rule.local_path)?;
    let remote_base = normalize_remote_base(&rule.remote_path)?;
    let conn = db::open(root)?;
    let entries = db::load_entries(&conn, &rule.id)?;
    let entry = entries
        .get(rel_path)
        .context("未找到对应的删除忽略记录")?
        .clone();
    ensure!(
        entry.state == "local_deleted_ignored" || entry.state == "remote_deleted_ignored",
        "该记录不在忽略删除状态"
    );
    let started = Instant::now();
    let started_at = now_secs();
    let mut client = SmbClient::connect(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let cancel = AtomicBool::new(false);
    let lp = safe_join_local(&local_root, rel_path)?;
    let rp = remote_join(&remote_base, rel_path)?;

    let (msg, uploaded, downloaded, action) = if entry.state == "local_deleted_ignored" {
        let st = client.stat(&rp).map_err(|e| anyhow::anyhow!("{e}"))?;
        let rm = RemoteMeta {
            size: st.size,
            mtime_ms: st.mtime_ms,
            change_time_ms: st.change_time_ms,
            file_id: entry.remote_file_id,
        };
        match download_atomic(
            &mut client,
            &rp,
            &lp,
            &rm,
            false,
            DOWNLOAD_CHUNK_SIZE,
            DOWNLOAD_IN_FLIGHT_BYTES,
            &cancel,
            |_, _| {},
        )? {
            DownloadOutcome::Done { sha256, local: lm } => {
                db::upsert_entry(
                    &conn,
                    &EntryRow {
                        rule_id: rule.id.clone(),
                        rel_path: rel_path.into(),
                        local_size: lm.size,
                        local_mtime_ms: lm.mtime_ms,
                        remote_size: rm.size,
                        remote_mtime_ms: rm.mtime_ms,
                        remote_change_ms: rm.change_time_ms,
                        remote_file_id: rm.file_id,
                        content_sha256: sha256,
                        state: "synced".into(),
                        state_reason: String::new(),
                        updated_at: started_at,
                    },
                )?;
                (
                    format!("已从远端重新拉回本机：{rel_path}"),
                    0,
                    1,
                    SyncActionKind::Download,
                )
            }
            DownloadOutcome::Locked(reason) => bail!("{reason}"),
        }
    } else {
        ensure!(lp.is_file(), "本机原文件已不存在，无法重新上传");
        let meta = fs::metadata(&lp)?;
        let lm = LocalMeta {
            size: meta.len(),
            mtime_ms: system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH)),
        };
        let mut ensured_dirs = HashSet::new();
        let (sha256, rm) = upload_atomic(
            &mut client,
            &lp,
            &rp,
            &lm,
            &mut ensured_dirs,
            UPLOAD_CHUNK_SIZE,
            UPLOAD_IN_FLIGHT_BYTES,
            &cancel,
            |_, _| {},
        )
        .map_err(|(e, _)| e)?;
        db::upsert_entry(
            &conn,
            &EntryRow {
                rule_id: rule.id.clone(),
                rel_path: rel_path.into(),
                local_size: lm.size,
                local_mtime_ms: lm.mtime_ms,
                remote_size: rm.size,
                remote_mtime_ms: rm.mtime_ms,
                remote_change_ms: rm.change_time_ms,
                remote_file_id: rm.file_id,
                content_sha256: sha256,
                state: "synced".into(),
                state_reason: String::new(),
                updated_at: started_at,
            },
        )?;
        (
            format!("已从本机重新上传至远端：{rel_path}"),
            1,
            0,
            SyncActionKind::Upload,
        )
    };

    let _ = db::insert_run_with_items(
        &conn,
        &rule.id,
        "手动恢复",
        started_at,
        started.elapsed().as_millis() as u64,
        "ok",
        uploaded,
        downloaded,
        0,
        0,
        0,
        0,
        &[SyncRunItem {
            action,
            rel_path: rel_path.into(),
            detail: msg.clone(),
        }],
    );
    Ok(msg)
}

pub fn resolve_conflict(
    root: &Path,
    rule: &RuleRow,
    conflict_id: i64,
    resolution: ConflictResolution,
) -> Result<String> {
    let local_root = validate_local_dir(root, &rule.local_path)?;
    let conn = db::open(root)?;
    let conflict =
        db::get_conflict(&conn, &rule.id, conflict_id)?.context("该冲突记录不存在或已处理")?;
    let local_orig = safe_join_local(&local_root, &conflict.rel_path)?;
    let local_copy = safe_join_local(&local_root, &conflict.conflict_copy_path)?;
    let msg = match resolution {
        ConflictResolution::KeepBoth => {
            format!("已确认保留双方：{} 与冲突副本均保留", conflict.rel_path)
        }
        ConflictResolution::KeepLocalDeleteCopy => {
            if local_copy.is_file() {
                fs::remove_file(&local_copy).context("无法删除冲突副本（可能被占用）")?;
            }
            format!("已保留本机版本并删除副本：{}", conflict.conflict_copy_path)
        }
        ConflictResolution::UseCopyReplaceLocal => {
            ensure!(local_copy.is_file(), "冲突副本文件已不存在，无法替换");
            replace_local_file_with_retry(&local_copy, &local_orig)
                .context("用冲突副本替换本机文件失败")?;
            if let Ok(meta) = fs::metadata(&local_orig) {
                let mut entries = db::load_entries(&conn, &rule.id)?;
                if let Some(mut e) = entries.remove(&conflict.rel_path) {
                    e.local_size = meta.len();
                    e.local_mtime_ms = system_time_to_ms(meta.modified().unwrap_or(UNIX_EPOCH));
                    e.updated_at = now_secs();
                    let _ = db::upsert_entry(&conn, &e);
                }
            }
            format!("已用远端冲突副本替换本机原文件：{}", conflict.rel_path)
        }
    };
    db::resolve_conflict(&conn, &rule.id, conflict_id)?;
    Ok(msg)
}
