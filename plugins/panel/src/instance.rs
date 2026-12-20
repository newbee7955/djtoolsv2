use super::*;
use std::{
    os::windows::io::{FromRawHandle, OwnedHandle},
    ptr::{null, null_mut},
    sync::OnceLock,
};
use windows_sys::Win32::{
    Foundation::*,
    System::{LibraryLoader::GetModuleHandleW, Threading::CreateMutexW},
    UI::WindowsAndMessaging::*,
};
static TX: OnceLock<mpsc::Sender<Input>> = OnceLock::new();
const ACTIVATE: u32 = WM_APP + 2;
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
pub fn alert(msg: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(msg).as_ptr(),
            wide("豆角 2.0").as_ptr(),
            MB_OK | MB_ICONWARNING,
        );
    }
}
unsafe extern "system" fn wnd(w: HWND, m: u32, p: WPARAM, l: LPARAM) -> LRESULT {
    match m {
        dj_native::IDLE_VIEW => {
            let _ = TX.get().unwrap().send(Input::Idle(p));
        }
        ACTIVATE => {
            let _ = TX.get().unwrap().send(Input::Focus);
        }
        WM_CLOSE => {
            let _ = TX.get().unwrap().send(Input::Quit);
        }
        WM_APP => {
            DestroyWindow(w);
        }
        WM_DESTROY => PostQuitMessage(0),
        _ => return DefWindowProcW(w, m, p, l),
    }
    0
}
pub struct Instance {
    hwnd: isize,
    thread: Option<thread::JoinHandle<()>>,
    _guard: OwnedHandle,
}
impl Drop for Instance {
    fn drop(&mut self) {
        unsafe {
            PostMessageW(self.hwnd as HWND, WM_APP, 0, 0);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
pub fn acquire(profile: &str, sender: mpsc::Sender<Input>) -> Result<Option<Instance>> {
    let name = format!("Doujiao2.Native.{profile}.{ID}");
    let class = wide(&name);
    unsafe {
        let mutex = CreateMutexW(null(), 0, wide(&format!("Local\\{name}")).as_ptr());
        let another = GetLastError() == ERROR_ALREADY_EXISTS;
        ensure!(!mutex.is_null(), "无法取得插件锁");
        let guard = OwnedHandle::from_raw_handle(mutex);
        if another {
            for _ in 0..60 {
                let w = FindWindowW(class.as_ptr(), null());
                if !w.is_null() {
                    PostMessageW(w, ACTIVATE, 0, 0);
                    return Ok(None);
                }
                thread::sleep(Duration::from_millis(40))
            }
            bail!("插件正在启动")
        }
        let (ready, rx) = mpsc::channel();
        let _ = TX.set(sender);
        let thread = thread::spawn(move || {
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wnd),
                hInstance: GetModuleHandleW(null()),
                lpszClassName: class.as_ptr(),
                ..Default::default()
            };
            if RegisterClassW(&wc) == 0 {
                return;
            }
            let w = CreateWindowExW(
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
            if w.is_null() {
                return;
            }
            let _ = ready.send(w as isize);
            let mut m = MSG::default();
            while GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        });
        Ok(Some(Instance {
            hwnd: rx.recv().context("窗口注册失败")?,
            thread: Some(thread),
            _guard: guard,
        }))
    }
}
