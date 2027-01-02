//! Native launchpad. Keep message dispatch reentrant while a plugin closes or
//! the system file picker runs. Mutations execute only in the outer loop.
use super::*;
use std::{
    ffi::OsString,
    mem::size_of,
    os::windows::ffi::OsStringExt,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{Controls::Dialogs::*, HiDpi::*, Shell::*},
};
const TRAY: u32 = WM_APP + 1;
const SHOW: u32 = WM_APP + 2;
const ACT: u32 = WM_APP + 3;
const LIST: i32 = 100;
const OPEN: usize = 1;
const ADD: usize = 2;
const STATE: usize = 3;
const BACK: usize = 4;
const REMOVE: usize = 5;
const LOCAL: usize = 6;
const REFRESH: usize = 7;
const QUIT: usize = 8;
pub(crate) fn request_exit(window: HWND) -> Result<()> {
    anyhow::ensure!(
        unsafe { PostMessageW(window, ACT, QUIT, 0) } != 0,
        "无法请求旧版本退出"
    );
    Ok(())
}
const INIT: usize = 10;
const HOME: usize = 11;
const POP: usize = 12;
const RETURN: usize = 13;
const CLOSE: usize = 14;
const PREVIOUS: usize = 15;
const NEXT: usize = 16;
const SCROLL_UP: usize = 17;
const SCROLL_DOWN: usize = 18;
const REST: usize = 6;
const ROW_MENU: usize = 7;
const ROW_INFO: usize = 8;
const FILTER_ALL: usize = 30;
const FILTER_RUNNING: usize = 31;
const FILTER_DISABLED: usize = 32;
const FILTER_INSTALLED: usize = 33;
const FILTER_UPDATES: usize = 34;
const SYNC: usize = 35;
const BATCH: usize = 36;
const PAUSE: usize = 37;
const STOP_DOWNLOAD: usize = 38;
const QUEUE: usize = 39;
const PICK: usize = 9;
#[path = "market.rs"]
mod market;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Filter {
    #[default]
    All,
    Running,
    Disabled,
    Installed,
    Updates,
}
impl Filter {
    fn command(self) -> usize {
        match self {
            Self::All => FILTER_ALL,
            Self::Running => FILTER_RUNNING,
            Self::Disabled => FILTER_DISABLED,
            Self::Installed => FILTER_INSTALLED,
            Self::Updates => FILTER_UPDATES,
        }
    }
    fn includes(self, row: &Row, running: bool) -> bool {
        match self {
            Self::All => true,
            Self::Running => row.installed && row.enabled && running,
            Self::Disabled => row.installed && !row.enabled,
            Self::Installed => row.installed,
            Self::Updates => row.installed && (row.available.is_some() || row.remote.is_some()),
        }
    }
}
impl Row {
    fn menu(&self, can_rest: bool) -> Vec<(usize, String)> {
        let mut items = vec![(ROW_INFO, "查看详情".to_owned())];
        if self.installed {
            let system = dj_native::system_plugin(&self.app.id);
            if can_rest && self.enabled {
                items.push((REST, "休眠释放内存".into()));
            }
            if self.enabled && !system {
                items.push((STATE, "停用插件".into()));
            }
            if let Some(version) = &self.previous {
                items.push((BACK, format!("回滚至上一版本\t{version}")));
            }
            if !system {
                items.push((0, String::new()));
                items.push((REMOVE, "卸载插件…".into()));
            }
        }
        items
    }
}

const SCROLL_TO: u32 = WM_APP + 15;
#[path = "resources.rs"]
mod resources;

const TAB: usize = 300;
const ROW: usize = 1000;
const LAYOUT: u32 = WM_APP + 4;
const FLOAT_CLOSE: u32 = WM_APP + 5;
const FLOAT_DOCK: u32 = WM_APP + 6;

const REGISTER: u32 = WM_APP + 81;
const KEYEND: u32 = WM_APP + 101;
const QUICK: u32 = WM_APP + 13;
const TAB_OP: u32 = WM_APP + 14;
const CANCEL: usize = 19;
const RETRY: usize = 20;
const DETAILS: usize = 21;
const EARLIER: usize = 22;
const LATER: usize = 23;
const MORE: usize = 24;
const PALETTE: usize = 25;
const COLLAPSE: usize = 26;
#[path = "rail.rs"]
mod rail;
#[path = "tabs.rs"]
mod tabs;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};
use tabs::{Launch, Opening};
use windows_sys::Win32::UI::{
    Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
    Input::KeyboardAndMouse::{GetFocus, SetFocus},
};
#[path = "paint.rs"]
mod paint;
#[path = "panes.rs"]
mod panes;
use panes::{Pane, Workspace};
pub(super) fn activate_controller(window: HWND, expected: &std::ffi::OsStr) -> bool {
    panes::activate_controller(window, Path::new(expected))
}
pub fn alert(s: &str) {
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(s).as_ptr(),
            wide("豆角 2.0").as_ptr(),
            MB_ICONWARNING | MB_OK,
        );
    }
}
fn ask(w: HWND, s: &str) -> bool {
    unsafe { paint::prompt(w, "确认插件操作", s, true) }
}
fn choose(w: HWND) -> Option<PathBuf> {
    unsafe {
        let mut file = vec![0u16; 32768];
        let ext = wide("豆角原生插件 (*.djn)\0*.djn\0");
        let title = wide("选择安装或升级包");
        let mut d = OPENFILENAMEW {
            lStructSize: size_of::<OPENFILENAMEW>() as u32,
            hwndOwner: w,
            lpstrTitle: title.as_ptr(),
            lpstrFilter: ext.as_ptr(),
            lpstrFile: file.as_mut_ptr(),
            nMaxFile: file.len() as u32,
            Flags: OFN_NOCHANGEDIR | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_DONTADDTORECENT,
            ..Default::default()
        };
        if GetOpenFileNameW(&mut d) == 0 {
            return None;
        }
        let n = file.iter().position(|x| *x == 0)?;
        Some(OsString::from_wide(&file[..n]).into())
    }
}
unsafe fn tray(w: HWND, op: u32) {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: w,
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY,
        hIcon: LoadIconW(GetModuleHandleW(null()), std::ptr::without_provenance(1)),
        ..Default::default()
    };
    let s = wide("豆角 2.0  ·  打开主窗口");
    data.szTip[..s.len()].copy_from_slice(&s);
    Shell_NotifyIconW(op, &data);
}
#[derive(Clone)]
struct Row {
    app: App,
    available: Option<(App, PathBuf)>,
    remote: Option<dj_native::catalog::Offer>,
    installed: bool,
    enabled: bool,
    previous: Option<String>,
}

