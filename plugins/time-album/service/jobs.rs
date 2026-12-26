//! Cancelable and pausable background jobs for visual indexing, InsightFace face
//! scanning, Windows OCR text extraction, and FFmpeg video frame indexing.
use super::{thumb::load_photo_bytes, Service};
use anyhow::{ensure, Result};
use dj_studio::album::{Event, JobProgress, PhotoFilter};
use dj_time_album::{db::RegroupMode, exif, face, fingerprint, geo, s3, AlbumDb, PhotoMetaRow};
use image::ImageReader;
use std::{
    fs::File,
    io::{Cursor, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant, UNIX_EPOCH},
};
use windows_sys::Win32::{Storage::FileSystem::GetDriveTypeW, System::Threading::CREATE_NO_WINDOW};

#[derive(Clone)]
pub(crate) enum JobKind {
    ScanLocal {
        dir: PathBuf,
        name: String,
        add: bool,
    },
    ScanS3 {
        name: String,
    },
    Gps,
    IdleFaces,
    Regroup {
        threshold: f32,
        repair: bool,
    },
    VisualIndex,
    Selected(Vec<i64>),
    FaceScan {
        only_missing: bool,
    },
    PhotoOcr,
    VideoIndex {
        video_id: i64,
        ffmpeg: PathBuf,
    },
}

impl Service {
    pub fn cancel_job(&mut self) {
        self.pending_local = None;
        self.active_job_id.fetch_add(1, Ordering::AcqRel);
        self.job_cancel.store(true, Ordering::Release);
        self.job_pause.store(false, Ordering::Release);
        if let Some(h) = self.job_handle.take() {
            if h.is_finished() {
                let _ = h.join();
            } else {
                // Detach so a worker blocked in slow SMB/network I/O never freezes the UI thread.
                drop(h);
            }
        }
        self.job_cancel = Arc::new(AtomicBool::new(false));
        self.job_pause = Arc::new(AtomicBool::new(false));
        *self.job_progress.lock().unwrap() = None;
    }

