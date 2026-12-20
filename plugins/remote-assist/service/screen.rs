//! A capture worker owns one reusable DIB for the approved display. It only
//! samples on request from a live, visible sharing session. No queued desktop
//! history, no hooks and no capture while waiting for consent.
use super::*;
use std::{
    hash::{DefaultHasher, Hasher},
    ptr::null_mut,
    sync::mpsc::{sync_channel, Receiver, SyncSender},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    UI::{HiDpi::*, WindowsAndMessaging::*},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub ordinal: u32,
}
impl Area {
    pub fn id(&self) -> String {
        format!(
            "DISPLAY{} · {}×{} @ {},{}",
            self.ordinal, self.w, self.h, self.x, self.y
        )
    }
    pub fn size(&self, quality: u8) -> (i32, i32) {
        let (max, limit) = match quality {
            0 => (960, 600),
            2 => (1920, 1200),
            _ => (1366, 800),
        };
        let scale = (max as f64 / self.w as f64)
            .min(limit as f64 / self.h as f64)
            .min(1.);
        (
            ((self.w as f64 * scale) as i32 & !3).max(4),
            ((self.h as f64 * scale) as i32).max(1),
        )
    }
    pub fn point(&self, x: u16, y: u16) -> (i32, i32) {
        let convert = |p: u16, w: i32| ((p as i64 * (w - 1) as i64 + 32767) / 65535) as i32;
        (self.x + convert(x, self.w), self.y + convert(y, self.h))
    }
}
pub(super) struct Dpi(DPI_AWARENESS_CONTEXT);
impl Dpi {
    pub fn enter() -> Self {
        Self(unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) })
    }
}
impl Drop for Dpi {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.0);
            }
        }
    }
}
pub(super) fn displays() -> Vec<Area> {
    unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, ptr: LPARAM) -> i32 {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as _;
        if GetMonitorInfoW(m, &mut info.monitorInfo) != 0 {
            let r = info.monitorInfo.rcMonitor;
            let id = String::from_utf16_lossy(&info.szDevice)
                .trim_end_matches('\0')
                .rsplit("DISPLAY")
                .next()
                .and_then(|s| s.parse().ok())
                .unwrap_or(m as usize as u32);
            if r.right > r.left && r.bottom > r.top {
                (*(ptr as *mut Vec<Area>)).push(Area {
                    x: r.left,
                    y: r.top,
                    w: r.right - r.left,
                    h: r.bottom - r.top,
                    ordinal: id,
                });
            }
        }
        1
    }
    let _dpi = Dpi::enter();
    let mut entries: Vec<Area> = vec![];
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null_mut(),
            Some(collect),
            (&mut entries as *mut Vec<Area>) as isize,
        );
    }
    entries.sort_by_key(|v| v.ordinal);
    entries
}
pub(super) fn find(id: &str) -> Result<Area> {
    #[cfg(test)]
    if id == "synthetic-display" {
        return Ok(Area {
            x: 0,
            y: 0,
            w: 16,
            h: 16,
            ordinal: u32::MAX,
        });
    }
    displays()
        .into_iter()
        .find(|d| d.id() == id)
        .context("所选显示器已变更，请重新授权")
}
struct Dib {
    source: HDC,
    target: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bytes: *mut u8,
    area: Area,
    w: i32,
    h: i32,
    quality: u8,
    last: u64,
    last_sent: Instant,
}
impl Drop for Dib {
    fn drop(&mut self) {
        unsafe {
            if !self.old.is_null() {
                SelectObject(self.target, self.old);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.target.is_null() {
                DeleteDC(self.target);
            }
            if !self.source.is_null() {
                ReleaseDC(null_mut(), self.source);
            }
        }
    }
}
fn encode(pixels: &mut [u8], w: i32, h: i32, q: u8) -> Result<Vec<u8>> {
    ensure!(
        pixels.len() == w as usize * h as usize * 3,
        "帧缓冲尺寸无效"
    );
    for p in pixels.chunks_exact_mut(3) {
        p.swap(0, 2);
    }
    let mut jpeg = Vec::with_capacity(pixels.len() / 8);
    image::codecs::jpeg::JpegEncoder::new_with_quality(
        &mut jpeg,
        match q {
            0 => 46,
            2 => 84,
            _ => 66,
        },
    )
    .encode(pixels, w as _, h as _, image::ExtendedColorType::Rgb8)?;
    ensure!(jpeg.len() <= 1536 * 1024, "画面数据过大，请降低画质");
    Ok(jpeg)
}
impl Dib {
    fn new(area: Area, quality: u8, mobile: bool) -> Result<Self> {
        let (w, h) = if mobile {
            mobile_size(area, quality)
        } else {
            area.size(quality)
        };
        let mut frame = Self {
            source: null_mut(),
            target: null_mut(),
            bitmap: null_mut(),
            old: null_mut(),
            bytes: null_mut(),
            area,
            w,
            h,
            quality,
            last: 0,
            last_sent: Instant::now() - Duration::from_secs(3),
        };
        unsafe {
            frame.source = GetDC(null_mut());
            ensure!(!frame.source.is_null(), "系统未授权共享当前桌面");
            frame.target = CreateCompatibleDC(frame.source);
            ensure!(!frame.target.is_null(), "无法创建共享画布");
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biBitCount: 24,
                    biPlanes: 1,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut raw = null_mut();
            frame.bitmap =
                CreateDIBSection(frame.source, &info, DIB_RGB_COLORS, &mut raw, null_mut(), 0);
            ensure!(
                !frame.bitmap.is_null() && !raw.is_null(),
                "无法分配共享画布"
            );
            frame.bytes = raw.cast::<u8>();
            frame.old = SelectObject(frame.target, frame.bitmap);
            ensure!(!frame.old.is_null(), "无法准备屏幕共享");
            SetStretchBltMode(frame.target, COLORONCOLOR);
        }
        Ok(frame)
    }
    fn capture(
        &mut self,
        encoder: &mut Option<phone_video::Encoder>,
        force: bool,
    ) -> Result<Option<Vec<u8>>> {
        let a = self.area;
        ensure!(displays().contains(&a), "显示器已脱离，停止共享");
        let pixels = unsafe {
            ensure!(
                StretchBlt(
                    self.target,
                    0,
                    0,
                    self.w,
                    self.h,
                    self.source,
                    a.x,
                    a.y,
                    a.w,
                    a.h,
                    SRCCOPY | CAPTUREBLT
                ) != 0,
                "无法读取所选屏幕，已停止协助"
            );
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bytes, (self.w * self.h * 3) as usize)
        };
        let mut h = DefaultHasher::new();
        h.write(pixels);
        let hash = h.finish();
        let refresh = force || self.last_sent.elapsed() >= Duration::from_secs(2);
        if hash == self.last && !refresh {
            return Ok(None);
        }
        self.last = hash;
        self.last_sent = Instant::now();
        if let Some(encoder) = encoder {
            encoder.encode(pixels, refresh)
        } else {
            encode(pixels, self.w, self.h, self.quality).map(Some)
        }
    }
}
fn cursor(a: Area) -> (String, u16, u16) {
    let mut c = CURSORINFO {
        cbSize: std::mem::size_of::<CURSORINFO>() as _,
        ..Default::default()
    };
    unsafe {
        if GetCursorInfo(&mut c) == 0 || c.flags != CURSOR_SHOWING {
            return ("hidden".into(), 0, 0);
        }
        let (x, y) = (c.ptScreenPos.x - a.x, c.ptScreenPos.y - a.y);
        if x < 0 || y < 0 || x >= a.w || y >= a.h {
            return ("hidden".into(), 0, 0);
        }
        let shape = [
            (IDC_IBEAM, "text"),
            (IDC_HAND, "hand"),
            (IDC_WAIT, "wait"),
            (IDC_CROSS, "cross"),
        ]
        .iter()
        .find(|(v, _)| LoadCursorW(null_mut(), *v) == c.hCursor)
        .map_or("arrow", |p| p.1);
        (
            shape.into(),
            (x as i64 * 65535 / (a.w - 1).max(1) as i64) as u16,
            (y as i64 * 65535 / (a.h - 1).max(1) as i64) as u16,
        )
    }
}
fn mobile_size(area: Area, q: u8) -> (i32, i32) {
    let (x, y) = match q {
        0 => (960, 540),
        2 => (1920, 1080),
        _ => (1280, 720),
    };
    let scale = (x as f64 / area.w as f64)
        .min(y as f64 / area.h as f64)
        .min(1.);
    (
        ((area.w as f64 * scale) as i32 & !3).max(4),
        ((area.h as f64 * scale) as i32 & !1).max(2),
    )
}
pub(super) struct Frame {
    pub bytes: Option<Vec<u8>>,
    pub cursor: (String, u16, u16),
    pub cost: u128,
}
pub(super) struct Camera {
    trigger: SyncSender<(u8, u8, bool)>,
    pub result: Receiver<Result<Frame>>,
    pub last: Instant,
    pub last_cursor: (String, u16, u16),
}
impl Camera {
    pub fn start(area: Area, codec: Option<phone_video::Codec>, root: PathBuf) -> Result<Self> {
        let (trigger, rx) = sync_channel::<(u8, u8, bool)>(0);
        let (send, result) = sync_channel(1);
        std::thread::Builder::new()
            .name("support-display".into())
            .spawn(move || {
                let _dpi = Dpi::enter();
                let mut dib: Option<Dib> = None;
                let mut encoder = None;
                let mut previous = None;
                while let Ok((quality, fps, keyframe)) = rx.recv() {
                    let start = Instant::now();
                    let result = (|| {
                        if let Some(codec) = &codec {
                            if previous != Some((quality, fps)) {
                                let (w, h) = mobile_size(area, quality);
                                #[cfg(test)]
                                let (w, h) = if area.ordinal == u32::MAX {
                                    (160, 96)
                                } else {
                                    (w, h)
                                };
                                encoder = Some(phone_video::Encoder::open(
                                    codec, w as u32, h as u32, fps, &root,
                                )?);
                                previous = Some((quality, fps));
                            }
                        }
                        #[cfg(test)]
                        if area.ordinal == u32::MAX {
                            return Ok(Frame {
                                bytes: if let Some(enc) = &mut encoder {
                                    enc.encode(&vec![120; 160 * 96 * 3], keyframe)?
                                } else {
                                    Some(encode(&mut [120; 16 * 16 * 3], 16, 16, quality)?)
                                },
                                cursor: ("hand".into(), 32768, 32768),
                                cost: 0,
                            });
                        }
                        if dib.as_ref().is_none_or(|d| d.quality != quality) {
                            dib = Some(Dib::new(area, quality, codec.is_some())?)
                        }
                        let bytes = dib.as_mut().unwrap().capture(&mut encoder, keyframe)?;
                        Ok(Frame {
                            bytes,
                            cursor: cursor(area),
                            cost: start.elapsed().as_millis(),
                        })
                    })();
                    if send.send(result).is_err() {
                        break;
                    }
                }
            })?;
        Ok(Self {
            trigger,
            result,
            last: Instant::now() - Duration::from_secs(2),
            last_cursor: Default::default(),
        })
    }
    pub fn request(&mut self, q: u8, fps: u8, keyframe: bool) -> bool {
        if self.last.elapsed() >= Duration::from_millis(1000 / fps.max(1) as u64)
            && self.trigger.try_send((q, fps, keyframe)).is_ok()
        {
            self.last = Instant::now();
            true
        } else {
            false
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn synthetic_dimensions_and_compression() -> Result<()> {
        let a = Area {
            x: -1600,
            y: 120,
            w: 1600,
            h: 900,
            ordinal: 2,
        };
        assert_eq!(a.point(0, 0), (-1600, 120));
        assert_eq!(a.point(65535, 65535), (-1, 1019));
        let (w, h) = a.size(1);
        assert!(w <= 1366 && h <= 800 && w % 4 == 0);
        let mut rgb: Vec<_> = (0..w * h * 3).map(|x| (x / 47) as u8).collect();
        let begin = Instant::now();
        let mut len = 0;
        for _ in 0..10 {
            len += encode(&mut rgb, w, h, 1)?.len()
        }
        println!(
            "10 synthetic {w}×{h} desktop JPEGs, {:?}, {} bytes",
            begin.elapsed(),
            len
        );
        Ok(())
    }
}
