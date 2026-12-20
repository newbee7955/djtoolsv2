//! One recording per controller. The UI never receives raw audio, pixels or executable paths.
use crate::session::{local_file, pinned_local};
use anyhow::{bail, ensure, Context, Result};
use dj_studio::recorder::{Op, Settings, Stage, View};
use std::{
    fs::{self, File},
    io::Write,
    os::windows::{fs::OpenOptionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};
mod audio;
mod encode;
mod overlay;
#[cfg(test)]
mod tests;
use overlay::Area;

#[derive(Default)]
struct State {
    view: View,
    stop: bool,
    cancel: bool,
    result: Option<(PathBuf, SystemTime)>,
}
type Shared = Arc<Mutex<State>>;

pub(crate) struct Service {
    root: PathBuf,
    state: Shared,
    screens: Vec<Area>,
    job: Option<JoinHandle<()>>,
}
impl Drop for Service {
    fn drop(&mut self) {
        if let Some(t) = self.job.take() {
            self.state.lock().unwrap_or_else(|e| e.into_inner()).cancel = true;
            let _ = t.join();
        }
    }
}

impl Service {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        Ok(Self {
            root: root.into(),
            state: Default::default(),
            screens: vec![],
            job: None,
        })
    }
    pub(crate) fn handle(&mut self, op: Op) -> Result<View> {
        if self.job.as_ref().is_some_and(|t| t.is_finished()) {
            if self.job.take().unwrap().join().is_err() {
                let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
                s.view.stage = Stage::Failed;
                s.view.message = "录制进程异常退出，请重新检测".into();
                self.state.clear_poison();
            }
        }
        let mut s = self.state.lock().unwrap();
        match op {
            Op::Refresh if !s.view.stage.busy() => {
                let root = self.root.clone();
                let v = &mut s.view;
                self.screens = overlay::screens();
                v.monitors = self
                    .screens
                    .iter()
                    .enumerate()
                    .map(|(i, r)| format!("显示器 {} · {}×{}", i + 1, r.w, r.h))
                    .collect();
                v.devices.clear();
                v.audio_note.clear();
                match thread::spawn(audio::devices).join() {
                    Ok(Ok(items)) => v.devices = items,
                    _ => {
                        v.audio_note =
                            "无法枚举麦克风，请检查 Windows 音频服务。仍可选择无声录制。".into()
                    }
                }
                v.folder = default_dir(&root)?.display().to_string();
                v.engine.clear();
                match engine(&root) {
                    Ok((_, desc)) => v.engine = desc,
                    Err(e) => {
                        v.message = e.to_string();
                        v.stage = Stage::Failed
                    }
                }
                if self.screens.is_empty() {
                    v.message = "未找到活动显示器，请重新连接后检测".into();
                    v.stage = Stage::Failed
                } else if !v.engine.is_empty() && v.stage == Stage::Failed {
                    v.message.clear();
                    v.stage = Stage::Idle
                }
            }
            Op::Start(opts) => {
                ensure!(!s.view.stage.busy(), "已有录制任务");
                validate(&opts, &s.view)?;
                let target = opts.monitor.map(|i| self.screens[i]);
                let root = self.root.clone();
                let state = self.state.clone();
                let worker = thread::Builder::new()
                    .name("recorder".into())
                    .spawn(move || {
                        let result = record(&root, &opts, target, &state);
                        let mut s = state.lock().unwrap();
                        match result {
                            Ok((path, time, len)) => {
                                s.view.output = path.display().to_string();
                                s.view.bytes = len;
                                s.result = Some((path, time));
                                s.view.stage = Stage::Done;
                                s.view.message = "已保存，可打开成品或定位文件。".into();
                            }
                            Err(_) if s.cancel => {
                                s.view.stage = Stage::Cancelled;
                                s.view.message = "已取消，未保存本次录制。".into()
                            }
                            Err(e) => {
                                s.view.stage = Stage::Failed;
                                s.view.message = format!("{e:#}")
                            }
                        }
                    })?;
                self.job = Some(worker);
                s.result = None;
                s.cancel = false;
                s.stop = false;
                let v = &mut s.view;
                v.elapsed = 0;
                v.system_muted = false;
                v.mic_muted = false;
                v.output.clear();
                v.bytes = 0;
                v.stage = Stage::Preparing;
                v.message = "正在检查媒体组件和输出目录…".into();
            }
            Op::Poll | Op::Refresh => {}
            Op::Mute { system, muted } if s.view.stage == Stage::Recording => {
                if system {
                    s.view.system_muted = muted
                } else {
                    s.view.mic_muted = muted
                }
            }
            Op::Mute { .. } => {}
            Op::Stop => s.stop = true,
            Op::Cancel => s.cancel = true,
            Op::Open | Op::Locate => {
                let (path, time) = s.result.as_ref().context("当前没有已保存的成品")?;
                let pins = pinned_local(path, true)?;
                let meta = pins.last().unwrap().metadata()?;
                ensure!(
                    meta.modified()? == *time && meta.len() == s.view.bytes,
                    "文件已被修改，请在保存目录中核对"
                );
                let mut explorer = Command::new(
                    PathBuf::from(std::env::var_os("SystemRoot").context("无法定位资源管理器")?)
                        .join("explorer.exe"),
                );
                if matches!(op, Op::Locate) {
                    explorer.arg("/select,");
                }
                explorer
                    .arg(path)
                    .spawn()
                    .context("无法打开成品，请检查默认程序")?;
            }
        }
        Ok(s.view.clone())
    }
}
fn validate(o: &Settings, v: &View) -> Result<()> {
    ensure!(
        !v.engine.is_empty() && !v.monitors.is_empty(),
        "请先重新检测录制环境"
    );
    ensure!(
        o.monitor.is_none_or(|i| i < v.monitors.len()),
        "请重新选择显示器"
    );
    ensure!(o.rates().contains(&o.fps), "不支持此帧率");
    ensure!(
        matches!(o.width(), 640 | 960 | 1280 | 1920),
        "不支持此 GIF 宽度"
    );
    ensure!(
        o.seconds
            .is_none_or(|n| n > 0 && n <= if o.gif { 60 } else { 3600 }),
        "时长不在允许范围内"
    );
    ensure!(!o.gif || (!o.mic && !o.system), "GIF 不支持音频");
    ensure!(
        o.device
            .as_ref()
            .is_none_or(|id| o.mic && v.devices.iter().any(|(d, _)| id == d)),
        "麦克风已变化，请重新选择"
    );
    Ok(())
}
fn default_dir(root: &Path) -> Result<PathBuf> {
    Ok(crate::prefs::Service::consumer(root, false, true, false)?
        .downloads_dir()
        .join("录屏"))
}
fn engine(root: &Path) -> Result<(PathBuf, String)> {
    let cfg = dj_profile::media(root)?;
    ensure!(
        !cfg.media_path.is_empty(),
        "请先在应用设置选择并核验 FFmpeg。"
    );
    crate::prefs::Service::consumer(root, false, true, false)?
        .configured_ffmpeg()
        .context("FFmpeg 缺失或已更改，请在应用设置重新核验。")
}
fn stage(state: &Shared, next: Stage, msg: impl Into<String>) -> Result<()> {
    let mut s = state.lock().unwrap();
    ensure!(!s.cancel, "已取消");
    s.view.stage = next;
    s.view.message = msg.into();
    Ok(())
}
fn record(
    root: &Path,
    o: &Settings,
    target: Option<Area>,
    state: &Shared,
) -> Result<(PathBuf, SystemTime, u64)> {
    let exe = PathBuf::from(dj_profile::media(root)?.media_path);
    let _exe_dirs = pinned_local(&exe, true)?;
    let _guard = File::options().read(true).share_mode(1).open(&exe)?;
    ensure!(engine(root)?.0 == exe, "媒体配置已改变，请重新检测");
    let folder = if let Some(raw) = &o.folder {
        let p = local_file(raw)?;
        dj_workspace::external(p, root)?;
        p.to_owned()
    } else {
        let p = default_dir(root)?;
        let parent = p.parent().unwrap();
        if parent == root.join("downloads") && !parent.exists() {
            fs::create_dir(parent)?
        }
        let _pins = pinned_local(&p, false)?;
        if !p.exists() {
            fs::create_dir(&p)?
        }
        p
    };
    let _pins = pinned_local(&folder.join("output"), false)?;
    let temp = tempfile::Builder::new()
        .prefix(".dj-record-")
        .tempdir_in(&folder)
        .context("无法写入，请更换保存目录")?;
    let work = temp.path();
    let _dpi = overlay::Dpi::enter();
    let area = match target {
        Some(rect) => {
            ensure!(
                overlay::screens().contains(&rect),
                "显示器已变化，请重新检测"
            );
            rect
        }
        None => {
            stage(
                state,
                Stage::Selecting,
                "按住鼠标左键框选，松开开始录制。按 Esc 取消。",
            )?;
            overlay::select(root, state)?
        }
    };
    stage(state, Stage::Preparing, "正在准备设备，录制状态见悬浮栏")?;
    let mut bar = overlay::Bar::new(root, area, o, state.clone())?;
    let mut sound = audio::Session::new(o, work)?;
    bar.pump()?;
    stage(
        state,
        Stage::Recording,
        format!("正在录制 {} × {} · 可从悬浮栏停止或取消", area.w, area.h),
    )?;
    bar.redraw();
    let video = work.join("capture.mp4");
    let mut cmd = encode::command(&exe);
    encode::desktop(&mut cmd, o, area);
    encode::video(&mut cmd, o, &video);
    let mut child = encode::Process::start(cmd)?;
    let start = Instant::now();
    sound.start()?;
    let mut quit = None;
    loop {
        bar.pump()?;
        let elapsed = start.elapsed();
        let (stop, sys, mic) = {
            let mut s = state.lock().unwrap();
            ensure!(!s.cancel, "已取消");
            s.view.elapsed = elapsed.as_secs();
            (
                s.stop || o.seconds.is_some_and(|n| elapsed.as_secs() >= n as u64),
                s.view.system_muted,
                s.view.mic_muted,
            )
        };
        if quit.is_none() {
            sound.poll(elapsed, sys, mic)?
        }
        if let Some(status) = child.0.try_wait()? {
            ensure!(
                status.success()
                    && (stop
                        || o.seconds
                            .is_some_and(|n| elapsed.as_millis() + 300 >= n as u128 * 1000)),
                "录制意外结束，请检查磁盘空间、屏幕状态和 FFmpeg 的 gdigrab、libx264 支持。"
            );
            break;
        }
        if stop && quit.is_none() {
            if let Some(mut pipe) = child.0.stdin.take() {
                let _ = pipe.write_all(b"q\n");
            }
            quit = Some(Instant::now());
            stage(state, Stage::Saving, "正在结束录制…")?;
        }
        ensure!(
            quit.is_none_or(|q| q.elapsed() < Duration::from_secs(15)),
            "编码器未能正常停止，请降低帧率后重试"
        );
        thread::sleep(Duration::from_millis(if sound.tracks.is_empty() {
            15
        } else {
            6
        }));
    }
    drop(child);
    drop(bar);
    let tracks = sound.finish()?;
    stage(
        state,
        Stage::Saving,
        if o.gif {
            "正在生成 GIF…"
        } else {
            "正在保存 MP4…"
        },
    )?;
    let final_file = encode::finish(&exe, &video, work, o, &tracks, state)?;
    publish(&final_file, &folder, o.gif, state)
}

fn publish(
    src: &Path,
    folder: &Path,
    gif: bool,
    state: &Shared,
) -> Result<(PathBuf, SystemTime, u64)> {
    let metadata = src.metadata()?;
    ensure!(metadata.len() > 0, "编码器未生成有效文件");
    let ext = if gif { "gif" } else { "mp4" };
    let path = folder.join(format!(
        "录屏-{}-{:08x}.{ext}",
        chrono::Local::now().format("%Y%m%d-%H%M%S"),
        rand::random::<u32>()
    ));
    let s = state.lock().unwrap();
    ensure!(!s.cancel, "已取消");
    let modified = metadata.modified()?;
    // MoveFileW never replaces an existing destination, even in a racing writer.
    use std::os::windows::ffi::OsStrExt;
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    unsafe {
        if windows_sys::Win32::Storage::FileSystem::MoveFileW(
            wide(src).as_ptr(),
            wide(&path).as_ptr(),
        ) == 0
        {
            return Err(std::io::Error::last_os_error()).context("无法发布成品，请检查目录权限");
        }
    }
    Ok((path, modified, metadata.len()))
}
