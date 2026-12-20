//! OLE target local to the shelf. Never re-enter GPUI from an OLE callback.
use super::*;
use std::cell::Cell;
use windows::{
    core::{implement, w, Ref, Result as ComResult},
    Win32::{
        Foundation::{DRAGDROP_E_ALREADYREGISTERED, HGLOBAL, HWND, POINTL, S_OK},
        System::{
            Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, STGMEDIUM, TYMED_HGLOBAL},
            DataExchange::RegisterClipboardFormatW,
            Memory::{GlobalLock, GlobalSize, GlobalUnlock},
            Ole::{
                IDropTarget, IDropTarget_Impl, RegisterDragDrop, ReleaseStgMedium, RevokeDragDrop,
                CF_DIB, CF_DIBV5, CF_HDROP, CF_UNICODETEXT, DROPEFFECT, DROPEFFECT_COPY,
                DROPEFFECT_NONE,
            },
            SystemServices::MODIFIERKEYS_FLAGS,
        },
        UI::Shell::{DragQueryFileW, HDROP},
    },
};

const TEXT_LIMIT: usize = 2 << 20;
const IMAGE_LIMIT: usize = 7 << 20;
const PATH_LIMIT: usize = 2 << 20;

pub(super) enum Payload {
    Files(Vec<String>),
    Text(String),
    Picture(Vec<u8>),
}

#[derive(Clone, Copy)]
enum Kind {
    Files,
    Image,
    Dib,
    Text,
}

#[implement(IDropTarget)]
struct Target {
    tx: async_channel::Sender<Payload>,
    formats: [(u16, Kind); 8],
    accepts: Cell<bool>,
}

/// Call once for each shelf HWND on its GPUI thread. The platform initialized
/// OLE and calls RevokeDragDrop before DestroyWindow. Registration owns a COM
/// reference until that revoke. No Window, Desktop or IDataObject is retained.
/// A false return must surface a file-picker / paste fallback in the caller.
pub(super) fn attach(w: &Window, tx: async_channel::Sender<Payload>) -> bool {
    let hwnd = HWND(native::hwnd(w) as *mut _);
    if hwnd.is_invalid() || tx.is_closed() {
        return false;
    }
    // Registering a format only resolves its OLE identifier. No clipboard access.
    let formats = unsafe {
        [
            (CF_HDROP.0, Kind::Files),
            (RegisterClipboardFormatW(w!("PNG")) as u16, Kind::Image),
            (
                RegisterClipboardFormatW(w!("image/png")) as u16,
                Kind::Image,
            ),
            (CF_DIBV5.0, Kind::Dib),
            (CF_DIB.0, Kind::Dib),
            (
                RegisterClipboardFormatW(w!("image/bmp")) as u16,
                Kind::Image,
            ),
            (RegisterClipboardFormatW(w!("BMP")) as u16, Kind::Image),
            (CF_UNICODETEXT.0, Kind::Text),
        ]
    };
    let target: IDropTarget = Target {
        tx,
        formats,
        accepts: Cell::new(false),
    }
    .into();
    unsafe {
        match RegisterDragDrop(hwnd, &target) {
            Ok(()) => true,
            Err(e) if e.code() == DRAGDROP_E_ALREADYREGISTERED => {
                RevokeDragDrop(hwnd).is_ok() && RegisterDragDrop(hwnd, &target).is_ok()
            }
            Err(_) => false,
        }
    }
}

fn format(id: u16) -> FORMATETC {
    FORMATETC {
        cfFormat: id,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    }
}

impl Target {
    // OLE supplies the source's allowed effects on every call. Never advertise
    // a move or link, including when delivery is rejected by a full channel.
    fn effect(&self, out: *mut DROPEFFECT, accept: impl FnOnce() -> bool) {
        if out.is_null() {
            return;
        }
        let copy = unsafe { (*out).0 & DROPEFFECT_COPY.0 != 0 };
        unsafe { *out = DROPEFFECT_NONE };
        if copy && !self.tx.is_closed() && !self.tx.is_full() && accept() {
            unsafe { *out = DROPEFFECT_COPY };
        }
    }

