use super::*;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use windows_sys::Win32::System::JobObjects::*;

pub(super) fn command(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    c.current_dir(exe.parent().unwrap())
        .creation_flags(0x08000000)
        .env_remove("FFREPORT")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .args(["-hide_banner", "-loglevel", "error", "-n"]);
    c
}
pub(super) struct Process(pub std::process::Child, OwnedHandle);
impl Process {
    pub fn start(mut cmd: Command) -> Result<Self> {
        // The worker owns the only job handle. A controller crash also terminates FFmpeg.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            ensure!(!job.is_null(), "无法创建录制任务");
            let guard = OwnedHandle::from_raw_handle(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            ensure!(
                SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32
                ) != 0,
                "无法限制录制任务"
            );
            let process = Self(
                cmd.spawn()
                    .context("无法启动媒体组件，请检查可执行文件和依赖")?,
                guard,
            );
            ensure!(
                AssignProcessToJobObject(job, process.0.as_raw_handle()) != 0,
                "无法管理录制任务，已中止"
            );
            Ok(process)
        }
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
pub(super) fn desktop(c: &mut Command, o: &Settings, r: Area) {
    c.args([
        "-f",
        "gdigrab",
        "-draw_mouse",
        if o.pointer { "1" } else { "0" },
        "-framerate",
    ])
    .arg(o.fps.to_string())
    .arg("-offset_x")
    .arg(r.x.to_string())
    .arg("-offset_y")
    .arg(r.y.to_string())
    .arg("-video_size")
    .arg(format!("{}x{}", r.w, r.h))
    .args(["-i", "desktop"]);
    // Never read an extra row or column outside the consented rectangle.
    if r.w % 2 != 0 || r.h % 2 != 0 {
        c.args(["-vf", "pad=ceil(iw/2)*2:ceil(ih/2)*2"]);
    }
}
pub(super) fn video(c: &mut Command, o: &Settings, file: &Path) {
    if let Some(n) = o.seconds {
        c.arg("-t").arg(n.to_string());
    }
    c.args([
        "-an",
        "-filter_threads",
        "4",
        "-fps_mode",
        "cfr",
        "-c:v",
        "libx264",
        "-pix_fmt",
        "yuv420p",
        "-preset",
        "ultrafast",
        "-tune",
        "zerolatency",
        "-crf",
        "20",
        "-threads",
        "6",
    ])
    .arg(file);
}
pub(super) fn finish(
    exe: &Path,
    video: &Path,
    work: &Path,
    o: &Settings,
    tracks: &[audio::Track],
    state: &Shared,
) -> Result<PathBuf> {
    if !o.gif && tracks.is_empty() {
        return Ok(video.to_owned());
    }
    let mut c = command(exe);
    let progress = work.join("progress.txt");
    c.arg("-progress").arg(&progress);
    c.args(["-nostdin", "-i"]).arg(video);
    let out = work.join(if o.gif { "output.gif" } else { "output.mp4" });
    if o.gif {
        // One palette per frame. No whole-clip buffering on long sessions.
        c.args(["-filter_complex_threads","2","-filter_complex",
            &format!("[0:v]scale=w='min({},iw)':h=-1:flags=bicubic,split[x][y];[x]palettegen=stats_mode=single:max_colors=192[p];[y][p]paletteuse=new=1:dither=bayer:bayer_scale=3[v]",o.width()),
            "-map","[v]","-loop","0"]);
    } else {
        for t in tracks {
            c.args(["-f", t.format, "-ar"])
                .arg(t.rate.to_string())
                .arg("-ac")
                .arg(t.channels.to_string())
                .arg("-i")
                .arg(&t.path);
        }
        let mix = if tracks.len() == 2 {
            "[1:a]aformat=sample_rates=48000:channel_layouts=stereo[a];[2:a]aformat=sample_rates=48000:channel_layouts=stereo[b];[a][b]amix=inputs=2:duration=longest:dropout_transition=0,apad[out]"
        } else {
            "[1:a]aformat=sample_rates=48000:channel_layouts=stereo,apad[out]"
        };
        c.args([
            "-filter_complex",
            mix,
            "-map",
            "0:v:0",
            "-map",
            "[out]",
            "-c:v",
            "copy",
            "-c:a",
            "aac",
            "-b:a",
            "160k",
            "-shortest",
            "-movflags",
            "+faststart",
        ]);
    }
    c.arg(&out);
    let mut p = Process::start(c)?;
    let start = Instant::now();
    let limit = Duration::from_secs(120 + state.lock().unwrap().view.elapsed * 5);
    let mut last_update = Instant::now();
    loop {
        ensure!(!state.lock().unwrap().cancel, "已取消");
        ensure!(start.elapsed() < limit, "媒体处理超时，请尝试缩短录制");
        if last_update.elapsed() >= Duration::from_millis(500) {
            last_update = Instant::now();
            if let Some(seconds) = processed(&progress) {
                let mut s = state.lock().unwrap();
                s.view.message = format!(
                    "正在生成 {}，已处理 {:.1} 秒画面",
                    if o.gif { "GIF" } else { "MP4" },
                    seconds
                );
            }
        }
        if let Some(status) = p.0.try_wait()? {
            ensure!(
                status.success(),
                "保存失败，请检查剩余空间和 FFmpeg 的 GIF、AAC 编码能力"
            );
            return Ok(out);
        }
        thread::sleep(Duration::from_millis(35));
    }
}

fn processed(path: &Path) -> Option<f64> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = File::open(path).ok()?;
    let offset = file.metadata().ok()?.len().saturating_sub(2048);
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut data = String::new();
    file.take(2048).read_to_string(&mut data).ok()?;
    data.lines()
        .rev()
        .find_map(|line| line.strip_prefix("out_time_us=")?.parse::<u64>().ok())
        .map(|us| us as f64 / 1e6)
}
