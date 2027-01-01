#![windows_subsystem = "windows"]
#[path = "../center.rs"]
mod center;
#[path = "../distribution.rs"]
mod distribution;
#[path = "../update_ui.rs"]
mod update_ui;
#[path = "../updater.rs"]
mod updater;
use anyhow::{bail, ensure, Context, Result};
use dj_native::{profile_dir, public_key, Action, App, Store, PROFILE};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn find(name: &str) -> HWND {
    unsafe { FindWindowW(wide(name).as_ptr(), std::ptr::null()) }
}
// Use only the versions shipped for known built-ins. Never adopt an
// arbitrary upgrade candidate from the external plugin catalog.
fn bundled(id: &str) -> &'static str {
    match id {
        "knowledge-base" => "2.11.4",
        "remote-assist" => "2.10.5",
        "samba-manager" => "2.11.4",
        "time-album" | "settings" => "2.10.4",
        "video-downloader" => "2.10.2",
        "markdown-editor" | "clipboard-history" | "object-storage" | "file-workspace"
        | "image-editor" | "lan-transfer" | "drop-shelf" | "video-analyzer" | "screen-recorder"
        | "dev-toys" => "2.10.1",
        _ => "",
    }
}

#[test]
fn offline_upgrade_versions_match_signed_package_sources() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugins");
    let mut checked = 0;
    for folder in std::fs::read_dir(root).unwrap() {
        let file = folder.unwrap().path().join("app.json");
        if file.is_file() {
            let app: serde_json::Value =
                serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
            let id = app["id"].as_str().unwrap();
            assert_eq!(bundled(id), app["version"].as_str().unwrap(), "{id}");
            checked += 1;
        }
    }
    assert_eq!(checked, 16);
    assert_eq!(bundled("external"), "");
}

