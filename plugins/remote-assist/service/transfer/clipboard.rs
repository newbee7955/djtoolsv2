//! Clipboard access occurs only inside SendClipboard or final delivery
//! after both endpoints opted in. No subscription or historical reads.
use super::*;
use image::{DynamicImage, ImageDecoder};
pub(super) enum Payload {
    Paths(Vec<String>),
    Data(Kind, Vec<u8>),
}
fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(|n| n.to_le_bytes())
        .collect()
}
fn text(buf: &[u8]) -> Result<String> {
    let s = buf
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
        .take_while(|v| *v != 0)
        .collect::<Vec<_>>();
    ensure!(!s.is_empty(), "剪贴板文字为空");
    Ok(String::from_utf16(&s)?)
}
fn dropfiles(path: &Path) -> Result<Vec<u8>> {
    let mut data = vec![0; 20];
    data[..4].copy_from_slice(&20u32.to_le_bytes());
    data[16..20].copy_from_slice(&1u32.to_le_bytes());
    data.extend(wide(path.to_str().context("本机路径编码异常")?));
    data.extend([0, 0]);
    Ok(data)
}
// Convert local DIB to normalized dimensions and uncompressed RGB. Never
// accept a peer-provided bitmap header or invoke a decoder on peer bytes.
fn pixels(data: &[u8]) -> Result<Vec<u8>> {
    let mut dec = image::codecs::bmp::BmpDecoder::new_without_file_header(Cursor::new(data))?;
    let (width, height) = dec.dimensions();
    ensure!(
        width > 0
            && height > 0
            && width <= 8192
            && height <= 8192
            && width as u64 * height as u64 * 3 + 8 <= Kind::Image.limit(),
        "图片过大"
    );
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(32 << 20);
    dec.set_limits(limits)?;
    let img = DynamicImage::from_decoder(dec)?.into_rgb8();
    let mut out = Vec::with_capacity(img.as_raw().len() + 8);
    out.extend(width.to_le_bytes());
    out.extend(height.to_le_bytes());
    out.extend(img.into_raw());
    Ok(out)
}
fn bitmap(data: &[u8]) -> Result<Vec<u8>> {
    ensure!(
        data.len() > 8 && data.len() <= Kind::Image.limit() as usize,
        "图片长度异常"
    );
    let w = u32::from_le_bytes(data[..4].try_into()?);
    let h = u32::from_le_bytes(data[4..8].try_into()?);
    ensure!(
        (1..=8192).contains(&w)
            && (1..=8192).contains(&h)
            && w as usize * h as usize * 3 + 8 == data.len(),
        "图片尺寸异常"
    );
    let mut out = Cursor::new(Vec::new());
    image::codecs::bmp::BmpEncoder::new(&mut out).encode(
        &data[8..],
        w,
        h,
        image::ExtendedColorType::Rgb8,
    )?;
    let mut dib = out.into_inner();
    dib.drain(..14);
    Ok(dib)
}
pub(super) fn publish(kind: Kind, data: Vec<u8>) -> Result<()> {
    match kind {
        Kind::Image => platform::write(8, &bitmap(&data)?),
        Kind::Text => {
            let text = std::str::from_utf8(&data)?;
            ensure!(!text.is_empty() && !text.contains('\0'), "无效文字");
            platform::write(13, &wide(text))
        }
        _ => bail!("剪贴板类型不匹配"),
    }
}
pub(super) fn publish_path(path: &Path) -> Result<()> {
    platform::write(15, &dropfiles(path)?)
}
pub(super) fn read(mask: u8) -> Result<Payload> {
    platform::read(mask)
}

