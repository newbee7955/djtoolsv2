//! Native plugin controller. The signed packet contains this executable,
// the component definitions it builds and any private computation modules.
#![windows_subsystem = "windows"]
#![allow(unused_imports, dead_code)]
use anyhow::{anyhow, bail, ensure, Context, Result};
use dj_contract::{Reply, Request};
use dj_surface::{btn, Button, Editor, Entry, Event, Field, Message, Screen, API};
use ed25519_dalek::VerifyingKey;
use serde::Deserialize;
use std::{
    env, fs,
    io::{Read, Write},
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
#[path = "../../runtime-service/src/links.rs"]
mod bridge;
#[path = "../../runtime-service/src/paths.rs"]
mod paths;
#[path = "../../runtime-service/src/vault.rs"]
mod vault;
mod studio {
    use super::*;
    include!("../../runtime-service/src/source_guard.rs");
}
#[cfg(feature = "tools")]
#[path = "../../dev-toys/service/mod.rs"]
mod session;
#[cfg(feature = "tools")]
use session::Session;
#[cfg(feature = "tools")]
#[path = "../../runtime-service/src/smoke.rs"]
mod smoke;
use paths::Interrupt;
#[cfg(feature = "tools")]
#[path = "../../dev-toys/ui/surface.rs"]
mod screen;
#[cfg(not(feature = "tools"))]
#[path = "../../file-workspace/ui/surface.rs"]
mod screen;
use screen::{Model, ID};
mod instance;
use dj_profile::paths;
enum Input {
    Idle(usize),
    Action(Event),
    Focus,
    Quit,
    Gone,
}
struct Renderer(Child);
impl Drop for Renderer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn show(root: &Path, dir: &Path, key: VerifyingKey, profile: &str, probe: bool) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let _lock = if probe {
        None
    } else {
        let Some(guard) = instance::acquire(profile, tx.clone())? else {
            return Ok(());
        };
        Some(guard)
    };
    let kill = Interrupt::default();
    let runtime = PathBuf::from(env::var_os("DOUJIAO_UI").context("请从支持共享运行时的豆角启动")?);
    ensure!(
        runtime.is_absolute() && runtime.file_name() == Some(std::ffi::OsStr::new("dj-ui.exe")),
        "运行时路径无效"
    );
    let began = std::time::Instant::now();
    let mut ui = Renderer(
        Command::new(&runtime)
            .current_dir(runtime.parent().unwrap())
            .arg("--surface-v1")
            .env("DOUJIAO_WINDOW_PROBE", if probe { "1" } else { "0" })
            .env_remove("DOUJIAO_UI")
            .env_remove("DOUJIAO_HOST")
            .env_remove("DOUJIAO_ID")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("无法打开共享窗口")?,
    );
    dj_native::timing::current("renderer_spawn", began);
    let mut out = ui.0.stdout.take().unwrap();
    let mut input = ui.0.stdin.take().unwrap();
    let interrupt = kill.clone();
    thread::spawn(move || {
        while let Ok(ev) = dj_surface::read::<Event>(&mut out) {
            if ev.id == "$cancel" {
                if let Some(k) = interrupt.lock().unwrap().take() {
                    k.stop();
                }
                continue;
            }
            if tx.send(Input::Action(ev)).is_err() {
                break;
            }
        }
        if let Some(k) = interrupt.lock().unwrap().take() {
            k.stop();
        }
        let _ = tx.send(Input::Gone);
    });
    let state_start = std::time::Instant::now();
    let mut model = Model::new(root, dir, key, profile, kill)?;
    use dj_studio::Appearance;
    let mut themes = dj_profile::AppearanceWatch::default();
    let appearance = std::cell::Cell::new(themes.poll(root).unwrap_or_default());
    let mut last_theme = std::time::Instant::now();
    let download = paths(root)?
        .downloads
        .filter(|s| {
            Path::new(s).is_dir() && studio::safe_source(&Path::new(s).join("check")).is_ok()
        })
        .unwrap_or_default();
    let mut seq = 1;
    let paint = |model: &mut Model, error: Option<String>, seq| -> Message {
        let mut screen = model.view();
        screen.dark = appearance.get() != Appearance::Light;
        screen.blue = appearance.get() == Appearance::Blue;
        screen.downloads = download.clone();
        if cfg!(feature = "sample") {
            screen.title.push_str("  ·  2.7.1");
        }
        if let Some(e) = error {
            screen.warning = true;
            screen.notice = e
        }
        Message::View {
            api: API,
            seq,
            screen: Box::new(screen),
        }
    };
    dj_surface::write(&mut input, &paint(&mut model, None, seq))?;
    dj_native::timing::current("initial_state", state_start);
    loop {
        if !probe && last_theme.elapsed() >= Duration::from_millis(950) {
            last_theme = std::time::Instant::now();
            if let Some(next) = themes.poll(root) {
                if appearance.replace(next) != next {
                    // Same revision, so legacy renderers ignore this cosmetic patch.
                    let screen = Screen {
                        dark: next != Appearance::Light,
                        blue: next == Appearance::Blue,
                        theme_only: true,
                        ..Default::default()
                    };
                    dj_surface::write(
                        &mut input,
                        &Message::View {
                            api: API,
                            seq,
                            screen: Box::new(screen),
                        },
                    )?;
                }
            }
        }
        let event = if probe {
            rx.recv_timeout(Duration::from_secs(30))
                .context("界面自检超时")?
        } else {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(ev) => ev,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(e) => return Err(e.into()),
            }
        };
        match event {
            Input::Idle(_handle) => {
                if dj_native::hidden_view(_handle, ui.0.id()) {
                    // Same sequence keeps older runtimes from treating the hint as a form update.
                    let _ = dj_surface::write(
                        &mut input,
                        &Message::View {
                            api: API,
                            seq,
                            screen: Box::new(Screen {
                                theme_only: true,
                                idle: true,
                                ..Default::default()
                            }),
                        },
                    );
                    #[cfg(feature = "tools")]
                    {
                        let t = std::time::Instant::now();
                        if model.idle() {
                            dj_native::timing::current("idle_worker_release", t);
                        }
                    }
                }
            }
            Input::Gone => {
                ensure!(!probe, "原生窗口提前退出");
                break;
            }
            Input::Quit => {
                let _ = dj_surface::write(&mut input, &Message::Quit);
                break;
            }
            Input::Focus => {
                dj_surface::write(&mut input, &Message::Focus)?;
            }
            Input::Action(ev) if ev.seq == seq => {
                if ev.id == "$ready" && probe {
                    return Ok(());
                }
                let error = model.handle(ev).err().map(|e| format!("{e:#}"));
                seq += 1;
                dj_surface::write(&mut input, &paint(&mut model, error, seq))?;
            }
            _ => {}
        }
    }
    Ok(())
}
fn run() -> Result<()> {
    let profile = bridge::profile()?;
    let root = dj_native::profile_dir(&profile)?;
    let key = dj_native::public_key()?;
    ensure!(env::var("DOUJIAO_ID").as_deref() == Ok(ID), "插件标识无效");
    let exe = env::current_exe()?;
    let dir = exe.parent().unwrap();
    let args = env::args().skip(1).collect::<Vec<_>>();
    let flag = |s: &str| args.iter().any(|a| a == s);
    if flag("--check") || flag("--check-ui") {
        let tmp = tempfile::tempdir()?;
        if flag("--check-ui") {
            return show(tmp.path(), dir, key, "health", true);
        }
        #[cfg(feature = "tools")]
        smoke::check(dir, key)?;
        return screen::self_test(tmp.path(), dir, key);
    }
    if flag("--rpc") {
        let (name, text) = dj_studio::read::<(String, String)>(&mut std::io::stdin().lock())?;
        let response =
            screen::rpc(&root, dir, key, &profile, name, text).map_err(|e| e.to_string());
        return dj_studio::write(&mut std::io::stdout().lock(), &response);
    }
    if flag("--deactivate") {
        return Ok(());
    }
    ensure!(
        args == ["--profile".to_string(), profile.clone()],
        "未知的窗口参数"
    );
    show(&root, dir, key, &profile, false)
}
fn main() {
    if let Err(e) = run() {
        if env::args().any(|a| a == "--check" || a == "--check-ui" || a == "--rpc") {
            eprintln!("{e:#}")
        } else {
            instance::alert(&format!("{e:#}"))
        }
        std::process::exit(1);
    }
}
