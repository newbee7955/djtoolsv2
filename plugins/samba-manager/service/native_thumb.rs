//! A seekable, read-only SMB stream for the Windows inbox video decoders.
//! No shell handlers, local media copies, proxy settings or remote URLs.
use dj_smb2::{SmbClient, SmbConfig, SmbFileHandle};
use std::{
    ffi::c_void,
    sync::Mutex,
    time::{Duration, Instant},
};
use windows::{
    core::{implement, Ref, Result, HRESULT},
    Win32::{
        Foundation::{E_FAIL, E_NOTIMPL, E_POINTER, S_FALSE, S_OK},
        Media::MediaFoundation::*,
        System::Com::*,
    },
};

struct File {
    client: SmbClient,
    handle: SmbFileHandle,
    pos: u64,
    remaining: u64,
}

#[implement(IStream)]
struct Remote {
    file: Mutex<File>,
    size: u64,
    until: Instant,
    cancelled: Box<dyn Fn() -> bool + Send + Sync>,
}

impl ISequentialStream_Impl for Remote_Impl {
    fn Read(&self, dst: *mut c_void, count: u32, read: *mut u32) -> HRESULT {
        // ISequentialStream supplies count writable bytes and an optional counter.
        if !read.is_null() {
            unsafe { *read = 0 };
        }
        if count == 0 {
            return S_OK;
        }
        if dst.is_null() {
            return E_POINTER;
        }
        let Ok(mut file) = self.file.lock() else {
            return E_FAIL;
        };
        let mut copied = 0;
        while copied < count && file.pos < self.size {
            if (self.cancelled)() || Instant::now() >= self.until || file.remaining == 0 {
                return E_FAIL;
            }
            let len = u64::from(count - copied)
                .min(65536)
                .min(self.size - file.pos)
                .min(file.remaining) as u32;
            let File {
                client,
                handle,
                pos,
                remaining,
            } = &mut *file;
            let Ok(chunk) = client.read_at(*handle, *pos, len) else {
                return E_FAIL;
            };
            if chunk.is_empty() || chunk.len() > len as usize {
                return E_FAIL;
            }
            unsafe {
                std::ptr::copy_nonoverlapping(
                    chunk.as_ptr(),
                    dst.cast::<u8>().add(copied as usize),
                    chunk.len(),
                );
            }
            copied += chunk.len() as u32;
            *pos += chunk.len() as u64;
            *remaining -= chunk.len() as u64;
        }
        if !read.is_null() {
            unsafe { *read = copied };
        }
        if copied == count {
            S_OK
        } else {
            S_FALSE
        }
    }
    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_NOTIMPL
    }
}

impl IStream_Impl for Remote_Impl {
    fn Seek(&self, offset: i64, whence: STREAM_SEEK, out: *mut u64) -> Result<()> {
        let mut file = self.file.lock().map_err(|_| E_FAIL)?;
        let base = match whence {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => file.pos,
            STREAM_SEEK_END => self.size,
            _ => return Err(E_FAIL.into()),
        };
        file.pos = base.checked_add_signed(offset).ok_or(E_FAIL)?;
        if !out.is_null() {
            unsafe {
                *out = file.pos;
            }
        }
        Ok(())
    }
    fn Stat(&self, out: *mut STATSTG, _: &STATFLAG) -> Result<()> {
        if out.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            out.write(STATSTG {
                r#type: STGTY_STREAM.0 as u32,
                cbSize: self.size,
                ..Default::default()
            });
        }
        Ok(())
    }
    fn SetSize(&self, _: u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn CopyTo(&self, _: Ref<IStream>, _: u64, _: *mut u64, _: *mut u64) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Commit(&self, _: &STGC) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Revert(&self) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn Clone(&self) -> Result<IStream> {
        Err(E_NOTIMPL.into())
    }
}

pub(super) fn jpeg(
    cfg: &SmbConfig,
    path: &str,
    cancelled: impl Fn() -> bool + Send + Sync + 'static,
) -> Option<Vec<u8>> {
    if cancelled() {
        return None;
    }
    let until = Instant::now() + Duration::from_secs(12);
    let mut client = SmbClient::connect(cfg).ok()?;
    let (handle, size) = client.open_read(path).ok()?;
    if size == 0 || cancelled() {
        return None;
    }
    let remote = Remote {
        file: Mutex::new(File {
            client,
            handle,
            pos: 0,
            remaining: 16 << 20,
        }),
        size,
        until,
        cancelled: Box::new(cancelled),
    };
    // Balance startup and COM on the same dedicated thumbnail worker, after
    // dropping every reader and sample. Neither is owned by a window thread.
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
        let frame = if MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() {
            let result = first_frame(remote.into());
            let _ = MFShutdown();
            result.ok()
        } else {
            None
        };
        CoUninitialize();
        frame
    }
}

