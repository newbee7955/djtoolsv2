//! Host update handoff, lock probing, atomic managed-file swap and rollback.
//! Zero HTTP, ZIP or GPUI dependencies; never terminates running processes.
use super::{center, find, update_ui::ProgressWindow};
use anyhow::{bail, ensure, Context, Result};
use dj_native::{host_release, profile_dir, public_key, release_file, verify_release};
use ed25519_dalek::VerifyingKey;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    env,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::UI::WindowsAndMessaging::IsWindow;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_ALL: u32 = 7;

const MAX_SUMS_BYTES: u64 = 65_536;
const SIG_BYTES: usize = 64;
const MAX_SINGLE_FILE: u64 = 512 << 20;

const EXIT_POLL: Duration = Duration::from_millis(100);
const EXIT_TIMEOUT: Duration = Duration::from_secs(120);
const LOCK_GRACE: Duration = Duration::from_secs(3);
const LOCK_POLL: Duration = Duration::from_millis(150);

const CLEANUP_RETRIES: usize = 20;
const CLEANUP_BACKOFF: Duration = Duration::from_millis(150);

const STAGE_PREFIX: &str = ".dj-update-stage-";
const ROLLBACK_PREFIX: &str = ".dj-rollback-";

fn is_reparse_attr(meta: &fs::Metadata) -> bool {
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

fn is_reserved_name(segment: &str) -> bool {
    let base = segment.split('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(base.as_str(), "con" | "prn" | "aux" | "nul")
        || (base.len() == 4
            && matches!(&base[..3], "com" | "lpt")
            && base.as_bytes()[3].is_ascii_digit()
            && base.as_bytes()[3] != b'0')
}

fn validate_relative_path(raw: &str) -> Result<PathBuf> {
    ensure!(
        !raw.is_empty()
            && !raw.contains(':')
            && !raw.chars().any(|c| c.is_control())
            && !raw.starts_with(['/', '\\'])
            && !raw.ends_with(['/', '\\']),
        "更新清单包含无效路径：{raw}"
    );
    let mut out = PathBuf::new();
    for seg in raw.split(['/', '\\']) {
        ensure!(
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && !seg.ends_with([' ', '.'])
                && !is_reserved_name(seg),
            "更新清单包含非法路径段：{raw}"
        );
        out.push(seg);
    }
    let lowered = out
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    ensure!(
        lowered != "sha256sums.txt" && lowered != "sha256sums.sig",
        "更新清单不得重复包含签名文件：{raw}"
    );
    Ok(out)
}

fn has_reparse_in_ancestry(path: &Path) -> Result<bool> {
    let mut cur = Some(path);
    while let Some(p) = cur {
        // Drive roots (e.g. C:\) have no parent and are never symlinks/junctions here.
        if p.parent().is_none() {
            break;
        }
        match fs::symlink_metadata(p) {
            Ok(meta) => {
                if is_reparse_attr(&meta) {
                    return Ok(true);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("无法检查路径属性：{}", p.display())),
        }
        cur = p.parent();
    }
    Ok(false)
}

fn normalize_win(path: &Path) -> String {
    path.to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn is_inside_profiles(target: &Path) -> bool {
    let norm = normalize_win(target);
    if norm.contains(r"\doujiao2\profiles\") || norm.ends_with(r"\doujiao2\profiles") {
        return true;
    }
    if let Some(local) = env::var_os("LOCALAPPDATA") {
        let profiles = normalize_win(&PathBuf::from(local).join("Doujiao2").join("profiles"));
        if norm == profiles || norm.starts_with(&format!("{profiles}\\")) {
            return true;
        }
    }
    false
}

fn validate_portable_target(target: &Path, key: &VerifyingKey) -> Result<()> {
    ensure!(target.is_absolute(), "目标程序目录必须是绝对路径");
    ensure!(
        !has_reparse_in_ancestry(target)?,
        "目标程序目录包含符号链接或目录联接，已拒绝更新"
    );
    let meta = fs::symlink_metadata(target).context("目标程序目录不存在")?;
    ensure!(meta.is_dir() && !is_reparse_attr(&meta), "目标程序目录无效");
    ensure!(
        !is_inside_profiles(target),
        "拒绝将配置数据目录作为程序更新目标"
    );
    if let Ok(shape) = host_release::detect_shape(target, key) {
        ensure!(
            shape.install != host_release::InstallKind::Setup,
            "当前目录属于安装版，请使用安装版在线更新或新版 Setup.exe"
        );
    }
    Ok(())
}

fn open_regular_readonly(path: &Path, share_mode: u32) -> Result<File> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(share_mode)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .with_context(|| format!("无法打开文件：{}", path.display()))?;
    let meta = file.metadata()?;
    ensure!(
        meta.is_file() && !is_reparse_attr(&meta),
        "目标不是普通文件：{}",
        path.display()
    );
    Ok(file)
}

fn sha256_file_shared(path: &Path) -> Result<(File, String)> {
    let mut file = open_regular_readonly(path, FILE_SHARE_READ)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 65_536];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        total += n as u64;
        ensure!(
            total <= MAX_SINGLE_FILE,
            "文件超出大小限制：{}",
            path.display()
        );
        hasher.update(&buf[..n]);
    }
    Ok((file, hex::encode(hasher.finalize())))
}

fn read_verified_sums(dir: &Path, key: &VerifyingKey) -> Result<Vec<(PathBuf, String)>> {
    let mut sums_bytes = Vec::new();
    open_regular_readonly(&dir.join("SHA256SUMS.txt"), FILE_SHARE_READ)?
        .take(MAX_SUMS_BYTES + 1)
        .read_to_end(&mut sums_bytes)?;
    let mut sig_bytes = Vec::new();
    open_regular_readonly(&dir.join("SHA256SUMS.sig"), FILE_SHARE_READ)?
        .take(SIG_BYTES as u64 + 1)
        .read_to_end(&mut sig_bytes)?;
    verify_release(&sums_bytes, &sig_bytes, key)?;

    let text = std::str::from_utf8(&sums_bytes).context("发行清单不是有效 UTF-8")?;
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    for line in text.lines() {
        if line.is_empty() {
            continue;
        }
        let (hash, raw_name) = line.split_once("  ").context("发行清单格式无效")?;
        ensure!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "发行清单摘要格式无效"
        );
        let rel = validate_relative_path(raw_name)?;
        let key_norm = rel
            .to_string_lossy()
            .replace('/', "\\")
            .to_ascii_lowercase();
        ensure!(seen.insert(key_norm), "发行清单包含重复文件：{raw_name}");
        entries.push((rel, hash.to_ascii_lowercase()));
    }
    ensure!(!entries.is_empty(), "发行清单为空");
    Ok(entries)
}

