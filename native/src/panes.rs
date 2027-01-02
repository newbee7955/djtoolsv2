//! One native surface per plugin and profile. A floating frame borrows the same
//! HWND. Only the plugin decides whether it is safe to close its document.
use super::*;
use windows_sys::Win32::System::{
    Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    },
    Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION},
};

fn image(pid: u32) -> Result<PathBuf> {
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        ensure!(!h.is_null(), "无法检查窗口程序");
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(h);
        ensure!(ok != 0, "无法识别窗口程序");
        Ok(PathBuf::from(OsString::from_wide(&buf[..len as usize])).canonicalize()?)
    }
}
pub(super) fn activate_controller(w: HWND, expected: &Path) -> bool {
    let pid = process(w);
    if pid == 0 {
        return false;
    }
    let (Ok(actual), Ok(expected)) = (image(pid), expected.canonicalize()) else {
        return false;
    };
    // Controllers of both existing APIs use WM_APP+2 for ordinary activation.
    actual == expected && process(w) == pid && unsafe { PostMessageW(w, WM_APP + 2, 0, 0) != 0 }
}
fn direct_child(pid: u32, owner: u32) -> bool {
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if h == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut item = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(h, &mut item);
        let mut yes = false;
        while ok != 0 {
            if item.th32ProcessID == pid {
                yes = item.th32ParentProcessID == owner;
                break;
            }
            ok = Process32NextW(h, &mut item);
        }
        CloseHandle(h);
        yes
    }
}
fn process(w: HWND) -> u32 {
    let mut id = 0;
    unsafe {
        GetWindowThreadProcessId(w, &mut id);
    }
    id
}
pub(super) fn reveal(w: HWND) {
    unsafe {
        if IsIconic(w) != 0 {
            ShowWindow(w, SW_RESTORE);
        } else if IsWindowVisible(w) == 0 {
            ShowWindow(w, SW_SHOW);
        }
        if GetForegroundWindow() != w {
            SetForegroundWindow(w);
        }
    }
}
pub(super) struct Pane {
    pub id: String,
    pub view: HWND,
    pub controller: HWND,
    pub frame: HWND,
    pid: u32,
    owner: u32,
    hidden_since: std::cell::Cell<Option<Instant>>,
    level: std::cell::Cell<u8>,
}
impl Pane {
    pub fn attach(
        host: &Host,
        main: HWND,
        app: &App,
        view: HWND,
        controller: HWND,
    ) -> Result<Self> {
        // Never reparent a window by title, class or untrusted IPC handle alone.
        let pid = process(view);
        let owner = process(controller);
        ensure!(
            pid != 0 && owner != 0 && direct_child(pid, owner),
            "窗口不属于当前插件"
        );
        let entry = host.store.entry(&app.id)?.canonicalize()?;
        ensure!(image(owner)? == entry, "控制器与已安装插件不符");
        let expected = host.runtime(app)?.unwrap_or(entry).canonicalize()?;
        ensure!(image(pid)? == expected, "插件窗口程序不匹配");
        unsafe {
            ensure!(GetAncestor(view, GA_ROOT) == view, "窗口已挂接");
            let style = GetWindowLongW(view, GWL_STYLE) as u32;
            let ex = GetWindowLongW(view, GWL_EXSTYLE) as u32;
            let shell = WS_POPUP | WS_OVERLAPPEDWINDOW | WS_VISIBLE | WS_MAXIMIZE | WS_MINIMIZE;
            SetWindowLongW(
                view,
                GWL_STYLE,
                ((style & !shell) | WS_CHILD | WS_CLIPSIBLINGS) as i32,
            );
            SetWindowLongW(
                view,
                GWL_EXSTYLE,
                (ex & !(WS_EX_APPWINDOW | WS_EX_WINDOWEDGE | WS_EX_CLIENTEDGE | WS_EX_TOPMOST))
                    as i32,
            );
            SetParent(view, main);
            if GetParent(view) != main {
                SetWindowLongW(view, GWL_STYLE, style as i32);
                SetWindowLongW(view, GWL_EXSTYLE, ex as i32);
                PostMessageW(view, WM_CLOSE, 0, 0);
                bail!("无法挂接插件窗口，请重新打开");
            }
            SetWindowPos(
                view,
                null_mut(),
                0,
                0,
                1,
                1,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOSIZE | SWP_NOMOVE,
            );
        }
        Ok(Self {
            id: app.id.clone(),
            view,
            controller,
            hidden_since: Default::default(),
            level: Default::default(),
            frame: null_mut(),
            pid,
            owner,
        })
    }
    pub fn alive(&self) -> bool {
        process(self.view) == self.pid && process(self.controller) == self.owner
    }
    pub fn floating(&self) -> bool {
        !self.frame.is_null()
    }
    pub fn show(&self, active: bool, rect: RECT, focus: bool) {
        if !self.alive() {
            return;
        }
        unsafe {
            if !active {
                if GetWindowLongW(self.view, GWL_STYLE) as u32 & WS_VISIBLE != 0 {
                    PostMessageW(self.view, WM_ACTIVATE, WA_INACTIVE as usize, 0);
                    ShowWindow(self.view, SW_HIDE);
                    self.level.set(0);
                    self.hidden_since.set(Some(Instant::now()));
                }
                return;
            }
            self.hidden_since.set(None);
            let was_hidden = GetWindowLongW(self.view, GWL_STYLE) as u32 & WS_VISIBLE == 0;
            SetWindowPos(
                self.view,
                HWND_TOP,
                rect.left,
                rect.top,
                (rect.right - rect.left).max(1),
                (rect.bottom - rect.top).max(1),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            if self.level.replace(0) > 0 {
                PostMessageW(self.controller, dj_native::IDLE_VIEW, self.view as usize, 1);
            }
            if was_hidden || focus {
                PostMessageW(self.view, WM_ACTIVATE, WA_ACTIVE as usize, 0);
                if focus {
                    SetFocus(self.view);
                }
            }
        }
    }
    pub fn pids(&self) -> [u32; 2] {
        [self.pid, self.owner]
    }
    pub fn state(&self) -> &'static str {
        if self.floating() {
            "独立窗口"
        } else if self.level.get() > 1 {
            "深度节省"
        } else if self.level.get() == 1 {
            "视图休眠"
        } else if self.hidden_since.get().is_some() {
            "后台待命"
        } else {
            "运行中"
        }
    }
    // Send at most two hints per hide. The controller rechecks the same
    // child HWND and never cancels a background operation for these hints.
    pub fn release_if_idle(&self) -> bool {
        let Some(since) = self.hidden_since.get() else {
            return false;
        };
        let age = since.elapsed().as_secs();
        if age >= 60 {
            self.rest(2)
        } else if age >= 12 {
            self.rest(1)
        } else {
            false
        }
    }
    pub fn can_offer_rest(&self) -> bool {
        self.level.get() == 0 && self.can_rest()
    }
    fn can_rest(&self) -> bool {
        !self.floating()
            && self.hidden_since.get().is_some()
            && self.alive()
            && dj_native::hidden_view(self.view as usize, self.pid)
    }
    pub fn rest(&self, level: u8) -> bool {
        if level <= self.level.get() || !self.can_rest() {
            return false;
        }
        if unsafe { PostMessageW(self.controller, dj_native::IDLE_VIEW, self.view as usize, 0) }
            != 0
        {
            self.level.set(level);
            true
        } else {
            false
        }
    }
    pub fn reparent(&mut self, parent: HWND, main: HWND) -> Result<()> {
        ensure!(self.alive(), "插件已经关闭");
        unsafe {
            ShowWindow(self.view, SW_HIDE);
            SetParent(self.view, parent);
            if GetParent(self.view) != parent {
                ShowWindow(self.view, SW_SHOWNA);
                bail!("无法移动标签，请重试")
            }
            let old = self.frame;
            self.frame = if parent == main { null_mut() } else { parent };
            if !old.is_null() {
                DestroyWindow(old);
            }
            Ok(())
        }
    }
    pub fn close(&self) {
        if self.alive() {
            unsafe {
                PostMessageW(self.view, WM_CLOSE, 0, 0);
            }
        }
    }
}
#[derive(Default)]
pub(super) struct Workspace {
    pub panes: Vec<Pane>,
    pub active: Option<String>,
}
impl Workspace {
    pub fn find(&self, id: &str) -> Option<usize> {
        self.panes.iter().position(|p| p.id == id)
    }
    pub fn current(&self) -> Option<usize> {
        self.find(self.active.as_deref()?)
    }
    pub fn visible(&self) -> Vec<usize> {
        self.panes
            .iter()
            .enumerate()
            .filter(|(_, p)| !p.floating())
            .map(|(i, _)| i)
            .collect()
    }
    pub fn cycle(&self, previous: bool) -> Option<usize> {
        let list = self.visible();
        let n = list.len();
        if n == 0 {
            return None;
        }
        let i = self
            .current()
            .and_then(|i| list.iter().position(|&x| x == i));
        Some(
            list[match i {
                Some(a) if previous => (a + n - 1) % n,
                Some(a) => (a + 1) % n,
                None if previous => n - 1,
                None => 0,
            }],
        )
    }
    pub fn fallback(&mut self, at: usize) {
        let list = self.visible();
        self.active = list
            .iter()
            .find(|&&i| i >= at)
            .or_else(|| list.last())
            .map(|&i| self.panes[i].id.clone());
    }
    pub fn prune_for(&mut self, managed: Option<&str>) -> bool {
        let mut changed = false;
        for i in (0..self.panes.len()).rev() {
            if self.panes[i].alive() {
                continue;
            }
            let p = self.panes.remove(i);
            if p.floating() {
                unsafe {
                    DestroyWindow(p.frame);
                }
            }
            if self.active.as_ref() == Some(&p.id) {
                if managed == Some(p.id.as_str()) {
                    self.active = None;
                } else {
                    self.fallback(i);
                }
            }
            changed = true;
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn switching_skips_detached_pages_and_wraps() {
        let mut ui = Workspace::default();
        for id in ["a", "b", "c"] {
            ui.panes.push(Pane {
                id: id.into(),
                pid: 1,
                owner: 2,
                view: null_mut(),
                controller: null_mut(),
                hidden_since: Default::default(),
                level: Default::default(),
                frame: null_mut(),
            });
        }
        ui.active = Some("b".to_string());
        ui.panes[1].frame = std::ptr::dangling_mut();
        ui.fallback(1);
        assert_eq!(ui.current(), Some(2));
        assert_eq!(ui.cycle(false), Some(0));
        ui.active = Some("a".to_string());
        assert_eq!(ui.cycle(true), Some(2));
        ui.panes.remove(0);
        ui.fallback(0);
        assert_eq!(ui.active.as_deref(), Some("c"));
        ui.panes.remove(1);
        ui.fallback(1);
        assert!(ui.active.is_none());
        assert_eq!(ui.cycle(false), None);
    }
    #[test]
    fn managed_prune_returns_home_without_falling_back_to_sibling_tab() {
        let make = || {
            let mut ui = Workspace::default();
            for (id, pid) in [("a", 0), ("b", 1), ("c", 0)] {
                ui.panes.push(Pane {
                    id: id.into(),
                    pid,
                    owner: pid * 2,
                    view: null_mut(),
                    controller: null_mut(),
                    hidden_since: Default::default(),
                    level: Default::default(),
                    frame: null_mut(),
                });
            }
            ui
        };
        let mut ui = make();
        ui.active = Some("b".into());
        assert!(ui.prune_for(Some("b")));
        assert!(ui.find("b").is_none());
        assert!(ui.active.is_none());

        let mut ui = make();
        ui.active = Some("b".into());
        assert!(ui.prune_for(None));
        assert_eq!(ui.active.as_deref(), Some("c"));

        let mut ui = make();
        ui.active = Some("a".into());
        assert!(ui.prune_for(Some("b")));
        assert_eq!(ui.active.as_deref(), Some("a"));

        let mut ui = make();
        ui.active = None;
        assert!(ui.prune_for(Some("b")));
        assert!(ui.active.is_none());
    }
}
