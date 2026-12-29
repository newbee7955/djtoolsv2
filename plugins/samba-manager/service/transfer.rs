use anyhow::{bail, ensure, Context, Result};
use dj_smb2::{guard::samba_relative_path, SmbClient, SmbConfig};
use dj_studio::{
    samba::{Event, TransferKind, TransferStatus, TransferTask},
    Server,
};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

struct Slot {
    task: TransferTask,
    cancel: Arc<AtomicBool>,
    abort: Arc<Mutex<Option<dj_smb2::SmbAbort>>>,
}

struct TransferAbortGuard<'a>(&'a Arc<Mutex<Option<dj_smb2::SmbAbort>>>);

impl<'a> TransferAbortGuard<'a> {
    fn install(slot: &'a Arc<Mutex<Option<dj_smb2::SmbAbort>>>, client: &SmbClient) -> Self {
        if let Ok(mut g) = slot.lock() {
            *g = client.abort_handle();
        }
        Self(slot)
    }
}

impl Drop for TransferAbortGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut g) = self.0.lock() {
            *g = None;
        }
    }
}

pub struct TransferManager {
    slots: Arc<Mutex<HashMap<String, Slot>>>,
    order: Arc<Mutex<Vec<String>>>,
    pipe: Arc<Mutex<Option<crate::progress::Pipe>>>,
    handles: Mutex<Vec<JoinHandle<()>>>,
}

impl TransferManager {
    pub fn new() -> Self {
        Self {
            slots: Arc::new(Mutex::new(HashMap::new())),
            order: Arc::new(Mutex::new(Vec::new())),
            pipe: Arc::new(Mutex::new(None)),
            handles: Mutex::new(Vec::new()),
        }
    }

    pub fn attach_pipe(&self, pipe: crate::progress::Pipe) {
        if let Ok(mut g) = self.pipe.lock() {
            *g = Some(pipe);
        }
    }

    pub fn list(&self) -> Vec<TransferTask> {
        let order = self.order.lock().unwrap();
        let slots = self.slots.lock().unwrap();
        order
            .iter()
            .filter_map(|id| slots.get(id).map(|s| s.task.clone()))
            .collect()
    }

    pub fn cancel(&self, task_id: &str) -> Result<()> {
        let mut abort_handle = None;
        {
            let mut slots = self.slots.lock().unwrap();
            if let Some(slot) = slots.get_mut(task_id) {
                slot.cancel.store(true, Ordering::Release);
                if let Ok(g) = slot.abort.lock() {
                    abort_handle = g.clone();
                }
                if slot.task.status == TransferStatus::Transferring {
                    slot.task.status = TransferStatus::Cancelled;
                    slot.task.speed = "已取消".into();
                    slot.task.error = Some("用户取消传输".into());
                    emit_transfer(&self.pipe, slot.task.clone());
                }
            }
        }
        if let Some(h) = abort_handle {
            h.abort();
        }
        Ok(())
    }

    pub fn clear_finished(&self) {
        let mut order = self.order.lock().unwrap();
        let mut slots = self.slots.lock().unwrap();
        order.retain(|id| {
            slots
                .get(id)
                .is_some_and(|s| s.task.status == TransferStatus::Transferring)
        });
        slots.retain(|id, _| order.contains(id));
    }

    pub fn shutdown(&self) {
        let mut aborts = Vec::new();
        if let Ok(slots) = self.slots.lock() {
            for s in slots.values() {
                s.cancel.store(true, Ordering::Release);
                if let Ok(g) = s.abort.lock() {
                    if let Some(h) = g.clone() {
                        aborts.push(h);
                    }
                }
            }
        }
        for h in aborts {
            h.abort();
        }
        if let Ok(mut hs) = self.handles.lock() {
            for h in hs.drain(..) {
                let _ = h.join();
            }
        }
    }