struct Host {
    profile: String,
    store: Store,
    base: PathBuf,
    distribution: dj_native::Distribution,
    ui: dj_native::UiSession,
}
impl Host {
    fn catalog(&self) -> PathBuf {
        self.base.join("plugins")
    }
    fn handle(&self, id: &str) -> HWND {
        find(&format!("Doujiao2.Native.{}.{}", self.profile, id))
    }
    fn runtime(&self, app: &App) -> Result<Option<PathBuf>> {
        match &app.runtime {
            Some(r) => {
                let start = std::time::Instant::now();
                let result = self.ui.resolve(r)?;
                dj_native::timing::record(&self.profile, "runtime", start);
                Ok(Some(result))
            }
            None => Ok(None),
        }
    }
    fn command(&self, id: &str) -> Result<Command> {
        self.prepare(id, |_| Ok(()))
    }
    fn prepare(&self, id: &str, stage: impl Fn(u8) -> Result<()>) -> Result<Command> {
        stage(1)?;
        let start = std::time::Instant::now();
        let image = self.store.entry(id)?;
        dj_native::timing::record(&self.profile, "plugin_check", start);
        let mut c = Command::new(&image);
        stage(2)?;
        let rt = self.runtime(&self.store.list()?.get(id).context("未安装插件")?.current)?;
        c.env_remove("DOUJIAO_UI");
        if let Some(engine) = rt {
            c.env("DOUJIAO_UI", engine);
        }
        c.current_dir(image.parent().unwrap())
            .arg("--profile")
            .arg(&self.profile)
            .env("DOUJIAO_HOST", env::current_exe()?)
            .env(
                "DOUJIAO_HOST_VERSION",
                include_str!("../../../release-version.txt").trim(),
            )
            .env("DOUJIAO_PROFILE", &self.profile)
            .env("DOUJIAO_ID", id)
            .env("DOUJIAO_DOCK", id);
        Ok(c)
    }
    fn launch(&self, id: &str, args: &[String]) -> Result<()> {
        self.launch_tracked(id, args, |_| Ok(()))
    }
    fn launch_tracked(
        &self,
        id: &str,
        args: &[String],
        stage: impl Fn(u8) -> Result<()>,
    ) -> Result<()> {
        let command = &mut self.prepare(id, &stage)?;
        stage(3)?;
        // An existing, verified controller can open or focus its own view.
        // Preserve the normal delivery path for ingest, links and other arguments.
        if args.is_empty() {
            let handle = self.handle(id);
            if !handle.is_null() && center::activate_controller(handle, command.get_program()) {
                return stage(4);
            }
        }
        let start = std::time::Instant::now();
        command.args(args).spawn().context("插件启动失败")?;
        dj_native::timing::record(&self.profile, "controller_spawn", start);
        stage(4)
    }
    fn start_services(&self) -> Result<()> {
        let image = self.base.join("dj-services.exe");
        if !image.exists() && !self.store.list()?.contains_key(dj_native::SETTINGS) {
            return Ok(());
        }
        if self.handle(dj_native::SERVICES).is_null() {
            let _pin = dj_native::release_file(&self.base, "dj-services.exe", &public_key()?)?;
            Command::new(image)
                .current_dir(&self.base)
                .env("DOUJIAO_PROFILE", &self.profile)
                .env("DOUJIAO_HOST", env::current_exe()?)
                .env(
                    "DOUJIAO_HOST_VERSION",
                    include_str!("../../../release-version.txt").trim(),
                )
                .env("DOUJIAO_MANAGER_PID", std::process::id().to_string())
                .spawn()
                .context("公共服务启动失败")?;
        }
        Ok(())
    }
    fn start_background(&self, foreground: &[String]) -> Result<()> {
        let services = self.start_services();
        for s in self.store.list()?.values().filter(|s| {
            s.enabled
                && s.current.background
                && !foreground.contains(&s.current.id)
                && !dj_native::system_plugin(&s.current.id)
        }) {
            if self.handle(&s.current.id).is_null() {
                if let Err(e) = self.launch(&s.current.id, &["--hidden".into()]) {
                    center::alert(&format!("{} 无法启动\n{e:#}", s.current.title))
                }
            }
        }
        services
    }
    fn stop(&self, id: &str) -> Result<()> {
        let w = self.handle(id);
        if w.is_null() {
            return Ok(());
        }
        unsafe { PostMessageW(w, WM_CLOSE, 0, 0) };
        for _ in 0..60 {
            if self.handle(id).is_null() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(45))
        }
        bail!("请先处理插件窗口中未保存的内容并关闭该窗口，然后重试")
    }
    fn install(&self, p: &Path, expected: Option<&App>) -> Result<()> {
        let app = self.store.inspect(p)?;
        ensure!(
            expected.is_none_or(|e| e == &app),
            "安装文件已改变，请重新选择"
        );
        let runtime = self.runtime(&app)?;
        self.store.install_validated(p, Some(&app), |exe| {
            // Reject broken packages while the previous application is still open.
            let mut prepare = Command::new(exe);
            prepare.env_remove("DOUJIAO_UI");
            if let Some(path) = &runtime {
                prepare.env("DOUJIAO_UI", path);
            }
            let mut child = prepare
                .arg(if app.api == 3 {
                    "--check-ui"
                } else {
                    "--check"
                })
                .arg("--profile")
                .arg(&self.profile)
                .env("DOUJIAO_PROFILE", &self.profile)
                .env("DOUJIAO_ID", &app.id)
                .env("DOUJIAO_HOST", env::current_exe()?)
                .env(
                    "DOUJIAO_HOST_VERSION",
                    include_str!("../../../release-version.txt").trim(),
                )
                .current_dir(exe.parent().unwrap())
                .spawn()
                .context("插件预检未能启动")?;
            let deadline = std::time::Instant::now() + Duration::from_secs(45);
            loop {
                if let Some(status) = child.try_wait()? {
                    ensure!(status.success(), "插件自检失败，现有版本未切换");
                    break;
                }
                if std::time::Instant::now() > deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    bail!("插件自检超时，现有版本未切换")
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            self.stop(&app.id)
        })?;
        Ok(())
    }
    fn change(&self, id: &str, a: Action) -> Result<()> {
        self.store.change_validated(id, a, |slot, target| {
            if let Some(app) = target {
                self.runtime(app)?;
            }
            self.stop(id)?;
            if target.is_none() && slot.enabled && slot.current.background {
                if let Ok(mut command) = self.command(id) {
                    ensure!(
                        command.arg("--deactivate").status()?.success(),
                        "插件未能移除系统集成，操作已取消"
                    );
                }
            }
            Ok(())
        })
    }
    fn initialize(&self) -> Result<()> {
        let existing = self.store.list()?;
        let first = !self.store.initialized();
        let marker = profile_dir(&self.profile)?
            .join("native-v1")
            .join("bundles-2.6");
        // A successful import is remembered independently of apps.json so a
        // subsequent uninstall is never undone on the next launch.
        let introduce = first || !marker.exists();
        let media_marker = marker.with_file_name("bundles-2.8");
        let add_media = first || !media_marker.exists();
        let settings = existing.get(dj_native::SETTINGS);
        let enable_settings = || -> Result<()> {
            if settings.is_some_and(|s| !s.enabled) {
                self.store.change(dj_native::SETTINGS, Action::Enable)?;
            }
            Ok(())
        };
        if self.is_online() {
            self.check_seed()?;
            enable_settings()?;
            // A profile created online already made its own choices. Switching
            // to the offline edition must not introduce previously bundled apps.
            if first {
                self.store.init_empty()?;
            }
            if add_media {
                std::fs::write(media_marker, b"2.8.0")?;
            }
            if introduce {
                std::fs::write(marker, b"2.6.0")?;
            }
            return Ok(());
        }
        let upgrade = |s: &dj_native::Slot| {
            let Ok(current) = semver::Version::parse(&s.current.version) else {
                return false;
            };
            current.major == 2
                && current.minor >= 4
                && semver::Version::parse(bundled(&s.current.id))
                    .is_ok_and(|target| current.cmp_precedence(&target).is_lt())
                && s.previous.as_ref().is_none_or(|old| {
                    semver::Version::parse(&old.version)
                        .is_ok_and(|prev| prev.cmp_precedence(&current).is_lt())
                })
        };
        let repair = match settings {
            Some(s) if s.current.version == bundled(dj_native::SETTINGS) => {
                self.store.needs_repair(&s.current)?
            }
            _ => false,
        };
        if !introduce
            && !add_media
            && settings.is_some()
            && !repair
            && !existing.values().any(upgrade)
        {
            return enable_settings();
        }
        let mut packages = self.bundles(first)?;
        if repair {
            ensure!(
                packages
                    .iter()
                    .any(|(a, _)| settings.is_some_and(|s| &s.current == a)),
                "请使用与已安装版本相同的签名包修复应用设置"
            );
        }
        packages.retain(|(a, _)| {
            if first {
                return true;
            }
            match existing.get(&a.id) {
                Some(slot) => {
                    (a.version == bundled(&a.id) && upgrade(slot))
                        || (repair && dj_native::system_plugin(&a.id) && a == &slot.current)
                }
                None => {
                    dj_native::system_plugin(&a.id)
                        || (add_media
                            && a.version == bundled(&a.id)
                            && matches!(
                                a.id.as_str(),
                                "remote-assist"
                                    | "video-analyzer"
                                    | "object-storage"
                                    | "screen-recorder"
                            ))
                        || (introduce
                            && matches!(
                                a.id.as_str(),
                                "clipboard-history"
                                    | "lan-transfer"
                                    | "image-editor"
                                    | "drop-shelf"
                            ))
                }
            }
        });
        for (a, _) in &packages {
            self.runtime(a)?;
        }
        if first && !packages.is_empty() {
            self.store.init_bundled(&packages)?;
        } else {
            for (a, p) in packages {
                self.store.install_checked(&p, Some(&a))?;
            }
        }
        enable_settings()?;
        if add_media && self.store.initialized() {
            std::fs::write(media_marker, b"2.8.0")?;
        }
        if introduce && self.store.initialized() {
            std::fs::write(marker, b"2.6.0")?;
        }
        Ok(())
    }
    fn verify(&self) -> Result<()> {
        if self.is_online() {
            self.check_seed()?;
        }
        if self.store.list()?.contains_key(dj_native::SETTINGS) {
            dj_native::release_file(&self.base, "dj-services.exe", &public_key()?)?;
            dj_native::release_file(&self.base, "dj-core.exe", &public_key()?)?;
        }
        for s in self.store.list()?.values().filter(|s| s.enabled) {
            self.runtime(&s.current)?;
            self.store.entry(&s.current.id)?;
        }
        Ok(())
    }
}
fn split_profile(raw: impl IntoIterator<Item = String>) -> Result<(String, Vec<String>)> {
    let mut profile = None;
    let mut rest = Vec::new();
    let mut iter = raw.into_iter().filter(|a| a != "--batch");
    while let Some(arg) = iter.next() {
        if arg == "--profile" {
            ensure!(profile.is_none(), "重复指定 --profile");
            profile = Some(iter.next().context("缺少配置名")?);
        } else {
            rest.push(arg);
        }
    }
    Ok((profile.unwrap_or_else(|| PROFILE.into()), rest))
}

