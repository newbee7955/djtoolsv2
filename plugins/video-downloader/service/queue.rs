use super::http::{open_stream_with_redirects, request_bytes, request_json};
use anyhow::{anyhow, bail, ensure, Context, Result};
use dj_studio::{
    downloader::{DownloadTask, Event, Platform, TaskStatus},
    Server,
};
use dj_video_downloader::{
    bilibili::{self, DEFAULT_UA as BILI_UA, REFERER as BILI_REFERER},
    douyin::{self, DESKTOP_UA, MOBILE_UA},
    sanitize::{next_available_path, sanitize_filename, validate_output_filename},
};
use std::{
    collections::{HashMap, VecDeque},
    fs::{self, File},
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const WORKER_COUNT: usize = 3;

#[derive(Clone)]
pub enum JobSource {
    Douyin {
        aweme_id: String,
        url: String,
    },
    Bilibili {
        bvid: String,
        cid: u64,
        qn: u32,
        direct_urls: Vec<String>,
        audio_urls: Vec<String>,
    },
}

#[derive(Clone)]
pub struct JobSpec {
    pub task_id: String,
    pub platform: Platform,
    pub title: String,
    pub author: String,
    pub quality: String,
    pub filename: String,
    pub download_dir: PathBuf,
    pub proxy: Option<String>,
    pub douyin_cookie: Option<String>,
    pub ffmpeg: Option<PathBuf>,
    pub allow_loopback_http: bool,
    pub source: JobSource,
}

struct TaskSlot {
    task: DownloadTask,
    spec: JobSpec,
    cancel: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

struct Inner {
    slots: HashMap<String, TaskSlot>,
    order: Vec<String>,
    pending: VecDeque<String>,
    pipe: Option<crate::progress::Pipe>,
    shutdown: bool,
}

pub struct Queue {
    shared: Arc<(Mutex<Inner>, Condvar)>,
    workers: Vec<JoinHandle<()>>,
}

impl Queue {
    pub fn new() -> Self {
        let shared = Arc::new((
            Mutex::new(Inner {
                slots: HashMap::new(),
                order: Vec::new(),
                pending: VecDeque::new(),
                pipe: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let mut workers = Vec::with_capacity(WORKER_COUNT);
        for idx in 0..WORKER_COUNT {
            let s = shared.clone();
            if let Ok(handle) = thread::Builder::new()
                .name(format!("dj-dl-worker-{idx}"))
                .spawn(move || worker_loop(s))
            {
                workers.push(handle);
            }
        }
        Self { shared, workers }
    }

    pub fn attach_pipe(&self, pipe: crate::progress::Pipe) {
        let (lock, _) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.pipe = Some(pipe);
        }
    }

    pub fn enqueue(&self, mut spec: JobSpec) -> Result<DownloadTask> {
        validate_output_filename(&spec.filename, &["mp4", "m4s", "flv"])?;
        spec.filename = format!(
            "{}.{}",
            sanitize_filename(
                Path::new(&spec.filename)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("video")
            ),
            Path::new(&spec.filename)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("mp4")
        );
        let task = DownloadTask {
            task_id: spec.task_id.clone(),
            platform: spec.platform,
            title: spec.title.clone(),
            author: spec.author.clone(),
            quality: spec.quality.clone(),
            filename: spec.filename.clone(),
            save_path: String::new(),
            downloaded_bytes: 0,
            total_bytes: 0,
            progress: 0,
            speed: "排队中".into(),
            status: TaskStatus::Pending,
            error: None,
            created_at: dj_catalog::now() as i64,
        };
        let (lock, cv) = &*self.shared;
        let mut g = lock.lock().unwrap();
        let id = spec.task_id.clone();
        g.order.insert(0, id.clone());
        g.pending.push_back(id.clone());
        g.slots.insert(
            id,
            TaskSlot {
                task: task.clone(),
                spec,
                cancel: Arc::new(AtomicBool::new(false)),
                child: Arc::new(Mutex::new(None)),
            },
        );
        emit_event(&g.pipe, Event::TaskUpdate(task.clone()));
        cv.notify_one();
        Ok(task)
    }

    pub fn cancel(&self, task_id: &str) -> Result<()> {
        let (lock, _) = &*self.shared;
        let mut g = lock.lock().unwrap();
        if let Some(slot) = g.slots.get_mut(task_id) {
            slot.cancel.store(true, Ordering::Release);
            if let Ok(mut ch) = slot.child.lock() {
                if let Some(mut c) = ch.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
            }
            if matches!(
                slot.task.status,
                TaskStatus::Pending | TaskStatus::Downloading | TaskStatus::Merging
            ) {
                slot.task.status = TaskStatus::Cancelled;
                slot.task.speed = "已取消".into();
                slot.task.error = Some("用户取消下载".into());
                let updated = slot.task.clone();
                emit_event(&g.pipe, Event::TaskUpdate(updated));
            }
        }
        Ok(())
    }

    pub fn retry(
        &self,
        task_id: &str,
        prefs_dir: PathBuf,
        proxy: Option<String>,
        ffmpeg: Option<PathBuf>,
        douyin_cookie: Option<String>,
    ) -> Result<()> {
        let new_spec = {
            let (lock, _) = &*self.shared;
            let g = lock.lock().unwrap();
            let old = g.slots.get(task_id).context("未找到该下载任务")?;
            ensure!(
                matches!(old.task.status, TaskStatus::Failed | TaskStatus::Cancelled),
                "仅可重试失败或已取消的任务"
            );
            let mut spec = old.spec.clone();
            spec.task_id = format!(
                "task_{}_{:06x}",
                dj_catalog::now(),
                rand::random::<u32>() & 0xff_ffff
            );
            spec.download_dir = prefs_dir;
            spec.proxy = proxy;
            spec.ffmpeg = ffmpeg;
            spec.douyin_cookie = douyin_cookie;
            spec
        };
        self.enqueue(new_spec)?;
        Ok(())
    }

    /// A queued job must not keep a previous account after authorization
    /// changes. Already-running requests own their in-flight copy.
    pub(super) fn forget_authorization(&self) {
        use zeroize::Zeroize;
        if let Ok(mut inner) = self.shared.0.lock() {
            for slot in inner.slots.values_mut() {
                if let Some(mut old) = slot.spec.douyin_cookie.take() {
                    old.zeroize()
                }
            }
        }
    }

    pub fn clear(&self, only_finished: bool) {
        let (lock, _) = &*self.shared;
        let mut g = lock.lock().unwrap();
        let keep: Vec<String> = g
            .order
            .iter()
            .filter(|id| {
                g.slots.get(*id).is_some_and(|s| {
                    if only_finished {
                        s.task.status != TaskStatus::Completed
                    } else {
                        matches!(
                            s.task.status,
                            TaskStatus::Pending | TaskStatus::Downloading | TaskStatus::Merging
                        )
                    }
                })
            })
            .cloned()
            .collect();
        g.slots.retain(|id, _| keep.contains(id));
        g.order = keep;
    }

    pub fn list(&self) -> Vec<DownloadTask> {
        let (lock, _) = &*self.shared;
        let g = lock.lock().unwrap();
        g.order
            .iter()
            .filter_map(|id| g.slots.get(id).map(|s| s.task.clone()))
            .collect()
    }

    pub fn shutdown(&self) {
        let (lock, cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.shutdown = true;
            for slot in g.slots.values() {
                slot.cancel.store(true, Ordering::Release);
                if let Ok(mut ch) = slot.child.lock() {
                    if let Some(mut c) = ch.take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }
                }
            }
            cv.notify_all();
        }
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.shutdown();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

fn emit_event(pipe: &Option<crate::progress::Pipe>, event: Event) {
    if let Some(p) = pipe {
        if let Ok(mut locked) = p.lock() {
            let _ = dj_studio::write(&mut *locked, &Server::DownloaderEvent(Box::new(event)));
        }
    }
}

fn worker_loop(shared: Arc<(Mutex<Inner>, Condvar)>) {
    loop {
        let job = {
            let (lock, cv) = &*shared;
            let mut g = lock.lock().unwrap();
            loop {
                if g.shutdown {
                    return;
                }
                if let Some(id) = g.pending.pop_front() {
                    let info = if let Some(slot) = g.slots.get_mut(&id) {
                        if slot.cancel.load(Ordering::Acquire) {
                            None
                        } else {
                            slot.task.status = TaskStatus::Downloading;
                            slot.task.speed = "准备连接...".into();
                            Some((
                                slot.task.clone(),
                                slot.spec.clone(),
                                slot.cancel.clone(),
                                slot.child.clone(),
                            ))
                        }
                    } else {
                        None
                    };
                    if let Some((t, spec, cancel, child)) = info {
                        emit_event(&g.pipe, Event::TaskUpdate(t));
                        break Some((spec, cancel, child));
                    }
                } else {
                    g = cv.wait(g).unwrap();
                }
            }
        };

        let Some((spec, cancel, child_slot)) = job else {
            continue;
        };
        let task_id = spec.task_id.clone();
        let outcome = execute_job(&shared, &spec, &cancel, &child_slot);
        let (lock, _) = &*shared;
        let mut g = lock.lock().unwrap();
        let pipe = g.pipe.clone();
        if let Some(slot) = g.slots.get_mut(&task_id) {
            match outcome {
                Ok((final_path, final_name, total)) => {
                    slot.task.status = TaskStatus::Completed;
                    slot.task.progress = 100;
                    slot.task.speed = "完成".into();
                    slot.task.save_path = final_path;
                    slot.task.filename = final_name;
                    if total > 0 {
                        slot.task.downloaded_bytes = total;
                        slot.task.total_bytes = total;
                    }
                    slot.task.error = None;
                }
                Err(err) => {
                    if cancel.load(Ordering::Acquire) {
                        slot.task.status = TaskStatus::Cancelled;
                        slot.task.speed = "已取消".into();
                        slot.task.error = Some("用户取消下载".into());
                    } else {
                        slot.task.status = TaskStatus::Failed;
                        slot.task.speed = "失败".into();
                        slot.task.error = Some(err.to_string());
                    }
                }
            }
            emit_event(&pipe, Event::TaskUpdate(slot.task.clone()));
        }
    }
}

fn update_progress(
    shared: &Arc<(Mutex<Inner>, Condvar)>,
    task_id: &str,
    status: TaskStatus,
    progress: u8,
    downloaded: u64,
    total: u64,
    speed: String,
    force: bool,
    last_emit: &mut Instant,
) {
    if !force && last_emit.elapsed() < Duration::from_millis(250) {
        return;
    }
    *last_emit = Instant::now();
    let (lock, _) = &**shared;
    if let Ok(mut g) = lock.lock() {
        let pipe = g.pipe.clone();
        if let Some(slot) = g.slots.get_mut(task_id) {
            if slot.cancel.load(Ordering::Acquire) {
                return;
            }
            slot.task.status = status;
            slot.task.progress = progress;
            slot.task.downloaded_bytes = downloaded;
            slot.task.total_bytes = total;
            slot.task.speed = speed;
            emit_event(&pipe, Event::TaskUpdate(slot.task.clone()));
        }
    }
}

fn format_speed(bytes_per_sec: f64, prefix: &str) -> String {
    let base = if bytes_per_sec > 1024.0 * 1024.0 {
        format!("{:.1} MB/s", bytes_per_sec / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB/s", bytes_per_sec / 1024.0)
    };
    if prefix.is_empty() {
        base
    } else {
        format!("{prefix}: {base}")
    }
}

struct StagingGuard(PathBuf);
impl Drop for StagingGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn execute_job(
    shared: &Arc<(Mutex<Inner>, Condvar)>,
    spec: &JobSpec,
    cancel: &Arc<AtomicBool>,
    child_slot: &Arc<Mutex<Option<Child>>>,
) -> Result<(String, String, u64)> {
    fs::create_dir_all(&spec.download_dir).context("无法创建下载保存目录")?;
    let staging_dir = tempfile::Builder::new()
        .prefix(".doujiao-download-")
        .tempdir_in(&spec.download_dir)
        .context("无法创建下载临时目录")?
        .keep();
    let _cleanup = StagingGuard(staging_dir.clone());

    let mut last_emit = Instant::now() - Duration::from_secs(1);

    let (video_urls, audio_urls, headers): (
        Vec<String>,
        Vec<String>,
        Vec<(&'static str, &'static str)>,
    ) = match &spec.source {
        JobSource::Douyin { aweme_id, url } => {
            let resolved_url = if douyin::is_douyin_page_url(url) && !aweme_id.is_empty() {
                resolve_douyin_stream_url(
                    aweme_id,
                    spec.proxy.as_deref(),
                    spec.douyin_cookie.as_deref(),
                )?
            } else {
                url.clone()
            };
            (
                vec![resolved_url],
                vec![],
                vec![
                    ("User-Agent", DESKTOP_UA),
                    ("Referer", "https://www.douyin.com/"),
                ],
            )
        }
        JobSource::Bilibili {
            bvid,
            cid,
            qn,
            direct_urls,
            audio_urls,
        } => {
            if !direct_urls.is_empty() {
                (
                    direct_urls.clone(),
                    audio_urls.clone(),
                    vec![("User-Agent", BILI_UA), ("Referer", BILI_REFERER)],
                )
            } else {
                let prefer_dash = spec.ffmpeg.is_some();
                let stream =
                    fetch_bili_stream(bvid, *cid, *qn, prefer_dash, spec.proxy.as_deref())?;
                if !stream.audio_urls.is_empty() && spec.ffmpeg.is_none() {
                    bail!(
                        "检测到音视频分离流，但未配置 FFmpeg，请前往「应用设置」配置或检测 FFmpeg"
                    );
                }
                (
                    stream.video_urls,
                    stream.audio_urls,
                    vec![("User-Agent", BILI_UA), ("Referer", BILI_REFERER)],
                )
            }
        }
    };

    ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
    let ext = Path::new(&spec.filename)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("mp4");
    let staged_complete = staging_dir.join(format!("complete.{ext}"));

    if !audio_urls.is_empty() {
        let ffmpeg = spec
            .ffmpeg
            .as_ref()
            .context("检测到音视频分离流，但未配置可用的 FFmpeg")?;
        let video_part = staging_dir.join("video.part");
        let audio_part = staging_dir.join("audio.part");

        download_candidates(
            &video_urls,
            &headers,
            spec,
            &video_part,
            cancel,
            |dl, total, speed, force| {
                let pct = if total > 0 {
                    ((dl * 50) / total).min(49) as u8
                } else {
                    25
                };
                update_progress(
                    shared,
                    &spec.task_id,
                    TaskStatus::Downloading,
                    pct,
                    dl,
                    total,
                    format_speed(speed, "视频流"),
                    force,
                    &mut last_emit,
                );
            },
        )?;

        ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
        download_candidates(
            &audio_urls,
            &headers,
            spec,
            &audio_part,
            cancel,
            |dl, total, speed, force| {
                let pct = if total > 0 {
                    (50 + ((dl * 45) / total)).min(95) as u8
                } else {
                    75
                };
                update_progress(
                    shared,
                    &spec.task_id,
                    TaskStatus::Downloading,
                    pct,
                    dl,
                    total,
                    format_speed(speed, "音频流"),
                    force,
                    &mut last_emit,
                );
            },
        )?;

        ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
        update_progress(
            shared,
            &spec.task_id,
            TaskStatus::Merging,
            98,
            0,
            0,
            "音视频混流中...".into(),
            true,
            &mut last_emit,
        );
        merge_media(
            ffmpeg,
            &video_part,
            &audio_part,
            &staged_complete,
            cancel,
            child_slot,
        )?;
    } else {
        download_candidates(
            &video_urls,
            &headers,
            spec,
            &staged_complete,
            cancel,
            |dl, total, speed, force| {
                let pct = if total > 0 {
                    ((dl * 100) / total).min(99) as u8
                } else {
                    50
                };
                update_progress(
                    shared,
                    &spec.task_id,
                    TaskStatus::Downloading,
                    pct,
                    dl,
                    total,
                    format_speed(speed, ""),
                    force,
                    &mut last_emit,
                );
            },
        )?;
    }

    ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
    let final_size = fs::metadata(&staged_complete)
        .context("读取下载文件长度失败")?
        .len();
    static PUBLISH_LOCK: Mutex<()> = Mutex::new(());
    let _pub_guard = PUBLISH_LOCK.lock().unwrap();
    ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
    let (dest_path, final_name) = next_available_path(&spec.download_dir, &spec.filename)?;
    if let Err(err) = fs::hard_link(&staged_complete, &dest_path) {
        ensure!(
            err.kind() != std::io::ErrorKind::AlreadyExists,
            "目标文件已存在，请重试"
        );
        let mut src = File::open(&staged_complete).context("读取已下载文件失败")?;
        publish_copy(&mut src, &dest_path, final_size, cancel)?;
    }
    Ok((dest_path.display().to_string(), final_name, final_size))
}

pub(super) fn publish_copy(
    src: &mut impl Read,
    dest_path: &Path,
    expected: u64,
    cancel: &AtomicBool,
) -> Result<()> {
    let mut temp = tempfile::Builder::new()
        .prefix(".doujiao-video-")
        .suffix(".part")
        .tempfile_in(dest_path.parent().context("下载目录无效")?)
        .context("创建下载临时文件失败")?;
    let mut copied = 0u64;
    let mut buf = [0; 64 * 1024];
    loop {
        ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
        let n = src.read(&mut buf).context("读取已下载文件失败")?;
        if n == 0 {
            break;
        }
        copied += n as u64;
        ensure!(copied <= expected, "下载文件长度已变化，请重试");
        temp.write_all(&buf[..n]).context("写入下载临时文件失败")?;
    }
    temp.flush().context("写入下载临时文件失败")?;
    ensure!(
        copied == expected && temp.as_file().metadata()?.len() == expected,
        "下载文件复制不完整，请重试"
    );
    temp.as_file().sync_all().context("下载临时文件刷盘失败")?;
    ensure!(!cancel.load(Ordering::Acquire), "已取消下载");
    temp.persist_noclobber(dest_path)
        .map_err(|err| err.error)
        .context("保存下载文件失败，请检查目标是否已存在或被占用")?;
    Ok(())
}

fn download_candidates(
    urls: &[String],
    headers: &[(&str, &str)],
    spec: &JobSpec,
    dest: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_tick: impl FnMut(u64, u64, f64, bool),
) -> Result<()> {
    let mut last_err = None;
    for url in urls {
        if cancel.load(Ordering::Acquire) {
            bail!("已取消下载");
        }
        match download_one(
            url,
            headers,
            spec.proxy.as_deref(),
            spec.allow_loopback_http,
            dest,
            cancel,
            &mut on_tick,
        ) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = fs::remove_file(dest);
                last_err = Some(e);
            }
        }
    }
    Err(last_err.unwrap_or_else(|| anyhow!("没有可用的下载流地址")))
}

fn download_one(
    url: &str,
    headers: &[(&str, &str)],
    proxy: Option<&str>,
    allow_loopback_http: bool,
    dest: &Path,
    cancel: &Arc<AtomicBool>,
    on_tick: &mut impl FnMut(u64, u64, f64, bool),
) -> Result<()> {
    let (total, mut reader) =
        open_stream_with_redirects(url, headers, proxy, 300, allow_loopback_http)?;
    let mut file = File::create(dest).context("创建下载分片文件失败")?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    let started = Instant::now();
    on_tick(0, total, 0.0, true);
    loop {
        if cancel.load(Ordering::Acquire) {
            bail!("已取消下载");
        }
        let n = reader.read(&mut buf).context("读取下载数据流中断")?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).context("写入本地文件失败")?;
        downloaded += n as u64;
        let secs = started.elapsed().as_secs_f64().max(0.05);
        on_tick(downloaded, total, downloaded as f64 / secs, false);
    }
    file.flush()?;
    on_tick(downloaded, total, 0.0, true);
    Ok(())
}

pub fn merge_media(
    ffmpeg: &Path,
    video_part: &Path,
    audio_part: &Path,
    output_path: &Path,
    cancel: &Arc<AtomicBool>,
    child_slot: &Arc<Mutex<Option<Child>>>,
) -> Result<()> {
    let child = Command::new(ffmpeg)
        .arg("-y")
        .arg("-i")
        .arg(video_part)
        .arg("-i")
        .arg(audio_part)
        .args(["-c:v", "copy", "-c:a", "aac", "-strict", "experimental"])
        .arg(output_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .context("无法启动 FFmpeg 执行音视频混流")?;
    {
        let mut guard = child_slot.lock().unwrap();
        *guard = Some(child);
    }
    loop {
        if cancel.load(Ordering::Acquire) {
            let mut guard = child_slot.lock().unwrap();
            if let Some(mut c) = guard.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            bail!("已取消混流");
        }
        let status = {
            let mut guard = child_slot.lock().unwrap();
            let Some(c) = guard.as_mut() else {
                bail!("混流进程已终止");
            };
            c.try_wait()?
        };
        if let Some(st) = status {
            let mut c = child_slot.lock().unwrap().take().unwrap();
            let mut stderr_text = String::new();
            if let Some(mut err_pipe) = c.stderr.take() {
                let _ = err_pipe.read_to_string(&mut stderr_text);
            }
            if !st.success() || !output_path.is_file() {
                let tail: String = stderr_text
                    .chars()
                    .rev()
                    .take(300)
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                bail!(
                    "FFmpeg 合成失败 (退出码 {}): {tail}",
                    st.code().unwrap_or(-1)
                );
            }
            return Ok(());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn resolve_douyin_stream_url(
    aweme_id: &str,
    proxy: Option<&str>,
    douyin_cookie: Option<&str>,
) -> Result<String> {
    let api_url = format!(
        "https://www.douyin.com/aweme/v1/web/aweme/detail/?aweme_id={aweme_id}&device_platform=webapp&aid=6383&channel=channel_pc_web"
    );
    if let Ok(json) = request_json(
        &api_url,
        &[
            ("User-Agent", DESKTOP_UA),
            ("Referer", "https://www.douyin.com/"),
        ],
        proxy,
        douyin_cookie,
        20,
    ) {
        if let Ok(item) = douyin::parse_video_detail_json(&json) {
            if !douyin::is_douyin_page_url(&item.video_url) {
                return Ok(item.video_url);
            }
        }
    }
    let mobile_url = format!("https://m.douyin.com/share/video/{aweme_id}");
    let resp = request_bytes(
        &mobile_url,
        &[("User-Agent", MOBILE_UA)],
        proxy,
        None,
        20,
        false,
    )?;
    let html = String::from_utf8_lossy(&resp.body);
    let item = douyin::parse_mobile_share_html(&html, aweme_id)?;
    Ok(item.video_url)
}

fn fetch_bili_stream(
    bvid: &str,
    cid: u64,
    qn: u32,
    prefer_dash: bool,
    proxy: Option<&str>,
) -> Result<bilibili::BiliPlayStream> {
    let fnval = if prefer_dash { "16&fourk=1" } else { "0" };
    let url = format!(
        "https://api.bilibili.com/x/player/playurl?bvid={bvid}&cid={cid}&qn={qn}&fnval={fnval}"
    );
    let json = request_json(
        &url,
        &[("User-Agent", BILI_UA), ("Referer", BILI_REFERER)],
        proxy,
        None,
        20,
    )?;
    match bilibili::parse_playurl_json(&json, qn, prefer_dash) {
        Ok(stream) => Ok(stream),
        Err(_) if prefer_dash => {
            let fallback_url = format!(
                "https://api.bilibili.com/x/player/playurl?bvid={bvid}&cid={cid}&qn={qn}&fnval=0"
            );
            let fb_json = request_json(
                &fallback_url,
                &[("User-Agent", BILI_UA), ("Referer", BILI_REFERER)],
                proxy,
                None,
                20,
            )?;
            bilibili::parse_playurl_json(&fb_json, qn, false)
        }
        Err(e) => Err(e),
    }
}