fn validate_no_reparse_children(base: &Path, entries: &[(PathBuf, String)]) -> Result<()> {
    for (rel, _) in entries {
        let mut cur = base.to_owned();
        let components: Vec<_> = rel.components().collect();
        for (idx, comp) in components.iter().enumerate() {
            cur.push(comp);
            match fs::symlink_metadata(&cur) {
                Ok(meta) => {
                    ensure!(
                        !is_reparse_attr(&meta),
                        "拒绝操作符号链接或目录联接：{}",
                        cur.display()
                    );
                    if idx + 1 < components.len() {
                        ensure!(meta.is_dir(), "路径冲突（非目录）：{}", cur.display());
                    } else {
                        ensure!(meta.is_file(), "路径冲突（非文件）：{}", cur.display());
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(e) => return Err(e.into()),
            }
        }
    }
    Ok(())
}

fn verify_stage_files(stage_dir: &Path, entries: &[(PathBuf, String)]) -> Result<()> {
    for (rel, expected_hash) in entries {
        let path = stage_dir.join(rel);
        let (_, got) = sha256_file_shared(&path)
            .with_context(|| format!("暂存文件缺失或不可读：{}", rel.display()))?;
        ensure!(
            got.eq_ignore_ascii_case(expected_hash),
            "暂存文件校验失败：{}",
            rel.display()
        );
    }
    Ok(())
}

fn ensure_parent_dirs(base: &Path, rel: &Path, created: &mut Vec<PathBuf>) -> Result<()> {
    let Some(parent) = rel.parent() else {
        return Ok(());
    };
    let mut cur_rel = PathBuf::new();
    for comp in parent.components() {
        cur_rel.push(comp);
        let full = base.join(&cur_rel);
        match fs::symlink_metadata(&full) {
            Ok(meta) => {
                ensure!(
                    meta.is_dir() && !is_reparse_attr(&meta),
                    "目录异常或为链接：{}",
                    full.display()
                );
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&full)
                    .with_context(|| format!("无法创建目录：{}", full.display()))?;
                created.push(cur_rel.clone());
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

fn rename_retry(from: &Path, to: &Path) -> Result<()> {
    let mut backoff = [20u64, 40, 80, 160].into_iter();
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) => {
                if matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
                    if let Some(ms) = backoff.next() {
                        std::thread::sleep(Duration::from_millis(ms));
                        continue;
                    }
                }
                return Err(e).with_context(|| {
                    format!("无法移动文件 {} -> {}", from.display(), to.display())
                });
            }
        }
    }
}

fn undo_new_file(from: &Path, to: &Path) -> Result<()> {
    rename_retry(from, to).or_else(|_| fs::remove_file(from).map_err(anyhow::Error::from))
}

fn restore_old(
    target_dir: &Path,
    stage_dir: &Path,
    rollback_dir: &Path,
    moved_new: &[PathBuf],
    moved_new_sums: bool,
    moved_new_sig: bool,
    created_dirs: &[PathBuf],
    moved_old: &[PathBuf],
    moved_old_sums: bool,
    moved_old_sig: bool,
    key: &VerifyingKey,
) -> Result<()> {
    let mut errs = Vec::new();
    if moved_new_sig {
        let from = target_dir.join("SHA256SUMS.sig");
        let to = stage_dir.join("SHA256SUMS.sig");
        if from.exists() {
            if let Err(e) = undo_new_file(&from, &to) {
                errs.push(format!("撤回新 SHA256SUMS.sig 失败：{e}"));
            }
        }
    }
    if moved_new_sums {
        let from = target_dir.join("SHA256SUMS.txt");
        let to = stage_dir.join("SHA256SUMS.txt");
        if from.exists() {
            if let Err(e) = undo_new_file(&from, &to) {
                errs.push(format!("撤回新 SHA256SUMS.txt 失败：{e}"));
            }
        }
    }
    for rel in moved_new.iter().rev() {
        let from = target_dir.join(rel);
        let to = stage_dir.join(rel);
        if from.exists() {
            let mut dummy = Vec::new();
            let _ = ensure_parent_dirs(stage_dir, rel, &mut dummy);
            if let Err(e) = undo_new_file(&from, &to) {
                errs.push(format!("撤回新文件 {} 失败：{e}", rel.display()));
            }
        }
    }
    for rel in created_dirs.iter().rev() {
        let _ = fs::remove_dir(target_dir.join(rel));
    }
    for rel in moved_old.iter().rev() {
        let from = rollback_dir.join(rel);
        let to = target_dir.join(rel);
        if from.exists() {
            let mut dummy = Vec::new();
            if let Err(e) = ensure_parent_dirs(target_dir, rel, &mut dummy) {
                errs.push(format!("重建旧目录 {} 失败：{e}", rel.display()));
                continue;
            }
            if let Err(e) = rename_retry(&from, &to) {
                errs.push(format!("恢复旧文件 {} 失败：{e}", rel.display()));
            }
        }
    }
    if moved_old_sums {
        let from = rollback_dir.join("SHA256SUMS.txt");
        let to = target_dir.join("SHA256SUMS.txt");
        if from.exists() {
            if let Err(e) = rename_retry(&from, &to) {
                errs.push(format!("恢复旧 SHA256SUMS.txt 失败：{e}"));
            }
        }
    }
    if moved_old_sig {
        let from = rollback_dir.join("SHA256SUMS.sig");
        let to = target_dir.join("SHA256SUMS.sig");
        if from.exists() {
            if let Err(e) = rename_retry(&from, &to) {
                errs.push(format!("恢复旧 SHA256SUMS.sig 失败：{e}"));
            }
        }
    }
    if let Err(e) = read_verified_sums(target_dir, key) {
        errs.push(format!("回滚后旧清单验签失败：{e}"));
    }
    if errs.is_empty() {
        Ok(())
    } else {
        bail!("{}", errs.join("；"))
    }
}

fn remove_empty_old_dirs(target_dir: &Path, moved_old: &[PathBuf]) {
    let mut dirs = BTreeSet::new();
    for rel in moved_old {
        let mut p = rel.parent();
        while let Some(dir) = p {
            if dir.as_os_str().is_empty() {
                break;
            }
            dirs.insert(dir.to_owned());
            p = dir.parent();
        }
    }
    let mut sorted: Vec<_> = dirs.into_iter().collect();
    sorted.sort_by_key(|p| std::cmp::Reverse(p.components().count()));
    for rel in sorted {
        let full = target_dir.join(rel);
        // remove_dir only removes empty directories, leaving non-managed files untouched.
        let _ = fs::remove_dir(full);
    }
}

pub fn swap_managed_files(
    stage_dir: &Path,
    target_dir: &Path,
    rollback_dir: &Path,
    key: &VerifyingKey,
    mut on_progress: impl FnMut(usize, usize),
) -> Result<()> {
    swap_managed_files_inner(stage_dir, target_dir, rollback_dir, key, |done, total| {
        on_progress(done, total);
        Ok(())
    })
}

fn swap_managed_files_inner(
    stage_dir: &Path,
    target_dir: &Path,
    rollback_dir: &Path,
    key: &VerifyingKey,
    mut on_step: impl FnMut(usize, usize) -> Result<()>,
) -> Result<()> {
    ensure!(
        normalize_win(stage_dir) != normalize_win(target_dir),
        "暂存目录不能与目标程序目录相同"
    );
    validate_portable_target(target_dir, key)?;
    ensure!(
        !has_reparse_in_ancestry(stage_dir)?,
        "暂存目录包含符号链接或目录联接，已拒绝更新"
    );
    ensure!(
        !has_reparse_in_ancestry(rollback_dir)?,
        "回滚目录包含符号链接或目录联接，已拒绝更新"
    );

    let old_entries = read_verified_sums(target_dir, key).context("当前版本签名校验失败")?;
    let new_entries = read_verified_sums(stage_dir, key).context("新版本签名校验失败")?;

    validate_no_reparse_children(target_dir, &old_entries)?;
    validate_no_reparse_children(stage_dir, &new_entries)?;
    validate_no_reparse_children(target_dir, &new_entries)?;
    verify_stage_files(stage_dir, &new_entries)?;

    if !rollback_dir.exists() {
        fs::create_dir_all(rollback_dir).context("无法创建回滚备份目录")?;
    }

    let total = old_entries.len() + new_entries.len();
    let mut done = 0usize;
    let mut moved_old = Vec::new();
    let mut moved_old_sums = false;
    let mut moved_old_sig = false;
    let mut moved_new = Vec::new();
    let mut moved_new_sums = false;
    let mut moved_new_sig = false;
    let mut created_dirs = Vec::new();
    let mut rb_created_dirs = Vec::new();

    let result: Result<()> = (|| {
        // Phase A: move old managed files + sidecars into rollback_dir.
        for (rel, _) in &old_entries {
            let src = target_dir.join(rel);
            match fs::symlink_metadata(&src) {
                Ok(meta) => {
                    ensure!(
                        meta.is_file() && !is_reparse_attr(&meta),
                        "旧文件类型异常：{}",
                        rel.display()
                    );
                    ensure_parent_dirs(rollback_dir, rel, &mut rb_created_dirs)?;
                    rename_retry(&src, &rollback_dir.join(rel))?;
                    moved_old.push(rel.clone());
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.into()),
            }
            done += 1;
            on_step(done, total)?;
        }
        rename_retry(
            &target_dir.join("SHA256SUMS.txt"),
            &rollback_dir.join("SHA256SUMS.txt"),
        )?;
        moved_old_sums = true;
        rename_retry(
            &target_dir.join("SHA256SUMS.sig"),
            &rollback_dir.join("SHA256SUMS.sig"),
        )?;
        moved_old_sig = true;

        // Phase B: move new managed files into target_dir.
        for (rel, _) in &new_entries {
            ensure_parent_dirs(target_dir, rel, &mut created_dirs)?;
            let src = stage_dir.join(rel);
            let dst = target_dir.join(rel);
            rename_retry(&src, &dst)?;
            moved_new.push(rel.clone());
            done += 1;
            on_step(done, total)?;
        }
        // Commit point: move signed manifests LAST.
        rename_retry(
            &stage_dir.join("SHA256SUMS.txt"),
            &target_dir.join("SHA256SUMS.txt"),
        )?;
        moved_new_sums = true;
        rename_retry(
            &stage_dir.join("SHA256SUMS.sig"),
            &target_dir.join("SHA256SUMS.sig"),
        )?;
        moved_new_sig = true;
        Ok(())
    })();

    if let Err(err) = result {
        let rb = restore_old(
            target_dir,
            stage_dir,
            rollback_dir,
            &moved_new,
            moved_new_sums,
            moved_new_sig,
            &created_dirs,
            &moved_old,
            moved_old_sums,
            moved_old_sig,
            key,
        );
        return match rb {
            Ok(()) => Err(err).context("更新已中止并已安全还原至旧版本"),
            Err(rb_err) => Err(err).context(format!("更新失败且回滚遇到错误：{rb_err:#}")),
        };
    }

    // Phase C: remove empty old managed directories (e.g. runtime/<old_ver>).
    remove_empty_old_dirs(target_dir, &moved_old);
    Ok(())
}

fn check_writable_lock(path: &Path, out: &mut Vec<PathBuf>) {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if !meta.is_file() || is_reparse_attr(&meta) {
        return;
    }
    let res = OpenOptions::new()
        .write(true)
        .share_mode(FILE_SHARE_ALL)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    if let Err(e) = res {
        if matches!(e.raw_os_error(), Some(5 | 32 | 33)) {
            out.push(path.to_owned());
        }
    }
}

pub fn probe_locks(dir: &Path) -> Vec<PathBuf> {
    let mut locked = Vec::new();
    for name in ["dj-core.exe", "dj-services.exe"] {
        check_writable_lock(&dir.join(name), &mut locked);
    }
    let runtime = dir.join("runtime");
    if let Ok(meta) = fs::symlink_metadata(&runtime) {
        if meta.is_dir() && !is_reparse_attr(&meta) {
            if let Ok(entries) = fs::read_dir(&runtime) {
                for entry in entries.flatten() {
                    let sub = entry.path();
                    let Ok(sm) = fs::symlink_metadata(&sub) else {
                        continue;
                    };
                    if sm.is_dir() && !is_reparse_attr(&sm) {
                        check_writable_lock(&sub.join("dj-ui.exe"), &mut locked);
                        check_writable_lock(&sub.join("dj_gpui_v1.dll"), &mut locked);
                    }
                }
            }
        }
    }
    locked
}

fn sleep_pumping(ui: &ProgressWindow, total: Duration) -> bool {
    let step = Duration::from_millis(50);
    let deadline = Instant::now() + total;
    loop {
        ui.pump();
        if ui.cancelled() {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        std::thread::sleep(step.min(deadline - now));
    }
}

fn wait_manager_exit(profile: &str, ui: &ProgressWindow) -> Result<bool> {
    let old = find(&format!("Doujiao2.Manager.{profile}"));
    if old.is_null() {
        return Ok(true);
    }
    if unsafe { IsWindow(old) } != 0 {
        let _ = center::request_exit(old);
    }
    ui.set_stage("正在安全关闭旧版本（如有未保存文档请在原窗口确认）…", None);
    let deadline = Instant::now() + EXIT_TIMEOUT;
    loop {
        ui.pump();
        if ui.cancelled() {
            return Ok(false);
        }
        if unsafe { IsWindow(old) } == 0 {
            let _ = sleep_pumping(ui, Duration::from_millis(300));
            return Ok(!ui.cancelled());
        }
        if Instant::now() >= deadline {
            bail!("旧版本在 120 秒内未退出，升级已取消。请保存工作并退出后重试。");
        }
        if !sleep_pumping(ui, EXIT_POLL) {
            return Ok(false);
        }
    }
}

fn wait_locks_clear(target_dir: &Path, ui: &ProgressWindow) -> Result<bool> {
    let grace_end = Instant::now() + LOCK_GRACE;
    loop {
        let locked = probe_locks(target_dir);
        if locked.is_empty() {
            return Ok(true);
        }
        if Instant::now() >= grace_end {
            break;
        }
        if !sleep_pumping(ui, LOCK_POLL) {
            return Ok(false);
        }
    }
    loop {
        let locked = probe_locks(target_dir);
        if locked.is_empty() {
            return Ok(true);
        }
        let names: Vec<String> = locked
            .iter()
            .take(4)
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .collect();
        let detail = format!(
            "检测到其他配置实例正在使用当前程序目录，请从系统托盘退出后点击“重试”，或点击“取消升级”。\n占用文件：{}",
            names.join("、")
        );
        if !ui.prompt_retry("等待释放程序文件", &detail, "重试") {
            return Ok(false);
        }
        let _ = sleep_pumping(ui, Duration::from_millis(400));
    }
}

fn restart_host(app_dir: &Path, profile: &str, cleanup_dirs: &[&Path]) -> Result<()> {
    let exe = app_dir.join("dj-core.exe");
    let mut cmd = Command::new(&exe);
    cmd.current_dir(app_dir).arg("--profile").arg(profile);
    if !cleanup_dirs.is_empty() {
        cmd.arg("--cleanup-update");
        for dir in cleanup_dirs {
            cmd.arg(dir);
        }
    }
    cmd.spawn()
        .with_context(|| format!("无法启动主程序：{}", exe.display()))?;
    Ok(())
}

fn detect_old_runtime_version(target_dir: &Path) -> String {
    let runtime = target_dir.join("runtime");
    if let Ok(entries) = fs::read_dir(runtime) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                let safe = !name.is_empty()
                    && name.len() <= 32
                    && name
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'));
                (safe && e.file_type().ok()?.is_dir()).then_some(name)
            })
            .collect();
        names.sort();
        if let Some(last) = names.pop() {
            return last;
        }
    }
    "prev".to_owned()
}

