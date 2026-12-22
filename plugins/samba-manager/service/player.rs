use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_smb2::SmbClient;
use dj_studio::{
    samba::{Event, ImagePreview, TextPreview},
    Server,
};
use image::{
    codecs::{jpeg::JpegEncoder, png::PngEncoder},
    ImageEncoder,
};
use regex::Regex;
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub const MAX_TEXT_BYTES: u64 = 512 * 1024;
pub const MAX_IMAGE_BYTES: u64 = 16 * 1024 * 1024;

pub fn decode_text_bytes(bytes: &[u8]) -> (String, String) {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return (
            String::from_utf8_lossy(rest).into_owned(),
            "UTF-8 BOM".into(),
        );
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (text, _, _) = encoding_rs::UTF_16LE.decode(rest);
        return (text.into_owned(), "UTF-16LE".into());
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (text, _, _) = encoding_rs::UTF_16BE.decode(rest);
        return (text.into_owned(), "UTF-16BE".into());
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => (s.to_string(), "UTF-8".into()),
        Err(e) if e.error_len().is_none() && e.valid_up_to() > 0 => {
            let valid = &bytes[..e.valid_up_to()];
            (String::from_utf8_lossy(valid).into_owned(), "UTF-8".into())
        }
        Err(_) => {
            let (text, _, had_errors) = encoding_rs::GB18030.decode(bytes);
            if !had_errors {
                (text.into_owned(), "GBK / GB18030".into())
            } else {
                (
                    String::from_utf8_lossy(bytes).into_owned(),
                    "UTF-8 (含替换符)".into(),
                )
            }
        }
    }
}

pub fn preview_text(client: &mut SmbClient, path: &str) -> Result<TextPreview> {
    let (bytes, total) = client
        .read_range(path, 0, MAX_TEXT_BYTES)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let (content, encoding) = decode_text_bytes(&bytes);
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string();
    Ok(TextPreview {
        name,
        path: path.to_string(),
        content,
        encoding,
        truncated: total > MAX_TEXT_BYTES,
        size: total,
    })
}

