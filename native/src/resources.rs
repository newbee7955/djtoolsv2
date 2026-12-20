//! One on-demand pair of samples per visit. No sampler or timers of our own.
use super::*;
use std::collections::BTreeMap;
use windows_sys::Win32::System::Threading::{
    GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
};

#[repr(C)]
#[derive(Default)]
struct Counters {
    cb: u32,
    faults: u32,
    peak_ws: usize,
    ws: usize,
    paged_peak: usize,
    paged: usize,
    nonpaged_peak: usize,
    nonpaged: usize,
    pagefile: usize,
    peak_file: usize,
    private: usize,
}
#[link(name = "kernel32")]
extern "system" {
    fn K32GetProcessMemoryInfo(h: HANDLE, counters: *mut Counters, len: u32) -> i32;
}
#[derive(Default)]
struct Reading {
    members: Vec<(u32, u64)>,
    bytes: usize,
    cpu: u64,
}
impl Reading {
    fn add(&mut self, pid: u32) {
        if pid == 0 {
            return;
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return;
            }
            let mut v = Counters {
                cb: size_of::<Counters>() as u32,
                ..Default::default()
            };
            let (mut born, mut end, mut kernel, mut user) = (0u64, 0u64, 0u64, 0u64);
            let ok = K32GetProcessMemoryInfo(h, &mut v, v.cb) != 0
                && GetProcessTimes(
                    h,
                    (&mut born as *mut u64).cast(),
                    (&mut end as *mut u64).cast(),
                    (&mut kernel as *mut u64).cast(),
                    (&mut user as *mut u64).cast(),
                ) != 0;
            CloseHandle(h);
            if ok {
                self.members.push((pid, born));
                self.bytes += v.private;
                self.cpu += kernel + user;
            }
        }
    }
}
#[derive(Clone)]
pub(super) struct Usage {
    pub state: &'static str,
    pub detail: String,
}
#[derive(Default)]
pub(super) struct Resources {
    first: Option<(Instant, BTreeMap<String, Reading>)>,
    pub labels: BTreeMap<String, Usage>,
}
impl Manager {
    pub(super) fn measure(&mut self, first: bool) {
        if self.selected.is_some()
            || self.space.active.is_some()
            || unsafe { IsWindowVisible(self.w) == 0 || IsIconic(self.w) != 0 }
        {
            self.resources.first = None;
            return;
        }
        let now = Instant::now();
        let start = self.resources.first.take();
        let mut values = BTreeMap::new();
        self.resources.labels.clear();
        for row in &self.rows {
            let id = &row.app.id;
            let mut reading = Reading::default();
            let state =
                if let Some(pane) = self.space.panes.iter().find(|v| v.id == *id && v.alive()) {
                    for pid in pane.pids() {
                        reading.add(pid)
                    }
                    pane.state()
                } else {
                    let hwnd = self.host.handle(id);
                    if hwnd.is_null() {
                        continue;
                    }
                    let mut pid = 0;
                    unsafe {
                        GetWindowThreadProcessId(hwnd, &mut pid);
                    }
                    reading.add(pid);
                    "后台服务"
                };
            if reading.members.is_empty() {
                continue;
            }
            let cpu = start
                .as_ref()
                .and_then(|(time, map)| {
                    let old = map.get(id)?;
                    if old.members != reading.members {
                        return None;
                    }
                    let dt = now.duration_since(*time).as_secs_f64();
                    if dt < 0.25 {
                        return None;
                    }
                    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
                    Some(format!(
                        "{:.1}%",
                        100.0 * reading.cpu.saturating_sub(old.cpu) as f64
                            / (dt * 10_000_000. * cores as f64)
                    ))
                })
                .unwrap_or_else(|| "…".to_string());
            self.resources.labels.insert(
                id.clone(),
                Usage {
                    state,
                    detail: format!(
                        "内存 {:.1} MiB   ·   CPU {cpu}   ·   {} 个进程",
                        reading.bytes as f64 / 1048576.,
                        reading.members.len()
                    ),
                },
            );
            values.insert(id.clone(), reading);
        }
        if first && !values.is_empty() {
            self.resources.first = Some((now, values))
        }
    }
    pub(super) fn sample_due(&mut self) -> bool {
        if self
            .resources
            .first
            .as_ref()
            .is_some_and(|(at, _)| at.elapsed() >= Duration::from_millis(860))
        {
            self.measure(false);
            return true;
        }
        false
    }
}
