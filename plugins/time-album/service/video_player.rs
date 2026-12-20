//! In-window FFmpeg + WinMM waveOut local video player for Time Album search hits (`AL-047`).
use anyhow::{bail, ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::{album::Event, Server};
use std::{
    io::Read,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

pub struct Player {
    pipe: Option<crate::progress::Pipe>,
    stop_flag: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    video_id: i64,
    file_path: String,
    duration_secs: f64,
    position_secs: f64,
    playing: bool,
    ffmpeg_path: Option<PathBuf>,
}

impl Player {
    pub fn new() -> Self {
        Self {
            pipe: None,
            stop_flag: Arc::new(AtomicBool::new(false)),
            worker: None,
            video_id: 0,
            file_path: String::new(),
            duration_secs: 0.0,
            position_secs: 0.0,
            playing: false,
            ffmpeg_path: None,
        }
    }

    pub fn attach_pipe(&mut self, pipe: crate::progress::Pipe) {
        self.pipe = Some(pipe);
    }

    pub fn stop(&mut self) {
        self.playing = false;
        self.stop_flag.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            let _ = w.join();
        }
        self.stop_flag = Arc::new(AtomicBool::new(false));
    }

    pub fn open(
        &mut self,
        video_id: i64,
        file_path: String,
        seek_secs: f64,
        duration_secs: f64,
        ffmpeg: Option<&str>,
    ) -> Result<()> {
        ensure!(
            Path::new(&file_path).is_file(),
            "本地视频文件不存在或已移动：{file_path}"
        );
        let ff = ffmpeg
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .filter(|p| p.is_file());
        if ff.is_none() {
            bail!("请先在「设置 -> FFmpeg 组件」配置并校验 ffmpeg.exe 后再播放视频");
        }
        self.stop();
        self.video_id = video_id;
        self.file_path = file_path;
        self.duration_secs = duration_secs.max(0.0);
        self.position_secs = seek_secs.max(0.0);
        self.playing = true;
        self.ffmpeg_path = ff;
        self.start_worker()?;
        Ok(())
    }

    pub fn play_pause(&mut self) -> Result<()> {
        ensure!(
            self.video_id != 0 && !self.file_path.is_empty(),
            "请先选择要播放的视频片段"
        );
        if self.playing {
            self.stop();
            self.playing = false;
            self.emit_preview_frame_paused();
        } else {
            self.playing = true;
            self.start_worker()?;
        }
        Ok(())
    }

    pub fn seek(&mut self, pos_secs: f64) -> Result<()> {
        ensure!(
            self.video_id != 0 && !self.file_path.is_empty(),
            "请先选择要播放的视频片段"
        );
        self.stop();
        self.position_secs = pos_secs.max(0.0);
        self.playing = true;
        self.start_worker()?;
        Ok(())
    }

    fn emit_preview_frame_paused(&self) {
        if let Some(ref pipe) = self.pipe {
            let mut dst = pipe.lock().unwrap();
            let _ = dj_studio::write(
                &mut *dst,
                &Server::AlbumEvent(Box::new(Event::VideoFrameReady {
                    video_id: self.video_id,
                    timestamp_secs: self.position_secs,
                    duration_secs: self.duration_secs,
                    playing: false,
                    b64: String::new(),
                })),
            );
        }
    }

    fn start_worker(&mut self) -> Result<()> {
        let Some(ref ff) = self.ffmpeg_path else {
            bail!("未检测到可用的 FFmpeg 组件");
        };
        let Some(ref pipe) = self.pipe else {
            return Ok(());
        };
        let ff = ff.clone();
        let file = self.file_path.clone();
        let pipe = pipe.clone();
        let stop = self.stop_flag.clone();
        let video_id = self.video_id;
        let start_pos = self.position_secs;
        let dur = self.duration_secs;

        let worker = thread::Builder::new()
            .name("dj-album-vplay".into())
            .spawn(move || {
                run_ffmpeg_stream(&ff, &file, start_pos, dur, video_id, &pipe, &stop);
            })?;
        self.worker = Some(worker);
        Ok(())
    }
}

fn emit(pipe: &crate::progress::Pipe, ev: Event) {
    let mut dst = pipe.lock().unwrap();
    let _ = dj_studio::write(&mut *dst, &Server::AlbumEvent(Box::new(ev)));
}

fn run_ffmpeg_stream(
    ffmpeg: &Path,
    file: &str,
    start_pos: f64,
    duration_secs: f64,
    video_id: i64,
    pipe: &crate::progress::Pipe,
    stop: &Arc<AtomicBool>,
) {
    let ss = format!("{:.2}", start_pos.max(0.0));
    let mut vchild = match Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-re",
            "-ss",
            &ss,
            "-i",
            file,
            "-vf",
            "scale=960:-2",
            "-r",
            "24",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "-q:v",
            "6",
            "-an",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        Ok(c) => c,
        Err(_) => {
            emit(pipe, Event::VideoPlaybackEnded { video_id });
            return;
        }
    };

    let mut achild: Option<Child> = Command::new(ffmpeg)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-ss",
            &ss,
            "-i",
            file,
            "-vn",
            "-ac",
            "2",
            "-ar",
            "44100",
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .ok();

    let audio_stop = stop.clone();
    let audio_thread = achild
        .as_mut()
        .and_then(|c| c.stdout.take())
        .map(|stdout| thread::spawn(move || audio_loop(stdout, audio_stop)));

    if let Some(mut vout) = vchild.stdout.take() {
        let mut buf = Vec::with_capacity(128 * 1024);
        let mut chunk = [0u8; 16384];
        let started = Instant::now();
        let mut last_emit = Instant::now() - Duration::from_millis(100);
        while !stop.load(Ordering::Acquire) {
            match vout.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    buf.extend_from_slice(&chunk[..n]);
                    while let Some(soi) = buf.windows(2).position(|w| w == [0xFF, 0xD8]) {
                        if let Some(rel_eoi) =
                            buf[soi + 2..].windows(2).position(|w| w == [0xFF, 0xD9])
                        {
                            let end = soi + 2 + rel_eoi + 2;
                            let frame = buf[soi..end].to_vec();
                            buf.drain(..end);
                            if last_emit.elapsed() >= Duration::from_millis(40) {
                                last_emit = Instant::now();
                                let pos = start_pos + started.elapsed().as_secs_f64();
                                emit(
                                    pipe,
                                    Event::VideoFrameReady {
                                        video_id,
                                        timestamp_secs: pos,
                                        duration_secs,
                                        playing: true,
                                        b64: STANDARD.encode(frame),
                                    },
                                );
                            }
                        } else {
                            break;
                        }
                    }
                    if buf.len() > 4 * 1024 * 1024 {
                        buf.clear();
                    }
                }
            }
        }
    }

    let _ = vchild.kill();
    let _ = vchild.wait();
    if let Some(mut ac) = achild {
        let _ = ac.kill();
        let _ = ac.wait();
    }
    if let Some(at) = audio_thread {
        let _ = at.join();
    }
    if !stop.load(Ordering::Acquire) {
        emit(pipe, Event::VideoPlaybackEnded { video_id });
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
        w_format_tag: 1,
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
                Ok(0) | Err(_) => break,
                Ok(n) => filled += n,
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