pub fn preview_image(
    client: &mut SmbClient,
    path: &str,
    mut progress: impl FnMut(u64, u64) -> bool,
) -> Result<ImagePreview> {
    let (file, total) = client
        .open_read(path)
        .map_err(|e| anyhow::anyhow!("{}", e.user_message()))?;
    let read = (|| -> Result<_> {
        ensure!(
            total <= MAX_IMAGE_BYTES,
            "图片超过 16 MiB，请下载到本地查看"
        );
        ensure!(total > 0, "图片文件为空");
        let mut bytes = Vec::with_capacity(total as usize);
        while (bytes.len() as u64) < total {
            let offset = bytes.len() as u64;
            ensure!(progress(offset, total), "预览已取消");
            let want = (total - offset).min(65536) as u32;
            let chunk = client
                .read_at(file, offset, want)
                .map_err(|e| anyhow::anyhow!("{}", e.user_message()))?;
            ensure!(
                !chunk.is_empty() && chunk.len() <= want as usize,
                "图片读取不完整，请重试"
            );
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    })();
    let _ = client.close_file(file);
    let bytes = read?;
    ensure!(progress(total, total), "预览已取消");
    let img = super::thumb::decode_scaled(&bytes, 1920, 1920)
        .context("无法解码或图片尺寸超出预览限制，请下载到本地查看")?;
    drop(bytes);
    let ext = Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let use_png = matches!(ext.as_str(), "png" | "gif" | "webp");
    let mut encoded = Vec::new();
    let (mime, is_png) = if use_png {
        // 1.9 MP RGBA still fits the 12 MiB studio frame after base64.
        let img = if img.width() * img.height() > 1_900_000 {
            img.thumbnail(1360, 1360)
        } else {
            img
        };
        let rgba = img.into_rgba8();
        PngEncoder::new(&mut encoded)
            .write_image(
                rgba.as_raw(),
                rgba.width(),
                rgba.height(),
                image::ExtendedColorType::Rgba8,
            )
            .context("编码预览图片失败")?;
        ("image/png".to_string(), true)
    } else {
        let rgb = img.into_rgb8();
        JpegEncoder::new_with_quality(&mut encoded, 90)
            .encode(
                rgb.as_raw(),
                rgb.width(),
                rgb.height(),
                image::ExtendedColorType::Rgb8,
            )
            .context("编码预览图片失败")?;
        ("image/jpeg".to_string(), false)
    };
    let name = Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(path)
        .to_string();
    Ok(ImagePreview {
        name,
        path: path.to_string(),
        mime,
        is_png,
        data_b64: STANDARD.encode(encoded),
        size: total,
    })
}

pub fn probe_video_stream(ffmpeg: &Path, stream_url: &str) -> (f64, u32, u32) {
    let mut child = match Command::new(ffmpeg)
        .args(["-hide_banner", "-i", stream_url])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return (0.0, 0, 0),
    };
    let mut stderr = child.stderr.take();
    let reader = thread::spawn(move || {
        let mut s = String::new();
        if let Some(ref mut pipe) = stderr {
            let mut buf = Vec::new();
            let _ = pipe.take(64 * 1024).read_to_end(&mut buf);
            s = String::from_utf8_lossy(&buf).into_owned();
        }
        s
    });
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if child.try_wait().ok().flatten().is_some() {
            break;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        thread::sleep(Duration::from_millis(25));
    }
    let text = reader.join().unwrap_or_default();
    static DUR_RE: OnceLock<Regex> = OnceLock::new();
    static DIM_RE: OnceLock<Regex> = OnceLock::new();
    let dur_re =
        DUR_RE.get_or_init(|| Regex::new(r"Duration:\s*(\d+):(\d+):(\d+(?:\.\d+)?)").unwrap());
    let dim_re = DIM_RE.get_or_init(|| Regex::new(r"Video:.*?\b(\d{2,5})x(\d{2,5})\b").unwrap());
    let duration = dur_re
        .captures(&text)
        .and_then(|c| {
            let h: f64 = c.get(1)?.as_str().parse().ok()?;
            let m: f64 = c.get(2)?.as_str().parse().ok()?;
            let s: f64 = c.get(3)?.as_str().parse().ok()?;
            Some(h * 3600.0 + m * 60.0 + s)
        })
        .unwrap_or(0.0);
    let (w, h) = dim_re
        .captures(&text)
        .and_then(|c| {
            Some((
                c.get(1)?.as_str().parse().ok()?,
                c.get(2)?.as_str().parse().ok()?,
            ))
        })
        .unwrap_or((0, 0));
    (duration, w, h)
}

struct ActiveSession {
    session_id: u64,
    stop: Arc<AtomicBool>,
    video_child: Arc<Mutex<Option<Child>>>,
    audio_child: Arc<Mutex<Option<Child>>>,
    threads: Vec<JoinHandle<()>>,
}

pub struct VideoPlayer {
    next_id: AtomicU64,
    active: Mutex<Option<ActiveSession>>,
    pipe: Arc<Mutex<Option<crate::progress::Pipe>>>,
}

