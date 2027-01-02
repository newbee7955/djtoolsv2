//! A capture worker owns one reusable DIB for the approved display. It only
//! samples on request from a live, visible sharing session. No queued desktop
//! history, no hooks and no capture while waiting for consent.
use super::*;
mod jpeg;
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
        let (long, short) = match quality {
            0 => (960, 540),
            1 => (1280, 720),
            3 => (2560, 1440),
            4 => (3840, 2160),
            _ => (1920, 1080),
        };
        if self.h > self.w {
            self.fit(short, long)
        } else {
            self.fit(long, short)
        }
    }
    fn fit(&self, max: i32, limit: i32) -> (i32, i32) {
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
    if id == "synthetic-uhd" {
        return Ok(Area {
            x: 0,
            y: 0,
            w: 3840,
            h: 2160,
            ordinal: u32::MAX,
        });
    }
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
fn encode(pixels: &[u8], w: i32, h: i32, q: u8) -> Result<Vec<u8>> {
    ensure!(
        pixels.len() == w as usize * h as usize * 3,
        "帧缓冲尺寸无效"
    );
    jpeg::encode(pixels, w as u32, h as u32, q)
}
impl Dib {
    fn new(area: Area, quality: u8, mobile: bool, extended: bool) -> Result<Self> {
        let (w, h) = if mobile {
            mobile_size(area, quality)
        } else if !extended && area.h > area.w {
            // Original receivers impose a hard 1200-pixel height limit.
            let (w, h) = area.size(quality);
            if h > 1200 {
                area.fit(w, 1200)
            } else {
                (w, h)
            }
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
        jpeg_quality: Option<u8>,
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
            jpeg::encode_with(
                pixels,
                self.w as u32,
                self.h as u32,
                self.quality,
                jpeg_quality,
            )
            .map(Some)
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
pub(super) fn mobile_size(area: Area, q: u8) -> (i32, i32) {
    let (x, y) = match q {
        0 => (960, 540),
        2 => (1920, 1080),
        3 => (2560, 1440),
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
#[derive(Clone, Copy)]
struct Request {
    generation: u64,
    quality: u8,
    fps: u8,
    keyframe: bool,
    video: Option<Codec>,
    bps: u32,
    jpeg_quality: Option<u8>,
}
struct DesktopEncoder {
    config: (Codec, u8, u8),
    encoder: dj_assist_video::Encoder,
    bitrate: u32,
}
pub(super) struct Camera {
    trigger: SyncSender<Request>,
    pub result: Receiver<(u64, Result<Frame>)>,
    pub generation: u64,
    pub last: Instant,
    pub last_cursor: (String, u16, u16),
    pub output_size: (u32, u32),
}
impl Camera {
    pub fn start(
        area: Area,
        codec: Option<phone_video::Codec>,
        extended: bool,
        root: PathBuf,
        wake: Wake,
    ) -> Result<Self> {
        let (trigger, rx) = sync_channel::<Request>(0);
        let (send, result) = sync_channel(1);
        let initial_size = area.size(2);
        std::thread::Builder::new()
            .name("support-display".into())
            .spawn(move || {
                let _dpi = Dpi::enter();
                let mut dib: Option<Dib> = None;
                let mut encoder: Option<phone_video::Encoder> = None;
                let mut previous = None;
                let mut desktop: Option<DesktopEncoder> = None;
                let mut mobile_hw_failed = false;
                let mut sw_bps: u32 = 0;
                #[cfg(test)]
                let mut tick = 0u8;
                while let Ok(Request {
                    generation,
                    quality,
                    fps,
                    keyframe,
                    video,
                    bps,
                    jpeg_quality,
                }) = rx.recv()
                {
                    let start = Instant::now();
                    let result = (|| {
                        if let Some(format) = video {
                            let (w, h) = area.size(quality);
                            let size = (w as u32, h as u32 & !1);
                            #[cfg(test)]
                            let synthetic = area.ordinal == u32::MAX;
                            #[cfg(not(test))]
                            let synthetic = false;
                            ensure!(
                                synthetic || displays().contains(&area),
                                "显示器已脱离，停止共享"
                            );
                            let config = (format, quality, fps);
                            if desktop.as_ref().is_none_or(|d| d.config != config) {
                                // Release the old DXGI duplication before opening a new one.
                                // On failure its configuration must disappear with it.
                                drop(desktop.take());
                                let open = || {
                                    dj_assist_video::Encoder::desktop(
                                        format,
                                        (
                                            area.ordinal,
                                            area.x,
                                            area.y,
                                            area.w as u32,
                                            area.h as u32,
                                        ),
                                        size,
                                        fps,
                                        bps,
                                    )
                                };
                                #[cfg(test)]
                                let open = || {
                                    if synthetic {
                                        // A zero budget is reserved for the constructor-failure test.
                                        ensure!(bps != 0, "synthetic encoder rejected {fps} fps");
                                        let mut pixels =
                                            vec![120; size.0 as usize * size.1 as usize * 4];
                                        let gray = match size.0 {
                                            2560 => 108,
                                            3840 => 132,
                                            _ => 120,
                                        };
                                        for (i, p) in pixels.chunks_exact_mut(4).enumerate() {
                                            let x = (i % size.0 as usize) * 12 / size.0 as usize;
                                            let y = (i / size.0 as usize) * 8 / size.1 as usize;
                                            p.copy_from_slice(&if x == 0
                                                || x == 11
                                                || y == 0
                                                || y == 7
                                            {
                                                [130, 136, 45, 255]
                                            } else {
                                                [gray, gray, gray, 255]
                                            });
                                        }
                                        dj_assist_video::Encoder::from_bgra(
                                            format, size, fps, bps, &pixels,
                                        )
                                    } else {
                                        open()
                                    }
                                };
                                desktop = Some(DesktopEncoder {
                                    config,
                                    encoder: open()?,
                                    bitrate: bps,
                                });
                            }
                            let active = desktop.as_mut().context("视频编码器不可用")?;
                            let hardware = &mut active.encoder;
                            if active.bitrate != bps {
                                // Some integrated GPU MFTs reject dynamic bitrate updates mid-stream.
                                // Keep hardware video alive with the driver's active rate instead.
                                let _ = hardware.bitrate(bps);
                                active.bitrate = bps;
                            }
                            #[cfg(test)]
                            if synthetic && size.0 > 400 {
                                tick = tick.wrapping_add(13);
                                hardware.patch(120, 120, 160, 80, &vec![tick; 160 * 80 * 4])?;
                            }
                            let bytes = hardware.encode(keyframe)?;
                            return Ok(Frame {
                                bytes,
                                cursor: if synthetic {
                                    ("hand".into(), 32768, 32768)
                                } else {
                                    cursor(area)
                                },
                                cost: start.elapsed().as_millis(),
                            });
                        }
                        if video.is_none()
                            && matches!(codec, Some(phone_video::Codec::H264(_)))
                            && !mobile_hw_failed
                            && area.ordinal != u32::MAX
                        {
                            let (w, h) = mobile_size(area, quality);
                            let size = (w as u32, h as u32 & !1);
                            let config = (Codec::Avc, quality, fps);
                            let hw_result = (|| -> Result<Option<Vec<u8>>> {
                                ensure!(displays().contains(&area), "显示器已脱离，停止共享");
                                if desktop.as_ref().is_none_or(|d| d.config != config) {
                                    drop(desktop.take());
                                    desktop = Some(DesktopEncoder {
                                        config,
                                        encoder: dj_assist_video::Encoder::desktop_baseline(
                                            Codec::Avc,
                                            (
                                                area.ordinal,
                                                area.x,
                                                area.y,
                                                area.w as u32,
                                                area.h as u32,
                                            ),
                                            size,
                                            fps,
                                            bps,
                                        )?,
                                        bitrate: bps,
                                    });
                                }
                                let active = desktop.as_mut().context("视频编码器不可用")?;
                                if active.bitrate != bps {
                                    let _ = active.encoder.bitrate(bps);
                                    active.bitrate = bps;
                                }
                                active.encoder.encode(keyframe)
                            })();
                            match hw_result {
                                Ok(bytes) => {
                                    return Ok(Frame {
                                        bytes,
                                        cursor: cursor(area),
                                        cost: start.elapsed().as_millis(),
                                    });
                                }
                                Err(_) => {
                                    drop(desktop.take());
                                    mobile_hw_failed = true;
                                }
                            }
                        }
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
                                    codec, w as u32, h as u32, fps, bps, &root,
                                )?);
                                previous = Some((quality, fps));
                                sw_bps = bps;
                            } else if let Some(enc) = encoder.as_mut() {
                                if sw_bps == 0
                                    || bps.abs_diff(sw_bps) >= (sw_bps / 7).max(1)
                                {
                                    enc.set_bitrate(bps);
                                    sw_bps = bps;
                                }
                            }
                        }
                        #[cfg(test)]
                        if area.ordinal == u32::MAX {
                            let (w, h) = area.size(quality);
                            return Ok(Frame {
                                bytes: if let Some(enc) = &mut encoder {
                                    enc.encode(&vec![120; 160 * 96 * 3], keyframe)?
                                } else {
                                    // The window test can distinguish actual decoded
                                    // sizes without relying on the requested tier label.
                                    let gray = match (w, h) {
                                        (2560, 1440) => 108,
                                        (3840, 2160) => 132,
                                        _ => 120,
                                    };
                                    let mut bgr = vec![gray; (w * h * 3) as usize];
                                    if w > 16 {
                                        for y in 0..h {
                                            for x in 0..w {
                                                let i = ((y * w + x) * 3) as usize;
                                                let tile = (x * 12 / w, y * 8 / h);
                                                if tile.0 == 0
                                                    || tile.0 == 11
                                                    || tile.1 == 0
                                                    || tile.1 == 7
                                                {
                                                    let light = if (tile.0 + tile.1) % 2 == 0 {
                                                        48
                                                    } else {
                                                        12
                                                    };
                                                    bgr[i..i + 3].copy_from_slice(&[
                                                        115 + light,
                                                        120 + light,
                                                        27 + light,
                                                    ]);
                                                }
                                            }
                                        }
                                    }
                                    Some(encode(&bgr, w, h, quality)?)
                                },
                                cursor: ("hand".into(), 32768, 32768),
                                cost: 0,
                            });
                        }
                        if dib.as_ref().is_none_or(|d| d.quality != quality) {
                            dib = Some(Dib::new(area, quality, codec.is_some(), extended)?)
                        }
                        let bytes =
                            dib.as_mut()
                                .unwrap()
                                .capture(&mut encoder, keyframe, jpeg_quality)?;
                        Ok(Frame {
                            bytes,
                            cursor: cursor(area),
                            cost: start.elapsed().as_millis(),
                        })
                    })();
                    if send.send((generation, result)).is_err() {
                        break;
                    }
                    wake();
                }
            })?;
        Ok(Self {
            trigger,
            result,
            generation: 0,
            last: Instant::now() - Duration::from_secs(2),
            last_cursor: Default::default(),
            output_size: (initial_size.0 as u32, initial_size.1 as u32),
        })
    }
    pub fn request(
        &mut self,
        q: u8,
        fps: u8,
        keyframe: bool,
        video: Option<Codec>,
        bps: u32,
        jpeg_quality: Option<u8>,
    ) -> bool {
        let now = Instant::now();
        let period = Duration::from_nanos(1_000_000_000 / fps.max(1) as u64);
        if now >= self.last
            && self
                .trigger
                .try_send(Request {
                    generation: self.generation,
                    quality: q,
                    fps,
                    keyframe,
                    video,
                    bps,
                    jpeg_quality,
                })
                .is_ok()
        {
            // Accumulate fractional periods, but never catch up a stale backlog.
            self.last = if now.duration_since(self.last) > period / 2 {
                now + period
            } else {
                self.last + period
            };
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

#[cfg(test)]
mod desktop_tests {
    use super::*;
    #[test]
    #[ignore = "requires a hardware AVC MFT, synthetic UHD frames only"]
    fn uhd_reopens_after_failed_60fps_switch() -> Result<()> {
        let camera = Camera::start(
            find("synthetic-uhd")?,
            None,
            true,
            PathBuf::new(),
            Arc::new(|| {}),
        )?;
        let capture = |fps, bps| -> Result<()> {
            camera.trigger.send(Request {
                generation: 0,
                quality: 4,
                fps,
                keyframe: true,
                video: Some(Codec::Avc),
                bps,
                jpeg_quality: None,
            })?;
            let frame = camera.result.recv_timeout(Duration::from_secs(15))?.1?;
            ensure!(frame.bytes.is_some_and(|b| !b.is_empty()));
            Ok(())
        };
        capture(30, 22_000_000)?;
        assert!(capture(60, 0)
            .unwrap_err()
            .to_string()
            .contains("rejected 60"));
        capture(30, 22_000_000)
    }

    #[test]
    fn late_uhd_error_does_not_downgrade_new_1080p_stream() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = Service::new(dir.path())?;
        let (tx, mut outgoing) = tokio::sync::mpsc::channel(128);
        let (_sink, rx) = tokio::sync::mpsc::channel(1);
        s.link = Some(wire::Link { tx, rx });
        s.view.session = "late".into();
        s.view.sharing = true;
        s.view.phase = "connected".into();
        s.view.display = "synthetic-uhd".into();
        s.visible = Some(Instant::now());
        s.extended = true;
        s.video = Some(Codec::Avc);
        let (trigger, requests) = sync_channel(1);
        let (reply, result) = sync_channel(1);
        s.camera = Some(Camera {
            trigger,
            result,
            generation: 0,
            last: Instant::now(),
            last_cursor: Default::default(),
            output_size: (3840, 2160),
        });
        s.receive_control(&serde_json::to_vec(&Control::Quality(60, 4, true))?)?;
        s.tick()?;
        let request = requests.try_recv()?;
        assert_eq!((request.quality, request.fps), (4, 60));
        s.receive_control(&serde_json::to_vec(&Control::Quality(60, 2, true))?)?;
        reply
            .send((
                request.generation,
                Err(anyhow::anyhow!("failed to open 4K60")),
            ))
            .unwrap();
        s.tick()?;
        assert_eq!(s.video, Some(Codec::Avc));
        assert_eq!((s.view.quality, s.view.fps), (2, 60));
        assert!(outgoing.try_recv().is_err());
        Ok(())
    }

    #[test]
    fn pending_keyframe_survives_transport_and_camera_backpressure() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = Service::new(dir.path())?;
        let (tx, mut outgoing) = tokio::sync::mpsc::channel(128);
        let (_sink, rx) = tokio::sync::mpsc::channel(1);
        s.link = Some(wire::Link { tx, rx });
        s.view.sharing = true;
        s.video = Some(Codec::Avc);
        let (trigger, requests) = sync_channel(1);
        let (_reply, result) = sync_channel(1);
        trigger.send(Request {
            generation: 0,
            quality: 2,
            fps: 30,
            keyframe: false,
            video: s.video,
            bps: 1,
            jpeg_quality: None,
        })?;
        s.camera = Some(Camera {
            trigger,
            result,
            generation: 0,
            last: Instant::now(),
            last_cursor: Default::default(),
            output_size: (1920, 1080),
        });
        for i in 1..=5 {
            s.control(Control::Ping(i))?;
        }
        s.adaptation.force = false;
        s.adaptation.feedback(false, 0);
        s.adaptation.feedback(true, 0);
        s.adaptation.feedback(true, 0);
        s.tick()?;
        assert!(s.adaptation.force);
        outgoing.try_recv()?;
        s.tick()?;
        assert!(s.adaptation.force);
        assert!(!requests.try_recv()?.keyframe);
        s.tick()?;
        assert!(requests.try_recv()?.keyframe);
        assert!(!s.adaptation.force);
        s.camera.as_mut().unwrap().last -= Duration::from_secs(1);
        s.tick()?;
        assert!(!requests.try_recv()?.keyframe);
        Ok(())
    }

    fn monitor(w: i32, h: i32) -> Area {
        Area {
            x: -w,
            y: 0,
            w,
            h,
            ordinal: 1,
        }
    }

    #[test]
    fn desktop_tiers_fit_source_and_rotated_monitors() {
        let a = monitor(3840, 2160);
        for (level, size) in [
            (0, (960, 540)),
            (1, (1280, 720)),
            (2, (1920, 1080)),
            (3, (2560, 1440)),
            (4, (3840, 2160)),
        ] {
            assert_eq!(a.size(level), size, "desktop tier {level}");
            assert_eq!(monitor(a.h, a.w).size(level), (size.1, size.0));
        }
        assert_eq!(monitor(1280, 720).size(4), (1280, 720));
        assert_eq!(monitor(5120, 1440).size(4), (3840, 1080));
        assert_eq!(mobile_size(a, 1), (1280, 720));
    }

    #[test]
    fn synthetic_camera_switches_tiers_without_restart() -> Result<()> {
        let camera = Camera::start(
            find("synthetic-uhd")?,
            None,
            true,
            PathBuf::new(),
            Arc::new(|| {}),
        )?;
        for (q, size, gray) in [
            (2, (1920, 1080), 120),
            (3, (2560, 1440), 108),
            (4, (3840, 2160), 132),
        ] {
            camera.trigger.send(Request {
                generation: 0,
                quality: q,
                fps: 30,
                keyframe: false,
                video: None,
                bps: 0,
                jpeg_quality: None,
            })?;
            let bytes = camera
                .result
                .recv_timeout(Duration::from_secs(5))?
                .1?
                .bytes
                .unwrap();
            let image = image::load_from_memory(&bytes)?.to_rgb8();
            assert_eq!(image.dimensions(), size);
            let value = image.get_pixel(size.0 / 2, size.1 / 2).0;
            assert!(value.iter().all(|c| c.abs_diff(gray) <= 2), "{value:?}");
        }
        Ok(())
    }

    #[test]
    fn noisy_uhd_stays_inside_frame_budget() -> Result<()> {
        let mut state = 17u32;
        let mut sample: Vec<u8> = (0..3840 * 2160 * 3)
            .map(|_| {
                state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                (state >> 24) as u8
            })
            .collect();
        let data = encode(&mut sample, 3840, 2160, 4)?;
        assert!(data.len() <= 1536 * 1024);
        let decoded = image::load_from_memory(&data)?;
        assert_eq!((decoded.width(), decoded.height()), (3840, 2160));
        Ok(())
    }

    #[test]
    #[ignore = "deterministic release-mode timing, no screen access"]
    fn desktop_timings() -> Result<()> {
        for (w, h, q) in [(1920, 1080, 2), (2560, 1440, 3), (3840, 2160, 4)] {
            let sample: Vec<u8> = (0..w * h)
                .flat_map(|i| {
                    let (x, y) = (i % w, i / w);
                    let v = if y % 48 < 3 || x % 237 < 2 {
                        44
                    } else if x % 13 < 8 && y % 48 > 20 && y % 48 < 30 && x % 237 < 100 {
                        88
                    } else {
                        241
                    };
                    [v, v, v]
                })
                .collect();
            let mut values = vec![];
            let mut bytes = 0;
            for _ in 0..11 {
                let mut buf = sample.clone();
                let start = Instant::now();
                let jpeg = encode(&mut buf, w, h, q)?;
                values.push(start.elapsed().as_micros());
                bytes = jpeg.len();
            }
            values.sort_unstable();
            println!(
                "{w}x{h} JPEG {bytes} bytes median {} us, 11 samples {values:?}",
                values[5]
            );
        }
        Ok(())
    }
}