    pub fn spawn_job(
        &mut self,
        kind: JobKind,
        source_gen: u64,
        source_id: String,
        prefs: &crate::prefs::Service,
    ) -> Result<()> {
        if self.job_handle.as_ref().is_some_and(|h| !h.is_finished()) {
            self.cancel_job();
        }
        let job_id = self.active_job_id.fetch_add(1, Ordering::AcqRel) + 1;
        let active_job_id = self.active_job_id.clone();
        self.job_cancel = Arc::new(AtomicBool::new(false));
        self.job_pause = Arc::new(AtomicBool::new(false));
        let (s3_cfg, proxy) = if matches!(kind, JobKind::Regroup { .. } | JobKind::ScanLocal { .. })
        {
            (None, None)
        } else {
            (
                AlbumDb::open(&self.root)
                    .ok()
                    .and_then(|d| self.active_s3_for_source(&d, &source_id)),
                prefs.proxy().ok().flatten(),
            )
        };
        let root = self.root.clone();
        let gen_ref = self.source_gen.clone();
        let cancel = self.job_cancel.clone();
        let pause = self.job_pause.clone();
        let prog_arc = self.job_progress.clone();
        let pipe = self.pipe.clone();
        let engine = self.engine.clone();
        let results = self.results.clone();
        let offline_cache = self.source_offline.clone();

        let label = match kind {
            JobKind::ScanLocal { .. } | JobKind::ScanS3 { .. } => "scan",
            JobKind::Gps => "gps",
            JobKind::IdleFaces => "idle_faces",
            JobKind::Regroup { .. } => "regroup",
            JobKind::VisualIndex | JobKind::Selected(_) => "visual",
            JobKind::FaceScan { .. } => "faces",
            JobKind::PhotoOcr => "ocr",
            JobKind::VideoIndex { .. } => "video",
        };
        *prog_arc.lock().unwrap() = Some(JobProgress {
            kind: label.into(),
            running: true,
            paused: false,
            processed: 0,
            total: 0,
            message: match &kind {
                JobKind::ScanLocal { name, .. } => format!("正在准备扫描「{name}」…"),
                JobKind::ScanS3 { name } => format!("正在连接对象存储「{name}」…"),
                _ => "正在准备任务…".into(),
            },
        });

        let handle = thread::spawn(move || {
            let res = match kind {
                JobKind::ScanLocal { dir, name, add } => run_scan_local_job(
                    &root,
                    &source_id,
                    &dir,
                    &name,
                    add,
                    &offline_cache,
                    source_gen,
                    &gen_ref,
                    &cancel,
                    &pause,
                    job_id,
                    &active_job_id,
                    &prog_arc,
                    &pipe,
                ),
                JobKind::ScanS3 { name } => run_scan_s3_job(
                    &root,
                    &source_id,
                    &name,
                    s3_cfg.as_ref(),
                    proxy.as_deref(),
                    source_gen,
                    &gen_ref,
                    &cancel,
                    &pause,
                    job_id,
                    &active_job_id,
                    &prog_arc,
                    &pipe,
                ),
                JobKind::Regroup { threshold, repair } => (|| -> Result<String> {
                    let db = AlbumDb::open(&root)?;
                    if repair && !db.needs_face_repair(&source_id)? {
                        return Ok("已完成当前来源的人物整理".into());
                    }
                    update_prog(
                        job_id,
                        &active_job_id,
                        &prog_arc,
                        &pipe,
                        "regroup",
                        0,
                        0,
                        "正在核对重复人脸和已确认的分组…".into(),
                    );
                    let mode = if repair {
                        RegroupMode::Repair
                    } else {
                        RegroupMode::Manual
                    };
                    let n = db.regroup_job(
                        &source_id,
                        threshold,
                        mode,
                        || !wait_if_paused(source_gen, &gen_ref, &cancel, &pause),
                        || {
                            cancel.load(Ordering::Acquire)
                                || gen_ref.load(Ordering::Acquire) != source_gen
                        },
                    )?;
                    Ok(format!(
                        "已整理为 {n} 个自动分组（阈值 {threshold:.2}），手动归属已保留"
                    ))
                })(),
                JobKind::Gps => (|| -> Result<String> {
                    let db = AlbumDb::open(&root)?;
                    let rows = db.missing_gps_rows(&source_id)?;
                    let total = rows.len();
                    let mut filled = 0usize;
                    for (i, (id, key)) in rows.into_iter().enumerate() {
                        if !wait_if_paused(source_gen, &gen_ref, &cancel, &pause) {
                            return Ok(format!("GPS 补读已中止，新增 {filled} 张"));
                        }
                        let stamp = db.visual_stamp(&source_id, id)?;
                        if let Ok(buf) = super::actions::read_head_bytes(
                            &db,
                            s3_cfg.as_ref(),
                            proxy.as_deref(),
                            &source_id,
                            &key,
                        ) {
                            let ex = exif::extract_from_bytes(&buf, &key);
                            if let (Some(lat), Some(lng)) = (ex.lat, ex.lng) {
                                let place =
                                    dj_time_album::geo::nearest_place(lat, lng).unwrap_or_default();
                                db.save_if_current(&source_id, &stamp, || {
                                    db.update_photo_gps(id, lat, lng, &place)
                                })?;
                                filled += 1;
                            }
                        }
                        if i % 5 == 0 || i + 1 == total {
                            update_prog(
                                job_id,
                                &active_job_id,
                                &prog_arc,
                                &pipe,
                                "gps",
                                i + 1,
                                total,
                                format!("正在补读 GPS 信息 {}/{total} · 新增 {filled} 张", i + 1),
                            );
                        }
                    }
                    Ok(format!("GPS 补读完成，新增地理坐标 {filled} 张"))
                })(),
                JobKind::VisualIndex | JobKind::Selected(_) => run_visual_job(
                    &root,
                    &engine,
                    &results,
                    if let JobKind::Selected(ids) = &kind {
                        Some(ids.as_slice())
                    } else {
                        None
                    },
                    &source_id,
                    s3_cfg.as_ref(),
                    proxy.as_deref(),
                    source_gen,
                    &gen_ref,
                    &cancel,
                    &pause,
                    job_id,
                    &active_job_id,
                    &prog_arc,
                    &pipe,
                ),
                JobKind::FaceScan { .. } | JobKind::IdleFaces => run_face_job(
                    &root,
                    &source_id,
                    matches!(kind, JobKind::FaceScan { only_missing: true }),
                    matches!(kind, JobKind::IdleFaces),
                    s3_cfg.as_ref(),
                    proxy.as_deref(),
                    source_gen,
                    &gen_ref,
                    &cancel,
                    &pause,
                    job_id,
                    &active_job_id,
                    &prog_arc,
                    &pipe,
                ),
                JobKind::PhotoOcr => run_ocr_job(
                    &root,
                    &source_id,
                    s3_cfg.as_ref(),
                    proxy.as_deref(),
                    source_gen,
                    &gen_ref,
                    &cancel,
                    &pause,
                    job_id,
                    &active_job_id,
                    &prog_arc,
                    &pipe,
                ),
                JobKind::VideoIndex { video_id, ffmpeg } => run_video_job(
                    &root,
                    &source_id,
                    video_id,
                    &ffmpeg,
                    source_gen,
                    &gen_ref,
                    &cancel,
                    &pause,
                    job_id,
                    &active_job_id,
                    &prog_arc,
                    &pipe,
                ),
            };
            if active_job_id.load(Ordering::Acquire) != job_id {
                return;
            }
            let msg = match res {
                Ok(m) => m,
                Err(e) => format!("任务中止：{e}"),
            };
            let final_prog = JobProgress {
                kind: label.into(),
                running: false,
                paused: false,
                processed: 0,
                total: 0,
                message: msg.clone(),
            };
            *prog_arc.lock().unwrap() = Some(final_prog.clone());
            Service::emit(&pipe, Event::JobUpdated(final_prog));
            // UI refreshes the live service so selections and filters survive.
        });
        self.job_handle = Some(handle);
        Ok(())
    }
}