impl VideoPlayer {
    pub fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            active: Mutex::new(None),
            pipe: Arc::new(Mutex::new(None)),
        }
    }

    pub fn attach_pipe(&self, pipe: crate::progress::Pipe) {
        if let Ok(mut g) = self.pipe.lock() {
            *g = Some(pipe);
        }
    }

    pub fn next_session_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    pub fn stop(&self) {
        let taken = self.active.lock().ok().and_then(|mut g| g.take());
        if let Some(mut sess) = taken {
            sess.stop.store(true, Ordering::Release);
            for slot in [&sess.video_child, &sess.audio_child] {
                if let Ok(mut cg) = slot.lock() {
                    if let Some(mut child) = cg.take() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                }
            }
            for t in sess.threads.drain(..) {
                let _ = t.join();
            }
        }
    }

    pub fn play(
        &self,
        ffmpeg: Option<&Path>,
        stream_url: &str,
        position_secs: f64,
        duration_secs: f64,
        session_id: u64,
    ) -> Result<()> {
        let ff = ffmpeg
            .context("未配置 FFmpeg，请先在应用设置配置 FFmpeg 或复制串流地址用外部播放器播放")?;
        self.stop();

        let stop = Arc::new(AtomicBool::new(false));
        let pos_str = format!("{:.3}", position_secs.max(0.0));
        let mut v_child = Command::new(ff)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &pos_str,
                "-re",
                "-i",
                stream_url,
            ])
            .args([
                "-vf",
                "scale='min(720,iw)':'min(1280,ih)':force_original_aspect_ratio=decrease:force_divisible_by=2,fps=15",
                "-f",
                "image2pipe",
                "-vcodec",
                "mjpeg",
                "-q:v",
                "6",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("无法启动 FFmpeg 视频解码流")?;
        let v_stdout = v_child.stdout.take().context("无法读取视频帧流")?;
        let video_child = Arc::new(Mutex::new(Some(v_child)));

        let audio_child = Arc::new(Mutex::new(None));
        let mut threads = Vec::new();

        // Best-effort PCM audio playback via Windows waveOut; gracefully omitted if audio device unavailable.
        if let Ok(mut a_child) = Command::new(ff)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-ss",
                &pos_str,
                "-i",
                stream_url,
            ])
            .args(["-vn", "-f", "s16le", "-ar", "44100", "-ac", "2", "pipe:1"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
        {
            if let Some(a_stdout) = a_child.stdout.take() {
                *audio_child.lock().unwrap() = Some(a_child);
                let stop_a = stop.clone();
                if let Ok(ah) = thread::Builder::new()
                    .name("dj-smb-audio".into())
                    .spawn(move || audio_loop(a_stdout, stop_a))
                {
                    threads.push(ah);
                }
            } else {
                let _ = a_child.kill();
                let _ = a_child.wait();
            }
        }

        let stop_v = stop.clone();
        let pipe = self.pipe.clone();
        let vh = thread::Builder::new()
            .name("dj-smb-video".into())
            .spawn(move || {
                video_frame_loop(
                    v_stdout,
                    stop_v,
                    pipe,
                    session_id,
                    position_secs.max(0.0),
                    duration_secs,
                );
            })?;
        threads.push(vh);

        *self.active.lock().unwrap() = Some(ActiveSession {
            session_id,
            stop,
            video_child,
            audio_child,
            threads,
        });
        Ok(())
    }

    pub fn active_session(&self) -> Option<u64> {
        self.active.lock().ok()?.as_ref().map(|s| s.session_id)
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn emit_player_event(pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>, ev: Event) {
    if let Some(p) = pipe.lock().ok().and_then(|g| g.clone()) {
        if let Ok(mut locked) = p.lock() {
            let _ = dj_studio::write(&mut *locked, &Server::SambaEvent(Box::new(ev)));
        }
    }
}

fn video_frame_loop(
    mut stdout: std::process::ChildStdout,
    stop: Arc<AtomicBool>,
    pipe: Arc<Mutex<Option<crate::progress::Pipe>>>,
    session_id: u64,
    start_pos: f64,
    duration_secs: f64,
) {
    let mut frames = 0u64;
    let mut last_emit = Instant::now() - Duration::from_secs(1);
    let mut acc = Vec::with_capacity(256 * 1024);
    let mut buf = [0u8; 32768];
    let mut error = None;

    while !stop.load(Ordering::Acquire) {
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                acc.extend_from_slice(&buf[..n]);
                if acc.len() > 8 * 1024 * 1024 {
                    acc.clear();
                    continue;
                }
                while let Some(soi) = acc.windows(2).position(|w| w == [0xFF, 0xD8]) {
                    let Some(eoi_rel) = acc[soi + 2..].windows(2).position(|w| w == [0xFF, 0xD9])
                    else {
                        if soi > 0 {
                            acc.drain(..soi);
                        }
                        break;
                    };
                    let end = soi + 2 + eoi_rel + 2;
                    frames += 1;
                    if last_emit.elapsed() >= Duration::from_millis(66) {
                        last_emit = Instant::now();
                        let pos = start_pos + (frames - 1) as f64 / 15.;
                        let pos = if duration_secs > 0. {
                            pos.min(duration_secs)
                        } else {
                            pos
                        };
                        emit_player_event(
                            &pipe,
                            Event::VideoFrame {
                                session_id,
                                position_secs: pos,
                                duration_secs,
                                jpeg_b64: STANDARD.encode(&acc[soi..end]),
                            },
                        );
                    }
                    acc.drain(..end);
                }
            }
            Err(e) => {
                error = Some(format!("解码视频流中断: {e}"));
                break;
            }
        }
    }

    if !stop.load(Ordering::Acquire) {
        if frames == 0 && error.is_none() {
            error = Some("无法解码画面，请检查网络、使用外部播放器或下载到本地。".into());
        }
        emit_player_event(&pipe, Event::VideoEnded { session_id, error });
    }
}