fn unique_suffix() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos:x}", std::process::id())
}

fn remove_cached_setup_artifact(setup: &Path, profile_root: &Path) {
    let expected_dir = host_release::directory(profile_root);
    let same_parent = setup
        .parent()
        .is_some_and(|p| normalize_win(p) == normalize_win(&expected_dir));
    let is_exe = setup
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !same_parent || !is_exe || has_reparse_in_ancestry(setup).unwrap_or(true) {
        return;
    }
    if let Ok(meta) = fs::symlink_metadata(setup) {
        if meta.is_file() && !is_reparse_attr(&meta) {
            let _ = fs::remove_file(setup);
        }
    }
}

pub fn apply_setup(
    setup: &Path,
    expected_sha256: &str,
    app_dir: &Path,
    profile: &str,
) -> Result<()> {
    ensure!(
        expected_sha256.len() == 64 && expected_sha256.bytes().all(|b| b.is_ascii_hexdigit()),
        "安装包校验摘要格式无效"
    );
    let profile_root = profile_dir(profile)?;
    let ui = ProgressWindow::open(&profile_root, "正在更新 豆角 2.0");

    if !wait_manager_exit(profile, &ui)? {
        return Ok(());
    }
    if !wait_locks_clear(app_dir, &ui)? {
        let _ = restart_host(app_dir, profile, &[]);
        return Ok(());
    }

    ui.set_stage("正在核验安装包完整性…", None);
    let (pinned_setup, actual_sha256) = match sha256_file_shared(setup) {
        Ok(v) => v,
        Err(e) => {
            ui.show_error(
                "安装包校验失败",
                &format!("无法读取安装包：{e:#}"),
                "重启旧版本",
            );
            let _ = restart_host(app_dir, profile, &[]);
            return Err(e);
        }
    };
    if !actual_sha256.eq_ignore_ascii_case(expected_sha256) {
        let msg = "安装包 SHA-256 与签名清单不符，已阻止安装。";
        ui.show_error("安装包校验失败", msg, "重启旧版本");
        let _ = restart_host(app_dir, profile, &[]);
        bail!("{msg}");
    }

    ui.hide();
    // Keep pinned_setup open with FILE_SHARE_READ while running Inno Setup so
    // the verified installer cannot be swapped or modified underneath us.
    let status = Command::new(setup)
        .args(["/SILENT", "/SP-", "/NORESTART"])
        .status();
    drop(pinned_setup);

    let handover_dir = env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_owned))
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.to_string_lossy().eq_ignore_ascii_case("handover"))
        })
        .unwrap_or_else(|| host_release::directory(&profile_root).join("handover"));

    match status {
        Ok(s) if s.success() => {
            remove_cached_setup_artifact(setup, &profile_root);
            restart_host(app_dir, profile, &[handover_dir.as_path()])?;
            Ok(())
        }
        Ok(s) => {
            let code = s
                .code()
                .map(|c| c.to_string())
                .unwrap_or_else(|| "未知".to_owned());
            let msg =
                format!("安装程序未完成（退出码：{code}）。安装包已保留在本地，可重新尝试更新。");
            ui.show_error("更新安装未完成", &msg, "重启旧版本");
            let _ = restart_host(app_dir, profile, &[]);
            bail!("{msg}");
        }
        Err(e) => {
            let msg = format!("无法启动安装程序：{e}。安装包已保留在本地，可重新尝试更新。");
            ui.show_error("更新安装未完成", &msg, "重启旧版本");
            let _ = restart_host(app_dir, profile, &[]);
            Err(e).context(msg)
        }
    }
}

