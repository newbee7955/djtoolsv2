//! Hidden native window owns the tray icon and receives activation from a second launch.
use super::Event;
use anyhow::{ensure, Result};
use dj_studio::Shortcut;
use std::sync::atomic::{AtomicIsize, AtomicU32, Ordering};
use std::{
    mem::size_of,
    ptr::{null, null_mut},
    sync::{mpsc::Sender, OnceLock},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::{Shell::*, WindowsAndMessaging::*},
};
const QUEUE: u32 = WM_APP + 5;
const REGISTER_CAPTURE: u32 = WM_APP + 6;
static CLIP: AtomicU32 = AtomicU32::new(0);
static SHOT: AtomicU32 = AtomicU32::new(0);
fn bind_capture(which: u32, k: (u32, u32)) -> Result<()> {
    let hwnd = TRAY_HWND.load(Ordering::Acquire) as HWND;
    let code = k.0 | (k.1 << 16);
    if hwnd.is_null() {
        ensure!(code == 0, "托盘尚未启动");
        return Ok(());
    }
    ensure!(
        unsafe { SendMessageW(hwnd, REGISTER_CAPTURE, which as WPARAM, code as LPARAM) } == 1,
        "快捷键已被占用，请重新选择"
    );
    Ok(())
}
pub fn capture_keys(clip: &str, shot: &str) -> Result<()> {
    let a = crate::shell::hotkey(clip)?;
    let b = crate::shell::hotkey(shot)?;
    ensure!(a.1 == 0 || a != b, "两个快捷键不能相同");
    let prior = [CLIP.load(Ordering::Acquire), SHOT.load(Ordering::Acquire)];
    bind_capture(1, (0, 0))?;
    bind_capture(2, (0, 0))?;
    if let Err(e) = bind_capture(1, a)
        .map_err(|e| anyhow::anyhow!("剪贴板 · {e}"))
        .and_then(|_| bind_capture(2, b).map_err(|e| anyhow::anyhow!("截图 · {e}")))
    {
        let _ = bind_capture(1, (0, 0));
        let _ = bind_capture(2, (0, 0));
        for (i, v) in prior.into_iter().enumerate() {
            let _ = bind_capture(i as u32 + 1, (v & 0xffff, v >> 16));
        }
        return Err(e);
    }
    Ok(())
}
pub fn keys_match(p: &dj_studio::capture::Prefs) -> [bool; 2] {
    [(&p.clipboard, &CLIP), (&p.screenshot, &SHOT)].map(|(k, v)| {
        crate::shell::hotkey(k).is_ok_and(|(m, key)| v.load(Ordering::Acquire) == (m | (key << 16)))
    })
}
const TRAY: u32 = WM_APP + 1;
const OPEN: u32 = WM_APP + 2;
const SHORTCUT: u32 = WM_APP + 4;
static TRAY_HWND: AtomicIsize = AtomicIsize::new(0);
static ACTIVE_KEY: AtomicU32 = AtomicU32::new(0);
pub fn set_shortcut(key: Shortcut) -> Result<()> {
    let hwnd = TRAY_HWND.load(Ordering::Acquire) as HWND;
    let (mods, vk) = match key {
        Shortcut::Off => (0, 0),
        Shortcut::CtrlAltD => (MOD_CONTROL | MOD_ALT, b'D' as u32),
        Shortcut::AltSpace => (MOD_ALT, 32),
        Shortcut::CtrlShiftSpace => (MOD_CONTROL | MOD_SHIFT, 32),
    };
    if hwnd.is_null() {
        ensure!(vk == 0, "无法连接托盘");
        return Ok(());
    }
    ensure!(
        unsafe { SendMessageW(hwnd, SHORTCUT, mods as WPARAM, vk as LPARAM) } == 1,
        "快捷键已被占用，原设置不变"
    );
    Ok(())
}
const ACCEPT_EXIT: u32 = WM_APP + 3;
pub fn finish(hwnd: isize) {
    unsafe {
        PostMessageW(hwnd as HWND, ACCEPT_EXIT, 0, 0);
    }
}
static CHANNEL: OnceLock<Sender<Event>> = OnceLock::new();
static RECREATE: OnceLock<u32> = OnceLock::new();
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn alert(s: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(s).as_ptr(),
            wide("豆角 2.0").as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}
