//! Keep the shell's modal OLE loop outside any live GPUI borrow.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{
    cell::Cell,
    ffi::c_void,
    ptr::{null, null_mut},
    rc::Rc,
};
use windows_sys::Win32::{
    Foundation::{HWND, RECT},
    Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST},
    System::Com::CoTaskMemFree,
    UI::{
        Shell::{
            Common::ITEMIDLIST, SHCreateDataObject, SHGetSpecialFolderLocation, SHParseDisplayName,
        },
        WindowsAndMessaging::*,
    },
};
#[link(name = "ole32")]
extern "system" {
    fn OleInitialize(p: *const c_void) -> i32;
    fn OleUninitialize();
}
#[link(name = "shell32")]
extern "system" {
    fn SHDoDragDrop(
        hwnd: HWND,
        data: *mut c_void,
        src: *mut c_void,
        effect: u32,
        done: *mut u32,
    ) -> i32;
}
struct Id(*mut ITEMIDLIST);
impl Drop for Id {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(self.0.cast()) }
    }
}
fn shell_drag(paths: Vec<String>) {
    if paths.is_empty() {
        return;
    }
    std::thread::spawn(move || unsafe {
        if OleInitialize(null()) < 0 {
            return;
        }
        struct Apartment;
        impl Drop for Apartment {
            fn drop(&mut self) {
                unsafe { OleUninitialize() }
            }
        }
        let _apt = Apartment;
        let mut desktop = Id(null_mut());
        if SHGetSpecialFolderLocation(null_mut(), 0, &mut desktop.0) < 0 {
            return;
        }
        let mut files = Vec::new();
        for path in paths {
            let name = path.encode_utf16().chain([0]).collect::<Vec<_>>();
            let mut item = Id(null_mut());
            if SHParseDisplayName(name.as_ptr(), null_mut(), &mut item.0, 0, null_mut()) < 0 {
                return;
            }
            files.push(item);
        }
        let references = files.iter().map(|i| i.0.cast_const()).collect::<Vec<_>>();
        let iid = windows_sys::core::GUID::from_u128(0x0000010e_0000_0000_c000_000000000046);
        let mut data = null_mut();
        if SHCreateDataObject(
            desktop.0,
            references.len() as u32,
            references.as_ptr(),
            null_mut(),
            &iid,
            &mut data,
        ) < 0
            || data.is_null()
        {
            return;
        }
        let mut effect = 0;
        SHDoDragDrop(null_mut(), data, null_mut(), 1, &mut effect);
        // IDataObject inherits IUnknown. Balance the successful creation above.
        let table = *(data as *const *const *const c_void);
        let release: unsafe extern "system" fn(*mut c_void) -> u32 =
            std::mem::transmute(*table.add(2));
        release(data);
    });
}
pub(super) fn drag(id: String, label: &str, paths: Vec<String>) -> impl IntoElement {
    let start = Rc::new(Cell::new(None::<Point<Pixels>>));
    let down = start.clone();
    row()
        .id(id)
        .flex_none()
        .h(px(30.))
        .px_2()
        .rounded(kit::radius())
        .text_size(kit::font(-1.))
        .bg(rgb(kit::tokens().selected))
        .text_color(gpui::rgb(kit::tokens().accent))
        .cursor_pointer().tab_index(0).focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
        .hover(|d| d.bg(rgb(kit::tokens().hover)))
        .child(label.to_string())
        .on_mouse_down(MouseButton::Left, move |e, _, cx| {
            down.set(Some(e.position));
            cx.stop_propagation()
        })
        .on_mouse_move(move |e, _, cx| {
            if !e.dragging() {
                start.set(None);
                return;
            }
            if start
                .get()
                .is_some_and(|p| (e.position - p).magnitude() > 3.0)
            {
                start.set(None);
                cx.stop_propagation();
                shell_drag(paths.clone())
            }
        })
}
pub(super) fn hwnd(w: &Window) -> isize {
    if let Some(RawWindowHandle::Win32(raw)) =
        HasWindowHandle::window_handle(w).ok().map(|h| h.as_raw())
    {
        raw.hwnd.get()
    } else {
        0
    }
}
pub(super) fn pin(w: &Window, collapsed: bool) {
    let target = hwnd(w);
    let dpi = w.scale_factor();
    std::thread::spawn(move || unsafe {
        let h = target as HWND;
        let mut pid = 0;
        GetWindowThreadProcessId(h, &mut pid);
        if h.is_null() || pid != std::process::id() {
            return;
        }
        let mut rect = RECT::default();
        if GetWindowRect(h, &mut rect) == 0 {
            return;
        }
        let monitor = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            return;
        }
        let area = info.rcWork;
        let width = ((if collapsed { 58. } else { 366. }) * dpi) as i32;
        let height =
            (((if collapsed { 146. } else { 468. }) * dpi) as i32).min(area.bottom - area.top);
        let left = (rect.right + rect.left) / 2 < (area.left + area.right) / 2;
        let x = if left { area.left } else { area.right - width };
        let y = rect.top.clamp(area.top, area.bottom - height);
        SetWindowPos(
            h,
            HWND_TOPMOST,
            x,
            y,
            width,
            height,
            SWP_ASYNCWINDOWPOS | SWP_NOACTIVATE,
        );
    });
}

pub(super) fn choose(owner: isize) -> Vec<String> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let mut buf = vec![0u16; 65536];
    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: owner as HWND,
        lpstrFile: buf.as_mut_ptr(),
        nMaxFile: buf.len() as u32,
        lpstrFilter: windows_sys::core::w!("所有文件\0*.*\0"),
        lpstrTitle: windows_sys::core::w!("添加到文件暂存岛"),
        Flags: OFN_ALLOWMULTISELECT
            | OFN_EXPLORER
            | OFN_PATHMUSTEXIST
            | OFN_FILEMUSTEXIST
            | OFN_NOCHANGEDIR
            | OFN_DONTADDTORECENT,
        ..Default::default()
    };
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return vec![];
    }
    let mut parts = buf
        .split(|c| *c == 0)
        .take_while(|s| !s.is_empty())
        .map(String::from_utf16_lossy);
    let Some(first) = parts.next() else {
        return vec![];
    };
    let mut result: Vec<_> = parts
        .map(|s| std::path::Path::new(&first).join(s).display().to_string())
        .collect();
    if result.is_empty() {
        result.push(first)
    }
    result
}
pub(super) fn move_window(w: &Window) {
    // Posting avoids entering a synchronous system move loop during a GPUI update.
    unsafe {
        windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture();
        PostMessageW(
            hwnd(w) as HWND,
            WM_SYSCOMMAND,
            (SC_MOVE | HTCAPTION) as usize,
            0,
        );
    }
}
pub(super) fn moving() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
    unsafe { GetAsyncKeyState(VK_LBUTTON as i32) < 0 }
}
