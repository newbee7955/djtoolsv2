use super::stream::StreamServer;
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_smb2::{SmbClient, SmbConfig};
use dj_studio::{
    samba::{Event, ThumbRequestItem},
    Server,
};
use image::{codecs::jpeg::JpegEncoder, ImageReader};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    fs,
    io::{Cursor, Read},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Condvar, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

const MAX_IMAGE_DECODE_BYTES: u64 = 24 * 1024 * 1024;
const WORKER_COUNT: usize = 2;

struct ThumbJob {
    cancelled: Arc<AtomicBool>,
    profile_id: String,
    cfg: SmbConfig,
    dir_gen: u64,
    item: ThumbRequestItem,
    ffmpeg: Option<PathBuf>,
}

struct QueueState {
    jobs: VecDeque<ThumbJob>,
    pipe: Option<crate::progress::Pipe>,
    shutdown: bool,
}

pub struct ThumbPool {
    cancelled: Arc<AtomicBool>,
    current_gen: Arc<AtomicU64>,
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    workers: Vec<JoinHandle<()>>,
}

impl ThumbPool {
    pub fn new(root: &Path, stream: Arc<StreamServer>) -> Self {
        let current_gen = Arc::new(AtomicU64::new(0));
        let shared = Arc::new((
            Mutex::new(QueueState {
                jobs: VecDeque::new(),
                pipe: None,
                shutdown: false,
            }),
            Condvar::new(),
        ));
        let mut workers = Vec::with_capacity(WORKER_COUNT);
        for idx in 0..WORKER_COUNT {
            let s = shared.clone();
            let g = current_gen.clone();
            let r = root.to_path_buf();
            let st = stream.clone();
            if let Ok(h) = thread::Builder::new()
                .name(format!("dj-smb-thumb-{idx}"))
                .spawn(move || thumb_worker(r, g, s, st))
            {
                workers.push(h);
            }
        }
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            current_gen,
            shared,
            workers,
        }
    }

    pub fn attach_pipe(&self, pipe: crate::progress::Pipe) {
        if let Ok(mut g) = self.shared.0.lock() {
            g.pipe = Some(pipe);
        }
    }

    pub fn cancel_below(&self, new_gen: u64) {
        self.current_gen.fetch_max(new_gen, Ordering::AcqRel);
        if let Ok(mut g) = self.shared.0.lock() {
            g.jobs.retain(|j| j.dir_gen >= new_gen);
        }
    }

    pub fn cancel_viewport(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        self.cancelled = Arc::new(AtomicBool::new(false));
        if let Ok(mut state) = self.shared.0.lock() {
            state.jobs.clear();
        }
    }

    pub fn enqueue(
        &self,
        profile_id: String,
        cfg: SmbConfig,
        dir_gen: u64,
        items: Vec<ThumbRequestItem>,
        ffmpeg: Option<PathBuf>,
    ) {
        if dir_gen != self.current_gen.load(Ordering::Acquire) {
            return;
        }
        let (lock, cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.jobs.retain(|j| j.dir_gen >= dir_gen);
            let slots = 12usize.saturating_sub(g.jobs.len());
            for item in items.into_iter().take(slots) {
                g.jobs.push_back(ThumbJob {
                    cancelled: self.cancelled.clone(),
                    profile_id: profile_id.clone(),
                    cfg: cfg.clone(),
                    dir_gen,
                    item,
                    ffmpeg: ffmpeg.clone(),
                });
            }
            cv.notify_all();
        }
    }

    pub fn shutdown(&self) {
        self.current_gen.store(u64::MAX, Ordering::Release);
        let (lock, cv) = &*self.shared;
        if let Ok(mut g) = lock.lock() {
            g.shutdown = true;
            g.jobs.clear();
            cv.notify_all();
        }
    }
}