    fn receive(&self, object: &IDataObject) -> bool {
        for &(id, kind) in &self.formats {
            let request = format(id);
            if id == 0 || unsafe { object.QueryGetData(&request) } != S_OK {
                continue;
            }
            let Ok(medium) = (unsafe { object.GetData(&request) }) else {
                continue;
            };
            if let Some(payload) = Medium(medium).read(kind) {
                return self.tx.try_send(payload).is_ok();
            }
        }
        false
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for Target_Impl {
    fn DragEnter(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> ComResult<()> {
        self.accepts.set(false);
        self.effect(effect, || {
            // Only negotiate formats here. A delayed-rendering source may do
            // significant work, or prompt its user, on an actual GetData.
            let ok = data.ok().is_ok_and(|object| {
                self.formats
                    .iter()
                    .any(|&(id, _)| id != 0 && unsafe { object.QueryGetData(&format(id)) } == S_OK)
            });
            self.accepts.set(ok);
            ok
        });
        Ok(())
    }
    fn DragOver(
        &self,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> ComResult<()> {
        self.effect(effect, || self.accepts.get());
        Ok(())
    }
    fn DragLeave(&self) -> ComResult<()> {
        self.accepts.set(false);
        Ok(())
    }
    fn Drop(
        &self,
        data: Ref<IDataObject>,
        _: MODIFIERKEYS_FLAGS,
        _: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> ComResult<()> {
        let accepted = self.accepts.replace(false);
        self.effect(effect, || {
            accepted && data.ok().is_ok_and(|object| self.receive(object))
        });
        Ok(())
    }
}

// The source may provide a custom pUnkForRelease. Always release the entire
// medium exactly once, even for malformed data. Never DragFinish this HDROP.
struct Medium(STGMEDIUM);
impl Drop for Medium {
    fn drop(&mut self) {
        unsafe { ReleaseStgMedium(&mut self.0) };
    }
}
struct Lock(HGLOBAL);
impl Drop for Lock {
    fn drop(&mut self) {
        unsafe {
            let _ = GlobalUnlock(self.0);
        }
    }
}
impl Medium {
    fn read(&self, kind: Kind) -> Option<Payload> {
        if self.0.tymed != TYMED_HGLOBAL.0 as u32 {
            return None;
        }
        let handle = unsafe { self.0.u.hGlobal };
        if handle.is_invalid() {
            return None;
        }
        let len = unsafe { GlobalSize(handle) };
        let limit = match kind {
            Kind::Files => PATH_LIMIT * 2 + 64,
            Kind::Text => TEXT_LIMIT * 2 + 16,
            Kind::Dib | Kind::Image => IMAGE_LIMIT,
        };
        if len == 0 || len > limit {
            return None;
        }
        let raw = unsafe { GlobalLock(handle) };
        if raw.is_null() {
            return None;
        }
        let _lock = Lock(handle);
        // Bounded by GlobalSize, copied into owned values before unlock.
        let bytes = unsafe { std::slice::from_raw_parts(raw.cast::<u8>(), len) };
        match kind {
            Kind::Files => files(handle, bytes).map(Payload::Files),
            Kind::Text => text(bytes).map(Payload::Text),
            Kind::Dib => dib(bytes).map(Payload::Picture),
            Kind::Image
                if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
                    || (bytes.len() >= 26 && bytes.starts_with(b"BM")) =>
            {
                Some(Payload::Picture(bytes.to_vec()))
            }
            Kind::Image => None,
        }
    }
}

fn word(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn files(handle: HGLOBAL, b: &[u8]) -> Option<Vec<String>> {
    // Validate DROPFILES and both terminating NULs before invoking the shell.
    // DragQueryFileW also handles legacy ANSI path lists in the system code page.
    let start = word(b, 0)? as usize;
    let wide = word(b, 16)? != 0;
    if start < 20 || (wide && start % 2 != 0) {
        return None;
    }
    let list = b.get(start..)?;
    let terminated = if wide {
        list.windows(4).step_by(2).any(|s| s == [0; 4])
    } else {
        list.windows(2).any(|s| s == [0; 2])
    };
    if !terminated {
        return None;
    }
    let drop = HDROP(handle.0);
    let count = unsafe { DragQueryFileW(drop, u32::MAX, None) };
    if !(1..=500).contains(&count) {
        return None;
    }
    let mut paths = Vec::with_capacity(count as usize);
    let mut remaining = PATH_LIMIT;
    for i in 0..count {
        let len = unsafe { DragQueryFileW(drop, i, None) };
        if !(1..=32767).contains(&len) {
            return None;
        }
        let mut name = vec![0u16; len as usize + 1];
        if unsafe { DragQueryFileW(drop, i, Some(&mut name)) } != len {
            return None;
        }
        let path = String::from_utf16(&name[..len as usize]).ok()?;
        remaining = remaining.checked_sub(path.len())?;
        paths.push(path);
    }
    Some(paths)
}

fn text(bytes: &[u8]) -> Option<String> {
    let mut units = bytes
        .chunks_exact(2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]));
    let count = units.clone().position(|u| u == 0)?;
    if count > TEXT_LIMIT {
        return None;
    }
    let mut out = String::new();
    for ch in char::decode_utf16(units.by_ref().take(count)) {
        out.push(ch.ok()?);
        if out.len() > TEXT_LIMIT {
            return None;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// Convert a packed CF_DIB/CF_DIBV5 to a BMP. Only support uncompressed
/// Windows bitmaps, with optional bit masks and indexed colour palettes.
/// The controller must independently decode and validate the image.
fn dib(b: &[u8]) -> Option<Vec<u8>> {
    let header = word(b, 0)? as usize;
    if !matches!(header, 40 | 52 | 56 | 108 | 124) || b.len() < header || b.len() + 14 > IMAGE_LIMIT
    {
        return None;
    }
    let width = word(b, 4)? as i32;
    let height = (word(b, 8)? as i32).unsigned_abs();
    if width <= 0 || height == 0 || width as u64 * height as u64 > 32_000_000 {
        return None;
    }
    let info = word(b, 12)?;
    let depth = info >> 16;
    if info & 0xffff != 1 || !matches!(depth, 1 | 4 | 8 | 16 | 24 | 32) {
        return None;
    }
    let masks = match word(b, 16)? {
        0 => 0,
        3 if matches!(depth, 16 | 32) => {
            if header == 40 {
                12
            } else {
                0
            }
        }
        6 if matches!(depth, 16 | 32) && header != 52 => {
            if header == 40 {
                16
            } else {
                0
            }
        }
        _ => return None,
    };
    let mut colors = word(b, 32)? as usize;
    if depth <= 8 {
        let maximum = 1usize << depth;
        if colors > maximum {
            return None;
        }
        if colors == 0 {
            colors = maximum;
        }
    }
    let pixels = header + masks + colors * 4;
    let stride = (width as usize * depth as usize).div_ceil(32) * 4;
    if pixels + stride * height as usize > b.len() {
        return None;
    }
    let mut bmp = Vec::with_capacity(b.len() + 14);
    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&((b.len() + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&((pixels + 14) as u32).to_le_bytes());
    bmp.extend_from_slice(b);
    Some(bmp)
}

#[cfg(test)]
mod tests {
    use super::{dib, text, word, TEXT_LIMIT};
    #[test]
    fn text_stops_at_nul_and_bounds_the_utf8_payload() {
        let encode = |s: &str| {
            s.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            text(&encode("豆角🍃\r\n第二行\0pad")).unwrap(),
            "豆角🍃\r\n第二行"
        );
        assert!(text(&encode("未终止")).is_none());
        assert!(text(&encode(" \n\0")).is_none());
        assert!(text(&[0, 216, 0, 0]).is_none());
        assert!(text(&encode(&("豆".repeat(TEXT_LIMIT / 3 + 1) + "\0"))).is_none());
    }
    #[test]
    fn dib_checks_palette_stride_and_masks() {
        let mut b = vec![0; 44];
        b[0] = 40;
        b[4] = 1;
        b[8] = 1;
        b[12] = 1;
        b[14] = 24;
        let bmp = dib(&b).unwrap();
        assert_eq!(&bmp[..2], b"BM");
        assert_eq!(word(&bmp, 2), Some(58));
        assert_eq!(word(&bmp, 10), Some(54));
        assert!(dib(&b[..43]).is_none());
        b[14] = 1;
        assert!(dib(&b).is_none());
        b.resize(52, 0);
        assert_eq!(word(&dib(&b).unwrap(), 10), Some(62));
        b[14] = 32;
        b[16] = 3;
        b.resize(56, 0);
        assert_eq!(word(&dib(&b).unwrap(), 10), Some(66));
    }
}
