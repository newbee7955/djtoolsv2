//! Offline recognition of explicitly supplied image bytes only. No arbitrary
//! URL or path is accessible directly from remote MCP calls.
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use png::ColorType;
use windows::{
    Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap},
    Media::Ocr::OcrEngine,
    Storage::Streams::DataWriter,
};

pub(crate) fn available() -> bool {
    OcrEngine::AvailableRecognizerLanguages()
        .and_then(|v| v.Size())
        .is_ok_and(|n| n != 0)
}

pub(crate) fn available_languages() -> Vec<String> {
    let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() else {
        return Vec::new();
    };
    let Ok(count) = langs.Size() else {
        return Vec::new();
    };
    let mut list = Vec::with_capacity(count as usize);
    for i in 0..count {
        if let Ok(lang) = langs.GetAt(i) {
            if let Ok(tag) = lang.LanguageTag() {
                list.push(tag.to_string());
            }
        }
    }
    list.sort_by_key(|tag| {
        let low = tag.to_ascii_lowercase();
        let pri = if low.starts_with("zh") {
            0
        } else if low.starts_with("en") {
            1
        } else {
            2
        };
        (pri, low)
    });
    list
}

fn png_grayscale(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    let mut decoder =
        png::Decoder::new_with_limits(std::io::Cursor::new(bytes), png::Limits { bytes: 64 << 20 });
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().context("请选择有效的图片文件")?;
    let (w, h) = reader.info().size();
    ensure!(
        w > 0
            && h > 0
            && w <= 4096
            && h <= 4096
            && w * h <= 12_000_000
            && reader.info().animation_control.is_none(),
        "请使用 4096 边长、1200 万像素以内的静态图片"
    );
    let mut pixels = vec![0; reader.output_buffer_size().context("图片尺寸无效")?];
    let frame = reader.next_frame(&mut pixels)?;
    let mut gray = Vec::with_capacity((w * h) as usize);
    for pixel in pixels[..frame.buffer_size()].chunks_exact(frame.color_type.samples()) {
        let (v, a) = match frame.color_type {
            ColorType::Grayscale => (pixel[0] as u32, 255),
            ColorType::GrayscaleAlpha => (pixel[0] as u32, pixel[1] as u32),
            ColorType::Rgb | ColorType::Rgba => {
                let luma = (u32::from(pixel[0]) * 77
                    + u32::from(pixel[1]) * 150
                    + u32::from(pixel[2]) * 29)
                    >> 8;
                (luma, u32::from(*pixel.get(3).unwrap_or(&255)))
            }
            ColorType::Indexed => anyhow::bail!("无法解码图像颜色"),
        };
        gray.push(((v * a + 255 * (255 - a)) / 255) as u8);
    }
    Ok((w, h, gray))
}

#[cfg(any(
    feature = "settings",
    feature = "album",
    feature = "knowledge",
    feature = "samba"
))]
fn image_grayscale(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return png_grayscale(bytes);
    }
    let dyn_img = image::load_from_memory(bytes).context("请选择有效的图片文件")?;
    let w = dyn_img.width();
    let h = dyn_img.height();
    ensure!(
        w > 0 && h > 0 && w <= 4096 && h <= 4096 && w * h <= 12_000_000,
        "请使用 4096 边长、1200 万像素以内的图片"
    );
    let rgba = dyn_img.into_rgba8();
    let mut gray = Vec::with_capacity((w * h) as usize);
    for p in rgba.pixels() {
        let luma = (u32::from(p[0]) * 77 + u32::from(p[1]) * 150 + u32::from(p[2]) * 29) >> 8;
        let a = u32::from(p[3]);
        gray.push(((luma * a + 255 * (255 - a)) / 255) as u8);
    }
    Ok((w, h, gray))
}

#[cfg(not(any(
    feature = "settings",
    feature = "album",
    feature = "knowledge",
    feature = "samba"
)))]
fn image_grayscale(bytes: &[u8]) -> Result<(u32, u32, Vec<u8>)> {
    png_grayscale(bytes)
}