pub fn apply_portable(stage_dir: &Path, target_dir: &Path, profile: &str) -> Result<()> {
    let profile_root = profile_dir(profile)?;
    let key = public_key()?;
    let ui = ProgressWindow::open(&profile_root, "正在更新 豆角 2.0");

    // Pre-validate before asking the running host to close.
    if let Err(e) = (|| {
        ensure!(
            normalize_win(stage_dir) != normalize_win(target_dir),
            "暂存目录不能与目标程序目录相同"
        );
        validate_portable_target(target_dir, &key)?;
        release_file(stage_dir, "dj-core.exe", &key)?;
        release_file(stage_dir, "dj-services.exe", &key)?;
        Ok(())
    })() {
        ui.show_error("无法执行便携版更新", &format!("{e:#}"), "关闭");
        return Err(e);
    }

    if !wait_manager_exit(profile, &ui)? {
        return Ok(());
    }
    if !wait_locks_clear(target_dir, &ui)? {
        let _ = restart_host(target_dir, profile, &[]);
        return Ok(());
    }

    let old_ver = detect_old_runtime_version(target_dir);
    let rollback_dir = target_dir.join(format!("{ROLLBACK_PREFIX}{old_ver}-{}", unique_suffix()));
    ui.set_swapping_stage("正在校验并备份当前版本…", Some(0));

    let swap_res = swap_managed_files(stage_dir, target_dir, &rollback_dir, &key, |done, total| {
        let pct = (done * 100 / total.max(1)).min(99) as u8;
        ui.set_swapping_stage(
            &format!("正在备份并替换程序文件（{done}/{total}）…"),
            Some(pct),
        );
    });

    if let Err(e) = swap_res {
        ui.show_error(
            "更新失败，已安全还原至旧版本",
            &format!("{e:#}"),
            "重启旧版本",
        );
        let _ = restart_host(target_dir, profile, &[]);
        return Err(e);
    }

    if let Err(e) = release_file(target_dir, "dj-core.exe", &key)
        .and_then(|_| release_file(target_dir, "dj-services.exe", &key))
    {
        ui.show_error("新版本签名复核失败", &format!("{e:#}"), "关闭");
        return Err(e);
    }

    ui.set_stage("升级完成，正在启动新版本…", Some(100));
    restart_host(target_dir, profile, &[stage_dir, rollback_dir.as_path()])?;
    Ok(())
}

