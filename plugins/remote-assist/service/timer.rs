//! Keep a 1 ms system timer resolution only while a remote-assist session is
//! actively connected so short sleeps and polling avoid Windows' 15.6 ms tick.
#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(uPeriod: u32) -> u32;
    fn timeEndPeriod(uPeriod: u32) -> u32;
}

pub(super) struct TimerGuard(bool);

impl TimerGuard {
    pub(super) fn acquire() -> Self {
        let ok = unsafe { timeBeginPeriod(1) } == 0;
        Self(ok)
    }
}

impl Drop for TimerGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                timeEndPeriod(1);
            }
        }
    }
}