    pub fn start_download(
        &self,
        profile_id: String,
        cfg: SmbConfig,
        remote_path: String,
        save_path: Option<String>,
        default_dir: PathBuf,
    ) -> Result<TransferTask> {
        let norm_remote = samba_relative_path(&remote_path)?;
        ensure!(!norm_remote.is_empty(), "请选择要下载的远端文件");
        let file_name = Path::new(&norm_remote)
            .file_name()
            .and_then(|s| s.to_str())
            .context("无效的远端文件名")?
            .to_string();
        let safe_name = sanitize_filename(&file_name);

        let explicit_target = if let Some(sp) = save_path.filter(|s| !s.trim().is_empty()) {
            let p = crate::session::local_file(&sp)?;
            crate::studio::safe_source(p)?;
            Some(p.to_path_buf())
        } else {
            None
        };

        let task_id = format!(
            "download_{}_{:06x}",
            dj_catalog::now(),
            rand::random::<u32>() & 0xff_ffff
        );
        let task = TransferTask {
            id: task_id.clone(),
            kind: TransferKind::Download,
            profile_id,
            file_name: safe_name.clone(),
            remote_path: dj_smb2::guard::to_display_path(&norm_remote),
            local_path: explicit_target
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            transferred_bytes: 0,
            total_bytes: 0,
            progress: 0,
            speed: "准备连接...".into(),
            status: TransferStatus::Transferring,
            error: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let abort = Arc::new(Mutex::new(None));
        {
            self.order.lock().unwrap().insert(0, task_id.clone());
            self.slots.lock().unwrap().insert(
                task_id.clone(),
                Slot {
                    task: task.clone(),
                    cancel: cancel.clone(),
                    abort: abort.clone(),
                },
            );
        }
        emit_transfer(&self.pipe, task.clone());

        let slots = self.slots.clone();
        let pipe = self.pipe.clone();
        let h = thread::Builder::new()
            .name("dj-smb-down".into())
            .spawn(move || {
                let res = run_download(
                    &task_id,
                    &cfg,
                    &norm_remote,
                    &safe_name,
                    explicit_target,
                    default_dir,
                    &cancel,
                    &abort,
                    &slots,
                    &pipe,
                );
                finish_task(&task_id, res, &cancel, &slots, &pipe);
            })?;
        self.handles.lock().unwrap().push(h);
        Ok(task)
    }

    pub fn start_upload(
        &self,
        profile_id: String,
        cfg: SmbConfig,
        local_path: String,
        remote_dir: String,
        overwrite: bool,
    ) -> Result<TransferTask> {
        let local_p = crate::session::local_file(&local_path)?;
        crate::studio::safe_source(local_p)?;
        ensure!(local_p.is_file(), "请选择存在的本机文件");
        let meta = fs::metadata(local_p)?;
        let file_name = local_p
            .file_name()
            .and_then(|s| s.to_str())
            .context("无效的本地文件名")?
            .to_string();
        let clean_dir = samba_relative_path(&remote_dir)?;
        let target_remote = if clean_dir.is_empty() {
            file_name.clone()
        } else {
            format!("{clean_dir}\\{file_name}")
        };
        samba_relative_path(&target_remote)?;

        let task_id = format!(
            "upload_{}_{:06x}",
            dj_catalog::now(),
            rand::random::<u32>() & 0xff_ffff
        );
        let task = TransferTask {
            id: task_id.clone(),
            kind: TransferKind::Upload,
            profile_id,
            file_name,
            remote_path: dj_smb2::guard::to_display_path(&target_remote),
            local_path: local_p.display().to_string(),
            transferred_bytes: 0,
            total_bytes: meta.len(),
            progress: 0,
            speed: "准备连接...".into(),
            status: TransferStatus::Transferring,
            error: None,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let abort = Arc::new(Mutex::new(None));
        {
            self.order.lock().unwrap().insert(0, task_id.clone());
            self.slots.lock().unwrap().insert(
                task_id.clone(),
                Slot {
                    task: task.clone(),
                    cancel: cancel.clone(),
                    abort: abort.clone(),
                },
            );
        }
        emit_transfer(&self.pipe, task.clone());

        let local_owned = local_p.to_path_buf();
        let slots = self.slots.clone();
        let pipe = self.pipe.clone();
        let h = thread::Builder::new()
            .name("dj-smb-up".into())
            .spawn(move || {
                let res = run_upload(
                    &task_id,
                    &cfg,
                    &local_owned,
                    &target_remote,
                    overwrite,
                    meta.len(),
                    &cancel,
                    &abort,
                    &slots,
                    &pipe,
                );
                finish_task(&task_id, res, &cancel, &slots, &pipe);
            })?;
        self.handles.lock().unwrap().push(h);
        Ok(task)
    }
}

impl Drop for TransferManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn emit_transfer(pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>, task: TransferTask) {
    if let Some(p) = pipe.lock().ok().and_then(|g| g.clone()) {
        if let Ok(mut locked) = p.lock() {
            let _ = dj_studio::write(
                &mut *locked,
                &Server::SambaEvent(Box::new(Event::Transfer(task))),
            );
        }
    }
}

fn format_speed(bps: f64) -> String {
    if bps > 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bps / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB/s", bps / 1024.0)
    }
}

#[cfg(test)]
fn tick_task(
    task_id: &str,
    transferred: u64,
    total: u64,
    started: Instant,
    last_emit: &mut Instant,
    slots: &Arc<Mutex<HashMap<String, Slot>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
    force: bool,
) {
    if !force && last_emit.elapsed() < Duration::from_millis(400) {
        return;
    }
    *last_emit = Instant::now();
    let bps = transferred as f64 / started.elapsed().as_secs_f64().max(0.05);
    let pct = if total > 0 {
        ((transferred * 100) / total).min(99) as u8
    } else {
        50
    };
    if let Ok(mut map) = slots.lock() {
        if let Some(slot) = map.get_mut(task_id) {
            if slot.cancel.load(Ordering::Acquire) {
                return;
            }
            slot.task.transferred_bytes = transferred;
            slot.task.total_bytes = total;
            slot.task.progress = pct;
            slot.task.speed = format_speed(bps);
            emit_transfer(pipe, slot.task.clone());
        }
    }
}

fn finish_task(
    task_id: &str,
    res: Result<(String, String, u64)>,
    cancel: &Arc<AtomicBool>,
    slots: &Arc<Mutex<HashMap<String, Slot>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) {
    if let Ok(mut map) = slots.lock() {
        if let Some(slot) = map.get_mut(task_id) {
            match res {
                Ok((local_path, file_name, total)) => {
                    slot.task.status = TransferStatus::Completed;
                    slot.task.progress = 100;
                    slot.task.speed = "完成".into();
                    slot.task.local_path = local_path;
                    slot.task.file_name = file_name;
                    slot.task.transferred_bytes = total;
                    slot.task.total_bytes = total;
                    slot.task.error = None;
                }
                Err(e) => {
                    if cancel.load(Ordering::Acquire) {
                        slot.task.status = TransferStatus::Cancelled;
                        slot.task.speed = "已取消".into();
                        slot.task.error = Some("用户取消传输".into());
                    } else {
                        slot.task.status = TransferStatus::Failed;
                        slot.task.speed = "失败".into();
                        slot.task.error = Some(e.to_string());
                    }
                }
            }
            emit_transfer(pipe, slot.task.clone());
        }
    }
}

fn run_download(
    task_id: &str,
    cfg: &SmbConfig,
    norm_remote: &str,
    safe_name: &str,
    explicit_target: Option<PathBuf>,
    default_dir: PathBuf,
    cancel: &Arc<AtomicBool>,
    abort: &Arc<Mutex<Option<dj_smb2::SmbAbort>>>,
    slots: &Arc<Mutex<HashMap<String, Slot>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<(String, String, u64)> {
    let target_dir = explicit_target
        .as_ref()
        .and_then(|p| p.parent())
        .map(Path::to_path_buf)
        .unwrap_or(default_dir);
    fs::create_dir_all(&target_dir).context("无法创建下载目录")?;

    let mut client = SmbClient::connect(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let _abort_guard = TransferAbortGuard::install(abort, &client);
    ensure!(!cancel.load(Ordering::Acquire), "用户取消传输");
    let (fid, total) = client
        .open_read(norm_remote)
        .map_err(|e| anyhow::anyhow!("{e}"))?;

    let mut temp_file = tempfile::Builder::new()
        .prefix(".doujiao-smb-")
        .suffix(".part")
        .tempfile_in(&target_dir)
        .context("无法创建本地临时文件")?;

    let mut last_emit = Instant::now();
    let mut last_bytes = 0u64;
    let mut ema_bps = 0.0f64;
    let read_res = client.read_stream(
        fid,
        total,
        1024 * 1024,
        4 * 1024 * 1024,
        |chunk, pos| -> Result<()> {
            if cancel.load(Ordering::Acquire) {
                bail!("用户取消传输");
            }
            temp_file
                .as_file_mut()
                .write_all(chunk)
                .context("写入本地文件失败")?;
            let elapsed = last_emit.elapsed();
            if last_bytes == 0 || elapsed >= Duration::from_millis(350) || pos >= total {
                let dt = elapsed.as_secs_f64().max(0.05);
                let inst = pos.saturating_sub(last_bytes) as f64 / dt;
                ema_bps = if ema_bps <= 1.0 {
                    inst
                } else {
                    ema_bps * 0.4 + inst * 0.6
                };
                last_emit = Instant::now();
                last_bytes = pos;
                let pct = if total > 0 {
                    ((pos * 100) / total).min(99) as u8
                } else {
                    50
                };
                if let Ok(mut map) = slots.lock() {
                    if let Some(slot) = map.get_mut(task_id) {
                        if !slot.cancel.load(Ordering::Acquire) {
                            slot.task.transferred_bytes = pos;
                            slot.task.total_bytes = total;
                            slot.task.progress = pct;
                            slot.task.speed = format_speed(ema_bps);
                            emit_transfer(pipe, slot.task.clone());
                        }
                    }
                }
            }
            Ok(())
        },
        |e, _| anyhow::anyhow!("{e}"),
    );
    if !client.is_broken() {
        let _ = client.close_file(fid);
    }
    let read_total = read_res?;
    if read_total != total {
        bail!("远端文件可能已变化，仅读取 {read_total}/{total} 字节，未保存文件，请重试");
    }
    temp_file.as_file_mut().flush()?;

    static SMB_PUBLISH_LOCK: Mutex<()> = Mutex::new(());
    let _pub_guard = SMB_PUBLISH_LOCK.lock().unwrap();
    let (final_path, final_name) = if let Some(p) = explicit_target {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(safe_name)
            .to_string();
        (p, name)
    } else {
        next_available_path(&target_dir, safe_name)?
    };
    ensure!(!cancel.load(Ordering::Acquire), "用户取消传输");
    temp_file
        .persist_noclobber(&final_path)
        .map_err(|e| e.error)
        .context("保存最终文件失败")?;
    Ok((final_path.display().to_string(), final_name, total))
}

#[cfg(test)]
pub(super) fn copy_download(
    out: &mut impl Write,
    total: u64,
    max_read: u32,
    mut read: impl FnMut(u64, u32) -> Result<Vec<u8>>,
    mut report: impl FnMut(u64, bool),
) -> Result<()> {
    let mut pos = 0;
    while pos < total {
        let len = (total - pos).min(u64::from(max_read)) as u32;
        let chunk = read(pos, len)?;
        if chunk.is_empty() {
            break;
        }
        ensure!(
            chunk.len() <= len as usize,
            "远端返回的数据超过请求长度，请重试"
        );
        out.write_all(&chunk).context("写入本地文件失败")?;
        pos += chunk.len() as u64;
        report(pos, false);
    }
    if pos != total {
        report(pos, true);
        bail!("远端文件可能已变化，仅读取 {pos}/{total} 字节，未保存文件，请重试");
    }
    out.flush()?;
    Ok(())
}

fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_end_matches(['.', ' ']);
    if trimmed.is_empty() {
        "download.bin".to_string()
    } else {
        trimmed.chars().take(200).collect()
    }
}

fn next_available_path(dir: &Path, filename: &str) -> Result<(PathBuf, String)> {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return Ok((candidate, filename.to_string()));
    }
    let path = Path::new(filename);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for i in 1..=9999u32 {
        let next_name = format!("{stem} ({i}){ext}");
        let next = dir.join(&next_name);
        if !next.exists() {
            return Ok((next, next_name));
        }
    }
    bail!("该目录包含过多同名文件")
}

fn run_upload(
    task_id: &str,
    cfg: &SmbConfig,
    local_path: &Path,
    target_remote: &str,
    overwrite: bool,
    total: u64,
    cancel: &Arc<AtomicBool>,
    abort: &Arc<Mutex<Option<dj_smb2::SmbAbort>>>,
    slots: &Arc<Mutex<HashMap<String, Slot>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<(String, String, u64)> {
    let mut local_file = File::open(local_path).context("无法打开本地上传文件")?;
    let mut client = SmbClient::connect(cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
    let _abort_guard = TransferAbortGuard::install(abort, &client);
    ensure!(!cancel.load(Ordering::Acquire), "用户取消传输");
    let fid = client
        .open_write(target_remote, overwrite)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    if total > 0 {
        match client.set_end_of_file(fid, total) {
            Ok(()) => {}
            Err(dj_smb2::SmbError::Network(m)) => {
                if !client.is_broken() {
                    let _ = client.close_file(fid);
                }
                bail!("{m}");
            }
            Err(_) => {}
        }
    }

    let mut last_emit = Instant::now();
    let mut last_bytes = 0u64;
    let mut ema_bps = 0.0f64;
    let upload_res = client.write_stream(
        fid,
        1024 * 1024,
        8 * 1024 * 1024,
        |buf| -> Result<usize> {
            if cancel.load(Ordering::Acquire) {
                bail!("用户取消传输");
            }
            local_file.read(buf).context("读取本地文件失败")
        },
        |acked| -> Result<()> {
            if cancel.load(Ordering::Acquire) {
                bail!("用户取消传输");
            }
            let elapsed = last_emit.elapsed();
            if last_bytes == 0 || elapsed >= Duration::from_millis(350) || acked >= total {
                let dt = elapsed.as_secs_f64().max(0.05);
                let inst = acked.saturating_sub(last_bytes) as f64 / dt;
                ema_bps = if ema_bps <= 1.0 {
                    inst
                } else {
                    ema_bps * 0.4 + inst * 0.6
                };
                last_emit = Instant::now();
                last_bytes = acked;
                let pct = if total > 0 {
                    ((acked * 100) / total).min(99) as u8
                } else {
                    50
                };
                if let Ok(mut map) = slots.lock() {
                    if let Some(slot) = map.get_mut(task_id) {
                        if !slot.cancel.load(Ordering::Acquire) {
                            slot.task.transferred_bytes = acked;
                            slot.task.total_bytes = total;
                            slot.task.progress = pct;
                            slot.task.speed = format_speed(ema_bps);
                            emit_transfer(pipe, slot.task.clone());
                        }
                    }
                }
            }
            Ok(())
        },
        |e, _| anyhow::anyhow!("{e}"),
    );
    if !client.is_broken() {
        let _ = client.close_file(fid);
    }
    let pos = upload_res?;

    let name = local_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("upload")
        .to_string();
    Ok((local_path.display().to_string(), name, pos))
}