impl Drop for ThumbPool {
    fn drop(&mut self) {
        self.shutdown();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

fn cache_file(
    root: &Path,
    cfg: &SmbConfig,
    profile_id: &str,
    path: &str,
    size: u64,
    mtime_ms: i64,
) -> PathBuf {
    // Keep picture caches, refresh video thumbnails that may include codec padding.
    let version = if video(&path.rsplit('.').next().unwrap_or("").to_ascii_lowercase()) {
        "v3"
    } else {
        "v2"
    };
    let key = format!(
        "{version}\0{}\0{}\0{}\0{}\0{}\0{}\0{profile_id}\0{path}\0{size}\0{mtime_ms}",
        cfg.host, cfg.port, cfg.share, cfg.base_path, cfg.username, cfg.domain
    );
    let digest = hex::encode(Sha256::digest(key.as_bytes()));
    root.join("samba-thumbs").join(format!("{digest}.jpg"))
}

fn thumb_worker(
    root: PathBuf,
    current_gen: Arc<AtomicU64>,
    shared: Arc<(Mutex<QueueState>, Condvar)>,
    stream: Arc<StreamServer>,
) {
    loop {
        let job = {
            let (lock, cv) = &*shared;
            let mut g = lock.lock().unwrap();
            loop {
                if g.shutdown {
                    return;
                }
                if let Some(j) = g.jobs.pop_front() {
                    if j.dir_gen < current_gen.load(Ordering::Acquire) {
                        continue;
                    }
                    break j;
                }
                g = cv.wait(g).unwrap();
            }
        };

        if job.cancelled.load(Ordering::Acquire)
            || job.dir_gen < current_gen.load(Ordering::Acquire)
        {
            continue;
        }
        // A failed job also releases one visible request slot in the UI.
        let jpeg_bytes = generate_thumbnail(&root, &job, &current_gen, &stream).unwrap_or_default();
        if job.cancelled.load(Ordering::Acquire)
            || job.dir_gen < current_gen.load(Ordering::Acquire)
        {
            continue;
        }
        let pipe = shared.0.lock().ok().and_then(|g| g.pipe.clone());
        if let Some(p) = pipe {
            if let Ok(mut locked) = p.lock() {
                let _ = dj_studio::write(
                    &mut *locked,
                    &Server::SambaEvent(Box::new(Event::Thumbnail {
                        dir_gen: job.dir_gen,
                        profile_id: job.profile_id,
                        path: job.item.path,
                        missing_ffmpeg: jpeg_bytes.is_empty()
                            && video(&job.item.ext)
                            && job.ffmpeg.is_none(),
                        jpeg_b64: STANDARD.encode(jpeg_bytes),
                    })),
                );
            }
        }
    }
}

pub fn image_ext(ext: &str) -> bool {
    matches!(ext, "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif")
}

pub fn video(ext: &str) -> bool {
    matches!(
        ext,
        "mp4"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "flv"
            | "wmv"
            | "m4v"
            | "3gp"
            | "ts"
            | "m2ts"
            | "mpg"
            | "mpeg"
    )
}

pub fn generate_thumbnail_sync(
    root: &Path,
    profile_id: &str,
    cfg: &SmbConfig,
    item: &ThumbRequestItem,
    ffmpeg: Option<&Path>,
    stream: &StreamServer,
    cancelled: impl Fn() -> bool + Send + Sync + 'static,
) -> Option<Vec<u8>> {
    if cancelled() {
        return None;
    }
    let cache = cache_file(root, cfg, profile_id, &item.path, item.size, item.mtime_ms);
    if let Ok(f) = fs::File::open(&cache) {
        let mut cached = Vec::new();
        if f.take(256 << 10).read_to_end(&mut cached).is_ok()
            && cached.starts_with(&[0xff, 0xd8])
            && cached.ends_with(&[0xff, 0xd9])
            && image::ImageReader::new(Cursor::new(&cached))
                .with_guessed_format()
                .ok()
                .and_then(|r| r.into_dimensions().ok())
                .is_some_and(|(w, h)| w <= 240 && h <= 180)
        {
            return Some(cached);
        }
    }
    let ext = item.ext.to_ascii_lowercase();
    let is_image = image_ext(&ext);
    let bytes = if is_image {
        let mut client = SmbClient::connect(cfg).ok()?;
        let (fid, size) = client.open_read(&item.path).ok()?;
        let decoded = (|| {
            let mut raw = Vec::with_capacity(size.min(65536) as usize);
            while (raw.len() as u64) < size {
                if cancelled() {
                    return None;
                }
                let want = (size - raw.len() as u64).min(65536) as u32;
                let chunk = client.read_at(fid, raw.len() as u64, want).ok()?;
                if chunk.is_empty() || chunk.len() > want as usize {
                    return None;
                }
                raw.extend_from_slice(&chunk);
                if raw.len() == chunk.len() && matches!(ext.as_str(), "jpg" | "jpeg") {
                    if let Some(jpeg) = extract_exif_jpeg_thumb(&raw)
                        .and_then(|embedded| encode_resized_jpeg(&embedded, 240, 180))
                    {
                        return Some(jpeg);
                    }
                }
                if size > MAX_IMAGE_DECODE_BYTES {
                    return None;
                }
                if raw.capacity() < size as usize {
                    raw.try_reserve_exact(size as usize - raw.len()).ok()?;
                }
            }
            encode_resized_jpeg(&raw, 240, 180)
        })();
        let _ = client.close_file(fid);
        decoded?
    } else if video(&ext) {
        if let Some(ff) = ffmpeg {
            stream.with_thumbnail_url(profile_id, &item.path, cfg.clone(), |url| {
                extract_video_frame_jpeg(ff, url, cancelled)
            })?
        } else {
            super::native_thumb::jpeg(cfg, &item.path, cancelled)?
        }
    } else {
        return None;
    };
    write_cache(&cache, &bytes);
    Some(bytes)
}

fn generate_thumbnail(
    root: &Path,
    job: &ThumbJob,
    current_gen: &Arc<AtomicU64>,
    stream: &StreamServer,
) -> Option<Vec<u8>> {
    if job.cancelled.load(Ordering::Acquire) || job.dir_gen < current_gen.load(Ordering::Acquire) {
        return None;
    }
    let stop = job.cancelled.clone();
    let generation = current_gen.clone();
    let dir_gen = job.dir_gen;
    generate_thumbnail_sync(
        root,
        &job.profile_id,
        &job.cfg,
        &job.item,
        job.ffmpeg.as_deref(),
        stream,
        move || stop.load(Ordering::Acquire) || dir_gen != generation.load(Ordering::Acquire),
    )
}

fn write_cache(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Some(dir) = path.parent() {
        if let Ok(mut tmp) = tempfile::NamedTempFile::new_in(dir) {
            if std::io::Write::write_all(&mut tmp, bytes).is_ok() {
                let _ = tmp.persist(path);
            }
        }
    }
}

// Both workers can read SMB ranges concurrently. Only one full-resolution
// image should be resident while reducing it to a preview or a thumbnail.
pub(super) fn decode_scaled(raw: &[u8], max_w: u32, max_h: u32) -> Option<image::DynamicImage> {
    static DECODING: Mutex<()> = Mutex::new(());
    let _permit = DECODING.lock().ok()?;
    let mut reader = ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(96 << 20);
    reader.limits(limits);
    let img = reader.decode().ok()?;
    Some(if img.width() > max_w || img.height() > max_h {
        img.thumbnail(max_w, max_h)
    } else {
        img
    })
}

fn encode_resized_jpeg(raw: &[u8], max_w: u32, max_h: u32) -> Option<Vec<u8>> {
    let resized = decode_scaled(raw, max_w, max_h)?.into_rgb8();
    let mut out = Vec::new();
    let mut enc = JpegEncoder::new_with_quality(&mut out, 80);
    enc.encode(
        resized.as_raw(),
        resized.width(),
        resized.height(),
        image::ExtendedColorType::Rgb8,
    )
    .ok()?;
    Some(out)
}

fn extract_video_frame_jpeg(
    ffmpeg: &Path,
    stream_url: &str,
    cancelled: impl Fn() -> bool,
) -> Option<Vec<u8>> {
    let mut child = Command::new(ffmpeg)
        .env_remove("http_proxy")
        .env_remove("HTTP_PROXY")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-threads",
            "1",
            "-filter_threads",
            "1",
            "-max_alloc",
            "67108864",
            "-max_pixels",
            "16777216",
            "-protocol_whitelist",
            "http,tcp",
            "-format_whitelist",
            "mov,matroska,avi,flv,asf,mpegts,mpeg",
            "-probesize",
            "2097152",
            "-analyzeduration",
            "2000000",
            "-i",
            stream_url,
            "-map",
            "0:v:0",
            "-an",
            "-sn",
            "-threads",
            "1",
        ])
        .args([
            "-vframes",
            "1",
            "-vf",
            "scale=240:180:force_original_aspect_ratio=decrease:force_divisible_by=2",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok()?;

    let out_pipe = child.stdout.take()?;
    let reader_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out_pipe.take(256 << 10).read_to_end(&mut buf);
        buf
    });

    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let bytes = reader_handle.join().unwrap_or_default();
            if status.success() && bytes.starts_with(&[0xFF, 0xD8]) {
                return Some(bytes);
            }
            return None;
        }
        if cancelled() || Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader_handle.join();
            return None;
        }
        thread::sleep(Duration::from_millis(30));
    }
}