unsafe fn first_frame(stream: IStream) -> Result<Vec<u8>> {
    let bytes = MFCreateMFByteStreamOnStream(&stream)?;
    let mut attrs = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let attrs = attrs.ok_or(E_FAIL)?;
    attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
    let reader = MFCreateSourceReaderFromByteStream(&bytes, &attrs)?;
    let video = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
    reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
    reader.SetStreamSelection(video, true)?;
    let source = reader.GetNativeMediaType(video, 0)?;
    let encoded = dimensions(&source)?;
    let format = MFCreateMediaType()?;
    format.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
    format.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
    reader.SetCurrentMediaType(video, None, &format)?;
    for _ in 0..8 {
        let mut sample = None;
        let mut flags = 0;
        reader.ReadSample(video, 0, None, Some(&mut flags), None, Some(&mut sample))?;
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 | MF_SOURCE_READERF_ERROR.0) as u32 != 0 {
            break;
        }
        let Some(sample) = sample else {
            continue;
        };
        let ty = reader.GetCurrentMediaType(video)?;
        let (w, h) = dimensions(&ty)?;
        // Some H.264 decoders return aligned RGB surfaces, including the
        // rows outside the visible picture. Stride still uses the full frame.
        let visible = aperture(&ty, w, h)
            .or_else(|| aperture(&source, w, h))
            .unwrap_or_else(|| {
                let (sw, sh) = encoded;
                if sw <= w && sh <= h && w - sw < 32 && h - sh < 32 {
                    (0, 0, sw, sh)
                } else {
                    (0, 0, w, h)
                }
            });
        let stride = ty.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(w * 4) as i32;
        let buf = sample.ConvertToContiguousBuffer()?;
        let mut len = 0;
        let mut ptr = std::ptr::null_mut();
        buf.Lock(&mut ptr, None, Some(&mut len))?;
        let rgb = if !ptr.is_null() && len <= 64 << 20 {
            // The buffer stays locked throughout this copy. Bound both stride
            // and the output allocation before using decoder-supplied metadata.
            downsample(
                std::slice::from_raw_parts(ptr, len as usize),
                w,
                h,
                stride,
                visible,
            )
        } else {
            None
        };
        buf.Unlock()?;
        let pic = rgb.ok_or(E_FAIL)?;
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 84)
            .encode(
                pic.as_raw(),
                pic.width(),
                pic.height(),
                image::ExtendedColorType::Rgb8,
            )
            .map_err(|_| E_FAIL)?;
        return Ok(out);
    }
    Err(E_FAIL.into())
}

unsafe fn dimensions(ty: &IMFMediaType) -> Result<(u32, u32)> {
    let size = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
    let (w, h) = ((size >> 32) as u32, size as u32);
    if w == 0 || h == 0 || w > 16384 || h > 16384 || w * h > 16_777_216 {
        return Err(E_FAIL.into());
    }
    Ok((w, h))
}

unsafe fn aperture(ty: &IMFMediaType, width: u32, height: u32) -> Option<(u32, u32, u32, u32)> {
    for key in [MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_GEOMETRIC_APERTURE] {
        let mut bytes = [0u8; std::mem::size_of::<MFVideoArea>()];
        let mut n = 0;
        if ty.GetBlob(&key, &mut bytes, Some(&mut n)).is_err() || n as usize != bytes.len() {
            continue;
        }
        // MFVideoArea is a C structure containing only integer fields.
        let area = bytes.as_ptr().cast::<MFVideoArea>().read_unaligned();
        let x = area.OffsetX.value as u32;
        let y = area.OffsetY.value as u32;
        let w = area.Area.cx as u32;
        let h = area.Area.cy as u32;
        if w > 0 && h > 0 && w <= width && h <= height && x <= width - w && y <= height - h {
            return Some((x, y, w, h));
        }
    }
    None
}

fn downsample(
    raw: &[u8],
    width: u32,
    height: u32,
    stride: i32,
    (left, top, w, h): (u32, u32, u32, u32),
) -> Option<image::RgbImage> {
    let pitch = stride.unsigned_abs() as usize;
    if pitch < (width * 4) as usize || pitch.checked_mul(height as usize)? > raw.len() {
        return None;
    }
    let (tw, th) = if w * 180 >= h * 240 {
        (240, (240 * h / w).max(1))
    } else {
        ((180 * w / h).max(1), 180)
    };
    Some(image::RgbImage::from_fn(tw, th, |x, y| {
        let row = top + y * h / th;
        let y = if stride < 0 { height - 1 - row } else { row };
        let i = y as usize * pitch + ((left + x * w / tw) * 4) as usize;
        image::Rgb([raw[i + 2], raw[i + 1], raw[i]])
    }))
}
