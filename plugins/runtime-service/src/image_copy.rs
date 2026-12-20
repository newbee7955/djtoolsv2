//! Decode on demand in the owning controller. Keep original-size pixels
//! off the renderer pipe and publish a standard, uncompressed Windows DIB.
use anyhow::{ensure, Result};
use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
use std::io::Cursor;

fn dib(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(
        u64::from(width) * u64::from(height) <= 32_000_000
            && decoder.total_bytes() <= 128 * 1024 * 1024,
        "图片解码尺寸超过限制"
    );
    let orientation = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    let mut bmp = Cursor::new(Vec::new());
    img.into_rgba8().write_to(&mut bmp, ImageFormat::Bmp)?;
    let mut data = bmp.into_inner();
    ensure!(data.starts_with(b"BM") && data.len() >= 54, "图片格式无效");
    data.drain(..14); // BITMAPFILEHEADER is not part of CF_DIB.
    Ok(data)
}
pub(super) fn original(bytes: &[u8]) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
        UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
    };
    let data = dib(bytes)?;
    let name = format!(
        "Doujiao2.Native.{}.{}",
        crate::bridge::profile()?,
        crate::ID
    );
    let class: Vec<_> = name.encode_utf16().chain([0]).collect();
    // Use our own message window as the clipboard owner. The OS owns the
    // memory only after SetClipboardData succeeds.
    unsafe {
        let owner = FindWindowW(class.as_ptr(), std::ptr::null());
        let mut pid = 0;
        ensure!(
            !owner.is_null()
                && GetWindowThreadProcessId(owner, &mut pid) != 0
                && pid == std::process::id(),
            "窗口已关闭，请重新打开照片"
        );
        let memory = GlobalAlloc(GMEM_MOVEABLE, data.len());
        ensure!(!memory.is_null(), "分配剪贴板内存失败");
        let ptr = GlobalLock(memory).cast::<u8>();
        if ptr.is_null() {
            GlobalFree(memory);
            anyhow::bail!("锁定剪贴板内存失败");
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        GlobalUnlock(memory);
        if OpenClipboard(owner) == 0 {
            GlobalFree(memory);
            anyhow::bail!("系统剪贴板正忙，请重试");
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(8, memory).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(memory);
            anyhow::bail!("复制图片失败");
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_keeps_dimensions_without_file_header() -> Result<()> {
        let mut png = Cursor::new(Vec::new());
        DynamicImage::new_rgba8(2048, 17).write_to(&mut png, ImageFormat::Png)?;
        let data = dib(png.get_ref())?;
        assert_eq!(&data[4..8], &2048i32.to_le_bytes());
        assert_eq!(&data[8..12], &17i32.to_le_bytes());
        assert!(dib(b"invalid").is_err());
        Ok(())
    }
}