static RESTORE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
const ACTIVATED: u32 = WM_APP + 8;

const READY: u32 = WM_APP + 10;
// Only a palette index crosses the service boundary, never a configuration file.
const APPEARANCE: u32 = WM_APP + 12;
const HOST_UPDATE: u32 = WM_APP + 16;
// OS dialogs, window dragging and cross-thread focus changes can all pump
// nested message loops. Retain user commands until the outer loop can safely
// update the workspace. Only the wake-up notice is expendable (timer fallback).
use std::collections::VecDeque;
thread_local! {
    static PENDING: std::cell::RefCell<VecDeque<(u32,usize,isize)>> = const { std::cell::RefCell::new(VecDeque::new()) };
}
unsafe fn enqueue(main: HWND, msg: u32, p: usize, l: isize) {
    PENDING.with(|q| q.borrow_mut().push_back((msg, p, l)));
    PostMessageW(main, READY, 0, 0);
}
unsafe extern "system" fn wnd(w: HWND, msg: u32, p: WPARAM, l: LPARAM) -> LRESULT {
    if msg == WM_NCCREATE {
        let ptr = (*(l as *const CREATESTRUCTW)).lpCreateParams;
        SetWindowLongPtrW(w, GWLP_USERDATA, ptr as isize);
    }
    let owner = GetWindowLongPtrW(w, GWLP_USERDATA) as HWND;
    let floating = !owner.is_null();
    let main = if floating { owner } else { w };
    match msg {
        WM_GETMINMAXINFO => {
            let mm = &mut *(l as *mut MINMAXINFO);
            mm.ptMinTrackSize.x =
                paint::px(w, if floating { 830 } else { 960 }).min(GetSystemMetrics(SM_CXSCREEN));
            mm.ptMinTrackSize.y = paint::px(w, 540).min(GetSystemMetrics(SM_CYSCREEN) - 32);
        }
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(
                w,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOACTIVATE | SWP_NOZORDER,
            );
            PostMessageW(main, LAYOUT, 0, w as isize);
        }
        WM_CONTEXTMENU if !floating && l != -1 => {
            let mut pt = POINT {
                x: l as i16 as i32,
                y: (l >> 16) as i16 as i32,
            };
            ScreenToClient(w, &mut pt);
            if let Some(i) = paint::card_index(pt) {
                enqueue(w, ACT, ROW + i * 10 + ROW_MENU, 0);
                return 0;
            }
            return DefWindowProcW(w, msg, p, l);
        }
        WM_COMMAND => {
            let id = p & 65535;
            let tag = p >> 16;
            if floating {
                if id == RETURN {
                    enqueue(main, FLOAT_DOCK, 0, w as isize);
                }
            } else if tag == BN_CLICKED as usize {
                enqueue(w, ACT, id, 0);
            }
        }
        WM_DRAWITEM => {
            paint::draw(w, &*(l as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_VSCROLL
            if !floating && !GetDlgItem(w, 27).is_null() && GetDlgItem(w, 27) == l as HWND =>
        {
            if let Some(index) = paint::track_index(p) {
                enqueue(w, SCROLL_TO, index, 0);
            }
            return 0;
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if !floating => {
            if paint::wheel(w, msg, p, l) || tabs::wheel(w, msg, p, l) {
                return 0;
            }
            return DefWindowProcW(w, msg, p, l);
        }
        WM_EXITSIZEMOVE if floating => {
            PostMessageW(main, LAYOUT, 0, w as isize);
        }
        WM_MOUSEMOVE | WM_CAPTURECHANGED | WM_LBUTTONUP if floating => {
            tabs::moving(w, main, msg, l)
        }
        WM_LBUTTONDOWN if floating && (l as i32 >> 16) < paint::px(w, 46) => {
            // Only a drag of our custom title strip may merge a floating frame.
            tabs::drag_frame(w, main, l);
        }
        WM_PAINT => paint::paint(w, floating),
        WM_ERASEBKGND => return 1,
        WM_SIZE if p != SIZE_MINIMIZED as usize => {
            PostMessageW(main, LAYOUT, 0, w as isize);
        }
        WM_ACTIVATE => {
            PostMessageW(main, ACTIVATED, p, w as isize);
        }
        WM_CLOSE if floating => {
            enqueue(main, FLOAT_CLOSE, 0, w as isize);
        }
        WM_CLOSE => {
            ShowWindow(w, SW_HIDE);
        }
        WM_DESTROY if !floating => {
            tray(w, NIM_DELETE);
            PostQuitMessage(0);
        }
        TRAY if !floating && l as u32 == WM_RBUTTONUP => {
            SetForegroundWindow(w);
            let op = tabs::menu(
                w,
                &[
                    (REFRESH, "打开主窗口".into()),
                    (HOME, "插件中心".into()),
                    (0, String::new()),
                    (QUIT, "退出豆角及插件".into()),
                ],
            ) as i32;
            if op == QUIT as i32 {
                enqueue(w, ACT, QUIT, 0);
            } else if op != 0 {
                PostMessageW(w, SHOW, (op == HOME as i32) as usize, 0);
            }
        }
        SHOW | TRAY if !floating && (msg == SHOW || l as u32 == WM_LBUTTONUP) => {
            panes::reveal(w);
            enqueue(
                w,
                ACT,
                if msg == SHOW && p != 0 { HOME } else { REFRESH },
                0,
            );
        }
        REGISTER..=KEYEND | ACT | FLOAT_CLOSE | FLOAT_DOCK | HOST_UPDATE if !floating => {
            enqueue(main, msg, p, l);
        }
        WM_EXITSIZEMOVE => {
            PostMessageW(main, LAYOUT, 0, w as isize);
        }
        _ if !floating && Some(&msg) == RESTORE.get() => tray(w, NIM_ADD),
        _ => return DefWindowProcW(w, msg, p, l),
    }
    0
}
unsafe fn new_frame(class: &str, title: &str, owner: HWND) -> Result<HWND> {
    let h = GetModuleHandleW(null());
    let name = wide(class);
    let wc = WNDCLASSW {
        lpfnWndProc: Some(wnd),
        hInstance: h,
        lpszClassName: name.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        hIcon: LoadIconW(h, std::ptr::without_provenance(1)),
        ..Default::default()
    };
    ensure!(
        RegisterClassW(&wc) != 0 || GetLastError() == ERROR_CLASS_ALREADY_EXISTS,
        "无法注册窗口"
    );
    let mut area = RECT::default();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut area as *mut RECT).cast(), 0);
    let scale = GetDpiForSystem() as i32;
    let dx = area.right - area.left;
    let dy = area.bottom - area.top;
    let width = (if owner.is_null() { 1420 } else { 1200 } * scale / 96).min(dx);
    let height = (870 * scale / 96).min(dy);
    let window = CreateWindowExW(
        WS_EX_APPWINDOW,
        name.as_ptr(),
        wide(title).as_ptr(),
        WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
        area.left + (dx - width) / 2,
        area.top + (dy - height) / 2,
        width,
        height,
        null_mut(),
        null_mut(),
        h,
        owner.cast(),
    );
    ensure!(!window.is_null(), "无法创建主窗口");
    Ok(window)
}
struct Job {
    rx: mpsc::Receiver<Result<bool>>,
    target: Option<String>,
    blocked_activate: bool,
}
fn suppress_job_activation(job: Option<&Job>, id: &str, dirty: bool) -> bool {
    job.is_some_and(|job| job.target.as_deref() == Some(id)) && !dirty
}
struct Manager {
    w: HWND,
    host: Arc<Host>,
    rows: Vec<Row>,
    space: Workspace,
    controls: Vec<usize>,
    page: usize,
    filter: Filter,
    market: market::Market,
    resources: resources::Resources,
    note: String,
    launches: Vec<(Option<Launch>, std::thread::JoinHandle<Result<()>>)>,
    opening: Vec<Opening>,
    selected: Option<String>,
    cancelled: std::collections::HashMap<String, Instant>,
    tab_order: Vec<String>,
    detached_at: std::collections::BTreeMap<String, usize>,
    dirty: std::collections::BTreeSet<String>,
    offset: usize,
    last_active: Option<String>,
    theme: dj_visual::Watcher,
    root: PathBuf,
    job: Option<Job>,
    changed: Option<std::time::SystemTime>,
}
impl Manager {
    pub(super) fn managed_target(&self) -> Option<&str> {
        self.job.as_ref().and_then(|job| job.target.as_deref())
    }
    fn title(&self, id: &str) -> String {
        self.rows
            .iter()
            .find(|r| r.app.id == id)
            .map(|r| r.app.title.clone())
            .unwrap_or_else(|| id.into())
    }
    fn stamp(&self) -> Option<std::time::SystemTime> {
        std::fs::metadata(
            profile_dir(&self.host.profile)
                .ok()?
                .join("native-v1/apps.json"),
        )
        .ok()?
        .modified()
        .ok()
    }
    fn layout(&mut self, focus: bool) {
        self.sync_tabs();
        let text = self
            .selected
            .as_ref()
            .or(self.space.active.as_ref())
            .map(String::as_str)
            .map(|id| self.title(id))
            .unwrap_or("插件中心".into());
        unsafe {
            paint::layout(self, focus);
            SetWindowTextW(
                self.w,
                wide(&format!(
                    "豆角 2.0   /   {text}   ·   {}",
                    include_str!("../../release-version.txt").trim()
                ))
                .as_ptr(),
            );
        }
    }
    fn refresh(&mut self) -> Result<()> {
        self.changed = self.stamp();
        let mut rows = std::collections::BTreeMap::new();
        for (id, s) in self.host.store.list()? {
            rows.insert(
                id,
                Row {
                    app: s.current,
                    installed: true,
                    enabled: s.enabled,
                    previous: s.previous.map(|p| p.version),
                    available: None,
                    remote: None,
                },
            );
        }
        for (a, p) in self.host.bundles(false)? {
            let r = rows.entry(a.id.clone()).or_insert_with(|| Row {
                app: a.clone(),
                installed: false,
                enabled: false,
                previous: None,
                available: None,
                remote: None,
            });
            if !r.installed
                || semver::Version::parse(&r.app.version)? < semver::Version::parse(&a.version)?
            {
                r.available = Some((a, p));
            }
        }
        self.merge_offers(&mut rows)?;
        self.rows = rows.into_values().collect();
        self.rows.sort_by_key(|r| r.app.order);
        // A previous manifest may not declare its icon. The ID can select a
        // built-in icon or the generic fallback, without changing the package.
        for r in &mut self.rows {
            if r.app.icon.is_empty() {
                r.app.icon = r.app.id.clone();
            }
        }
        self.measure(true);
        self.layout(false);
        Ok(())
    }

    fn select(&mut self, i: usize) {
        let Some(p) = self.space.panes.get(i) else {
            return;
        };
        if !p.alive() {
            return;
        }
        rail::recent(&p.id);
        let was_pending = self.selected.take().is_some();
        self.last_active = None;
        if p.floating() {
            if was_pending {
                self.layout(false);
            }
            let p = &self.space.panes[i];
            panes::reveal(p.frame);
            unsafe {
                paint::floating(p, true);
            }
        } else if !was_pending
            && self.space.active.as_ref() == Some(&p.id)
            && unsafe { IsWindowVisible(p.view) != 0 }
        {
            panes::reveal(self.w);
            unsafe {
                if GetFocus() != p.view {
                    SetFocus(p.view);
                }
            }
        } else {
            self.space.active = Some(p.id.clone());
            panes::reveal(self.w);
            self.layout(true);
        }
    }
    fn start_services(&mut self, request: Option<(String, Vec<String>)>) {
        let host = self.host.clone();
        let foreground = self
            .opening
            .iter()
            .map(|a| a.id.clone())
            .collect::<Vec<_>>();
        self.launches.push((
            None,
            std::thread::spawn(move || {
                let t = Instant::now();
                let requested = request
                    .map(|(id, args)| host.launch(&id, &args))
                    .transpose();
                let background = host.start_background(&foreground);
                dj_native::timing::record(&host.profile, "background_dispatch", t);
                requested?;
                background
            }),
        ));
    }
    fn open(&mut self, index: usize) -> Result<()> {
        self.open_with(index, Vec::new())
    }
    fn home(&mut self) {
        self.selected = None;
        self.space.active = None;
        self.layout(false);
        self.measure(true);
    }
    fn toggle(&mut self, i: usize) -> Result<()> {
        let Some(p) = self.space.panes.get(i) else {
            return Ok(());
        };
        let title = self.title(&p.id);
        if p.floating() {
            let name = p.id.clone();
            self.space.panes[i].reparent(self.w, self.w)?;
            if let Some(pos) = self.detached_at.remove(&name) {
                self.tab_order.insert(pos.min(self.tab_order.len()), name);
            }
            self.select(i);
        } else {
            let frame = unsafe {
                new_frame(
                    &format!("Doujiao2.Floating.{}", self.host.profile),
                    &format!("{title}    /    豆角 2.0"),
                    self.w,
                )?
            };
            unsafe {
                paint::decorate(frame);
            }
            if let Err(err) = self.space.panes[i].reparent(frame, self.w) {
                unsafe {
                    DestroyWindow(frame);
                }
                return Err(err);
            }
            if self.space.current() == Some(i) {
                self.space.fallback(i);
            }
            let pop_id = self.space.panes[i].id.clone();
            if let Some(pos) = self.tab_order.iter().position(|id| id == &pop_id) {
                self.detached_at.insert(pop_id.clone(), pos);
            }
            self.layout(false);
            let i = self.space.find(&pop_id).context("弹出窗口已关闭")?;
            panes::reveal(frame);
            unsafe {
                paint::floating(&self.space.panes[i], true);
            }
        }
        Ok(())
    }
    fn cycle(&mut self, prev: bool) {
        if let Some(i) = self.space.cycle(prev) {
            self.select(i)
        }
    }
    fn registered(&mut self, msg: u32, view: HWND, controller: HWND) -> Result<()> {
        if view.is_null() || controller.is_null() || unsafe { IsWindow(view) } == 0 {
            return Ok(());
        }
        if let Some(i) = self
            .space
            .panes
            .iter()
            .position(|p| p.view == view && p.controller == controller && p.alive())
        {
            match msg - REGISTER {
                0 => {}
                1 => {
                    let id = self.space.panes[i].id.clone();
                    if suppress_job_activation(self.job.as_ref(), &id, self.dirty.contains(&id)) {
                        if let Some(job) = self.job.as_mut() {
                            job.blocked_activate = true;
                        }
                    } else {
                        self.select(i);
                    }
                }
                2 => self.close_id(self.space.panes[i].id.clone()),
                3 | 4 => {
                    if !self.space.panes[i].floating() {
                        self.cycle(msg - REGISTER == 3)
                    }
                }
                5 => self.toggle(i)?,
                6 => self.perform(HOME)?,
                7..=15 => self.perform(TAB + 2 * (msg - REGISTER - 7) as usize)?,
                16 => self.perform(PALETTE)?,
                17 => self.perform(COLLAPSE)?,
                20 => self.capture_shortcut()?,
                18 | 19 => {
                    let name = self.space.panes[i].id.clone();
                    let changed = if msg == REGISTER + 18 {
                        self.dirty.insert(name)
                    } else {
                        self.dirty.remove(&name)
                    };
                    if changed {
                        self.layout(false);
                    }
                }
                _ => {}
            }
            return Ok(());
        }
        if msg != REGISTER {
            return Ok(());
        }
        let managed = self.managed_target().map(str::to_owned);
        self.space.prune_for(managed.as_deref());
        if self.changed != self.stamp() {
            self.refresh()?;
        }
        let Some(row) = self
            .rows
            .iter()
            .find(|row| row.enabled && self.host.handle(&row.app.id) == controller)
        else {
            return Ok(());
        };
        let id = row.app.id.clone();
        ensure!(self.space.find(&id).is_none(), "插件已有窗口");
        let started = Instant::now();
        let view = match Pane::attach(&self.host, self.w, &row.app, view, controller) {
            Ok(v) => v,
            Err(e) => {
                self.failure(&id, format!("{e:#}"));
                self.layout(false);
                return Ok(());
            }
        };
        if self.cancelled.remove(&id).is_some() {
            view.close();
            return Ok(());
        }
        dj_native::timing::record(&self.host.profile, "window_attach", started);
        let i = self.space.panes.len();
        self.space.panes.push(view);
        let capture = self.opening.iter().any(|a| a.id == id && a.capture);
        let pending = self.opening.iter().any(|a| a.id == id);
        if capture {
            tabs::notify_capture(&self.space.panes[i]);
        }
        self.opening.retain(|a| a.id != id);
        if self.opening.is_empty() {
            self.note = tip().into();
        }
        if !pending || self.selected.as_ref() == Some(&id) {
            self.select(i)
        } else {
            self.layout(false)
        }
        Ok(())
    }
    fn job(
        &mut self,
        target: Option<String>,
        f: impl FnOnce(&Host) -> Result<bool> + Send + 'static,
    ) -> Result<()> {
        ensure!(self.job.is_none(), "有插件正在更新，请稍后再试");
        let (tx, rx) = mpsc::channel();
        let host = self.host.clone();
        let launches = std::mem::take(&mut self.launches);
        self.job = Some(Job {
            rx,
            target,
            blocked_activate: false,
        });
        self.note = "正在处理，请稍候…".into();
        self.layout(false);
        std::thread::spawn(move || {
            // Management and exit must not race pending process creation.
            for (_, launch) in launches {
                let _ = launch.join();
            }
            let _ = tx.send(f(&host));
        });
        Ok(())
    }
    fn check(&mut self) -> Result<()> {
        let managed = self.managed_target().map(str::to_owned);
        let mut rebuild = self.space.prune_for(managed.as_deref());
        if let Some(next) = self.theme.poll(&self.root) {
            self.apply_theme(next);
            rebuild = true;
        }
        rebuild |= self.sample_due();
        let mut transition = false;
        for pane in &self.space.panes {
            transition |= pane.release_if_idle();
        }
        if transition && self.selected.is_none() && self.space.active.is_none() {
            self.measure(true);
            rebuild = true
        }
        while let Some(i) = self
            .launches
            .iter()
            .position(|(_, task)| task.is_finished())
        {
            let (id, task) = self.launches.swap_remove(i);
            if let Err(err) = task
                .join()
                .unwrap_or_else(|_| Err(anyhow::anyhow!("启动任务中断")))
            {
                if let Some(job) = id {
                    if self.opening.iter().any(|a| job.matches(a)) {
                        self.failure(&job.id, format!("{err:#}"));
                        rebuild = true;
                    } else if !job.cancelled() {
                        self.note = format!("{err:#}");
                        rebuild = true;
                    }
                } else {
                    return Err(err);
                }
            }
        }
        if let Some(job) = &self.job {
            let answer = match job.rx.try_recv() {
                Ok(v) => Some(v),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err(anyhow::anyhow!("插件管理任务已中断"))),
            };
            if let Some(answer) = answer {
                let job = self.job.take().unwrap();
                self.space.prune_for(job.target.as_deref());
                let installed = self.market.installing.take();
                if answer.is_err() && job.blocked_activate {
                    if let Some(i) = job.target.as_deref().and_then(|id| self.space.find(id)) {
                        self.select(i);
                    }
                }
                if let (Some(offer), Err(error)) = (&installed, &answer) {
                    self.note = format!("{} · {error}", offer.app.title);
                    self.market.failed.push((offer.clone(), error.to_string()));
                    self.refresh()?;
                    return Ok(());
                }
                if answer? {
                    unsafe {
                        DestroyWindow(self.w);
                    }
                    return Ok(());
                }
                self.note = installed.map_or_else(
                    || "操作完成，其他插件保持运行。".into(),
                    |o| {
                        if self.market.queue.is_empty() && !self.market.failed.is_empty() {
                            format!(
                                "{} 已安装，另有 {} 项未完成，可在下载管理中重试",
                                o.app.title,
                                self.market.failed.len()
                            )
                        } else {
                            format!("{} {} 安装完成", o.app.title, o.app.version)
                        }
                    },
                );
                self.refresh()?;
                self.start_services(None);
                return Ok(());
            }
        }
        self.step_market()?;
        rebuild |= self.progress();
        if self.changed != self.stamp() {
            self.refresh()?;
        } else if rebuild {
            self.layout(false);
        }
        Ok(())
    }
    fn row_menu(&mut self, i: usize, row: &Row) -> Result<()> {
        let id = &row.app.id;
        let can_rest = !self.dirty.contains(id)
            && self
                .space
                .panes
                .iter()
                .any(|p| p.id == *id && p.can_offer_rest());
        let items = row.menu(can_rest);
        let cmd = unsafe {
            let trigger = GetDlgItem(self.w, (ROW + i * 10 + ROW_MENU) as i32);
            if trigger.is_null() || IsWindowVisible(trigger) == 0 {
                return Ok(());
            }
            let mut r = RECT::default();
            GetWindowRect(trigger, &mut r);
            rail::popup_with_danger(
                self.w,
                &items,
                POINT {
                    x: r.left - paint::px(self.w, 124),
                    y: r.bottom,
                },
                Some(REMOVE),
            )
        };
        if cmd != 0 && items.iter().any(|(action, _)| *action == cmd) {
            self.perform(ROW + i * 10 + cmd)?;
        }
        Ok(())
    }
    fn perform(&mut self, cmd: usize) -> Result<()> {
        match cmd {
            INIT => self.refresh()?,
            tabs::CAPTURE => self.capture_shortcut()?,
            PALETTE => unsafe { rail::palette(self.w) },
            COLLAPSE => unsafe { rail::toggle(self.w) },
            CANCEL | RETRY | DETAILS | EARLIER | LATER | MORE => self.tab_command(cmd)?,

            SYNC | BATCH | PAUSE | STOP_DOWNLOAD => self.control_download(cmd)?,
            QUEUE => self.show_queue(),
            QUIT if self.market.busy() => {
                self.market.quitting = true;
                self.control_download(STOP_DOWNLOAD)?;
            }
            QUIT => self.job(None, |host| {
                for id in host.store.list()?.keys() {
                    host.stop(id)?;
                }
                host.stop(dj_native::SERVICES)?;
                Ok(true)
            })?,
            REFRESH => self.refresh()?,
            FILTER_ALL | FILTER_RUNNING | FILTER_DISABLED | FILTER_INSTALLED | FILTER_UPDATES
                if self.selected.is_none() && self.space.active.is_none() =>
            {
                self.filter = match cmd {
                    FILTER_RUNNING => Filter::Running,
                    FILTER_DISABLED => Filter::Disabled,
                    FILTER_INSTALLED => Filter::Installed,
                    FILTER_UPDATES => Filter::Updates,
                    _ => Filter::All,
                };
                self.page = 0;
                self.layout(false);
            }
            HOME => {
                self.home();
                self.refresh()?;
            }
            POP => {
                if let Some(i) = self.space.current() {
                    self.toggle(i)?;
                }
            }
            CLOSE => {
                if let Some(id) = self.selected.clone().or_else(|| self.space.active.clone()) {
                    self.close_id(id);
                }
            }
            PREVIOUS | NEXT => self.cycle(cmd == PREVIOUS),
            SCROLL_UP | SCROLL_DOWN => {
                self.page = if cmd == SCROLL_DOWN {
                    self.page + 1
                } else {
                    self.page.saturating_sub(1)
                };
                self.layout(false);
            }
            LOCAL => {
                let Some(path) = choose(self.w) else {
                    return Ok(());
                };
                let app = self.host.store.inspect(&path)?;
                if ask(self.w,&format!("安装或升级 {} {}？\n\n{}\n\n原生插件以当前用户权限运行。更新会关闭目标插件，请先保存其内容。",app.title,app.version,app.summary)){
                    let target = app.id.clone();
                    self.job(Some(target), move|h|h.install(&path,Some(&app)).map(|_|false))?;
                }
            }
            TAB..=999 => {
                if let Some(id) = self.tab_order.get((cmd - TAB) / 2).cloned() {
                    if cmd % 2 == 1 {
                        self.close_id(id)
                    } else {
                        self.pick(&id)
                    }
                }
            }
            ROW.. => {
                let i = (cmd - ROW) / 10;
                if cmd % 10 == OPEN {
                    return self.open(i);
                }
                let Some(row) = self.rows.get(i).cloned() else {
                    return Ok(());
                };
                let id = row.app.id.clone();
                let title = row.app.title.clone();
                if cmd % 10 == PICK {
                    self.choose_offer(&row);
                    return Ok(());
                }
                if cmd % 10 == ROW_MENU {
                    return self.row_menu(i, &row);
                }
                if cmd % 10 == ROW_INFO {
                    let resource = self
                        .resources
                        .labels
                        .get(&id)
                        .map_or("", |info| info.detail.as_str());
                    let label = if dj_native::system_plugin(&id) {
                        "内置系统插件"
                    } else if !row.installed {
                        "未安装"
                    } else if row.enabled {
                        "已启用"
                    } else {
                        "已停用"
                    };
                    let info = format!(
                        "{title}  ·  {}  ·  {label}\n{id}  ·  API {}\n\n{}\n\n{resource}",
                        row.app.version, row.app.api, row.app.summary
                    );
                    unsafe {
                        paint::prompt(self.w, "插件详情", info.trim(), false);
                    }
                    return Ok(());
                }
                if dj_native::system_plugin(&id) && matches!(cmd % 10, STATE | REMOVE) {
                    anyhow::bail!("系统插件仅可打开、升级和回滚");
                }
                if cmd % 10 == REST {
                    self.note = if !self.dirty.contains(&id)
                        && self.space.panes.iter().any(|p| p.id == id && p.rest(1))
                    {
                        format!("已请求「{title}」释放可重建的缓存。后台任务继续运行。")
                    } else {
                        "此标签当前无需休眠。".into()
                    };
                    self.measure(true);
                    self.layout(false);
                    return Ok(());
                }
                if cmd % 10 == ADD {
                    if let Some(offer) = row.remote {
                        if self.market.is_failed(&id) {
                            self.retry_downloads(Some(&id));
                            return Ok(());
                        }
                        if self.market.pending(&id) {
                            self.show_queue();
                            return Ok(());
                        }
                        return self.add_offers(vec![offer]);
                    }
                }
                ensure!(!self.market.pending(&id), "请先完成或取消此插件的下载任务");
                let op = match cmd % 10 {
                    ADD => {
                        let (a, path) = row.available.context("没有可用版本")?;
                        if ask(
                            self.w,
                            &format!(
                                "安装 {title} {}？\n\n原生程序将以当前用户权限运行。",
                                a.version
                            ),
                        ) {
                            self.job(Some(id), move |h| h.install(&path, Some(&a)).map(|_| false))?;
                        }
                        return Ok(());
                    }
                    BACK => {
                        let v = row.previous.context("没有上一版本")?;
                        if !ask(
                            self.w,
                            &format!("关闭{title}并回滚到 {v}？\n此操作仅恢复插件程序。"),
                        ) {
                            return Ok(());
                        }
                        Action::Rollback
                    }
                    REMOVE => {
                        if !ask(
                            self.w,
                            &format!("关闭并卸载{title}？已保存的数据和设置会保留。"),
                        ) {
                            return Ok(());
                        }
                        Action::Remove
                    }
                    STATE if row.enabled => Action::Disable,
                    STATE => Action::Enable,
                    _ => return Ok(()),
                };
                let target = id.clone();
                self.job(Some(target), move |h| h.change(&id, op).map(|_| false))?;
            }
            _ => {}
        }
        Ok(())
    }
    fn dispatch(&mut self, msg: &MSG) -> Result<bool> {
        let from = msg.lParam as HWND;
        match msg.message {
            ACT => self.perform(msg.wParam)?,
            SCROLL_TO => {
                if self.space.active.is_none() && self.selected.is_none() {
                    self.page = msg.wParam;
                    self.layout(false)
                }
            }
            APPEARANCE | WM_SETTINGCHANGE | WM_THEMECHANGED => {
                if let Some(next) = self.theme.poll(&self.root) {
                    self.apply_theme(next);
                    self.layout(false);
                }
            }
            HOST_UPDATE => rail::set_host_update(msg.wParam != 0),
            QUICK => {
                if let Some(action) = self
                    .rows
                    .get(msg.wParam)
                    .and_then(|r| r.app.actions.get(msg.lParam as usize))
                {
                    self.open_with(msg.wParam, action.args.clone())?;
                }
            }
            TAB_OP => self.tab_operation(msg.wParam, msg.lParam)?,
            READY | WM_TIMER => {
                while let Some((what, p, l)) = PENDING.with(|q| q.borrow_mut().pop_front()) {
                    if (REGISTER..=KEYEND).contains(&what) {
                        self.registered(what, p as HWND, l as HWND)?;
                    } else {
                        debug_assert!(matches!(
                            what,
                            ACT | FLOAT_DOCK
                                | FLOAT_CLOSE
                                | QUICK
                                | TAB_OP
                                | SCROLL_TO
                                | HOST_UPDATE
                        ));
                        self.dispatch(&MSG {
                            hwnd: self.w,
                            message: what,
                            wParam: p,
                            lParam: l,
                            ..MSG::default()
                        })?;
                    }
                }
                if msg.message == WM_TIMER {
                    self.check()?;
                }
            }
            LAYOUT if from == self.w => self.layout(false),
            LAYOUT | FLOAT_DOCK | FLOAT_CLOSE if !from.is_null() => {
                if let Some(i) = self.space.panes.iter().position(|p| p.frame == from) {
                    match msg.message {
                        FLOAT_DOCK => self.toggle(i)?,
                        FLOAT_CLOSE => self.space.panes[i].close(),
                        _ => unsafe {
                            paint::floating(&self.space.panes[i], false);
                        },
                    }
                }
            }
            ACTIVATED => {
                let target = if from == self.w {
                    self.space.current()
                } else {
                    self.space
                        .panes
                        .iter()
                        .position(|p| p.floating() && p.frame == from)
                };
                if let Some(i) = target {
                    let p = &self.space.panes[i];
                    if p.alive() {
                        unsafe {
                            PostMessageW(p.view, WM_ACTIVATE, msg.wParam, 0);
                            // Activation is queued. Do not take focus away from a
                            // button press, search field or tab drag that has since
                            // focused a child, or from another active frame.
                            let focus = GetFocus();
                            if msg.wParam & 0xffff != WA_INACTIVE as usize
                                && (focus.is_null() || focus == from)
                                && IsWindowVisible(p.view) != 0
                            {
                                SetFocus(p.view);
                            }
                        }
                    }
                }
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}
fn tip() -> &'static str {
    "Ctrl + K 快捷启动    ·    Ctrl + Shift + L 折叠侧栏    ·    Ctrl + Shift + Enter 弹出或收回"
}
pub fn run(
    host: Host,
    name: &str,
    hidden: bool,
    request: Option<(String, Vec<String>)>,
) -> Result<()> {
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = RESTORE.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
        let w = new_frame(name, "豆角 2.0", null_mut())?;
        let root = profile_dir(&host.profile)?;
        let mut theme = dj_visual::Watcher::default();
        paint::set_theme(theme.poll(&root).unwrap_or_default());
        paint::decorate(w);
        rail::init(w, &root)?;
        tray(w, NIM_ADD);
        SetTimer(w, 11, 250, None);
        let mut ui = Manager {
            w,
            market: market::Market::new(host.is_online()),
            host: Arc::new(host),
            rows: vec![],
            space: Workspace::default(),
            page: 0,
            filter: Filter::All,
            resources: Default::default(),
            controls: vec![],
            note: tip().into(),
            launches: vec![],
            opening: vec![],
            tab_order: vec![],
            detached_at: Default::default(),
            dirty: Default::default(),
            cancelled: Default::default(),
            offset: 0,
            last_active: None,
            root,
            theme,
            selected: None,
            job: None,
            changed: None,
        };
        let begin = Instant::now();
        let hidden = hidden && !request.as_ref().is_some_and(|(_, args)| args.is_empty());
        ui.perform(INIT)?;
        dj_native::timing::record(&ui.host.profile, "catalog", begin);
        if !hidden {
            panes::reveal(w);
            UpdateWindow(w);
        }
        dj_native::timing::record(&ui.host.profile, "shell_present", begin);
        if let Some((id, args)) = request {
            if let Some(i) = ui.rows.iter().position(|r| r.app.id == id) {
                if !hidden {
                    ui.open_with(i, args)?;
                } else {
                    ui.start_services(Some((id, args)));
                }
            }
        }
        // Background dispatch is separate from foreground navigation.
        if !ui.launches.iter().any(|(tag, _)| tag.is_none()) {
            ui.start_services(None);
        }
        if ui.host.is_online() {
            ui.sync_market()?;
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            if msg.hwnd == w {
                match ui.dispatch(&msg) {
                    Ok(true) => continue,
                    Err(e) => {
                        ui.note = format!("{e:#}");
                        paint::prompt(w, "操作未完成", &ui.note, false);
                        let _ = ui.refresh();
                        continue;
                    }
                    _ => {}
                }
            }
            if msg.message == WM_SYSKEYDOWN
                && msg.wParam == 0x41
                && msg.lParam & (1 << 29) != 0
                && msg.lParam & (1 << 30) == 0
            {
                enqueue(w, ACT, tabs::CAPTURE, 0);
                continue;
            }
            if msg.message == WM_KEYDOWN {
                use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
                    GetKeyState, VK_CONTROL, VK_SHIFT,
                };
                if ui.space.active.is_none()
                    && ui.selected.is_none()
                    && GetAncestor(msg.hwnd, GA_ROOT) == w
                    && matches!(msg.wParam, 33 | 34)
                {
                    if let Some(index) = paint::track_index(if msg.wParam == 33 { 2 } else { 3 }) {
                        enqueue(w, SCROLL_TO, index, 0)
                    }
                    continue;
                }
                if GetKeyState(VK_CONTROL as i32) < 0 {
                    let shift = GetKeyState(VK_SHIFT as i32) < 0;
                    let id = match msg.wParam {
                        9 if shift => PREVIOUS,
                        9 => NEXT,
                        87 => CLOSE,
                        13 if shift => POP,
                        0x50 if shift => HOME,
                        0x41 if shift => tabs::CAPTURE,
                        0x4b if !shift => PALETTE,
                        0x4c if shift => COLLAPSE,
                        0x31..=0x39 if !shift => TAB + 2 * (msg.wParam - 0x31),
                        _ => 0,
                    };
                    if id != 0 {
                        let root = GetAncestor(msg.hwnd, GA_ROOT);
                        if root != w && (id == POP || id == CLOSE) {
                            enqueue(
                                w,
                                if id == POP { FLOAT_DOCK } else { FLOAT_CLOSE },
                                0,
                                root as isize,
                            );
                        } else {
                            enqueue(w, ACT, id, 0);
                        }
                        continue;
                    }
                }
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn suppresses_activation_only_for_clean_managed_target() {
        let (_tx, rx) = mpsc::channel();
        let job = Job {
            rx,
            target: Some("remote-assist".into()),
            blocked_activate: false,
        };
        assert!(suppress_job_activation(Some(&job), "remote-assist", false));
        assert!(!suppress_job_activation(Some(&job), "remote-assist", true));
        assert!(!suppress_job_activation(Some(&job), "settings", false));
        assert!(!suppress_job_activation(None, "remote-assist", false));

        let (_tx, rx) = mpsc::channel();
        let quit_job = Job {
            rx,
            target: None,
            blocked_activate: false,
        };
        assert!(!suppress_job_activation(
            Some(&quit_job),
            "remote-assist",
            false
        ));
    }
}