fn grayscale(input: &str) -> Result<(u32, u32, Vec<u8>)> {
    ensure!(input.len() <= 4 * 1024 * 1024, "PNG 图片大小不能超过 3 MiB");
    let raw = STANDARD
        .decode(input)
        .context("请输入 Base64 编码的 PNG 图片")?;
    image_grayscale(&raw)
}

pub(crate) fn recognize_bytes(bytes: &[u8], preferred_lang: Option<&str>) -> Result<String> {
    let (w, h, gray) = image_grayscale(bytes)?;
    recognize_gray(w, h, &gray, preferred_lang)
}

pub(crate) fn recognize_with_lang(input: &str, preferred_lang: Option<&str>) -> Result<String> {
    let (w, h, gray) = grayscale(input)?;
    recognize_gray(w, h, &gray, preferred_lang)
}

fn recognize_gray(w: u32, h: u32, gray: &[u8], preferred_lang: Option<&str>) -> Result<String> {
    ensure!(
        w.max(h) <= OcrEngine::MaxImageDimension()?,
        "图片过大，请裁剪后重试"
    );
    let langs = OcrEngine::AvailableRecognizerLanguages()?;
    let preferred = preferred_lang
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let mut choices = Vec::new();
    for index in 0..langs.Size()? {
        let lang = langs.GetAt(index)?;
        let tag = lang.LanguageTag()?.to_string().to_ascii_lowercase();
        let priority = if let Some(ref want) = preferred {
            if tag == *want {
                0
            } else if tag.starts_with(want.as_str()) || want.starts_with(tag.as_str()) {
                1
            } else if tag.starts_with("zh") {
                2
            } else if tag.starts_with("en") {
                3
            } else {
                4
            }
        } else if tag.starts_with("zh") {
            0
        } else if tag.starts_with("en") {
            1
        } else {
            2
        };
        choices.push((priority, lang));
    }
    let (_, lang) = choices
        .into_iter()
        .min_by_key(|(priority, _)| *priority)
        .context("请在 Windows 语言选项中安装文字识别功能")?;
    let engine = OcrEngine::TryCreateFromLanguage(&lang)?;
    let writer = DataWriter::new()?;
    writer.WriteBytes(gray)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &writer.DetachBuffer()?,
        BitmapPixelFormat::Gray8,
        w as i32,
        h as i32,
    )?;
    let result = engine.RecognizeAsync(&bitmap)?.join()?;
    let lines = result.Lines()?;
    let mut output = Vec::new();
    for i in 0..lines.Size()? {
        output.push(lines.GetAt(i)?.Text()?.to_string());
    }
    let text = output.join("\n");
    ensure!(text.len() <= 256 * 1024, "识别结果过长，请裁剪图片");
    Ok(text)
}