#[test]
fn split_profile_accepts_flag_before_or_after_subcommand() {
    let to_vec = |xs: &[&str]| xs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    assert_eq!(
        split_profile(to_vec(&[
            "--profile",
            "foo",
            "--apply-setup",
            "s.exe",
            "abc",
            "app"
        ]))
        .unwrap(),
        (
            "foo".into(),
            to_vec(&["--apply-setup", "s.exe", "abc", "app"])
        )
    );
    assert_eq!(
        split_profile(to_vec(&[
            "--apply-setup",
            "s.exe",
            "abc",
            "app",
            "--profile",
            "foo"
        ]))
        .unwrap(),
        (
            "foo".into(),
            to_vec(&["--apply-setup", "s.exe", "abc", "app"])
        )
    );
    assert_eq!(
        split_profile(to_vec(&["--apply-portable", "target", "--profile", "foo"])).unwrap(),
        ("foo".into(), to_vec(&["--apply-portable", "target"]))
    );
    assert_eq!(
        split_profile(to_vec(&[
            "--profile",
            "foo",
            "--cleanup-update",
            "d1",
            "d2"
        ]))
        .unwrap(),
        ("foo".into(), to_vec(&["--cleanup-update", "d1", "d2"]))
    );
    assert_eq!(
        split_profile(to_vec(&["--cleanup-update", "d1", "--profile", "foo"])).unwrap(),
        ("foo".into(), to_vec(&["--cleanup-update", "d1"]))
    );
    assert_eq!(
        split_profile(to_vec(&["--list"])).unwrap(),
        (PROFILE.into(), to_vec(&["--list"]))
    );
    assert!(split_profile(to_vec(&["--profile", "a", "--profile", "b"])).is_err());
    assert!(split_profile(to_vec(&["--profile"])).is_err());
}