fn wait_if_paused(
    source_gen: u64,
    gen_ref: &std::sync::atomic::AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
) -> bool {
    while pause.load(Ordering::Acquire) {
        if cancel.load(Ordering::Acquire) || gen_ref.load(Ordering::Acquire) != source_gen {
            return false;
        }
        thread::sleep(Duration::from_millis(80));
    }
    !cancel.load(Ordering::Acquire) && gen_ref.load(Ordering::Acquire) == source_gen
}

#[allow(clippy::too_many_arguments)]
fn update_prog(
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
    kind: &str,
    processed: usize,
    total: usize,
    message: String,
) {
    if active_job_id.load(Ordering::Acquire) != job_id {
        return;
    }
    let jp = JobProgress {
        kind: kind.into(),
        running: true,
        paused: false,
        processed,
        total,
        message,
    };
    *prog_arc.lock().unwrap() = Some(jp.clone());
    Service::emit(pipe, Event::JobUpdated(jp));
}

fn is_remote_drive(path: &Path) -> bool {
    const DRIVE_REMOTE: u32 = 4;
    let Some(std::path::Component::Prefix(prefix)) = path.components().next() else {
        return false;
    };
    let root = format!("{}\\\0", prefix.as_os_str().to_string_lossy());
    let wide: Vec<u16> = root.encode_utf16().collect();
    unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_REMOTE }
}