#[repr(C)]
struct WaveFormatEx {
    w_format_tag: u16,
    n_channels: u16,
    n_samples_per_sec: u32,
    n_avg_bytes_per_sec: u32,
    n_block_align: u16,
    w_bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C)]
struct WaveHdr {
    lp_data: *mut u8,
    dw_buffer_length: u32,
    dw_bytes_recorded: u32,
    dw_user: usize,
    dw_flags: u32,
    dw_loops: u32,
    lp_next: *mut WaveHdr,
    reserved: usize,
}

#[link(name = "winmm")]
extern "system" {
    fn waveOutOpen(
        phwo: *mut isize,
        u_device_id: u32,
        pwfx: *const WaveFormatEx,
        dw_callback: usize,
        dw_instance: usize,
        fdw_open: u32,
    ) -> u32;
    fn waveOutPrepareHeader(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutWrite(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutUnprepareHeader(hwo: isize, pwh: *mut WaveHdr, cbwh: u32) -> u32;
    fn waveOutReset(hwo: isize) -> u32;
    fn waveOutClose(hwo: isize) -> u32;
}

const WAVE_MAPPER: u32 = u32::MAX;
const WHDR_DONE: u32 = 0x0000_0001;

fn audio_loop(mut stdout: std::process::ChildStdout, stop: Arc<AtomicBool>) {
    let fmt = WaveFormatEx {
        w_format_tag: 1, // WAVE_FORMAT_PCM
        n_channels: 2,
        n_samples_per_sec: 44100,
        n_avg_bytes_per_sec: 44100 * 4,
        n_block_align: 4,
        w_bits_per_sample: 16,
        cb_size: 0,
    };
    let mut hwo: isize = 0;
    if unsafe { waveOutOpen(&mut hwo, WAVE_MAPPER, &fmt, 0, 0, 0) } != 0 || hwo == 0 {
        return;
    }

    const BUFS: usize = 4;
    const CHUNK: usize = 16384;
    let mut buffers = vec![vec![0u8; CHUNK]; BUFS];
    let mut headers: Vec<WaveHdr> = buffers
        .iter_mut()
        .map(|b| WaveHdr {
            lp_data: b.as_mut_ptr(),
            dw_buffer_length: CHUNK as u32,
            dw_bytes_recorded: 0,
            dw_user: 0,
            dw_flags: WHDR_DONE,
            dw_loops: 0,
            lp_next: std::ptr::null_mut(),
            reserved: 0,
        })
        .collect();
    let mut idx = 0usize;

    while !stop.load(Ordering::Acquire) {
        let hdr = &mut headers[idx];
        while (hdr.dw_flags & WHDR_DONE) == 0 && !stop.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(10));
        }
        if stop.load(Ordering::Acquire) {
            break;
        }
        unsafe {
            let _ = waveOutUnprepareHeader(hwo, hdr, std::mem::size_of::<WaveHdr>() as u32);
        }
        let mut filled = 0usize;
        while filled < CHUNK && !stop.load(Ordering::Acquire) {
            match stdout.read(&mut buffers[idx][filled..]) {
                Ok(0) => break,
                Ok(n) => filled += n,
                Err(_) => break,
            }
        }
        if filled == 0 {
            break;
        }
        hdr.lp_data = buffers[idx].as_mut_ptr();
        hdr.dw_buffer_length = filled as u32;
        hdr.dw_flags = 0;
        unsafe {
            if waveOutPrepareHeader(hwo, hdr, std::mem::size_of::<WaveHdr>() as u32) != 0 {
                break;
            }
            if waveOutWrite(hwo, hdr, std::mem::size_of::<WaveHdr>() as u32) != 0 {
                let _ = waveOutUnprepareHeader(hwo, hdr, std::mem::size_of::<WaveHdr>() as u32);
                break;
            }
        }
        idx = (idx + 1) % BUFS;
    }

    unsafe {
        let _ = waveOutReset(hwo);
        for hdr in &mut headers {
            let _ = waveOutUnprepareHeader(hwo, hdr, std::mem::size_of::<WaveHdr>() as u32);
        }
        let _ = waveOutClose(hwo);
    }
}
