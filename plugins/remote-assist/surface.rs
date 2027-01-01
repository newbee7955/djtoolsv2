// One volatile BGRA surface per receive session/size. The name originates
// only in the local decoder, never from signaling or a peer. No backing file.
use windows_sys::Win32::{
    Foundation::*,
    System::{Memory::*, Threading::*},
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
struct Mapping(MEMORY_MAPPED_VIEW_ADDRESS);
impl Mapping {
    fn open(memory: &Handle, access: FILE_MAP, len: usize) -> Option<Self> {
        let ptr = unsafe { MapViewOfFile(memory.0, access, 0, 0, len) };
        (!ptr.Value.is_null()).then(|| Self(ptr))
    }
}
impl Drop for Mapping {
    fn drop(&mut self) {
        unsafe {
            UnmapViewOfFile(self.0);
        }
    }
}
struct Lock<'a>(&'a Handle);
impl<'a> Lock<'a> {
    fn acquire(mutex: &'a Handle, wait: u32) -> Option<Self> {
        match unsafe { WaitForSingleObject(mutex.0, wait) } {
            WAIT_OBJECT_0 | WAIT_ABANDONED => Some(Self(mutex)),
            _ => None,
        }
    }
}
impl Drop for Lock<'_> {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0 .0);
        }
    }
}
fn name(token: &str, kind: &str) -> Vec<u16> {
    format!("Local\\dj2-video-{token}-{kind}\0")
        .encode_utf16()
        .collect()
}
fn length(w: u32, h: u32) -> Option<usize> {
    if w == 0 || h == 0 || w > 3840 || h > 3840 || w * h > 3840 * 2160 {
        return None;
    }
    Some((w * h * 4) as usize)
}
#[allow(dead_code)]
pub(super) struct Reader {
    token: String,
    w: u32,
    h: u32,
    len: usize,
    _memory: Handle,
    mutex: Handle,
    mapping: Mapping,
}
// The view mapping and kernel handles are owned exclusively by one decode job at a time.
unsafe impl Send for Reader {}

#[allow(dead_code)]
impl Reader {
    pub(super) fn open(token: &str, w: u32, h: u32) -> Option<Self> {
        let len = length(w, h)?;
        if token.len() != 32 || !token.bytes().all(|c| c.is_ascii_hexdigit()) {
            return None;
        }
        unsafe {
            let memory = OpenFileMappingW(FILE_MAP_READ, 0, name(token, "pixels").as_ptr());
            if memory.is_null() {
                return None;
            }
            let memory = Handle(memory);
            let mutex = OpenMutexW(
                SYNCHRONIZATION_SYNCHRONIZE | MUTEX_MODIFY_STATE,
                0,
                name(token, "lock").as_ptr(),
            );
            if mutex.is_null() {
                return None;
            }
            let mutex = Handle(mutex);
            let mapping = Mapping::open(&memory, FILE_MAP_READ, len)?;
            Some(Self {
                token: token.to_owned(),
                w,
                h,
                len,
                _memory: memory,
                mutex,
                mapping,
            })
        }
    }
    pub(super) fn matches(&self, token: &str, w: u32, h: u32) -> bool {
        self.token == token && self.w == w && self.h == h
    }
    pub(super) fn copy(&self) -> Option<Vec<u8>> {
        let mut pixels = Vec::with_capacity(self.len);
        unsafe {
            let _guard = Lock::acquire(&self.mutex, 16)?;
            pixels.extend_from_slice(std::slice::from_raw_parts(
                self.mapping.0.Value.cast::<u8>(),
                self.len,
            ));
        }
        Some(pixels)
    }
}

#[allow(dead_code)]
pub(super) fn read(token: &str, w: u32, h: u32) -> Option<Vec<u8>> {
    Reader::open(token, w, h)?.copy()
}
