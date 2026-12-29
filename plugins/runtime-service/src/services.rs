//! One signed, headless process per profile. A settings window gets one
//! connection. Its file/KB grants end on EOF, including after a controller crash.
use super::*;
use dj_studio::{tools, Shortcut};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::File,
    os::windows::{
        ffi::OsStrExt,
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    sync::Mutex,
    time::Duration,
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_PIPE_CONNECTED, INVALID_HANDLE_VALUE, WAIT_OBJECT_0},
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::{Pipes::*, Threading::*},
};

#[derive(Serialize, Deserialize)]
enum RequestV1 {
    Shortcut(Shortcut),
    Tools(tools::Op),
}
type ReplyV1 = Result<Option<tools::View>, String>;

fn address(profile: &str) -> String {
    format!(r"\\.\pipe\Doujiao2.Services.v1.{profile}")
}
fn peer(pid: u32, path: &Path) -> Result<OwnedHandle> {
    unsafe {
        let handle = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        );
        ensure!(!handle.is_null(), "无法确认服务进程");
        let handle = OwnedHandle::from_raw_handle(handle);
        let mut buffer = vec![0u16; 32768];
        let mut len = buffer.len() as u32;
        ensure!(
            QueryFullProcessImageNameW(handle.as_raw_handle(), 0, buffer.as_mut_ptr(), &mut len)
                != 0,
            "无法验证通信进程"
        );
        let actual = String::from_utf16(&buffer[..len as usize])?;
        ensure!(
            actual.eq_ignore_ascii_case(&path.to_string_lossy().replace('/', "\\")),
            "通信进程与当前签名版本不匹配"
        );
        Ok(handle)
    }
}

static CONNECTION: Mutex<Option<File>> = Mutex::new(None);
pub(super) fn disconnect() {
    if let Ok(mut pipe) = CONNECTION.lock() {
        *pipe = None;
    }
}
fn connect() -> Result<File> {
    let addr = address(&bridge::profile()?);
    let dir = bridge::host()?
        .parent()
        .context("未找到系统目录")?
        .to_owned();
    for _ in 0..60 {
        // SECURITY_SQOS_PRESENT + SECURITY_IDENTIFICATION: no impersonation.
        if let Ok(file) = File::options()
            .read(true)
            .write(true)
            .security_qos_flags(0x10000)
            .open(&addr)
        {
            let mut pid = 0;
            ensure!(
                unsafe { GetNamedPipeServerProcessId(file.as_raw_handle(), &mut pid) } != 0,
                "未识别的公共服务"
            );
            let _pin = dj_native::release_file(&dir, "dj-services.exe", &dj_native::public_key()?)?;
            peer(pid, &dir.join("dj-services.exe"))?;
            return Ok(file);
        }
        thread::sleep(Duration::from_millis(50));
    }
    bail!("公共服务未启动，请从完整便携包重新打开豆角")
}
fn call(req: RequestV1) -> Result<Option<tools::View>> {
    let mut conn = CONNECTION
        .lock()
        .map_err(|_| anyhow::anyhow!("公共服务不可用"))?;
    if conn.is_none() {
        *conn = Some(connect()?);
    }
    let pipe = conn.as_mut().unwrap();
    let reply = write(pipe, &req).and_then(|_| read::<ReplyV1>(pipe));
    if reply.is_err() {
        *conn = None;
    }
    reply
        .context("公共服务已断开，请重新打开应用设置")?
        .map_err(anyhow::Error::msg)
}
pub(super) fn shortcut(key: Shortcut) -> Result<()> {
    call(RequestV1::Shortcut(key)).map(|_| ())
}
pub(super) fn tools(op: tools::Op) -> Result<tools::View> {
    call(RequestV1::Tools(op))?.context("未收到工具服务状态")
}