#[allow(clippy::too_many_arguments)]
fn run_scan_local_job(
    root: &Path,
    source_id: &str,
    dir: &Path,
    name: &str,
    add: bool,
    offline_cache: &Arc<Mutex<std::collections::HashMap<String, bool>>>,
    source_gen: u64,
    gen_ref: &AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    let db = AlbumDb::open(root)?;
    let remote_drive = is_remote_drive(dir);
    update_prog(
        job_id,
        active_job_id,
        prog_arc,
        pipe,
        "scan",
        0,
        0,
        if remote_drive {
            format!("正在连接远程挂载目录「{name}」…")
        } else {
            format!("正在检查目录「{name}」…")
        },
    );
    if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
        return Ok("扫描已取消".into());
    }
    // Slow I/O can finish after the user has cancelled or chosen another source.
    let validation = dj_workspace::external(dir, root).and_then(|_| {
        ensure!(dir.is_dir(), "所选本地相册目录不存在或当前不可访问");
        Ok(())
    });
    if !wait_if_paused(source_gen, gen_ref, cancel, pause)
        || active_job_id.load(Ordering::Acquire) != job_id
    {
        return Ok("扫描已取消".into());
    }
    if let Err(err) = validation {
        if db.list_sources()?.iter().any(|s| s.id == source_id) {
            offline_cache
                .lock()
                .unwrap()
                .insert(source_id.to_owned(), true);
            db.mark_source_scanned(source_id, &err.to_string())?;
        }
        Service::emit(pipe, Event::SearchReady(source_gen));
        return Err(err);
    }
    if add {
        db.upsert_source(
            source_id,
            dj_studio::album::SourceKind::Local,
            name,
            &dir.to_string_lossy(),
        )?;
        Service::emit(pipe, Event::SearchReady(source_gen));
    }
    offline_cache
        .lock()
        .unwrap()
        .insert(source_id.to_owned(), false);

    db.begin_scan()?;
    let mut failed_reads = 0usize;
    let mut slow_storage = remote_drive;
    let mut stack = vec![dir.to_path_buf()];
    let mut complete = true;
    let mut cancelled = false;
    let mut count = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut batch: Vec<PhotoMetaRow> = Vec::new();
    let mut deferred = 0usize;
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let mut last_flush = Instant::now();
    let mut last_refresh = Instant::now();
    let mut emitted_once = false;

    while let Some(cur_dir) = stack.pop() {
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            cancelled = true;
            break;
        }
        let t_rd = Instant::now();
        let rd = match std::fs::read_dir(&cur_dir) {
            Ok(rd) => rd,
            Err(_) => {
                complete = false;
                continue;
            }
        };
        if t_rd.elapsed().as_millis() > 40 {
            slow_storage = true;
        }
        for entry in rd {
            if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
                cancelled = true;
                break;
            }
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            let Ok(ft) = entry.file_type() else {
                complete = false;
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                stack.push(p);
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let file_name = entry.file_name().to_string_lossy().into_owned();
            let is_img = exif::is_image_ext(&file_name);
            let is_vid = exif::is_video_ext(&file_name);
            if !is_img && !is_vid {
                continue;
            }
            let Ok(rel) = p.strip_prefix(dir) else {
                continue;
            };
            let rel_key = rel.to_string_lossy().replace('\\', "/");
            let Ok(meta) = entry.metadata() else {
                complete = false;
                continue;
            };
            let size = meta.len();
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .unwrap_or_default();
            let mtime = modified.as_secs() as i64;
            let nanos = modified.subsec_nanos();
            count += 1;
            if db.scan_seen(source_id, &rel_key, size, mtime, nanos)? {
                skipped_unchanged += 1;
            } else {
                let mut row = PhotoMetaRow {
                    rel_key,
                    file_name,
                    media_type: if is_img { "image" } else { "video" }.into(),
                    size_bytes: size,
                    modified_at: mtime,
                    modified_nanos: nanos,
                    metadata_ready: false,
                    exif: Default::default(),
                    place_name: String::new(),
                };
                if slow_storage {
                    db.defer_read(&row.rel_key)?;
                    deferred += 1;
                } else {
                    let start = Instant::now();
                    read_local_meta(&mut row, &p);
                    slow_storage = start.elapsed().as_millis() > 40;
                    failed_reads += usize::from(!row.metadata_ready);
                }
                batch.push(row);
            }
            if cancel.load(Ordering::Acquire) || gen_ref.load(Ordering::Acquire) != source_gen {
                cancelled = true;
                break;
            }
            if batch.len() >= 40 || (!batch.is_empty() && last_flush.elapsed().as_millis() >= 800) {
                db.batch_upsert_photo_metas(source_id, &batch)?;
                batch.clear();
                last_flush = Instant::now();
                if !emitted_once || last_refresh.elapsed().as_millis() >= 1500 {
                    emitted_once = true;
                    last_refresh = Instant::now();
                    Service::emit(pipe, Event::SearchReady(source_gen));
                }
            }
            if last_report.elapsed().as_millis() >= 200 {
                last_report = Instant::now();
                let mode = if slow_storage {
                    "（慢速网络优先列出）"
                } else {
                    ""
                };
                update_prog(
                    job_id,
                    active_job_id,
                    prog_arc,
                    pipe,
                    "scan",
                    count,
                    0,
                    format!("正在扫描「{name}」{mode} · 已发现 {count} 个媒体文件"),
                );
            }
        }
        if cancelled {
            break;
        }
    }

    if cancelled || !wait_if_paused(source_gen, gen_ref, cancel, pause) {
        return Ok(format!("已取消扫描「{name}」，已发现 {count} 个文件"));
    }
    if !batch.is_empty() {
        db.batch_upsert_photo_metas(source_id, &batch)?;
        batch.clear();
        Service::emit(pipe, Event::SearchReady(source_gen));
    }

    // A bounded second pass reads only placeholders from this connection's inventory.
    let mut done = 0;
    let mut after = 0;
    while done < deferred {
        let chunk = db.deferred_reads(source_id, after)?;
        if chunk.is_empty() {
            break;
        }
        for (id, mut row) in chunk {
            if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
                return Ok(format!(
                    "已取消补读拍摄信息（{done}/{deferred}），下次扫描将继续"
                ));
            }
            after = id;
            let path = dir.join(&row.rel_key);
            read_local_meta(&mut row, &path);
            if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
                return Ok(format!(
                    "已取消补读拍摄信息（{done}/{deferred}），下次扫描将继续"
                ));
            }
            failed_reads += usize::from(!row.metadata_ready);
            done += 1;
            batch.push(row);
            if batch.len() >= 20 || last_flush.elapsed().as_millis() >= 800 {
                db.batch_upsert_photo_metas(source_id, &batch)?;
                batch.clear();
                last_flush = Instant::now();
                if last_refresh.elapsed().as_secs() >= 2 {
                    last_refresh = Instant::now();
                    Service::emit(pipe, Event::SearchReady(source_gen));
                }
            }
            if last_report.elapsed().as_millis() >= 200 || done == deferred {
                last_report = Instant::now();
                update_prog(
                    job_id,
                    active_job_id,
                    prog_arc,
                    pipe,
                    "scan",
                    done,
                    deferred,
                    format!("正在补读「{name}」拍摄信息 {done}/{deferred}…"),
                );
            }
        }
    }
    if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
        return Ok("扫描已取消".into());
    }
    if !batch.is_empty() {
        db.batch_upsert_photo_metas(source_id, &batch)?;
    }
    if complete && done == deferred {
        db.prune_unseen(source_id)?;
    } else {
        let msg = format!(
            "「{name}」仅扫描部分目录，已发现 {count} 个媒体文件。请检查访问权限后刷新扫描"
        );
        db.mark_source_scanned(source_id, &msg)?;
        Service::emit(pipe, Event::SearchReady(source_gen));
        return Ok(msg);
    }
    let result = finish_scan(&db, source_id, name, count, skipped_unchanged, failed_reads);
    Service::emit(pipe, Event::SearchReady(source_gen));
    result
}

