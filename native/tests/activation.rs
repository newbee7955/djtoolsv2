//! Exercise the hidden production launchpad and its background actors only in
//! a randomly named test profile. No user's window, data or shortcut is used.
use anyhow::{ensure, Context, Result};
use dj_native::Store;
use std::{
    env,
    os::windows::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    ptr::null,
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND, System::Threading::CREATE_NO_WINDOW, UI::WindowsAndMessaging::*,
};
fn handle(name: &str) -> HWND {
    let key: Vec<_> = name.encode_utf16().chain([0]).collect();
    unsafe { FindWindowW(key.as_ptr(), null()) }
}
fn wait(mut check: impl FnMut() -> bool, text: &str) -> Result<()> {
    let end = Instant::now() + Duration::from_secs(35);
    while !check() {
        ensure!(Instant::now() < end, "{text}");
        thread::sleep(Duration::from_millis(120))
    }
    Ok(())
}
struct Running {
    process: Child,
    name: String,
}
impl Running {
    fn quit(&mut self) {
        let win = handle(&self.name);
        if !win.is_null() {
            unsafe {
                PostMessageW(win, WM_COMMAND, 8, 0);
            }
        }
    }
}
impl Drop for Running {
    fn drop(&mut self) {
        if self.process.try_wait().ok() == Some(None) {
            self.quit();
            let _ = wait(
                || self.process.try_wait().is_ok_and(|s| s.is_some()),
                "shutdown",
            );
        }
    }
}
#[test]
#[ignore = "requires the freshly packaged Windows distribution"]
fn one_tray_and_independent_services() -> Result<()> {
    let exe = PathBuf::from(env::var_os("DJ_PORTABLE_FIXTURE").context("DJ_PORTABLE_FIXTURE")?);
    let dir = tempfile::tempdir()?;
    let profile = format!(
        "startup-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)?
            .subsec_nanos()
    );
    let cmd = || {
        let mut c = Command::new(&exe);
        c.env("LOCALAPPDATA", dir.path())
            .env("APPDATA", dir.path().join("Roaming"))
            .args(["--batch", "--profile", &profile])
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        c
    };
    let name = format!("Doujiao2.Manager.{profile}");
    ensure!(handle(&name).is_null());
    let mut app = Running {
        process: cmd().arg("--hidden").spawn()?,
        name,
    };
    let kb = format!("Doujiao2.Native.{profile}.knowledge-base");
    let settings = format!("Doujiao2.Native.{profile}.system-services");
    wait(
        || !handle(&settings).is_null() && !handle(&kb).is_null(),
        "background services did not start",
    )?;
    let manager = handle(&app.name);
    let global = handle(&settings);
    ensure!(handle(&format!("Doujiao2.Native.{profile}.settings")).is_null());
    for id in [
        "settings",
        "system-services",
        "SYSTEM-SERVICES",
        "not-installed",
    ] {
        for op in ["--disable", "--uninstall"] {
            ensure!(!cmd().args([op, id]).status()?.success());
            ensure!(handle(&settings) == global && handle(&app.name) == manager);
        }
    }
    ensure!(!cmd()
        .args(["--stop", "system-services"])
        .status()?
        .success());
    ensure!(!manager.is_null() && unsafe { IsWindowVisible(manager) } == 0);
    wait(
        || unsafe {
            let bar = GetDlgItem(manager, 100);
            !bar.is_null() && !GetDlgItem(bar, 101).is_null()
        },
        "missing launcher or search field",
    )?;
    for name in [
        "dev-toys",
        "markdown-editor",
        "file-workspace",
        "video-downloader",
        "samba-manager",
        "time-album",
        "clipboard-history",
        "lan-transfer",
        "image-editor",
        "drop-shelf",
        "remote-assist",
        "video-analyzer",
        "object-storage",
        "screen-recorder",
    ] {
        ensure!(
            handle(&format!("Doujiao2.Native.{profile}.{name}")).is_null(),
            "unselected worker launched"
        );
    }
    ensure!(cmd().arg("--hidden").status()?.success());
    let root = dir.path().join("Doujiao2/profiles").join(&profile);
    let db = Store::new(root.clone(), dj_native::public_key()?);
    ensure!(db.list()?.len() == 16, "missing installed plugins");
    let check_services = || -> Result<()> {
        let mut client = Command::new(db.entry("settings")?)
            .env("LOCALAPPDATA", dir.path())
            .env("APPDATA", dir.path().join("Roaming"))
            .env("DOUJIAO_ID", "settings")
            .env("DOUJIAO_HOST", &exe)
            .env("DOUJIAO_PROFILE", &profile)
            .arg("--check-services")
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()?;
        if let Err(e) = wait(
            || client.try_wait().is_ok_and(|s| s.is_some()),
            "service request timed out",
        ) {
            let _ = client.kill();
            return Err(e);
        }
        ensure!(client.wait()?.success(), "service handshake failed");
        ensure!(
            handle(&settings) == global
                && handle(&format!("Doujiao2.Native.{profile}.settings")).is_null()
        );
        Ok(())
    };
    check_services()?;
    check_services()?;
    let entry = db.entry("knowledge-base")?;
    let index = std::fs::read(entry.parent().unwrap().join("index.sig"))?;
    use sha2::Digest;
    let cache = root
        .join("worker-cache/knowledge-base")
        .join(hex::encode(sha2::Sha256::digest(index)));
    use std::io::{Read, Write};
    let mut rpc = Command::new(&entry)
        .env("LOCALAPPDATA", dir.path())
        .env("DOUJIAO_ID", "knowledge-base")
        .env("DOUJIAO_HOST", &exe)
        .env("DOUJIAO_PROFILE", &profile)
        .arg("--rpc")
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    let req = serde_json::to_vec(&("config.export", ""))?;
    let mut input = rpc.stdin.take().unwrap();
    input.write_all(&(req.len() as u32).to_le_bytes())?;
    input.write_all(&req)?;
    drop(input);
    let mut out = rpc.stdout.take().unwrap();
    let mut len = [0; 4];
    out.read_exact(&mut len)?;
    let size = u32::from_le_bytes(len) as usize;
    ensure!(size < 1024 * 1024);
    let mut buffer = vec![0; size];
    out.read_exact(&mut buffer)?;
    let reply: Result<String, String> = serde_json::from_slice(&buffer)?;
    ensure!(
        reply.is_ok() && rpc.wait()?.success(),
        "configuration RPC failed"
    );
    ensure!(
        cache.join("panels/knowledge-base").is_dir(),
        "worker catalog not scoped to installed signature"
    );

    ensure!(handle(&app.name) == manager);
    ensure!(cmd()
        .args(["--disable", "knowledge-base"])
        .status()?
        .success());
    wait(
        || handle(&kb).is_null(),
        "knowledge process survived disable",
    )?;
    ensure!(handle(&settings) == global);
    check_services()?;
    let root = dir.path().join("Doujiao2/profiles").join(&profile);
    let db = Store::new(root, dj_native::public_key()?);
    ensure!(db.entry("knowledge-base").is_err());
    ensure!(db.entry("settings").is_ok());
    app.quit();
    wait(
        || app.process.try_wait().is_ok_and(|s| s.is_some()),
        "manager did not exit",
    )?;
    ensure!(handle(&settings).is_null() && handle(&app.name).is_null());
    Ok(())
}
