#![allow(unused_imports, dead_code, unused_variables)]
mod bridge;
#[cfg(feature = "settings")]
mod services;
#[cfg(feature = "settings")]
pub use services::run_services;

#[cfg(feature = "settings")]
pub fn plugin_agent(
    root: &std::path::Path,
    loopback: bool,
    seconds: u64,
) -> anyhow::Result<ureq::Agent> {
    if loopback {
        return net::download_agent(Some(""), seconds);
    }
    let proxy = prefs::Service::consumer(root, false, false, true)?.proxy()?;
    net::download_agent(proxy.as_deref(), seconds)
}
mod probe;
pub use bridge::{open, receive, route, Link};
include!("id.rs");
pub fn title() -> String {
    bridge::apps()
        .into_iter()
        .find(|a| a.id == ID)
        .map(|a| a.title)
        .unwrap_or_else(|| ID.into())
}
pub fn apps() -> Vec<dj_native::App> {
    bridge::apps()
}
mod ai;
mod ai_tools;
mod net;
mod paths;
mod prefs;
mod progress;
#[cfg(feature = "knowledge")]
#[path = "../../knowledge-base/service/remote.rs"]
mod remote;
#[cfg(feature = "tools")]
#[path = "../../dev-toys/service/mod.rs"]
mod session;
#[cfg(not(feature = "tools"))]
use paths as session;
mod shell;
#[cfg(feature = "tools")]
mod smoke;
mod studio;
mod tray;
mod vault;
use anyhow::{bail, ensure, Context, Result};
use dj_contract::{Reply, Request};
use dj_studio::{read, write, Client, Server};
use ed25519_dalek::VerifyingKey;
use session::Interrupt;
#[cfg(feature = "tools")]
use session::Session;
use std::{
    io::Write,
    os::windows::process::CommandExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

enum Event {
    #[cfg(feature = "clips")]
    Clipboard(u32, isize),
    #[cfg(feature = "clips")]
    ExpireClips,
    Open,
    Idle(usize),
    Wake(usize),
    Started,
    #[cfg(feature = "assist")]
    AssistTick,
    #[cfg(feature = "knowledge")]
    AgentScan,
    Capture(u8),
    User(u64, Client),
    Gone(u64),
    RequestQuit(isize),
    Exit,
}
struct Window {
    child: Child,
    pipe: progress::Pipe,
    stop: progress::Cancel,
    #[cfg(feature = "assist")]
    assist_wake: std::sync::Arc<std::sync::atomic::AtomicBool>,
    id: u64,
    #[cfg(feature = "tools")]
    session: Session,
    docs: studio::Studio,
}
impl Drop for Window {
    fn drop(&mut self) {
        self.docs.stop();
        #[cfg(feature = "tools")]
        let _ = self.session.dispatch(Request::Exit);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Window {
    fn send(&mut self, msg: Reply) -> Result<()> {
        self.respond(Server::Tools(Box::new(msg)))
    }
    fn respond(&mut self, msg: Server) -> Result<()> {
        write(&mut *self.pipe.lock().unwrap(), &msg)
    }
    fn launch(
        root: &Path,
        profile: &str,
        dir: &Path,
        key: VerifyingKey,
        tx: Sender<Event>,
    ) -> Result<Self> {
        let kill = Interrupt::default();
        #[cfg(feature = "tools")]
        let session = Session::new(root, profile, &dir.join("bundled"), key, kill.clone())?;
        let begin = std::time::Instant::now();
        let mut docs = studio::Studio::new(root, profile, &dir.join("bundled"), key)?;
        #[cfg(feature = "assist")]
        let assist_wake = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(feature = "assist")]
        {
            let wake_flag = assist_wake.clone();
            let wake_tx = tx.clone();
            docs.assist.attach_wake(std::sync::Arc::new(move || {
                if !wake_flag.swap(true, std::sync::atomic::Ordering::AcqRel) {
                    let _ = wake_tx.send(Event::AssistTick);
                }
            }));
        }
        dj_native::timing::current("services", begin);
        let engine =
            PathBuf::from(std::env::var_os("DOUJIAO_UI").context("请使用配套的共享运行时")?);
        ensure!(
            engine.is_absolute() && engine.file_name() == Some(std::ffi::OsStr::new("dj-ui.exe")),
            "无效的窗口运行时"
        );
        let t = std::time::Instant::now();
        let mut child = Command::new(&engine)
            .current_dir(engine.parent().context("缺少运行时目录")?)
            .arg("--native-view-v1")
            .env("DOUJIAO_VIEW_DIR", dir)
            .env(
                "DOUJIAO_VIEW_VERSION",
                dir.file_name().context("缺少插件版本目录")?,
            )
            .env_remove("DOUJIAO_UI")
            .env(
                "DOUJIAO_WINDOW_PROBE",
                if std::env::args().any(|a| a == "--check-ui") {
                    "1"
                } else {
                    "0"
                },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .context("无法启动原生界面")?;
        dj_native::timing::current("renderer_spawn", t);
        let mut stdout = child.stdout.take().unwrap();
        let pipe = std::sync::Arc::new(std::sync::Mutex::new(
            child.stdin.take().context("桌面连接中断")?,
        ));
        docs.attach_pipe(pipe.clone());
        let stop = progress::Cancel::default();
        let cancel = stop.clone();
        let id = rand::random();
        thread::spawn(move || {
            while let Ok(req) = read::<Client>(&mut stdout) {
                use std::sync::atomic::Ordering;
                if matches!(&req, Client::Cancel) {
                    cancel.store(true, Ordering::Release);
                    continue;
                }
                if matches!(&req, Client::Studio(_)) {
                    cancel.store(false, Ordering::Release);
                }
                if matches!(&req,Client::Tools(x) if matches!(**x, Request::Cancel | Request::Exit))
                {
                    if let Some(k) = kill.lock().unwrap().take() {
                        k.stop();
                        if matches!(&req,Client::Tools(x) if matches!(**x, Request::Cancel)) {
                            continue;
                        }
                    }
                }
                if tx.send(Event::User(id, req)).is_err() {
                    break;
                }
            }
            if let Some(k) = kill.lock().unwrap().take() {
                k.stop();
            }
            cancel.store(true, std::sync::atomic::Ordering::Release);
            let _ = tx.send(Event::Gone(id));
        });
        Ok(Self {
            child,
            pipe,
            stop,
            #[cfg(feature = "assist")]
            assist_wake,
            id,
            #[cfg(feature = "tools")]
            session,
            docs,
        })
    }
}
fn serve(
    profile: String,
    dir: PathBuf,
    root: PathBuf,
    key: VerifyingKey,
    tx: Sender<Event>,
    rx: Receiver<Event>,
) {
    let mut window: Option<Window> = None;
    let mut tray_handle = None;
    #[cfg(feature = "knowledge")]
    let mut background = studio::agents::Background::default();

    loop {
        #[cfg(feature = "assist")]
        let event = if let Some(delay) = window.as_ref().and_then(|w| w.docs.assist.pump_interval())
        {
            match rx.recv_timeout(delay) {
                Ok(event) => Ok(event),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    if let Some(w) = window.as_mut() {
                        w.assist_wake
                            .store(false, std::sync::atomic::Ordering::Release);
                        if let Some(view) = w.docs.assist.pump_and_push() {
                            if w.respond(Server::AssistEvent(Box::new(view))).is_err() {
                                window.take();
                            }
                        }
                    }
                    continue;
                }
                Err(_) => break,
            }
        } else {
            rx.recv()
        };
        #[cfg(not(feature = "assist"))]
        let event = rx.recv();
        let Ok(event) = event else { break };
        match event {
            #[cfg(feature = "assist")]
            Event::AssistTick => {
                if let Some(w) = window.as_mut() {
                    w.assist_wake
                        .store(false, std::sync::atomic::Ordering::Release);
                    if let Some(view) = w.docs.assist.pump_and_push() {
                        if w.respond(Server::AssistEvent(Box::new(view))).is_err() {
                            window.take();
                        }
                    }
                }
            }
            Event::Wake(handle) => {
                if let Some(w) = window.as_mut() {
                    let mut owner = 0;
                    unsafe {
                        windows_sys::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId(
                            handle as _,
                            &mut owner,
                        );
                    }
                    if owner == w.child.id() && !dj_native::hidden_view(handle, owner) {
                        let _ = w.respond(Server::Rest);
                    }
                }
            }
            Event::Idle(handle) => {
                if let Some(w) = window.as_mut() {
                    let t = std::time::Instant::now();
                    if dj_native::hidden_view(handle, w.child.id()) {
                        if w.docs.release_workers() {
                            dj_native::timing::current("idle_worker_release", t);
                        }
                        let _ = w.respond(Server::Rest);
                    }
                }
            }
            Event::RequestQuit(handle) => {
                if let Some(w) = window.as_mut() {
                    tray_handle = Some((w.id, handle));
                    if w.respond(Server::RequestQuit).is_ok() {
                        continue;
                    }
                }
                #[cfg(feature = "samba")]
                studio::samba_svc::stop_scheduler(&root);
                tray::finish(handle);
            }
            #[cfg(feature = "clips")]
            Event::Clipboard(seq, foreground) => {
                if studio::clips_svc::capture(&root, seq, foreground).unwrap_or(false) {
                    if let Some(w) = window.as_mut() {
                        let _ = w.respond(Server::Capture(253));
                    }
                }
            }
            #[cfg(feature = "clips")]
            Event::ExpireClips => {
                if studio::clips_svc::expire(&root).is_ok() {
                    if let Some(w) = window.as_mut() {
                        let _ = w.respond(Server::Capture(253));
                    }
                }
            }
            Event::Started => {
                #[cfg(feature = "knowledge")]
                {
                    studio::sources::schedule(root.clone(), key);
                    let clock = tx.clone();
                    thread::spawn(move || {
                        while clock.send(Event::AgentScan).is_ok() {
                            thread::sleep(std::time::Duration::from_secs(15));
                        }
                    });
                }
                #[cfg(feature = "samba")]
                studio::samba_svc::start_scheduler(root.clone());
            }
            #[cfg(feature = "knowledge")]
            Event::AgentScan => {
                if window.is_none() {
                    let _ = background.tick(&root, key);
                }
            }
            Event::Open | Event::Capture(_) => {
                #[cfg(feature = "knowledge")]
                {
                    background = Default::default();
                }
                let capture = if let Event::Capture(kind) = event {
                    Some(kind)
                } else {
                    None
                };
                if let Some(w) = window.as_mut() {
                    if w.child.try_wait().ok() == Some(None)
                        && (capture.is_some_and(|kind| kind <= 2) || w.send(Reply::Focus).is_ok())
                    {
                        if let Some(kind) = capture {
                            let _ = w.respond(Server::Capture(kind));
                        }
                        continue;
                    }
                }
                #[cfg(feature = "settings")]
                services::disconnect();
                window.take();
                match Window::launch(&root, &profile, &dir, key, tx.clone()) {
                    Ok(mut w) => {
                        if let Some(kind) = capture {
                            let _ = w.respond(Server::Capture(kind));
                        }
                        window = Some(w)
                    }
                    Err(e) => {
                        tray::alert(&format!("{e:#}"));
                        if !cfg!(feature = "knowledge") {
                            tray::idle_exit();
                        }
                    }
                }
            }
            Event::Gone(id) if window.as_ref().is_some_and(|w| w.id == id) => {
                #[cfg(feature = "settings")]
                services::disconnect();
                window.take();
                #[cfg(feature = "clips")]
                if !studio::clips_svc::background(&root) {
                    tray::idle_exit();
                }
                #[cfg(feature = "samba")]
                if !studio::samba_svc::has_background_sync(&root) {
                    tray::idle_exit();
                }
                if !cfg!(any(
                    feature = "knowledge",
                    feature = "clips",
                    feature = "samba"
                )) {
                    tray::idle_exit();
                }
            }
            Event::User(id, req) => {
                let Some(w) = window.as_mut().filter(|w| w.id == id) else {
                    continue;
                };
                let req = match req {
                    Client::Cancel => continue,
                    Client::Quit => {
                        if let Some((_, handle)) =
                            tray_handle.take().filter(|(target, _)| *target == id)
                        {
                            tray::finish(handle);
                        }
                        continue;
                    }
                    Client::Tools(x) => {
                        w.docs.stop();
                        *x
                    }
                    Client::Studio(op) => {
                        #[cfg(feature = "album")]
                        if let dj_studio::Op::Album(a) = op.as_ref() {
                            if w.docs.album_stream(a) {
                                continue;
                            }
                        }
                        #[cfg(feature = "tools")]
                        w.session.close();
                        let _progress = progress::Guard::start(
                            &w.pipe,
                            &w.stop,
                            matches!(
                                &*op,
                                dj_studio::Op::AskModel {
                                    selection: Some(_),
                                    ..
                                } | dj_studio::Op::DigestPage { .. }
                            ),
                        );
                        let result = match *op {
                            #[cfg(feature = "settings")]
                            dj_studio::Op::Tools(action) => services::tools(*action)
                                .map(|view| dj_studio::Update::Tools(Box::new(view))),
                            op => {
                                let t = std::time::Instant::now();
                                let first = matches!(op, dj_studio::Op::Start);
                                let response = w.docs.apply(op);
                                if first {
                                    dj_native::timing::current("initial_state", t);
                                }
                                response
                            }
                        };
                        let response = match result {
                            Ok(u) => Server::Studio(Box::new(u)),
                            Err(e) => Server::Failed(e.to_string()),
                        };
                        if w.respond(response).is_err() {
                            #[cfg(feature = "settings")]
                            services::disconnect();
                            window.take();
                        }
                        continue;
                    }
                };
                #[cfg(not(feature = "tools"))]
                {
                    let _ = w.respond(Server::Failed("该插件没有开发者工具入口".into()));
                    continue;
                }
                #[cfg(feature = "tools")]
                {
                    let event = match &req {
                        Request::Install { .. } => "install",
                        Request::Enable { .. } => "enable",
                        Request::Rollback => "rollback",
                        Request::Uninstall => "uninstall",
                        Request::Copy { .. } => "clipboard",
                        Request::Save { .. } => "save",
                        Request::Run { .. } => "run",
                        Request::Permissions { .. } => "permission",
                        Request::Open => "open",
                        Request::Stop => "stop",
                        _ => "session",
                    };
                    let reply = w.session.dispatch(req).unwrap_or_else(|e| Reply::Error {
                        reason: e.to_string(),
                    });
                    if let Ok(mut f) = std::fs::OpenOptions::new()
                        .append(true)
                        .create(true)
                        .open(root.join("events.log"))
                    {
                        let _ = writeln!(
                            f,
                            "{} actor=desktop plugin=dev-toys version={} event={} result={}",
                            dj_catalog::now(),
                            w.session.audit_version(),
                            event,
                            match &reply {
                                Reply::Error { .. } => "error",
                                Reply::Status { .. } if event == "run" => "interrupted",
                                _ => "ok",
                            }
                        );
                    }
                    if w.send(reply).is_err() {
                        #[cfg(feature = "settings")]
                        services::disconnect();
                        window.take();
                    }
                }
            }
            Event::Exit => {
                #[cfg(feature = "samba")]
                studio::samba_svc::stop_scheduler(&root);
                break;
            }
            _ => {}
        }
    }
}
fn run() -> Result<()> {
    let profile = bridge::profile()?;
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let flag = |name: &str| args.iter().any(|a| a == name);
    let root = dj_native::profile_dir(&profile)?;
    let key = dj_native::public_key()?;
    let exe = std::env::current_exe()?;
    let dir = exe.parent().unwrap().to_owned();
    let repo = dir.join("bundled");
    ensure!(
        std::env::var("DOUJIAO_ID").as_deref() == Ok(ID),
        "插件标识与签名包不匹配"
    );
    #[cfg(feature = "settings")]
    if args == ["--check-services"] {
        // Do not emit MCP state, history or credentials to the caller.
        services::tools(dj_studio::tools::Op::Refresh)?;
        services::disconnect();
        return Ok(());
    }
    if flag("--rpc") {
        return bridge::respond(&root, key);
    }
    if flag("--deactivate") {
        #[cfg(feature = "knowledge")]
        studio::Studio::deactivate(&root, &profile)?;
        return Ok(());
    }
    if flag("--check") || flag("--check-ui") {
        std::env::set_var("DOUJIAO_CHECK", "1");
        let test = tempfile::tempdir()?;
        let testroot = test.path().join("profile");
        std::fs::create_dir_all(&testroot)?;
        if flag("--check-ui") {
            return probe::window(&testroot, &dir, key);
        }
        #[cfg(feature = "tools")]
        {
            smoke::check(&dir, key)?;
        }
        #[cfg(any(
            feature = "knowledge",
            feature = "markdown",
            feature = "settings",
            feature = "downloader",
            feature = "samba"
        ))]
        studio::check(&dir, key)?;
        studio::Studio::prepare(&testroot, &repo, &key)?;
        #[cfg(any(
            feature = "samba",
            feature = "markdown",
            feature = "downloader",
            feature = "album"
        ))]
        std::fs::write(
            testroot.join(dj_profile::MODELS),
            b"synthetic-damaged-model-profile",
        )?;
        let mut application = studio::Studio::new(&testroot, "health", &repo, key)?;
        #[cfg(not(feature = "settings"))]
        ensure!(
            application
                .apply(dj_studio::Op::Prefs(Box::new(
                    dj_studio::prefs::Op::ClearProxy
                )))
                .is_err(),
            "普通插件不应获准改写全局代理"
        );
        ensure!(matches!(
            application.apply(dj_studio::Op::Start)?,
            dj_studio::Update::Ready { .. }
        ));
        #[cfg(feature = "knowledge")]
        {
            application.apply(dj_studio::Op::Records(Box::new(
                dj_studio::records::Op::Refresh,
            )))?;
            application.apply(dj_studio::Op::Capture(Box::new(
                dj_studio::capture::Op::Refresh,
            )))?;
        }
        #[cfg(feature = "markdown")]
        {
            application.apply(dj_studio::Op::Check("# 豆角".into()))?;
        }
        #[cfg(feature = "files")]
        {
            application.apply(dj_studio::Op::Files(dj_studio::fs::Op::List {
                dir: String::new(),
            }))?;
        }
        #[cfg(feature = "downloader")]
        {
            application.apply(dj_studio::Op::Downloader(Box::new(
                dj_studio::downloader::Op::Refresh,
            )))?;
        }
        #[cfg(feature = "samba")]
        {
            application.apply(dj_studio::Op::Samba(Box::new(
                dj_studio::samba::Op::Refresh,
            )))?;
        }
        #[cfg(feature = "clips")]
        application.apply(dj_studio::Op::Clips(Box::new(
            dj_studio::clips::Op::Refresh,
        )))?;
        #[cfg(feature = "lan")]
        application.apply(dj_studio::Op::Lan(Box::new(dj_studio::lan::Op::Refresh)))?;
        #[cfg(feature = "picture")]
        application.apply(dj_studio::Op::Picture(Box::new(
            dj_studio::picture::Op::Refresh,
        )))?;
        #[cfg(feature = "stash")]
        application.apply(dj_studio::Op::Stash(Box::new(
            dj_studio::stash::Op::Refresh,
        )))?;
        #[cfg(feature = "assist")]
        application.apply(dj_studio::Op::Assist(Box::new(
            dj_studio::assist::Op::Refresh,
        )))?;
        #[cfg(feature = "analyzer")]
        application.apply(dj_studio::Op::Analyzer(Box::new(
            dj_studio::analyzer::Op::Refresh,
        )))?;
        #[cfg(feature = "storage")]
        application.apply(dj_studio::Op::Storage(Box::new(
            dj_studio::storage::Op::Refresh,
        )))?;
        #[cfg(feature = "recorder")]
        application.apply(dj_studio::Op::Recorder(Box::new(
            dj_studio::recorder::Op::Refresh,
        )))?;
        return Ok(());
    }
    // The public --ask shortcut goes through the same authenticated local
    // link as the Library home action, including when a view already exists.
    #[cfg(feature = "knowledge")]
    if flag("--ask") {
        ensure!(
            args == ["--profile", profile.as_str(), "--ask"],
            "问答入口不能与文件收录参数混用"
        );
        return bridge::route(ID, Link::Ask);
    }
    // Palette commands navigate through the same private link queue as in-app links.
    if let [flag, target, arg] = args.as_slice() {
        if let Some(section) = arg.strip_prefix("--section=") {
            ensure!(
                flag == "--profile"
                    && target == &profile
                    && matches!(
                        (ID, section),
                        ("settings", "theme" | "keys" | "ai")
                            | ("time-album", "timeline" | "map" | "trips")
                    ),
                "未知的导航动作"
            );
            return bridge::route(
                ID,
                if section == "ai" {
                    Link::Ai(0)
                } else {
                    Link::Section(section.to_string())
                },
            );
        }
    }
    let link = flag("--receive");
    let shell::Launch {
        profile: requested,
        hidden,
        smoke: _,
        paths,
    } = shell::parse(args.into_iter().filter(|a| a != "--receive"))?;
    ensure!(
        profile == requested && (cfg!(feature = "knowledge") || paths.is_empty()),
        "配置或收录请求不匹配"
    );
    #[cfg(feature = "clips")]
    if hidden && !studio::clips_svc::background(&root) {
        return Ok(());
    }
    #[cfg(feature = "samba")]
    if hidden && !studio::samba_svc::has_background_sync(&root) {
        return Ok(());
    }
    let ingest = !paths.is_empty();
    if ingest {
        shell::queue(&root, paths)?
    }
    let capture = if cfg!(feature = "knowledge") {
        crate::vault::load::<dj_studio::capture::Prefs>(&root.join("capture.dat"))
            .unwrap_or_default()
    } else {
        Default::default()
    };
    let (tx, rx) = mpsc::channel();
    let sender = tx.clone();
    let worker = profile.clone();
    let shortcut = dj_studio::Shortcut::Off;
    let controller = thread::spawn(move || serve(worker, dir, root, key, tx, rx));
    let r = tray::run(
        ID,
        &profile,
        hidden,
        sender.clone(),
        shortcut,
        ingest,
        capture,
        link,
    );
    let _ = sender.send(Event::Exit);
    let _ = controller.join();
    r
}
pub fn run_app() {
    #[cfg(feature = "album")]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--album-vectors")) {
        let ok = studio::album_svc::vectors::serve().is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }
    if let Err(err) = run() {
        if std::env::args().any(|a| {
            matches!(
                a.as_str(),
                "--check-ui" | "--check" | "--deactivate" | "--rpc" | "--check-services"
            )
        }) {
            eprintln!("{err:#}");
        } else {
            tray::alert(&format!("{err:#}"));
        }
        std::process::exit(1);
    }
}
