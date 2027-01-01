include!("../surface.rs");
use std::ptr::null;

pub(super) struct Surface {
    mapping: Mapping,
    _memory: Handle,
    mutex: Handle,
    len: usize,
}

impl Surface {
    pub(super) fn create(token: &str, w: u32, h: u32) -> Option<Self> {
        let len = length(w, h)?;
        unsafe {
            let memory = CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                null(),
                PAGE_READWRITE,
                0,
                len as u32,
                name(token, "pixels").as_ptr(),
            );
            if memory.is_null() {
                return None;
            }
            let memory = Handle(memory);
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return None;
            }
            let mutex = CreateMutexW(null(), 0, name(token, "lock").as_ptr());
            if mutex.is_null() {
                return None;
            }
            let mutex = Handle(mutex);
            if GetLastError() == ERROR_ALREADY_EXISTS {
                return None;
            }
            let mapping = Mapping::open(&memory, FILE_MAP_WRITE, len)?;
            Some(Self {
                mapping,
                _memory: memory,
                mutex,
                len,
            })
        }
    }
    pub(super) fn publish(&mut self, copy: impl FnOnce(&mut [u8])) -> bool {
        // The decoder owns a single mapping. Bound contention with a busy reader.
        let Some(_guard) = Lock::acquire(&self.mutex, 16) else {
            return false;
        };
        unsafe {
            copy(std::slice::from_raw_parts_mut(
                self.mapping.0.Value.cast::<u8>(),
                self.len,
            ));
        }
        true
    }
}