fn is_allowed_cleanup_dir(path: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    let allowed_name = lower.starts_with(STAGE_PREFIX)
        || lower.starts_with(ROLLBACK_PREFIX)
        || (lower == "handover"
            && path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|p| p.eq_ignore_ascii_case("host-update")));
    if !allowed_name {
        return false;
    }
    if has_reparse_in_ancestry(path).unwrap_or(true) {
        return false;
    }
    fs::symlink_metadata(path)
        .map(|m| m.is_dir() && !is_reparse_attr(&m))
        .unwrap_or(false)
}

fn remove_tree_no_follow(path: &Path) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if is_reparse_attr(&meta) {
        return Err(io::Error::other("refusing to remove reparse point"));
    }
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            remove_tree_no_follow(&entry.path())?;
        }
        fs::remove_dir(path)
    } else {
        fs::remove_file(path)
    }
}

pub fn cleanup(dirs: &[PathBuf]) {
    for dir in dirs {
        if !is_allowed_cleanup_dir(dir) {
            continue;
        }
        for attempt in 0..CLEANUP_RETRIES {
            match remove_tree_no_follow(dir) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                Err(_) if attempt + 1 < CLEANUP_RETRIES => {
                    std::thread::sleep(CLEANUP_BACKOFF);
                }
                Err(_) => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dj_native::sign_release;
    use ed25519_dalek::SigningKey;

    fn write_signed_tree(dir: &Path, files: &[(&str, &[u8])], key: &SigningKey) -> Result<()> {
        let mut sums = String::new();
        for (rel, content) in files {
            let path = dir.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(&path, content)?;
            sums.push_str(&format!("{:x}  {rel}\n", Sha256::digest(content)));
        }
        let sums_path = dir.join("SHA256SUMS.txt");
        fs::write(&sums_path, sums.as_bytes())?;
        sign_release(&sums_path, &dir.join("SHA256SUMS.sig"), key)?;
        Ok(())
    }

    #[test]
    fn swap_moves_old_to_rollback_preserves_user_files_and_cleans_empty_old_runtime() -> Result<()>
    {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x11; 32]);
        let pubkey = key.verifying_key();

        let target = tmp.path().join("app");
        let stage = tmp.path().join(".dj-update-stage-test1");
        let rollback = target.join(".dj-rollback-2.2.1-test1");
        fs::create_dir_all(&target)?;
        fs::create_dir_all(&stage)?;

        write_signed_tree(
            &target,
            &[
                ("dj-core.exe", b"old-core"),
                ("dj-services.exe", b"old-svc"),
                ("runtime/2.2.1/dj-ui.exe", b"old-ui"),
                ("runtime/2.2.1/dj_gpui_v1.dll", b"old-gpui"),
            ],
            &key,
        )?;
        fs::write(target.join("user-notes.txt"), b"keep me")?;

        write_signed_tree(
            &stage,
            &[
                ("dj-core.exe", b"new-core"),
                ("dj-services.exe", b"new-svc"),
                ("runtime/2.2.2/dj-ui.exe", b"new-ui"),
                ("runtime/2.2.2/dj_gpui_v1.dll", b"new-gpui"),
            ],
            &key,
        )?;

        let mut progress = Vec::new();
        swap_managed_files(&stage, &target, &rollback, &pubkey, |done, total| {
            progress.push((done, total));
        })?;

        assert!(!progress.is_empty());
        assert_eq!(progress.last().copied(), Some((8, 8)));

        assert_eq!(fs::read(target.join("dj-core.exe"))?, b"new-core");
        assert_eq!(fs::read(target.join("dj-services.exe"))?, b"new-svc");
        assert_eq!(fs::read(target.join("runtime/2.2.2/dj-ui.exe"))?, b"new-ui");
        assert_eq!(
            fs::read(target.join("runtime/2.2.2/dj_gpui_v1.dll"))?,
            b"new-gpui"
        );
        assert_eq!(fs::read(rollback.join("dj-core.exe"))?, b"old-core");
        assert_eq!(
            fs::read(rollback.join("runtime/2.2.1/dj-ui.exe"))?,
            b"old-ui"
        );
        assert!(rollback.join("SHA256SUMS.txt").is_file());
        assert!(rollback.join("SHA256SUMS.sig").is_file());
        assert!(!target.join("runtime/2.2.1").exists());
        assert_eq!(fs::read(target.join("user-notes.txt"))?, b"keep me");
        release_file(&target, "dj-core.exe", &pubkey)?;
        release_file(&target, "dj-services.exe", &pubkey)?;
        Ok(())
    }

    #[test]
    fn swap_rolls_back_completely_on_mid_swap_failure() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x22; 32]);
        let pubkey = key.verifying_key();

        let target = tmp.path().join("app");
        let stage = tmp.path().join(".dj-update-stage-test2");
        let rollback = target.join(".dj-rollback-2.2.1-test2");
        fs::create_dir_all(&target)?;
        fs::create_dir_all(&stage)?;

        write_signed_tree(
            &target,
            &[
                ("dj-core.exe", b"old-core"),
                ("dj-services.exe", b"old-svc"),
                ("runtime/2.2.1/dj-ui.exe", b"old-ui"),
            ],
            &key,
        )?;
        let old_sig = fs::read(target.join("SHA256SUMS.sig"))?;

        write_signed_tree(
            &stage,
            &[
                ("dj-core.exe", b"new-core"),
                ("dj-services.exe", b"new-svc"),
                ("runtime/2.2.2/dj-ui.exe", b"new-ui"),
            ],
            &key,
        )?;

        // Fail right after 2 new files are moved into target (step 5 of 6).
        let res = swap_managed_files_inner(&stage, &target, &rollback, &pubkey, |done, _total| {
            if done == 5 {
                bail!("simulated mid-swap failure");
            }
            Ok(())
        });
        assert!(res.is_err());

        assert_eq!(fs::read(target.join("dj-core.exe"))?, b"old-core");
        assert_eq!(fs::read(target.join("dj-services.exe"))?, b"old-svc");
        assert_eq!(fs::read(target.join("runtime/2.2.1/dj-ui.exe"))?, b"old-ui");
        assert!(!target.join("runtime/2.2.2/dj-ui.exe").exists());
        assert_eq!(fs::read(target.join("SHA256SUMS.sig"))?, old_sig);
        release_file(&target, "dj-core.exe", &pubkey)?;
        Ok(())
    }

    #[test]
    fn swap_rejects_profiles_dir_traversal_and_bad_signature() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x33; 32]);
        let wrong_key = SigningKey::from_bytes(&[0x44; 32]);
        let pubkey = key.verifying_key();

        // Target inside Doujiao2/profiles/* must be rejected.
        let profile_target = tmp.path().join("Doujiao2").join("profiles").join("demo");
        let stage = tmp.path().join(".dj-update-stage-test3");
        let rollback = tmp.path().join(".dj-rollback-test3");
        fs::create_dir_all(&profile_target)?;
        fs::create_dir_all(&stage)?;
        write_signed_tree(&profile_target, &[("dj-core.exe", b"old")], &key)?;
        write_signed_tree(&stage, &[("dj-core.exe", b"new")], &key)?;
        assert!(
            swap_managed_files(&stage, &profile_target, &rollback, &pubkey, |_, _| {}).is_err()
        );

        // Manifest containing path traversal must be rejected before any move.
        let normal_target = tmp.path().join("normal-app");
        fs::create_dir_all(&normal_target)?;
        write_signed_tree(&normal_target, &[("dj-core.exe", b"old")], &key)?;
        let evil_stage = tmp.path().join(".dj-update-stage-evil");
        fs::create_dir_all(&evil_stage)?;
        let evil_sums = format!("{:x}  ../escape.exe\n", Sha256::digest(b"evil"));
        let sums_path = evil_stage.join("SHA256SUMS.txt");
        fs::write(&sums_path, evil_sums.as_bytes())?;
        sign_release(&sums_path, &evil_stage.join("SHA256SUMS.sig"), &key)?;
        assert!(
            swap_managed_files(&evil_stage, &normal_target, &rollback, &pubkey, |_, _| {}).is_err()
        );
        assert_eq!(fs::read(normal_target.join("dj-core.exe"))?, b"old");

        // Wrong signature on stage must be rejected before any move.
        let bad_sig_stage = tmp.path().join(".dj-update-stage-badsig");
        fs::create_dir_all(&bad_sig_stage)?;
        write_signed_tree(&bad_sig_stage, &[("dj-core.exe", b"new")], &wrong_key)?;
        assert!(swap_managed_files(
            &bad_sig_stage,
            &normal_target,
            &rollback,
            &pubkey,
            |_, _| {}
        )
        .is_err());
        assert_eq!(fs::read(normal_target.join("dj-core.exe"))?, b"old");

        // Reject relative paths with drive letters, reserved names, or duplicate sidecar names.
        assert!(validate_relative_path("C:\\evil.exe").is_err());
        assert!(validate_relative_path("a\\..\\b").is_err());
        assert!(validate_relative_path("/abs.exe").is_err());
        assert!(validate_relative_path("con.txt").is_err());
        assert!(validate_relative_path("SHA256SUMS.txt").is_err());
        Ok(())
    }

    #[test]
    fn probe_locks_detects_exclusive_read_open_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let core = tmp.path().join("dj-core.exe");
        let svc = tmp.path().join("dj-services.exe");
        let rt = tmp.path().join("runtime/2.2.2");
        fs::create_dir_all(&rt)?;
        let dll = rt.join("dj_gpui_v1.dll");
        fs::write(&core, b"core")?;
        fs::write(&svc, b"svc")?;
        fs::write(&dll, b"dll")?;
        assert!(probe_locks(tmp.path()).is_empty());

        let _lock1 = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&core)?;
        let _lock2 = fs::OpenOptions::new().read(true).share_mode(1).open(&dll)?;
        let locked = probe_locks(tmp.path());
        assert_eq!(locked, vec![core, dll]);
        Ok(())
    }

    #[test]
    fn cleanup_only_removes_allowed_update_dirs() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let stage = tmp.path().join(".dj-update-stage-abc");
        let rollback = tmp.path().join(".dj-rollback-2.2.1-abc");
        let handover = tmp.path().join("host-update").join("handover");
        let bad_handover = tmp.path().join("other").join("handover");
        let unrelated = tmp.path().join("user-data");
        for d in [&stage, &rollback, &handover, &bad_handover, &unrelated] {
            fs::create_dir_all(d)?;
            fs::write(d.join("file.txt"), b"x")?;
        }
        cleanup(&[
            stage.clone(),
            rollback.clone(),
            handover.clone(),
            bad_handover.clone(),
            unrelated.clone(),
        ]);
        assert!(!stage.exists());
        assert!(!rollback.exists());
        assert!(!handover.exists());
        assert!(bad_handover.exists());
        assert!(unrelated.exists());
        Ok(())
    }

    #[test]
    fn swap_rejects_same_stage_and_target_dir() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x55; 32]);
        let pubkey = key.verifying_key();
        let app = tmp.path().join("app");
        let rollback = tmp.path().join(".dj-rollback-same");
        fs::create_dir_all(&app)?;
        write_signed_tree(&app, &[("dj-core.exe", b"core")], &key)?;
        assert!(swap_managed_files(&app, &app, &rollback, &pubkey, |_, _| {}).is_err());
        assert_eq!(fs::read(app.join("dj-core.exe"))?, b"core");
        Ok(())
    }

    #[test]
    fn cleanup_rejects_relative_paths() {
        assert!(!is_allowed_cleanup_dir(Path::new(".dj-update-stage-rel")));
        assert!(!is_allowed_cleanup_dir(Path::new(".dj-rollback-rel")));
        assert!(!is_allowed_cleanup_dir(Path::new("host-update/handover")));
    }

    #[test]
    fn junction_rejected_by_swap_and_cleanup() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let key = SigningKey::from_bytes(&[0x66; 32]);
        let pubkey = key.verifying_key();

        let real_dir = tmp.path().join("real-target");
        let stage = tmp.path().join(".dj-update-stage-junc");
        let junction_target = tmp.path().join("junction-app");
        let junction_cleanup = tmp.path().join(".dj-update-stage-junc-cleanup");
        let rollback = tmp.path().join(".dj-rollback-junc");
        fs::create_dir_all(&real_dir)?;
        fs::create_dir_all(&stage)?;
        write_signed_tree(&real_dir, &[("dj-core.exe", b"keep")], &key)?;
        write_signed_tree(&stage, &[("dj-core.exe", b"new")], &key)?;

        let status1 = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_target.to_string_lossy(),
                &real_dir.to_string_lossy(),
            ])
            .status();
        let Ok(st) = status1 else {
            return Ok(());
        };
        if !st.success() {
            // Skip cleanly only if the environment refuses junction creation.
            return Ok(());
        }
        let status2 = Command::new("cmd")
            .args([
                "/C",
                "mklink",
                "/J",
                &junction_cleanup.to_string_lossy(),
                &real_dir.to_string_lossy(),
            ])
            .status()?;
        assert!(status2.success());

        // Both swap_managed_files and cleanup must refuse junctions.
        assert!(
            swap_managed_files(&stage, &junction_target, &rollback, &pubkey, |_, _| {}).is_err()
        );
        cleanup(&[junction_cleanup.clone()]);
        assert!(junction_cleanup.exists());
        assert_eq!(fs::read(real_dir.join("dj-core.exe"))?, b"keep");

        // Remove only the junction links themselves (never target contents).
        let _ = fs::remove_dir(&junction_target);
        let _ = fs::remove_dir(&junction_cleanup);
        assert_eq!(fs::read(real_dir.join("dj-core.exe"))?, b"keep");
        Ok(())
    }

    #[test]
    fn remove_cached_setup_artifact_only_deletes_direct_exe() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let profile_root = tmp.path();
        let dir = host_release::directory(profile_root);
        let handover = dir.join("handover");
        fs::create_dir_all(&handover)?;

        let cached_exe = dir.join("Doujiao2-2.2.2-Online-win-x64-Setup.exe");
        let release_file = dir.join("release.v1");
        let nested_exe = handover.join("dj-core.exe");
        let outside_exe = profile_root.join("other-Setup.exe");
        for p in [&cached_exe, &release_file, &nested_exe, &outside_exe] {
            fs::write(p, b"x")?;
        }

        remove_cached_setup_artifact(&cached_exe, profile_root);
        remove_cached_setup_artifact(&release_file, profile_root);
        remove_cached_setup_artifact(&nested_exe, profile_root);
        remove_cached_setup_artifact(&outside_exe, profile_root);

        assert!(!cached_exe.exists());
        assert!(release_file.exists());
        assert!(nested_exe.exists());
        assert!(outside_exe.exists());
        Ok(())
    }
}