fn serve_connection(
    file: &mut File,
    root: &Path,
    service: &mut Result<ai_tools::Service>,
) -> Result<()> {
    let mut pid = 0;
    ensure!(
        unsafe { GetNamedPipeClientProcessId(file.as_raw_handle(), &mut pid) } != 0,
        "无法识别请求方"
    );
    let store = dj_native::Store::new(root.into(), dj_native::public_key()?);
    let _client = peer(pid, &store.entry(dj_native::SETTINGS)?)?;
    while let Ok(request) = read::<RequestV1>(file) {
        let reply: ReplyV1 = match request {
            RequestV1::Shortcut(key) => tray::set_shortcut(key).map(|_| None),
            RequestV1::Tools(op) => match service.as_mut() {
                Ok(s) => {
                    let mut shelf = dj_studio::Shelf {
                        profile: bridge::profile()?,
                        ..Default::default()
                    };
                    shelf.md.enabled = bridge::enabled(dj_studio::MD);
                    shelf.md.installed = shelf.md.enabled;
                    shelf.kb.enabled = bridge::enabled(dj_studio::KB);
                    shelf.kb.installed = shelf.kb.enabled;
                    s.panels(&shelf);
                    s.handle(op).map(Some)
                }
                Err(_) => Err(anyhow::anyhow!("无法读取本地 MCP 设置，请检查配置文件")),
            },
        }
        .map_err(|e| e.to_string());
        write(file, &reply)?;
    }
    Ok(())
}
fn listener(profile: &str) -> Result<File> {
    let path: Vec<_> = std::ffi::OsStr::new(&address(profile))
        .encode_wide()
        .chain([0])
        .collect();
    unsafe {
        let h = CreateNamedPipeW(
            path.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            65536,
            65536,
            1000,
            std::ptr::null(),
        );
        ensure!(h != INVALID_HANDLE_VALUE, "公共服务端点已被占用");
        Ok(File::from_raw_handle(h))
    }
}
fn serve_requests(mut pipe: File, root: PathBuf) {
    let mut service = ai_tools::Service::open(&root);
    loop {
        unsafe {
            if ConnectNamedPipe(pipe.as_raw_handle(), std::ptr::null_mut()) == 0
                && GetLastError() != ERROR_PIPE_CONNECTED
            {
                DisconnectNamedPipe(pipe.as_raw_handle());
                thread::sleep(Duration::from_millis(25));
                continue;
            }
        }
        let _ = serve_connection(&mut pipe, &root, &mut service);
        if let Ok(s) = &service {
            s.panels(&Default::default());
        }
        unsafe {
            DisconnectNamedPipe(pipe.as_raw_handle());
        }
    }
}
pub fn run_services() -> Result<()> {
    let profile = bridge::profile()?;
    let root = dj_native::profile_dir(&profile)?;
    let host = bridge::host()?;
    let manager_pid = env::var("DOUJIAO_MANAGER_PID")?.parse()?;
    let manager = peer(manager_pid, &host)?;
    let class: Vec<_> = format!("Doujiao2.Manager.{profile}")
        .encode_utf16()
        .chain([0])
        .collect();
    let _pin = dj_native::release_file(
        host.parent().context("缺少宿主目录")?,
        "dj-core.exe",
        &dj_native::public_key()?,
    )?;
    let shortcut = dj_profile::shortcut(&root);
    let (tx, rx) = mpsc::channel();
    let listener = listener(&profile)?;
    thread::spawn(move || {
        while let Ok(ev) = rx.recv() {
            match ev {
                Event::Started => {
                    let updates = root.clone();
                    let host_copy = host.clone();
                    let class_copy = class.clone();
                    thread::spawn(move || {
                        let _ = crate::prefs::check_host_on_start(
                            &updates,
                            &host_copy,
                            manager_pid,
                            &class_copy,
                        );
                    });
                    let config_root = root.clone();
                    thread::spawn(move || serve_requests(listener, root));
                    thread::spawn(move || {
                        use windows_sys::Win32::UI::WindowsAndMessaging::{
                            FindWindowW, GetWindowThreadProcessId, PostMessageW, WM_APP,
                        };
                        let mut watcher = dj_profile::ThemeWatch::default();
                        loop {
                            if let Some(theme) = watcher.poll(&config_root) {
                                // Older managers still understand these three base palettes.
                                // Preview 12 reloads the full semantic theme from its own root.
                                let index = if theme.blue {
                                    2
                                } else {
                                    usize::from(theme.dark)
                                };
                                // Post a scalar on the verified manager's own UI thread.
                                unsafe {
                                    let target = FindWindowW(class.as_ptr(), std::ptr::null());
                                    let mut owner = 0;
                                    if !target.is_null()
                                        && GetWindowThreadProcessId(target, &mut owner) != 0
                                        && owner == manager_pid
                                    {
                                        PostMessageW(target, WM_APP + 12, index, 0);
                                    }
                                }
                            }
                            if unsafe { WaitForSingleObject(manager.as_raw_handle(), 200) }
                                == WAIT_OBJECT_0
                            {
                                tray::idle_exit();
                                break;
                            }
                        }
                    });
                    break;
                }
                Event::RequestQuit(h) => {
                    tray::finish(h);
                    return;
                }
                Event::Exit => return,
                _ => (),
            }
        }
        for ev in rx {
            match ev {
                Event::RequestQuit(h) => tray::finish(h),
                Event::Exit => break,
                _ => (),
            }
        }
    });
    tray::run(
        dj_native::SERVICES,
        &profile,
        true,
        tx,
        shortcut,
        false,
        Default::default(),
        false,
    )
}