fn read_local_meta(row: &mut PhotoMetaRow, path: &Path) {
    let mut head = Vec::new();
    if File::open(path)
        .and_then(|f| f.take(65536).read_to_end(&mut head))
        .is_ok()
    {
        row.metadata_ready = true;
        row.exif = exif::extract_from_bytes(&head, &row.file_name);
        if let (Some(lat), Some(lng)) = (row.exif.lat, row.exif.lng) {
            row.place_name = geo::nearest_place(lat, lng).unwrap_or_default();
        }
    }
}

fn finish_scan(
    db: &AlbumDb,
    sid: &str,
    name: &str,
    count: usize,
    skipped: usize,
    failed: usize,
) -> Result<String> {
    if failed > 0 {
        let msg = format!(
            "「{name}」已列出 {count} 个文件，{failed} 个文件读取失败。请解除占用后刷新扫描"
        );
        db.mark_source_scanned(sid, &msg)?;
        return Ok(msg);
    }
    db.mark_source_scanned(sid, "")?;
    let mut msg = format!("「{name}」扫描完成：共 {count} 个媒体文件");
    if skipped > 0 {
        msg.push_str(&format!("（跳过未变动 {skipped} 个）"));
    }
    Ok(msg)
}

#[cfg(test)]
#[path = "s3_scan_tests.rs"]
mod s3_scan_tests;

#[allow(clippy::too_many_arguments)]
fn run_scan_s3_job(
    root: &Path,
    source_id: &str,
    name: &str,
    s3_cfg: Option<&s3::S3EndpointConfig>,
    proxy: Option<&str>,
    source_gen: u64,
    gen_ref: &AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    let cfg = s3_cfg.ok_or_else(|| anyhow::anyhow!("对应的对象存储连接配置不存在"))?;
    let db = AlbumDb::open(root)?;
    db.begin_scan()?;
    let mut failed_reads = 0usize;
    let mut cursor: Option<String> = None;
    let mut tokens = std::collections::HashSet::new();
    let mut count = 0usize;
    let mut skipped_unchanged = 0usize;
    let mut cancelled = false;
    let mut batch: Vec<PhotoMetaRow> = Vec::new();
    let mut last_report = Instant::now() - Duration::from_secs(1);
    let mut last_flush = Instant::now();
    let mut last_refresh = Instant::now();
    let mut emitted_once = false;

    loop {
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            cancelled = true;
            break;
        }
        update_prog(
            job_id,
            active_job_id,
            prog_arc,
            pipe,
            "scan",
            count,
            0,
            format!("正在列出对象存储「{name}」… 已发现 {count} 个媒体"),
        );
        let page = match s3::list_objects_page(cfg, proxy, cursor.as_deref(), 200) {
            Ok(p) => p,
            Err(e) => {
                let msg = format!("{e}，本次未清理旧索引，请重试");
                let _ = db.mark_source_scanned(source_id, &msg);
                anyhow::bail!(msg);
            }
        };
        for obj in page.objects {
            if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
                cancelled = true;
                break;
            }
            let is_img = exif::is_image_ext(&obj.key);
            let is_vid = exif::is_video_ext(&obj.key);
            if !is_img && !is_vid {
                continue;
            }
            count += 1;
            if db.scan_seen(source_id, &obj.key, obj.size, obj.last_modified, 0)? {
                skipped_unchanged += 1;
            } else {
                let file_name = obj.key.rsplit('/').next().unwrap_or(&obj.key).to_string();
                let ex = if is_img {
                    let Ok(head) = s3::get_object_range(cfg, proxy, &obj.key, 0, 131071) else {
                        failed_reads += 1;
                        continue;
                    };
                    exif::extract_from_bytes(&head, &file_name)
                } else {
                    Default::default()
                };
                let place_name = match (ex.lat, ex.lng) {
                    (Some(lat), Some(lng)) => geo::nearest_place(lat, lng).unwrap_or_default(),
                    _ => String::new(),
                };
                batch.push(PhotoMetaRow {
                    rel_key: obj.key,
                    file_name,
                    media_type: if is_img { "image" } else { "video" }.into(),
                    size_bytes: obj.size,
                    modified_at: obj.last_modified,
                    modified_nanos: 0,
                    metadata_ready: true,
                    exif: ex,
                    place_name,
                });
            }
            if cancel.load(Ordering::Acquire) || gen_ref.load(Ordering::Acquire) != source_gen {
                cancelled = true;
                break;
            }
            if batch.len() >= 20 || (!batch.is_empty() && last_flush.elapsed().as_millis() >= 800) {
                db.batch_upsert_photo_metas(source_id, &batch)?;
                batch.clear();
                last_flush = Instant::now();
                if !emitted_once || last_refresh.elapsed().as_millis() >= 1500 {
                    emitted_once = true;
                    last_refresh = Instant::now();
                    Service::emit(pipe, Event::SearchReady(source_gen));
                }
            }
            if last_report.elapsed().as_millis() >= 200 {
                last_report = Instant::now();
                update_prog(
                    job_id,
                    active_job_id,
                    prog_arc,
                    pipe,
                    "scan",
                    count,
                    0,
                    format!("正在扫描对象存储「{name}」· 已发现 {count} 个媒体"),
                );
            }
        }
        if cancelled {
            break;
        }
        cursor = page.next_token;
        let Some(token) = cursor.as_ref() else { break };
        if !tokens.insert(token.clone()) {
            let msg = "对象存储返回重复的分页标记，本次未清理旧索引，请重试";
            db.mark_source_scanned(source_id, msg)?;
            anyhow::bail!(msg);
        }
    }
    if cancelled || !wait_if_paused(source_gen, gen_ref, cancel, pause) {
        return Ok(format!(
            "已取消扫描对象存储「{name}」，已发现 {count} 个媒体"
        ));
    }
    if !batch.is_empty() {
        db.batch_upsert_photo_metas(source_id, &batch)?;
    }
    if failed_reads > 0 {
        let msg = format!("{failed_reads} 个对象读取失败，本次未清理旧索引，请检查读取权限后重试");
        db.mark_source_scanned(source_id, &msg)?;
        anyhow::bail!(msg);
    }
    if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
        return Ok("扫描已取消".into());
    }
    db.prune_unseen(source_id)?;
    let result = finish_scan(&db, source_id, name, count, skipped_unchanged, failed_reads);
    Service::emit(pipe, Event::SearchReady(source_gen));
    result
}