#[cfg(not(test))]
mod platform {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::{GlobalFree, HWND},
        System::{DataExchange::*, Memory::*},
        UI::{
            Shell::DragQueryFileW,
            WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
        },
    };
    struct Open;
    impl Open {
        fn new(owner: HWND) -> Result<Self> {
            ensure!(unsafe { OpenClipboard(owner) } != 0, "剪贴板正忙，请重试");
            Ok(Self)
        }
    }
    impl Drop for Open {
        fn drop(&mut self) {
            unsafe {
                CloseClipboard();
            }
        }
    }
    fn available(format: u32) -> bool {
        format != 0 && unsafe { IsClipboardFormatAvailable(format) } != 0
    }
    fn bytes(format: u32, limit: usize) -> Result<Vec<u8>> {
        unsafe {
            let h = GetClipboardData(format);
            ensure!(!h.is_null(), "剪贴板数据不可用");
            let len = GlobalSize(h);
            ensure!((1..=limit).contains(&len), "剪贴板内容超过大小限制");
            let p = GlobalLock(h).cast::<u8>();
            ensure!(!p.is_null(), "无法读取剪贴板");
            let data = std::slice::from_raw_parts(p, len).to_vec();
            GlobalUnlock(h);
            Ok(data)
        }
    }
    pub(super) fn read(mask: u8) -> Result<Payload> {
        let guard = Open::new(null_mut())?;
        let flag = |name: &str| unsafe {
            RegisterClipboardFormatW(name.encode_utf16().chain([0]).collect::<Vec<_>>().as_ptr())
        };
        let allow = flag("CanIncludeInClipboardHistory");
        ensure!(
            !available(flag("ExcludeClipboardContentFromMonitorProcessing"))
                && (!available(allow) || bytes(allow, 4096)?.starts_with(&1u32.to_le_bytes())),
            "来源应用已将内容标记为私密"
        );
        if available(15) {
            ensure!(mask & PATHS != 0, "双方须允许剪贴板文件");
            let mut paths = Vec::new();
            unsafe {
                let h = GetClipboardData(15);
                ensure!(!h.is_null(), "剪贴板文件不可用");
                let count = DragQueryFileW(h, u32::MAX, null_mut(), 0);
                ensure!(
                    (1..=MAX_FILES as u32).contains(&count),
                    "每批最多 24 个文件"
                );
                for index in 0..count {
                    let len = DragQueryFileW(h, index, null_mut(), 0);
                    ensure!((1..32768).contains(&len), "文件路径长度异常");
                    let mut buf = vec![0; len as usize + 1];
                    ensure!(
                        DragQueryFileW(h, index, buf.as_mut_ptr(), len + 1) == len,
                        "文件路径已更改"
                    );
                    paths.push(String::from_utf16(&buf[..len as usize])?);
                }
            }
            return Ok(Payload::Paths(paths));
        }
        if available(8) {
            ensure!(mask & IMAGE != 0, "双方须允许剪贴板图片");
            let bytes = bytes(8, 32 << 20)?;
            drop(guard);
            return Ok(Payload::Data(Kind::Image, pixels(&bytes)?));
        }
        ensure!(
            available(13) && mask & TEXT != 0,
            "剪贴板为空，或双方未允许该类型"
        );
        let bytes = bytes(13, 2 << 20)?;
        drop(guard);
        Ok(Payload::Data(Kind::Text, text(&bytes)?.into_bytes()))
    }
    pub(super) fn write(format: u32, bytes: &[u8]) -> Result<()> {
        let class: Vec<u16> = format!(
            "Doujiao2.Native.{}.{}",
            crate::bridge::profile()?,
            crate::ID
        )
        .encode_utf16()
        .chain([0])
        .collect();
        unsafe {
            let owner = FindWindowW(class.as_ptr(), null_mut());
            let mut pid = 0;
            ensure!(
                !owner.is_null()
                    && GetWindowThreadProcessId(owner, &mut pid) != 0
                    && pid == std::process::id(),
                "协助窗口已关闭"
            );
            let _guard = Open::new(owner)?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
            ensure!(!mem.is_null(), "分配剪贴板内存失败");
            let ptr = GlobalLock(mem).cast::<u8>();
            if ptr.is_null() {
                GlobalFree(mem);
                bail!("剪贴板内存不可写");
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            GlobalUnlock(mem);
            if EmptyClipboard() == 0 || SetClipboardData(format, mem).is_null() {
                GlobalFree(mem);
                bail!("剪贴板更新失败");
            }
        }
        Ok(())
    }
}
#[cfg(test)]
pub(super) mod platform {
    use super::*;
    use std::cell::RefCell;
    thread_local! {
        pub(in super::super) static LAST:RefCell<Option<(u32,Vec<u8>)>>=const{RefCell::new(None)};
        pub(in super::super) static SOURCE:RefCell<Option<Payload>>=const{RefCell::new(None)};
    }
    pub(super) fn read(_: u8) -> Result<Payload> {
        SOURCE.with(|s| s.take().context("empty mock clipboard"))
    }
    pub(super) fn write(fmt: u32, data: &[u8]) -> Result<()> {
        LAST.with(|s| s.replace(Some((fmt, data.to_vec()))));
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_clipboard_codecs() -> Result<()> {
        let mut data = vec![2, 0, 0, 0, 1, 0, 0, 0];
        data.extend([1, 2, 3, 121, 0, 255]);
        assert_eq!(pixels(&bitmap(&data)?)?, data);
        assert!(bitmap(&[255; 50]).is_err());
        assert_eq!(text(&wide("中文\nsecond line"))?, "中文\nsecond line");
        Ok(())
    }
}