pub(crate) fn recognize(input: &str) -> Result<String> {
    recognize_with_lang(input, None)
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}
pub(super) fn capture_region(input: &str) -> Result<Vec<u8>> {
    capture(Some(
        serde_json::from_str(input).context("请输入区域 JSON，包含 x、y、width、height")?,
    ))
}
pub(crate) fn capture_primary_screen_png() -> Result<Vec<u8>> {
    capture(None)
}
fn capture(region: Option<Region>) -> Result<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        BitBlt, CreateCompatibleBitmap, CreateCompatibleDC, DeleteDC, DeleteObject, GetDC,
        GetDIBits, ReleaseDC, SelectObject, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
        SRCCOPY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN};
    struct ScreenDc(windows_sys::Win32::Graphics::Gdi::HDC);
    impl Drop for ScreenDc {
        fn drop(&mut self) {
            unsafe {
                ReleaseDC(std::ptr::null_mut(), self.0);
            }
        }
    }
    struct MemDc(windows_sys::Win32::Graphics::Gdi::HDC);
    impl Drop for MemDc {
        fn drop(&mut self) {
            unsafe {
                DeleteDC(self.0);
            }
        }
    }
    struct GdiObj(windows_sys::Win32::Graphics::Gdi::HGDIOBJ);
    impl Drop for GdiObj {
        fn drop(&mut self) {
            unsafe {
                DeleteObject(self.0);
            }
        }
    }

    let width = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let height = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let bounds = (width, height);
    let Region {
        x,
        y,
        width,
        height,
    } = region.unwrap_or(Region {
        x: 0,
        y: 0,
        width,
        height,
    });
    ensure!(
        x >= 0
            && y >= 0
            && width > 0
            && height > 0
            && x.checked_add(width).is_some_and(|v| v <= bounds.0)
            && y.checked_add(height).is_some_and(|v| v <= bounds.1),
        "截图区域超出主屏幕"
    );
    ensure!(
        width <= 8192 && height <= 8192,
        "主屏幕分辨率超出安全截屏范围"
    );

    let screen = unsafe { GetDC(std::ptr::null_mut()) };
    ensure!(!screen.is_null(), "无法获取屏幕图形上下文");
    let _screen_guard = ScreenDc(screen);

    let mem = unsafe { CreateCompatibleDC(screen) };
    ensure!(!mem.is_null(), "无法创建内存图形上下文");
    let _mem_guard = MemDc(mem);

    let bmp = unsafe { CreateCompatibleBitmap(screen, width, height) };
    ensure!(!bmp.is_null(), "无法创建屏幕位图");
    let _bmp_guard = GdiObj(bmp as _);

    let prev = unsafe { SelectObject(mem, bmp as _) };
    ensure!(!prev.is_null(), "无法选定位图对象");
    let copied = unsafe { BitBlt(mem, 0, 0, width, height, screen, x, y, SRCCOPY) };
    unsafe { SelectObject(mem, prev) };
    ensure!(copied != 0, "屏幕图像复制失败");

    let mut bi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width,
            biHeight: -height, // top-down
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    let rows = unsafe {
        GetDIBits(
            mem,
            bmp,
            0,
            height as u32,
            bgra.as_mut_ptr() as *mut _,
            &mut bi,
            DIB_RGB_COLORS,
        )
    };
    ensure!(rows != 0, "读取屏幕像素数据失败");
    for px in bgra.chunks_exact_mut(4) {
        px.swap(0, 2);
        px[3] = 255;
    }

    let mut png_bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut png_bytes, width as u32, height as u32);
        encoder.set_color(ColorType::Rgba);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&bgra)?;
    }
    Ok(png_bytes)
}

pub(crate) fn write_clipboard_text(text: &str) -> Result<()> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::{
        DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
        Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
    };
    ensure!(text.len() <= 256 * 1024, "写入剪贴板文本不能超过 256 KiB");
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let byte_len = wide.len() * std::mem::size_of::<u16>();
    unsafe {
        let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len);
        ensure!(!hmem.is_null(), "分配剪贴板内存失败");
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            anyhow::bail!("锁定剪贴板内存失败");
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            GlobalFree(hmem);
            anyhow::bail!("无法打开系统剪贴板");
        }
        EmptyClipboard();
        // CF_UNICODETEXT == 13. On success the clipboard owns `hmem`.
        let placed = SetClipboardData(13, hmem);
        CloseClipboard();
        if placed.is_null() {
            GlobalFree(hmem);
            anyhow::bail!("写入系统剪贴板失败");
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn synthetic_png_uses_windows_ocr_when_installed() -> Result<()> {
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, 320, 120);
        encoder.set_color(ColorType::Grayscale);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(&vec![255; 320 * 120])?;
    }
    let encoded = STANDARD.encode(bytes);
    let (w, h, pixels) = grayscale(&encoded)?;
    assert_eq!((w, h, pixels.len()), (320, 120, 38400));
    if available() {
        assert_eq!(recognize(&encoded)?, "");
        println!("Windows OCR processed a synthetic image");
    }
    Ok(())
}