/// Pure-Rust JPEG APP1 EXIF IFD1 embedded thumbnail extractor (LE & BE TIFF headers).
pub fn extract_exif_jpeg_thumb(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 16 || data[0] != 0xFF || data[1] != 0xD8 {
        return None;
    }
    let mut pos = 2usize;
    while pos + 4 <= data.len() {
        if data[pos] != 0xFF {
            break;
        }
        let marker = data[pos + 1];
        if marker == 0xDA || marker == 0xD9 {
            break;
        }
        let seg_len = u16::from_be_bytes([data[pos + 2], data[pos + 3]]) as usize;
        if seg_len < 2 || pos + 2 + seg_len > data.len() {
            break;
        }
        if marker == 0xE1 && seg_len >= 16 && &data[pos + 4..pos + 10] == b"Exif\0\0" {
            let tiff = &data[pos + 10..pos + 2 + seg_len];
            if tiff.len() < 8 {
                return None;
            }
            let le = match &tiff[0..2] {
                b"II" => true,
                b"MM" => false,
                _ => return None,
            };
            let u16_at = |o: usize| -> Option<u16> {
                let s = tiff.get(o..o + 2)?;
                Some(if le {
                    u16::from_le_bytes([s[0], s[1]])
                } else {
                    u16::from_be_bytes([s[0], s[1]])
                })
            };
            let u32_at = |o: usize| -> Option<u32> {
                let s = tiff.get(o..o + 4)?;
                Some(if le {
                    u32::from_le_bytes([s[0], s[1], s[2], s[3]])
                } else {
                    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
                })
            };
            if u16_at(2)? != 42 {
                return None;
            }
            let ifd0 = u32_at(4)? as usize;
            let ifd0_count = u16_at(ifd0)? as usize;
            let ifd1 = u32_at(ifd0 + 2 + ifd0_count * 12)? as usize;
            if ifd1 == 0 || ifd1 + 2 > tiff.len() {
                return None;
            }
            let ifd1_count = u16_at(ifd1)? as usize;
            let mut thumb_off = None;
            let mut thumb_len = None;
            for i in 0..ifd1_count {
                let ent = ifd1 + 2 + i * 12;
                if ent + 12 > tiff.len() {
                    break;
                }
                let tag = u16_at(ent)?;
                let val = u32_at(ent + 8)? as usize;
                match tag {
                    0x0201 => thumb_off = Some(val),
                    0x0202 => thumb_len = Some(val),
                    _ => {}
                }
            }
            if let (Some(off), Some(len)) = (thumb_off, thumb_len) {
                if len >= 16 && off + len <= tiff.len() {
                    let slice = &tiff[off..off + len];
                    if slice.starts_with(&[0xFF, 0xD8]) {
                        return Some(slice.to_vec());
                    }
                }
            }
            return None;
        }
        pos += 2 + seg_len;
    }
    None
}