#[allow(clippy::too_many_arguments)]
fn run_visual_job(
    root: &Path,
    engine: &super::vectors::Engine,
    results: &Mutex<super::search::State>,
    subset: Option<&[i64]>,
    source_id: &str,
    s3_cfg: Option<&dj_time_album::s3::S3EndpointConfig>,
    proxy: Option<&str>,
    source_gen: u64,
    gen_ref: &std::sync::atomic::AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    let db = AlbumDb::open(root)?;
    let semantic = dj_album_models::group_ready(root, "vision");
    ensure!(db.get_bool("ai_consent_enabled", false), "请先授权智能分析");
    let (all, ready) = db.vector_counts(source_id)?;
    let mut ids = Vec::new();
    if let Some(subset) = subset {
        for &id in subset {
            if let Ok(st) = db.visual_stamp(source_id, id) {
                ids.push(st);
            }
        }
    } else if !semantic {
        for c in db.query_photos(source_id, &PhotoFilter::default())? {
            if c.media_type == "image" && (!c.has_thumb || c.dominant_color.is_empty()) {
                ids.push(db.visual_stamp(source_id, c.id)?);
            }
        }
    }
    let full = semantic && subset.is_none();
    let total = if full {
        all.saturating_sub(ready)
    } else {
        ids.len()
    };
    let (mut done, mut failed, mut after) = (0usize, 0usize, 0i64);
    let stop = || cancel.load(Ordering::Acquire) || gen_ref.load(Ordering::Acquire) != source_gen;
    let label = if semantic {
        "语义索引"
    } else {
        "色彩索引（未安装智能搜图模型）"
    };
    loop {
        if full {
            ids = db.vector_pending(source_id, after)?;
        }
        if ids.is_empty() {
            break;
        }
        for stamp in ids.drain(..) {
            after = stamp.id;
            if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
                return Ok(format!(
                    "已停止，已保存 {} 张，可继续构建",
                    done.saturating_sub(failed)
                ));
            }
            if semantic && db.vector_for(source_id, stamp.id)?.is_some() {
                continue;
            }
            done += 1;
            update_prog(
                job_id,
                active_job_id,
                prog_arc,
                pipe,
                "visual",
                done - 1,
                total,
                format!("正在构建{label} {done}/{total} · 失败 {failed}"),
            );
            match super::search::jpeg(root, &db, s3_cfg, proxy, stamp.id) {
                Ok(bytes) if semantic => {
                    let v = engine.run(root, true, bytes)?;
                    if stop() {
                        return Ok("已停止，已完成的索引可继续使用".into());
                    }
                    failed += usize::from(!db.save_vector(source_id, &stamp, &v)?);
                }
                Ok(_) => {}
                Err(_) => {
                    failed += 1;
                }
            }
            if semantic
                && (done <= 4 || done % 10 == 0)
                && super::search::refresh(results, &db, source_id, stop)?
            {
                Service::emit(pipe, Event::SearchReady(source_gen));
            }
        }
        if !full {
            break;
        }
    }
    if semantic {
        super::search::refresh(results, &db, source_id, stop)?;
    }
    Ok(format!(
        "{label}完成 · 新增 {} 张 · 失败 {failed} 张{}",
        done.saturating_sub(failed),
        if failed > 0 {
            "，检查原图后可续建"
        } else {
            ""
        }
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_face_job(
    root: &Path,
    source_id: &str,
    only_missing: bool,
    auto: bool,
    s3_cfg: Option<&dj_time_album::s3::S3EndpointConfig>,
    proxy: Option<&str>,
    source_gen: u64,
    gen_ref: &std::sync::atomic::AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    let sessions = face::ScanLease;
    let db = AlbumDb::open(root)?;
    let todo = db.face_pending(source_id, only_missing)?;
    let total = todo.len();
    let mut done = 0usize;
    let mut failures = 0;
    let mut found_faces = 0usize;
    for (id, key) in todo {
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            return Ok(format!("人脸扫描已取消（已扫描 {done}/{total}）"));
        }
        if auto && !idle() {
            break;
        }
        failures += 1;
        let stamp = db.visual_stamp(source_id, id)?;
        if let Ok((bytes, _)) = load_photo_bytes(&db, s3_cfg, proxy, source_id, &key) {
            let ex = exif::extract_from_bytes(&bytes, &key);
            if let Ok(dyn_img) = super::thumb::decode(&bytes) {
                drop(bytes);
                let oriented = exif::apply_orientation(dyn_img, ex.orientation);
                let detected = match face::detect_faces(root, &oriented) {
                    Ok(v) => v,
                    Err(_) => {
                        done += 1;
                        continue;
                    }
                };
                failures -= 1;
                found_faces += detected.len();
                if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
                    return Ok(format!("人脸扫描已取消（已扫描 {done}/{total}）"));
                }
                db.save_if_current(source_id, &stamp, || {
                    db.record_detected_faces(source_id, id, &detected)
                })?;
            }
        }
        done += 1;
        if done % 3 == 0 || done == total {
            update_prog(
                job_id,
                active_job_id,
                prog_arc,
                pipe,
                if auto { "idle_faces" } else { "faces" },
                done,
                total,
                format!("正在扫描人脸 ({done}/{total}) · 检出 {found_faces} 张人脸"),
            );
        }
    }
    drop(sessions);
    if auto && !idle() && done == 0 {
        return Ok(format!(
            "用户已返回，闲时扫描让行，已处理 {done} 张，失败 {failures} 张"
        ));
    }
    let groups = db.regroup_job(
        source_id,
        db.face_threshold(source_id),
        RegroupMode::AfterScan,
        || !wait_if_paused(source_gen, gen_ref, cancel, pause),
        || cancel.load(Ordering::Acquire) || gen_ref.load(Ordering::Acquire) != source_gen,
    )?;
    Ok(format!(
        "人脸识别扫描完成：扫描 {done} 张照片，检出 {found_faces} 处人脸，聚为 {groups} 个自动分组，失败 {failures} 张"
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_ocr_job(
    root: &Path,
    source_id: &str,
    s3_cfg: Option<&dj_time_album::s3::S3EndpointConfig>,
    proxy: Option<&str>,
    source_gen: u64,
    gen_ref: &std::sync::atomic::AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    anyhow::ensure!(
        crate::ai_tools::ocr::available(),
        "未检测到 Windows OCR 语言包，请在 Windows 语言设置中安装中英文识别能力"
    );
    let db = AlbumDb::open(root)?;
    let candidates = db.query_photos(source_id, &PhotoFilter::default())?;
    let todo: Vec<_> = candidates
        .into_iter()
        .filter(|c| c.media_type == "image" && c.ocr_text.is_empty())
        .collect();
    let total = todo.len();
    let mut done = 0usize;
    let mut matched = 0usize;
    for item in todo {
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            return Ok(format!("照片 OCR 识别已中止（已完成 {done}/{total}）"));
        }
        let stamp = db.visual_stamp(source_id, item.id)?;
        if let Ok((bytes, _)) = load_photo_bytes(&db, s3_cfg, proxy, source_id, &item.rel_key) {
            if let Ok(text) = crate::ai_tools::ocr::recognize_bytes(&bytes, None) {
                if !text.trim().is_empty() {
                    matched += 1;
                }
                db.save_if_current(source_id, &stamp, || {
                    db.set_photo_ocr(
                        item.id,
                        if text.trim().is_empty() {
                            " "
                        } else {
                            text.trim()
                        },
                    )
                })?;
            }
        }
        done += 1;
        if done % 3 == 0 || done == total {
            update_prog(
                job_id,
                active_job_id,
                prog_arc,
                pipe,
                "ocr",
                done,
                total,
                format!("正在提取图片文字 ({done}/{total}) · 含文字 {matched} 张"),
            );
        }
    }
    Ok(format!(
        "OCR 批量识别完成：处理 {done} 张图片，识别到文字 {matched} 张"
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_video_job(
    root: &Path,
    sid: &str,
    video_id: i64,
    ff: &Path,
    source_gen: u64,
    gen_ref: &std::sync::atomic::AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    job_id: u64,
    active_job_id: &Arc<AtomicU64>,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    ensure!(ff.is_file(), "找不到 FFmpeg，请在应用设置中检查组件");
    let db = AlbumDb::open(root)?;
    let (file_path, title, _) = db.video_info(sid, video_id)?;
    anyhow::ensure!(
        Path::new(&file_path).is_file(),
        "本地视频文件不存在：{file_path}"
    );

    let frame_dir = root
        .join("time-album")
        .join("vframes")
        .join(video_id.to_string());
    std::fs::create_dir_all(&frame_dir)?;

    // Stage each extraction independently. A shorter replacement must not
    // inherit JPEGs from a previous run or an interrupted FFmpeg process.
    let staging = tempfile::tempdir_in(&frame_dir)?;
    update_prog(
        job_id,
        active_job_id,
        prog_arc,
        pipe,
        "video",
        0,
        1,
        format!("正在用 FFmpeg 按每 2 秒抽帧：「{title}」"),
    );

    let pattern = staging.path().join("f_%09d.jpg");
    let mut child = Command::new(ff)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            &file_path,
            "-vf",
            "setpts=PTS-STARTPTS,fps=0.5:start_time=0:round=up,scale=360:360:force_original_aspect_ratio=decrease",
            "-q:v",
            "6",
        ])
        .arg(&pattern)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    loop {
        if cancel.load(Ordering::Acquire) || gen_ref.load(Ordering::Acquire) != source_gen {
            let _ = child.kill();
            let _ = child.wait();
            return Ok("已取消抽取视频关键帧".into());
        }
        if let Some(status) = child.try_wait()? {
            ensure!(status.success(), "FFmpeg 抽取视频帧失败");
            break;
        }
        thread::sleep(Duration::from_millis(80));
    }

    let mut files: Vec<PathBuf> = std::fs::read_dir(staging.path())?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
        .collect();
    files.sort();
    let total = files.len();

    ensure!(total > 0, "视频没有可用画面，请检查文件或重新抽取");
    if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
        return Ok("已取消抽取视频关键帧".into());
    }
    db.clear_video_frames(video_id)?;
    db.set_video_status(video_id, "partial", Some(total), Some(0), None)?;
    let mut done = 0usize;
    let ocr_ok = crate::ai_tools::ocr::available();
    for (idx, fp) in files.iter().enumerate() {
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            return Ok(format!("视频索引已暂停/取消（完成 {done}/{total} 帧）"));
        }
        let bytes = std::fs::read(fp)?;
        let dyn_img = ImageReader::new(Cursor::new(&bytes))
            .with_guessed_format()?
            .decode()?;
        let visual = fingerprint::compute(&dyn_img, &fp.to_string_lossy(), false);
        let caption = format!(
            "{} · {}",
            visual.dominant_color,
            visual.smart_tags.join(" ")
        );
        let ocr_text = if ocr_ok {
            crate::ai_tools::ocr::recognize_bytes(&bytes, None).unwrap_or_default()
        } else {
            String::new()
        };
        let ts = (idx as f64) * 2.0;
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            return Ok("已取消视频索引".into());
        }
        let name = format!("f_{:05}.jpg", idx + 1);
        std::fs::rename(fp, frame_dir.join(&name))?;
        let rel = format!("vframes/{video_id}/{name}");
        db.insert_video_frame(
            video_id,
            ts,
            &rel,
            &visual.color_sig,
            visual.dhash,
            &caption,
            ocr_text.trim(),
        )?;
        done += 1;
        if done % 4 == 0 || done == total {
            db.set_video_status(video_id, "partial", None, Some(done), None)?;
            update_prog(
                job_id,
                active_job_id,
                prog_arc,
                pipe,
                "video",
                done,
                total,
                format!("正在索引视频帧 ({done}/{total})"),
            );
        }
    }
    let est_duration = (total as f64) * 2.0;
    db.set_video_status(
        video_id,
        "indexed",
        Some(total),
        Some(total),
        Some(est_duration),
    )?;
    Ok(format!("视频「{title}」索引完成，共生成 {total} 个关键帧"))
}

pub(super) fn idle() -> bool {
    use windows_sys::Win32::{
        System::SystemInformation::GetTickCount,
        UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
    };
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // The OS only writes to the initialized stack buffer during this call.
    unsafe {
        GetLastInputInfo(&mut info) != 0 && GetTickCount().wrapping_sub(info.dwTime) >= 60_000
    }
}