fn run() -> Result<()> {
    let (profile, rest) = split_profile(env::args().skip(1))?;
    let mut args = rest.into_iter().peekable();
    let op = args.next().unwrap_or_default();
    if op == "--apply-setup" {
        let setup = args.next().context("缺少安装包路径")?;
        let sha256 = args.next().context("缺少安装包校验摘要")?;
        let app_dir = args.next().context("缺少安装目录路径")?;
        ensure!(args.next().is_none(), "多余参数");
        return updater::apply_setup(Path::new(&setup), &sha256, Path::new(&app_dir), &profile);
    }
    if op == "--apply-portable" {
        let target = args.next().context("缺少目标程序目录")?;
        ensure!(args.next().is_none(), "多余参数");
        let stage = env::current_exe()?
            .parent()
            .context("无法确定暂存目录")?
            .to_owned();
        return updater::apply_portable(&stage, Path::new(&target), &profile);
    }
    let root = profile_dir(&profile)?;
    let base = env::current_exe()?.parent().unwrap().to_owned();
    let host = Host {
        store: Store::new(root, public_key()?),
        profile,
        ui: dj_native::UiSession::new(base.join("runtime"), public_key()?),
        distribution: dj_native::distribution(&base, &public_key()?)?,
        base,
    };
    let mut arg = || args.peek().cloned().context("缺少插件或文件参数");
    match op.as_str() {
        "--list" => {
            println!("{}", serde_json::to_string_pretty(&host.store.list()?)?);
            Ok(())
        }
        "--init" => host.initialize(),
        "--sync-plugins" => host.sync_plugins(),
        "--install-online" => host.install_online(&arg()?),
        "--list-online" => {
            println!("{}", serde_json::to_string(&host.offers()?)?);
            Ok(())
        }
        "--verify" => host.verify(),
        "--install" | "--upgrade" => host.install(Path::new(&arg()?), None),
        "--enable" => host.change(&arg()?, Action::Enable),
        "--disable" => host.change(&arg()?, Action::Disable),
        "--rollback" => host.change(&arg()?, Action::Rollback),
        "--uninstall" => host.change(&arg()?, Action::Remove),
        "--open" => {
            let id = args.next().context("缺少插件号")?;
            let more = args.collect::<Vec<String>>();
            ensure!(
                more.iter()
                    .all(|s| s.starts_with("--kb-ingest=") || s == "--receive" || s == "--ask"),
                "不支持的插件参数"
            );
            manager(host, true, Some((id, more)), false)
        }
        "--check-app" | "--check-ui" => {
            let id = arg()?;
            ensure!(
                host.command(&id)?
                    .arg(if op == "--check-ui" {
                        "--check-ui"
                    } else {
                        "--check"
                    })
                    .status()?
                    .success(),
                "插件自检失败"
            );
            Ok(())
        }
        "--stop" => {
            let id = arg()?;
            ensure!(host.store.list()?.contains_key(&id), "插件未安装");
            host.stop(&id)
        }
        "--self-test" => {
            if host.is_online() {
                host.check_seed()?;
                ensure!(
                    host.store.available(&host.catalog())?.is_empty(),
                    "在线版混入离线插件"
                );
                return Ok(());
            }
            let tmp = tempfile::tempdir()?;
            for (a, file) in host.bundles(true)? {
                let store = Store::new(tmp.path().join(&a.id), public_key()?);
                host.runtime(&a)?;
                store.install(&file)?;
                store.entry(&a.id)?;
                if dj_native::system_plugin(&a.id) {
                    ensure!(store.change(&a.id, Action::Disable).is_err());
                    ensure!(store.change(&a.id, Action::Remove).is_err());
                    store.entry(&a.id)?;
                    continue;
                }
                store.change(&a.id, Action::Disable)?;
                ensure!(store.entry(&a.id).is_err());
                store.change(&a.id, Action::Enable)?;
                store.change(&a.id, Action::Remove)?;
                ensure!(store.list()?.is_empty());
            }
            Ok(())
        }
        "--after-exit" => {
            let _image = dj_native::release_file(&host.base, "dj-core.exe", &public_key()?)?;
            let _services = dj_native::release_file(&host.base, "dj-services.exe", &public_key()?)?;
            let old = find(&format!("Doujiao2.Manager.{}", host.profile));
            if !old.is_null() {
                center::request_exit(old)?;
                for _ in 0..1200 {
                    if unsafe { IsWindow(old) } == 0 {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                ensure!(
                    unsafe { IsWindow(old) } == 0,
                    "旧版本仍在运行，切换已取消。保存工作并退出后可从新目录启动。"
                );
                std::thread::sleep(Duration::from_millis(300));
            }
            manager(host, false, None, true)
        }
        "--cleanup-update" => {
            let dirs: Vec<PathBuf> = args.map(PathBuf::from).collect();
            updater::cleanup(&dirs);
            manager(host, false, None, false)
        }
        "--hidden" | "" | "--center" => manager(host, op == "--hidden", None, op == "--center"),
        _ => bail!("未知参数"),
    }
}
fn main() {
    if let Err(err) = run() {
        if env::args().any(|s| s == "--batch") {
            eprintln!("{err:#}");
        } else {
            center::alert(&format!("{err:#}"))
        }
        std::process::exit(1)
    }
}

fn manager(
    host: Host,
    hidden: bool,
    request: Option<(String, Vec<String>)>,
    center: bool,
) -> Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name = format!("Doujiao2.Manager.{}", host.profile);
    let id = wide(&format!("Local\\{name}"));
    let lock = unsafe { CreateMutexW(std::ptr::null(), 0, id.as_ptr()) };
    let exists = unsafe { GetLastError() == ERROR_ALREADY_EXISTS };
    ensure!(!lock.is_null(), "插件中心单实例锁不可用");
    let _mutex = unsafe { OwnedHandle::from_raw_handle(lock) };
    if exists {
        if hidden && request.is_none() {
            return Ok(());
        }
        for _ in 0..200 {
            let other = find(&name);
            if !other.is_null() {
                if let Some((ref id, ref args)) = request {
                    return host.launch(id, args);
                }
                unsafe {
                    PostMessageW(other, WM_APP + 2, center as usize, 0);
                    SetForegroundWindow(other);
                }
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(50))
        }
        bail!("插件中心正在初始化，请稍候")
    }
    let begin = std::time::Instant::now();
    host.initialize()?;
    dj_native::timing::record(&host.profile, "initialize", begin);
    center::run(host, &name, hidden, request)
}
