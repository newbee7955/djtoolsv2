//! Cancelable and pausable background jobs for visual indexing, InsightFace face
//! scanning, Windows OCR text extraction, and FFmpeg video frame indexing.
use super::{thumb::load_photo_bytes, Service};
use anyhow::{ensure, Result};
use dj_studio::album::{Event, JobProgress, PhotoFilter};
use dj_time_album::{exif, face, fingerprint, AlbumDb};
use image::ImageReader;
use std::{
    io::Cursor,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

#[derive(Clone)]
pub(crate) enum JobKind {
    Gps,
    IdleFaces,
    Regroup { threshold: f32, repair: bool },
    VisualIndex,
    Selected(Vec<i64>),
    FaceScan { only_missing: bool },
    PhotoOcr,
    VideoIndex { video_id: i64 },
}

impl Service {
    pub fn cancel_job(&mut self) {
        self.job_cancel.store(true, Ordering::Release);
        self.job_pause.store(false, Ordering::Release);
        if let Some(h) = self.job_handle.take() {
            let _ = h.join();
        }
        self.job_cancel.store(false, Ordering::Release);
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
        self.job_cancel.store(false, Ordering::Release);
        self.job_pause.store(false, Ordering::Release);
        let (s3_cfg, proxy) = if matches!(kind, JobKind::Regroup { .. }) {
            (None, None)
        } else {
            (
                AlbumDb::open(&self.root)
                    .ok()
                    .and_then(|d| self.active_s3_for_source(&d, &source_id)),
                prefs.proxy().ok().flatten(),
            )
        };
        let ffmpeg = if matches!(kind, JobKind::VideoIndex { .. }) {
            prefs
                .verified_ffmpeg()
                .map(|(p, _)| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            String::new()
        };

        let root = self.root.clone();
        let gen_ref = self.source_gen.clone();
        let cancel = self.job_cancel.clone();
        let pause = self.job_pause.clone();
        let prog_arc = self.job_progress.clone();
        let pipe = self.pipe.clone();
        let engine = self.engine.clone();
        let results = self.results.clone();

        let label = match kind {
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
            message: "正在准备任务…".into(),
        });

        let handle = thread::spawn(move || {
            let res = match kind {
                JobKind::Regroup { threshold, repair } => (|| -> Result<String> {
                    let db = AlbumDb::open(&root)?;
                    if repair && !db.needs_face_repair(&source_id)? {
                        return Ok("已完成当前来源的人物整理".into());
                    }
                    update_prog(
                        &prog_arc,
                        &pipe,
                        "regroup",
                        0,
                        0,
                        "正在核对重复人脸和已确认的分组…".into(),
                    );
                    let n = db.regroup_faces(&source_id, threshold, true, || {
                        !wait_if_paused(source_gen, &gen_ref, &cancel, &pause)
                    })?;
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
                                db.update_photo_gps(id, lat, lng, &place)?;
                                filled += 1;
                            }
                        }
                        if i % 5 == 0 || i + 1 == total {
                            update_prog(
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
                    &prog_arc,
                    &pipe,
                ),
                JobKind::VideoIndex { video_id } => run_video_job(
                    &root, video_id, &ffmpeg, source_gen, &gen_ref, &cancel, &pause, &prog_arc,
                    &pipe,
                ),
            };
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

fn update_prog(
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
    kind: &str,
    processed: usize,
    total: usize,
    message: String,
) {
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
                db.record_detected_faces(source_id, id, &detected)?;
            }
        }
        done += 1;
        if done % 3 == 0 || done == total {
            update_prog(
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
    let groups = db.regroup_faces(source_id, db.face_threshold(source_id), false, || {
        !wait_if_paused(source_gen, gen_ref, cancel, pause)
    })?;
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
        if let Ok((bytes, _)) = load_photo_bytes(&db, s3_cfg, proxy, source_id, &item.rel_key) {
            if let Ok(text) = crate::ai_tools::ocr::recognize_bytes(&bytes, None) {
                if !text.trim().is_empty() {
                    matched += 1;
                }
                let _ = db.set_photo_ocr(
                    item.id,
                    if text.trim().is_empty() {
                        " "
                    } else {
                        text.trim()
                    },
                );
            }
        }
        done += 1;
        if done % 3 == 0 || done == total {
            update_prog(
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
    video_id: i64,
    ffmpeg_path: &str,
    source_gen: u64,
    gen_ref: &std::sync::atomic::AtomicU64,
    cancel: &AtomicBool,
    pause: &AtomicBool,
    prog_arc: &Arc<Mutex<Option<JobProgress>>>,
    pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>,
) -> Result<String> {
    let ff = PathBuf::from(ffmpeg_path.trim());
    anyhow::ensure!(
        !ffmpeg_path.trim().is_empty() && ff.is_file(),
        "请先在「设置 -> FFmpeg 组件」配置 ffmpeg.exe 后再提取视频关键帧"
    );
    let db = AlbumDb::open(root)?;
    let (file_path, title, _) = db.video_info(video_id)?;
    anyhow::ensure!(
        Path::new(&file_path).is_file(),
        "本地视频文件不存在：{file_path}"
    );

    let frame_dir = root
        .join("time-album")
        .join("vframes")
        .join(video_id.to_string());
    std::fs::create_dir_all(&frame_dir)?;

    db.set_video_status(video_id, "indexing", None, None, None)?;
    update_prog(
        prog_arc,
        pipe,
        "video",
        0,
        1,
        format!("正在用 FFmpeg 按每 2 秒抽帧：「{title}」"),
    );

    let pattern = frame_dir.join("f_%05d.jpg");
    let status = Command::new(&ff)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-i",
            &file_path,
            "-vf",
            "fps=0.5,scale=360:-2",
            "-q:v",
            "6",
        ])
        .arg(&pattern)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .status()?;
    anyhow::ensure!(status.success(), "FFmpeg 抽取视频帧失败");

    let mut files: Vec<PathBuf> = std::fs::read_dir(&frame_dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
        .collect();
    files.sort();
    let total = files.len();

    db.clear_video_frames(video_id)?;
    let mut done = 0usize;
    let ocr_ok = crate::ai_tools::ocr::available();
    for (idx, fp) in files.iter().enumerate() {
        if !wait_if_paused(source_gen, gen_ref, cancel, pause) {
            db.set_video_status(video_id, "paused", None, Some(done), None)?;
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
        let rel = format!(
            "vframes/{video_id}/{}",
            fp.file_name().and_then(|s| s.to_str()).unwrap_or("f.jpg")
        );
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
            update_prog(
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