fn event(e: Event) {
    if let Some(tx) = CHANNEL.get() {
        let _ = tx.send(e);
    }
}
pub fn idle_exit() {
    finish(TRAY_HWND.load(Ordering::Acquire))
}
const LINK: u32 = WM_APP + 9;
unsafe extern "system" fn window(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    match msg {
        #[cfg(feature = "clips")]
        WM_CLIPBOARDUPDATE => event(Event::Clipboard(
            windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber(),
            GetForegroundWindow() as isize,
        )),
        #[cfg(feature = "clips")]
        WM_TIMER if w == 73 => event(Event::ExpireClips),
        #[cfg(feature = "picture")]
        m if m == WM_APP + 69 => event(Event::Capture(1)),
        LINK => event(Event::Capture(254)),
        QUEUE => {
            if SetTimer(hwnd, 42, 550, None) == 0 {
                event(Event::Capture(0));
            }
        }
        WM_TIMER if w == 42 => {
            KillTimer(hwnd, 42);
            event(Event::Capture(0));
        }
        REGISTER_CAPTURE if (1..=2).contains(&w) => {
            let state = if w == 1 { &CLIP } else { &SHOT };
            let code = l as u32;
            let id = w as i32 + 100;
            if state.load(Ordering::Acquire) == code {
                return 1;
            }
            if state.swap(0, Ordering::AcqRel) != 0 {
                UnregisterHotKey(hwnd, id);
            }
            if code != 0 {
                if RegisterHotKey(hwnd, id, code & 0xffff, code >> 16) == 0 {
                    return 0;
                }
                state.store(code, Ordering::Release);
            }
            return 1;
        }
        WM_HOTKEY if w == 101 || w == 102 => event(Event::Capture((w - 100) as u8)),
        dj_native::IDLE_VIEW if l == 1 => event(Event::Wake(w)),
        dj_native::IDLE_VIEW => event(Event::Idle(w)),
        OPEN => event(Event::Open),
        WM_HOTKEY if w != 0 && w as u32 == ACTIVE_KEY.load(Ordering::Acquire) => {
            if let Err(e) = crate::bridge::open_home() {
                alert(&e.to_string())
            }
        }
        SHORTCUT => {
            let old = ACTIVE_KEY.load(Ordering::Acquire);
            let new = if l == 0 {
                0
            } else if old == 1 {
                2
            } else {
                1
            };
            if new != 0 && RegisterHotKey(hwnd, new as i32, w as u32 | MOD_NOREPEAT, l as u32) == 0
            {
                return 0;
            }
            if old != 0 {
                UnregisterHotKey(hwnd, old as i32);
            }
            ACTIVE_KEY.store(new, Ordering::Release);
            return 1;
        }
        WM_CLOSE => event(Event::RequestQuit(hwnd as isize)),
        ACCEPT_EXIT => {
            DestroyWindow(hwnd);
        }
        WM_DESTROY => {
            #[cfg(feature = "clips")]
            {
                windows_sys::Win32::System::DataExchange::RemoveClipboardFormatListener(hwnd);
                KillTimer(hwnd, 73);
            }
            TRAY_HWND.store(0, Ordering::Release);
            let old = ACTIVE_KEY.swap(0, Ordering::AcqRel);
            if old != 0 {
                UnregisterHotKey(hwnd, old as i32);
            }

            event(Event::Exit);
            PostQuitMessage(0);
        }
        m if Some(&m) == RECREATE.get() => {}
        _ => return DefWindowProcW(hwnd, msg, w, l),
    }
    0
}
pub fn run(
    id: &str,
    profile: &str,
    hidden: bool,
    sender: Sender<Event>,
    shortcut: Shortcut,
    ingest: bool,
    capture: dj_studio::capture::Prefs,
    link: bool,
) -> Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};
    let class = wide(&format!("Doujiao2.Native.{profile}.{id}"));
    unsafe {
        let mutex = CreateMutexW(
            null(),
            0,
            wide(&format!("Local\\Doujiao2.Native.{profile}.{id}")).as_ptr(),
        );
        let exists = GetLastError() == ERROR_ALREADY_EXISTS;
        ensure!(!mutex.is_null(), "无法创建单实例锁");
        let _guard = OwnedHandle::from_raw_handle(mutex);
        if exists {
            for _ in 0..40 {
                let hwnd = FindWindowW(class.as_ptr(), null());
                if !hwnd.is_null() {
                    if !hidden {
                        PostMessageW(
                            hwnd,
                            if link {
                                LINK
                            } else if ingest {
                                QUEUE
                            } else {
                                OPEN
                            },
                            0,
                            0,
                        );
                    }
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            anyhow::bail!("已有实例正在启动");
        }
        let _ = CHANNEL.set(sender);
        let _ = RECREATE.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let wc = WNDCLASSW {
            lpfnWndProc: Some(window),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        ensure!(RegisterClassW(&wc) != 0, "无法注册托盘窗口");
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            wc.hInstance,
            null(),
        );
        ensure!(!hwnd.is_null(), "无法启动托盘");
        // Health probes still exercise the actual worker. Normal activation
        // prepares it on first use, outside the tray's window thread.
        #[cfg(feature = "tools")]
        {
            let root = dj_native::profile_dir(profile)?;
            let key = dj_native::public_key()?;
            let dir = std::env::current_exe()?.parent().unwrap().join("bundled");
            crate::session::prepare(&root, profile, &dir, key)?;
        }
        TRAY_HWND.store(hwnd as isize, Ordering::Release);
        if set_shortcut(shortcut).is_err() && !hidden {
            alert("偏好中的快捷键已被占用。请在应用设置中重新选择。")
        }
        #[cfg(feature = "clips")]
        {
            event(Event::ExpireClips);
            SetTimer(hwnd, 73, 60_000, None);
        }
        event(Event::Started);
        for (i, key) in [&capture.clipboard, &capture.screenshot]
            .into_iter()
            .enumerate()
        {
            if let Ok(binding) = crate::shell::hotkey(key) {
                let _ = bind_capture(i as u32 + 1, binding);
            }
        }
        if link {
            PostMessageW(hwnd, LINK, 0, 0);
        } else if ingest {
            PostMessageW(hwnd, QUEUE, 0, 0);
        } else if !hidden {
            event(Event::Open);
        }

        let mut m = MSG::default();
        while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
    Ok(())
}

#[cfg(feature = "clips")]
pub(crate) fn record_changes(enabled: bool) -> Result<()> {
    use std::sync::atomic::AtomicBool;
    use windows_sys::Win32::System::DataExchange::{
        AddClipboardFormatListener, RemoveClipboardFormatListener,
    };
    static LISTENING: AtomicBool = AtomicBool::new(false);
    let hwnd = TRAY_HWND.load(Ordering::Acquire) as HWND;
    if hwnd.is_null() || LISTENING.load(Ordering::Acquire) == enabled {
        return Ok(());
    }
    unsafe {
        if enabled {
            ensure!(AddClipboardFormatListener(hwnd) != 0, "未能启动剪贴板监听");
        } else {
            RemoveClipboardFormatListener(hwnd);
        }
    }
    LISTENING.store(enabled, Ordering::Release);
    Ok(())
}
