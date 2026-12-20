//! Native boundary for the editor's transient overlay. The test build never
//! reads a screen or opens the clipboard. No timers watch clipboard changes.
use super::pixels::Area;
use anyhow::{bail, ensure, Context, Result};
use gpui::Window;
use image::{ImageFormat, RgbaImage};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{io::Cursor, ptr::null_mut};
use windows_sys::Win32::{Foundation::POINT, Graphics::Gdi::*, UI::WindowsAndMessaging::*};

pub(in super::super) struct Screen {
    pub origin: (i32, i32),
    pub pixels: RgbaImage,
}
pub(super) fn handle(w: &Window) -> isize {
    match HasWindowHandle::window_handle(w).map(|v| v.as_raw()) {
        Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
        _ => 0,
    }
}
pub(super) fn place(w: &Window, origin: (i32, i32), width: i32, height: i32) {
    let handle = handle(w);
    // Apply physical coordinates after GPUI has finished creating the popup,
    // including secondary displays to the left of the primary monitor.
    std::thread::spawn(move || unsafe {
        let hwnd = handle as _;
        let mut pid = 0;
        if GetWindowThreadProcessId(hwnd, &mut pid) == 0 || pid != std::process::id() {
            return;
        }
        SetWindowLongW(
            hwnd,
            GWL_STYLE,
            (WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN) as i32,
        );
        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            origin.0,
            origin.1,
            width,
            height,
            SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
        SetForegroundWindow(hwnd);
    });
}

#[cfg(not(feature = "snip-fixture"))]
pub(in super::super) fn capture() -> Result<Screen> {
    unsafe {
        let mut cursor = POINT::default();
        ensure!(GetCursorPos(&mut cursor) != 0, "无法获取鼠标所在屏幕");
        let display = MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as _,
            ..Default::default()
        };
        ensure!(
            GetMonitorInfoW(display, &mut info) != 0,
            "读取显示器区域失败"
        );
        let r = info.rcMonitor;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        ensure!(
            w > 0 && h > 0 && w <= 16384 && h <= 16384 && w * h <= 32_000_000,
            "显示器分辨率超出截图上限"
        );
        let screen = GetDC(null_mut());
        ensure!(!screen.is_null(), "无法读取屏幕，请确认桌面可见");
        let mem = CreateCompatibleDC(screen);
        let bitmap_info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as _,
                biWidth: w,
                biHeight: -h,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = null_mut();
        let bitmap = CreateDIBSection(
            screen,
            &bitmap_info,
            DIB_RGB_COLORS,
            &mut data,
            null_mut(),
            0,
        );
        let result = (|| -> Result<Screen> {
            ensure!(
                !mem.is_null() && !bitmap.is_null() && !data.is_null(),
                "无法分配截图画布"
            );
            let old = SelectObject(mem, bitmap);
            ensure!(!old.is_null(), "无法初始化截图画布");
            let ok = BitBlt(mem, 0, 0, w, h, screen, r.left, r.top, SRCCOPY | CAPTUREBLT);
            GdiFlush();
            SelectObject(mem, old);
            ensure!(ok != 0, "截取显示器内容失败");
            let mut bytes =
                std::slice::from_raw_parts(data.cast::<u8>(), (w * h * 4) as usize).to_vec();
            for p in bytes.chunks_exact_mut(4) {
                p.swap(0, 2);
                p[3] = 255;
            }
            Ok(Screen {
                origin: (r.left, r.top),
                pixels: RgbaImage::from_raw(w as _, h as _, bytes).context("截图数据无效")?,
            })
        })();
        if !bitmap.is_null() {
            DeleteObject(bitmap);
        }
        if !mem.is_null() {
            DeleteDC(mem);
        }
        ReleaseDC(null_mut(), screen);
        result
    }
}

#[cfg(feature = "snip-fixture")]
pub(in super::super) fn capture() -> Result<Screen> {
    Ok(Screen {
        origin: (24, 24),
        pixels: RgbaImage::from_fn(1200, 760, |x, y| {
            let cell = if (x / 8 + y / 8) % 2 == 0 { 38 } else { 0 };
            image::Rgba([
                28 + cell + (x / 18) as u8,
                78 + cell + (y / 9) as u8,
                132 + cell,
                255,
            ])
        }),
    })
}

pub(super) fn png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

#[cfg(not(feature = "snip-fixture"))]
pub(super) fn copy(owner: isize, img: &RgbaImage) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
    };
    // CF_DIB uses a BITMAPINFOHEADER followed by packed BGRA rows.
    let header = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as _,
        biWidth: img.width() as _,
        biHeight: -(img.height() as i32),
        biPlanes: 1,
        biBitCount: 32,
        biSizeImage: img.len() as _,
        ..Default::default()
    };
    unsafe {
        let handle = owner as _;
        let mut pid = 0;
        ensure!(
            GetWindowThreadProcessId(handle, &mut pid) != 0 && pid == std::process::id(),
            "截图窗口已关闭"
        );
        let mem = GlobalAlloc(GMEM_MOVEABLE, header.biSize as usize + img.len());
        ensure!(!mem.is_null(), "无法分配剪贴板内存");
        let ptr = GlobalLock(mem).cast::<u8>();
        if ptr.is_null() {
            GlobalFree(mem);
            bail!("无法写入剪贴板内存")
        }
        ptr.cast::<BITMAPINFOHEADER>().write(header);
        let dst = std::slice::from_raw_parts_mut(ptr.add(header.biSize as usize), img.len());
        dst.copy_from_slice(img.as_raw());
        for px in dst.chunks_exact_mut(4) {
            px.swap(0, 2)
        }
        GlobalUnlock(mem);
        if OpenClipboard(handle) == 0 {
            GlobalFree(mem);
            bail!("剪贴板正忙，请重试")
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(8, mem).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
            bail!("复制图片失败")
        }
    }
    Ok(())
}

#[cfg(feature = "snip-fixture")]
pub(super) fn copy(_: isize, img: &RgbaImage) -> Result<()> {
    std::fs::write(
        crate::bridge::profile_root()?.join("SIMULATED-SNIP.png"),
        png(img)?,
    )?;
    Ok(())
}

pub(super) fn save(owner: isize, img: &RgbaImage) -> Result<bool> {
    #[cfg(not(feature = "snip-fixture"))]
    let Some(path) = crate::dialog::file(owner, true, "png", "").map(std::path::PathBuf::from) else {
        return Ok(false);
    };
    #[cfg(feature = "snip-fixture")]
    let path = crate::bridge::profile_root()?.join("SIMULATED-SAVE.png");
    ensure!(
        path.extension()
            .is_some_and(|s| s.eq_ignore_ascii_case("png")),
        "请使用 .png 扩展名"
    );
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().context("无效路径")?)?;
    img.write_to(tmp.as_file_mut(), ImageFormat::Png)?;
    tmp.persist_noclobber(path)
        .context("无法保存，请选择可写目录和新文件名")?;
    Ok(true)
}
