use super::*;
use std::ptr::null_mut;
use windows_sys::Win32::{
    Foundation::{CloseHandle, GlobalFree, HWND},
    System::{DataExchange::*, Memory::*, Threading::*},
    UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
};
struct Clipboard;
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
fn open(owner: HWND) -> Result<Clipboard> {
    for _ in 0..6 {
        if unsafe { OpenClipboard(owner) } != 0 {
            return Ok(Clipboard);
        }
        std::thread::sleep(std::time::Duration::from_millis(12));
    }
    anyhow::bail!("剪贴板正在使用")
}
fn source(hwnd: HWND) -> (String, u32) {
    if hwnd.is_null() {
        return (String::new(), 0);
    }
    let mut pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return (String::new(), pid);
        }
        let mut path = [0u16; 1024];
        let mut n = path.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, path.as_mut_ptr(), &mut n);
        CloseHandle(handle);
        if ok == 0 {
            return (String::new(), pid);
        }
        (
            String::from_utf16_lossy(&path[..n as usize])
                .rsplit('\\')
                .next()
                .unwrap_or("")
                .to_owned(),
            pid,
        )
    }
}
fn format(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(name.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr()) }
}
// Only call while the clipboard is open. Copy out before processing.
fn bytes(fmt: u32, limit: usize) -> Option<Vec<u8>> {
    unsafe {
        if fmt == 0 || IsClipboardFormatAvailable(fmt) == 0 {
            return None;
        }
        let h = GetClipboardData(fmt);
        if h.is_null() {
            return None;
        }
        let n = GlobalSize(h);
        if n == 0 || n > limit {
            return None;
        }
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            return None;
        }
        let result = std::slice::from_raw_parts(ptr.cast::<u8>(), n).to_vec();
        GlobalUnlock(h);
        Some(result)
    }
}
fn png_from_dib(dib: &[u8]) -> Result<Vec<u8>> {
    ensure!(dib.len() >= 40, "无效图片");
    let mut dec =
        image::codecs::bmp::BmpDecoder::new_without_file_header(std::io::Cursor::new(dib))?;
    use image::ImageDecoder;
    ensure!(dec.total_bytes() <= 96 << 20, "图片过大");
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(96 << 20);
    dec.set_limits(limits)?;
    let img = image::DynamicImage::from_decoder(dec)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}
pub(super) fn read(
    idx: &Index,
    seq: u32,
    foreground: isize,
) -> Result<Option<(Vec<u8>, bool, String)>> {
    let _clip = open(null_mut())?;
    let current = || unsafe { GetClipboardSequenceNumber() == seq };
    if !current() {
        return Ok(None);
    }
    let (owner, pid) = source(unsafe { GetClipboardOwner() });
    let (focus, _) = source(foreground as HWND);
    if pid == std::process::id() || !permitted(idx, &owner, &focus) {
        return Ok(None);
    }
    let app = if owner.is_empty() { focus } else { owner };
    let exclude = format("ExcludeClipboardContentFromMonitorProcessing");
    let allow = format("CanIncludeInClipboardHistory");
    if unsafe { IsClipboardFormatAvailable(exclude) != 0 }
        || (unsafe { IsClipboardFormatAvailable(allow) != 0 }
            && !bytes(allow, 4096).is_some_and(|b| b.starts_with(&1u32.to_le_bytes())))
    {
        return Ok(None);
    }
    let png = bytes(format("PNG"), 4 << 20);
    let dib = if png.is_none() {
        bytes(8, 96 << 20)
    } else {
        None
    };
    let text = if png.is_none() && dib.is_none() {
        bytes(13, 3 << 20)
    } else {
        None
    };
    if !current() {
        return Ok(None);
    }
    drop(_clip);
    if let Some(png) = png {
        if png.starts_with(b"\x89PNG\r\n\x1a\n") {
            return Ok(Some((png, true, app)));
        }
    }
    if let Some(dib) = dib {
        return Ok(Some((png_from_dib(&dib)?, true, app)));
    }
    let Some(text) = text else { return Ok(None) };
    let s = text
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&v| v != 0)
        .collect::<Vec<_>>();
    Ok(Some((
        String::from_utf16_lossy(&s).into_bytes(),
        false,
        app,
    )))
}
pub(super) fn copy_text(text: &str) -> Result<()> {
    let class: Vec<_> = format!(
        "Doujiao2.Native.{}.{}",
        crate::bridge::profile()?,
        crate::ID
    )
    .encode_utf16()
    .chain([0])
    .collect();
    let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let owner = FindWindowW(class.as_ptr(), null_mut());
        ensure!(source(owner).1 == std::process::id(), "窗口已关闭");
        let _clip = open(owner)?;
        let h = GlobalAlloc(GMEM_MOVEABLE, text.len() * 2);
        ensure!(!h.is_null(), "剪贴板内存不足");
        let ptr = GlobalLock(h);
        if ptr.is_null() {
            GlobalFree(h);
            anyhow::bail!("剪贴板不可写")
        }
        std::ptr::copy_nonoverlapping(text.as_ptr(), ptr.cast(), text.len());
        GlobalUnlock(h);
        if EmptyClipboard() == 0 || SetClipboardData(13, h).is_null() {
            GlobalFree(h);
            anyhow::bail!("复制失败")
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dib_import() -> Result<()> {
        let mut f = std::io::Cursor::new(vec![]);
        image::DynamicImage::new_rgb8(80, 50).write_to(&mut f, image::ImageFormat::Bmp)?;
        let bytes = png_from_dib(&f.into_inner()[14..])?;
        assert_eq!(image::load_from_memory(&bytes)?.width(), 80);
        assert!(png_from_dib(&[9; 5]).is_err());
        Ok(())
    }
}
