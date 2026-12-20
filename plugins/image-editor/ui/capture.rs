use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::{
    Input::KeyboardAndMouse::{
        RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT,
    },
    WindowsAndMessaging::{
        GetAncestor, IsIconic, IsWindowVisible, PeekMessageW, ShowWindowAsync, GA_ROOT, MSG,
        PM_REMOVE, SW_MINIMIZE, SW_RESTORE, WM_HOTKEY,
    },
};

// The view can be docked under a different process or detached. Only minimize
// its own visible root, and only restore that same root if it is still iconic.
pub(super) struct MinimizedHost {
    view: isize,
    root: isize,
}
impl MinimizedHost {
    fn start(w: &Window) -> Option<Self> {
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).ok()?.as_raw()
        else {
            return None;
        };
        let view = handle.hwnd.get();
        unsafe {
            let root = GetAncestor(view as _, GA_ROOT);
            if root.is_null()
                || IsWindowVisible(view as _) == 0
                || IsIconic(root) != 0
                || ShowWindowAsync(root, SW_MINIMIZE) == 0
            {
                return None;
            }
            Some(Self {
                view,
                root: root as isize,
            })
        }
    }
    fn minimized(&self) -> bool {
        unsafe {
            GetAncestor(self.view as _, GA_ROOT) as isize == self.root
                && IsIconic(self.root as _) != 0
        }
    }
}
impl Drop for MinimizedHost {
    fn drop(&mut self) {
        if self.minimized() {
            unsafe {
                ShowWindowAsync(self.root as _, SW_RESTORE);
            }
        }
    }
}

impl Desktop {
    pub(super) fn picture_paste(&mut self, cx: &mut Ctx) {
        if let Some(item) = cx.read_from_clipboard() {
            for entry in item.entries() {
                if let ClipboardEntry::Image(img) = entry {
                    if img.bytes.len() > 8 << 20 {
                        return self.alert("剪贴板图片超过 8 MiB，请改用打开文件", cx);
                    }
                    return self.import_picture(P::Paste(STANDARD.encode(&img.bytes)), cx);
                }
            }
        }
        self.alert("剪贴板里没有图片", cx)
    }
    pub(crate) fn picture_snip(&mut self, cx: &mut Ctx) {
        self.begin_snip(false, cx)
    }
    pub(super) fn picture_full(&mut self, cx: &mut Ctx) {
        self.begin_snip(true, cx)
    }
    fn begin_snip(&mut self, full: bool, cx: &mut Ctx) {
        if self.desk.picture_panel.shot.is_some() {
            return;
        }
        if self.pending.is_some() {
            crate::dock::reveal_registered();
            return;
        }
        if self.busy {
            // A cold editor may still be restoring the last gallery index at
            // registration. Keep only the most recent explicit key request.
            self.desk.picture_panel.serial += 1;
            let serial = self.desk.picture_panel.serial;
            cx.spawn(async move |this, cx| {
                for attempt in 0..100 {
                    cx.background_executor()
                        .timer(Duration::from_millis(80))
                        .await;
                    if this
                        .update(cx, |s, cx| {
                            if s.desk.picture_panel.serial != serial {
                                return true;
                            }
                            if !s.busy {
                                s.begin_snip(full, cx);
                                return true;
                            }
                            if s.pending.is_some() || attempt == 99 {
                                crate::dock::reveal_registered();
                                if s.pending.is_none() {
                                    s.alert("编辑器仍在处理任务，请稍后再截图", cx);
                                }
                                return true;
                            }
                            false
                        })
                        .unwrap_or(true)
                    {
                        break;
                    }
                }
            })
            .detach();
            return;
        }
        let p = &mut self.desk.picture_panel;
        p.serial += 1;
        let serial = p.serial;
        p.shot = Some(serial);
        self.notice = "正在准备截图，按 Esc 取消".into();
        cx.notify();
        let handle = self.handle;
        cx.spawn(async move |this, cx| {
            let Ok(host) = handle.update(cx, |_, w, _| MinimizedHost::start(w)) else {
                let _ = this.update(cx, |s, cx| s.snip_error(serial, "无法获取编辑器窗口", cx));
                return;
            };
            if host.is_some() {
                cx.background_executor()
                    .timer(Duration::from_millis(320))
                    .await;
            }
            if !this
                .update(cx, |s, cx| {
                    if s.desk.picture_panel.shot != Some(serial) {
                        return false;
                    }
                    if host.as_ref().is_some_and(|h| !h.minimized()) {
                        s.snip_error(serial, "窗口未最小化，已取消截图", cx);
                        return false;
                    }
                    true
                })
                .unwrap_or(false)
            {
                return;
            }
            let result = cx
                .background_executor()
                .spawn(async move { snip::native::capture() })
                .await;
            let _ = this.update(cx, move |s, cx| {
                if s.desk.picture_panel.shot != Some(serial) {
                    return;
                }
                match result {
                    Ok(screen) => snip::open(screen, host, serial, full, cx),
                    Err(err) => s.snip_error(serial, &err.to_string(), cx),
                }
            });
        })
        .detach();
    }
    pub(super) fn snip_error(&mut self, serial: u64, error: &str, cx: &mut Ctx) {
        if self.desk.picture_panel.shot == Some(serial) {
            self.desk.picture_panel.shot = None;
            crate::dock::reveal_registered();
            self.alert(error.to_owned(), cx)
        }
    }
    pub(super) fn picture_hotkey(&mut self, cx: &mut Ctx) {
        self.desk.picture_panel.hotkey_generation += 1;
        let generation = self.desk.picture_panel.hotkey_generation;
        if self.desk.picture_panel.hotkey.take().is_some() {
            self.notice = "全局截图快捷键已关闭".into();
            cx.notify();
            return;
        }
        let (stop, rx) = std::sync::mpsc::channel::<()>();
        self.desk.picture_panel.hotkey = Some(stop);
        let (tx, events) = async_channel::bounded(1);
        // A dedicated message queue owns the key only until the view closes
        // or the user turns it off. No keyboard hooks or clipboard listeners.
        std::thread::spawn(move || unsafe {
            let null = std::ptr::null_mut();
            let modifiers = MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT;
            // Allow a previous registration to unwind on a rapid off/on toggle.
            if RegisterHotKey(null, 1, modifiers, 65) == 0 {
                if !matches!(
                    rx.recv_timeout(Duration::from_millis(120)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
                if RegisterHotKey(null, 1, modifiers, 65) == 0 {
                    let _ = tx.try_send(false);
                    return;
                }
            }
            let mut msg = MSG::default();
            while matches!(
                rx.recv_timeout(Duration::from_millis(80)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                if PeekMessageW(&mut msg, null, WM_HOTKEY, WM_HOTKEY, PM_REMOVE) != 0 {
                    let _ = tx.try_send(true);
                }
            }
            UnregisterHotKey(null, 1);
        });
        self.notice = "编辑器打开期间可按 Ctrl + Shift + A 全局截图".into();
        cx.notify();
        cx.spawn(async move |this, cx| {
            while let Ok(ok) = events.recv().await {
                if this
                    .update(cx, |s, cx| {
                        if s.desk.picture_panel.hotkey_generation != generation {
                            return;
                        }
                        if !ok {
                            s.desk.picture_panel.hotkey = None;
                            s.alert("全局截图快捷键注册失败，可能已被占用", cx)
                        } else if s.desk.picture_panel.hotkey.is_some() {
                            s.picture_snip(cx)
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
}
