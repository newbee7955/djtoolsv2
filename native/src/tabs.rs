//! Workspace navigation owns transient tabs. A registration only selects the
//! latest requested view. Never wait for a renderer in the window procedure.
use super::*;
use std::sync::atomic::{AtomicU8, Ordering};
use windows_sys::Win32::UI::Controls::WM_MOUSELEAVE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
};

pub(super) const CAPTURE: usize = 27;
const CANCELLED: u8 = u8::MAX;
#[derive(Clone)]
pub(super) struct Launch {
    pub id: String,
    stage: Arc<AtomicU8>,
}
impl Launch {
    pub fn matches(&self, a: &Opening) -> bool {
        self.id == a.id && Arc::ptr_eq(&self.stage, &a.stage)
    }
    pub fn cancelled(&self) -> bool {
        self.stage.load(Ordering::Relaxed) == CANCELLED
    }
}
pub(super) struct Opening {
    pub id: String,
    pub since: Instant,
    pub deferred: bool,
    pub error: Option<String>,
    pub capture: bool,
    stage: Arc<AtomicU8>,
    args: Vec<String>,
    milestone: u8,
}
impl Opening {
    pub fn description(&self) -> &'static str {
        if self.deferred {
            return "等待上一个窗口关闭";
        }
        match self.stage.load(Ordering::Relaxed) {
            0 => "等待启动任务",
            1 => "正在验证插件签名和文件",
            2 => "正在验证共享运行时",
            3 => "正在联系插件控制器",
            _ => "已发送启动请求，等待界面就绪",
        }
    }
    fn launch(&self) -> Launch {
        Launch {
            id: self.id.clone(),
            stage: self.stage.clone(),
        }
    }
}
pub(super) fn move_tab(order: &mut Vec<String>, from: usize, slot: usize) {
    if from >= order.len() {
        return;
    }
    let id = order.remove(from);
    order.insert(
        (slot.saturating_sub(usize::from(slot > from))).min(order.len()),
        id,
    );
}
impl Manager {
    pub(super) fn sync_tabs(&mut self) {
        self.dirty.retain(|id| self.space.find(id).is_some());
        let live = self
            .space
            .panes
            .iter()
            .filter(|p| !p.floating())
            .map(|p| p.id.clone())
            .chain(self.opening.iter().map(|a| a.id.clone()))
            .collect::<Vec<_>>();
        self.tab_order.retain(|id| live.contains(id));
        for id in live {
            if !self.tab_order.contains(&id) {
                self.tab_order.push(id);
            }
        }
        self.space.panes.sort_by_key(|p| {
            self.tab_order
                .iter()
                .position(|id| id == &p.id)
                .unwrap_or(usize::MAX)
        });
    }
    pub(super) fn apply_theme(&mut self, t: dj_visual::Tokens) {
        paint::set_theme(t);
        unsafe {
            paint::decorate(self.w);
            for p in &self.space.panes {
                if p.floating() {
                    paint::decorate(p.frame);
                    paint::floating(p, false);
                }
            }
            RedrawWindow(self.w, null(), null_mut(), RDW_INVALIDATE | RDW_ALLCHILDREN);
        }
    }
    pub(super) fn capture_shortcut(&mut self) -> Result<()> {
        if let Some(i) = self
            .rows
            .iter()
            .position(|r| r.enabled && r.app.actions.iter().any(|a| is_capture(&a.args)))
        {
            self.open_with(i, vec!["--signal=capture".into()])?
        }
        Ok(())
    }
    fn start(&mut self, i: usize) {
        let a = &self.opening[i];
        let job = a.launch();
        let worker = job.clone();
        let args = if a.capture { vec![] } else { a.args.clone() };
        let host = self.host.clone();
        self.launches.push((
            Some(job),
            std::thread::spawn(move || {
                host.launch_tracked(&worker.id, &args, |stage| {
                    ensure!(
                        worker
                            .stage
                            .try_update(Ordering::SeqCst, Ordering::SeqCst, |v| (v != CANCELLED)
                                .then_some(stage))
                            .is_ok(),
                        "已取消打开"
                    );
                    Ok(())
                })
            }),
        ));
    }
    pub(super) fn open_with(&mut self, i: usize, args: Vec<String>) -> Result<()> {
        let Some(row) = self.rows.get(i) else {
            return Ok(());
        };
        if !row.enabled {
            self.note = format!("请先安装或启用「{}」。", row.app.title);
            self.page = 0;
            self.home();
            return Ok(());
        }
        let id = row.app.id.clone();
        let capture = is_capture(&args);
        let managed = self.managed_target().map(str::to_owned);
        self.space.prune_for(managed.as_deref());
        if let Some(n) = self.space.find(&id) {
            if capture {
                notify_capture(&self.space.panes[n]);
                return Ok(());
            }
            self.select(n);
            if !args.is_empty() {
                let host = self.host.clone();
                self.launches
                    .push((None, std::thread::spawn(move || host.launch(&id, &args))));
            }
            return Ok(());
        }
        ensure!(self.job.is_none(), "插件管理操作结束后可打开新标签");
        if !capture {
            self.selected = Some(id.clone());
        }
        if let Some(a) = self.opening.iter_mut().find(|a| a.id == id) {
            if capture {
                a.capture = true;
            }
            if a.error.is_some() {
                self.selected = Some(id);
            }
            self.layout(false);
            return Ok(());
        }
        self.cancelled.remove(&id);
        let deferred = !row.app.background && !self.host.handle(&id).is_null();
        self.opening.push(Opening {
            id: id.clone(),
            since: Instant::now(),
            deferred,
            error: None,
            stage: Arc::new(AtomicU8::new(0)),
            args,
            milestone: 0,
            capture,
        });
        if !deferred {
            self.start(self.opening.len() - 1);
        }
        self.note = format!("正在打开{}…", self.title(&id));
        self.layout(false);
        unsafe {
            SetTimer(self.w, 12, 75, None);
        }
        Ok(())
    }
    pub(super) fn failure(&mut self, id: &str, error: String) {
        if let Some(a) = self.opening.iter_mut().find(|a| a.id == id) {
            a.error = Some(error);
            a.deferred = false;
            if a.capture {
                self.selected = Some(id.into());
            }
        }
        self.note = format!("{} 未能打开，可在标签中查看详情或重试", self.title(id));
    }
    pub(super) fn progress(&mut self) -> bool {
        self.cancelled
            .retain(|_, t| t.elapsed() < Duration::from_secs(90));
        let mut refresh = false;
        let mut running = false;
        for i in 0..self.opening.len() {
            let a = &mut self.opening[i];
            if a.error.is_some() {
                continue;
            }
            running = true;
            let ms = a.since.elapsed().as_millis();
            if ms >= 35000 {
                a.error = Some(format!(
                    "{}。35 秒内未收到窗口注册，请检查安装包、运行时或插件状态。",
                    a.description()
                ));
                if a.capture {
                    self.selected = Some(a.id.clone());
                }
                refresh = true;
                continue;
            }
            let milestone = if ms >= 3000 {
                2 + a.stage.load(Ordering::Relaxed).min(4)
            } else {
                u8::from(ms >= 150)
            };
            if milestone != a.milestone {
                a.milestone = milestone;
                refresh = true;
            }
            if a.deferred && self.job.is_none() && (ms >= 750 || self.host.handle(&a.id).is_null())
            {
                a.deferred = false;
                self.start(i);
            }
        }
        unsafe {
            if !running {
                KillTimer(self.w, 12);
            } else if !refresh {
                paint::tick(self.w);
            }
        }
        refresh
    }
    pub(super) fn pick(&mut self, id: &str) {
        if let Some(n) = self.space.find(id) {
            self.select(n);
        } else if self.opening.iter().any(|a| a.id == id) {
            self.selected = Some(id.into());
            self.layout(false);
        }
    }
    fn cancel_open(&mut self, id: &str) {
        if let Some(i) = self.opening.iter().position(|a| a.id == id) {
            let a = self.opening.remove(i);
            a.stage.store(CANCELLED, Ordering::SeqCst);
            self.cancelled.insert(id.to_owned(), Instant::now());
            if self.selected.as_deref() == Some(id) {
                self.selected = None;
            }
            self.note = tip().into();
        }
    }
    pub(super) fn close_id(&mut self, id: String) {
        if let Some(i) = self.space.find(&id) {
            if self.dirty.contains(&id) {
                self.select(i);
            }
            // The window owns its document and may reject WM_CLOSE.
            if let Some(i) = self.space.find(&id) {
                self.space.panes[i].close();
            }
        } else {
            self.cancel_open(&id);
            self.layout(true);
        }
    }
    pub(super) fn tab_command(&mut self, cmd: usize) -> Result<()> {
        let current = self.selected.clone().or(self.space.active.clone());
        if cmd == EARLIER || cmd == LATER {
            self.offset = if cmd == EARLIER {
                self.offset.saturating_sub(1)
            } else {
                self.offset + 1
            };
            self.layout(false);
            return Ok(());
        }
        if cmd == MORE {
            let entries = self
                .tab_order
                .iter()
                .enumerate()
                .map(|(i, id)| {
                    (
                        i + 1,
                        format!(
                            "{}{}{}",
                            if current.as_ref() == Some(id) {
                                "✓  "
                            } else {
                                ""
                            },
                            self.title(id),
                            if self.dirty.contains(id) { "  ●" } else { "" }
                        ),
                    )
                })
                .collect::<Vec<_>>();
            let n = unsafe { menu(self.w, &entries) };
            if let Some(id) = n
                .checked_sub(1)
                .and_then(|i| self.tab_order.get(i))
                .cloned()
            {
                self.pick(&id);
            }
            return Ok(());
        }
        let Some(id) = current else { return Ok(()) };
        if let Some(a) = self.opening.iter().find(|a| a.id == id) {
            match cmd {
                DETAILS => {
                    if let Some(e) = &a.error {
                        unsafe {
                            paint::prompt(self.w, "插件启动详情", e, false);
                        }
                    }
                }
                CANCEL => self.close_id(id),
                RETRY => {
                    let args = a.args.clone();
                    if let Some(i) = self.rows.iter().position(|r| r.app.id == id) {
                        self.cancel_open(&id);
                        self.open_with(i, args)?;
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    pub(super) fn tab_operation(&mut self, p: usize, l: isize) -> Result<()> {
        let i = p >> 8;
        let Some(id) = self.tab_order.get(i).cloned() else {
            return Ok(());
        };
        match p & 255 {
            1 => self.close_id(id),
            2..=4 => {
                let list = self.tab_order.clone();
                for (j, item) in list.into_iter().enumerate().rev() {
                    if (p & 255 == 2 && j != i) || (p & 255 == 3 && j > i) || p & 255 == 4 {
                        self.close_id(item);
                    }
                }
            }
            5 => {
                move_tab(&mut self.tab_order, i, l as usize);
                self.last_active = None;
                self.pick(&id);
                self.layout(true);
            }
            6 => {
                if let Some(n) = self.space.find(&id) {
                    self.select(n);
                    self.toggle(n)?;
                    if let Some(idx) = self.space.find(&id) {
                        let frame = self.space.panes[idx].frame;
                        if !frame.is_null() && l != 0 {
                            unsafe {
                                place_at_pointer(frame, l);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
}
fn is_capture(args: &[String]) -> bool {
    matches!(args,[arg] if arg=="--signal=capture")
}
pub(super) fn notify_capture(p: &Pane) {
    if p.alive() {
        unsafe {
            PostMessageW(p.controller, WM_APP + 69, 0, 0);
        }
    }
}

fn unpack(l: isize) -> POINT {
    POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    }
}
fn packed(pt: POINT) -> isize {
    ((pt.y as u16 as usize) << 16 | pt.x as u16 as usize) as isize
}
unsafe fn place_at_pointer(w: HWND, l: isize) {
    let pt = unpack(l);
    let mut area = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let mut r = RECT::default();
    GetWindowRect(w, &mut r);
    if GetMonitorInfoW(MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST), &mut area) == 0 {
        return;
    }
    let a = area.rcWork;
    let width = (r.right - r.left).min(a.right - a.left);
    let height = (r.bottom - r.top).min(a.bottom - a.top);
    SetWindowPos(
        w,
        null_mut(),
        (pt.x - width / 3).clamp(a.left, a.right - width),
        (pt.y - paint::px(w, 37)).clamp(a.top, a.bottom - height),
        width,
        height,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
}
pub(super) unsafe fn menu(main: HWND, items: &[(usize, String)]) -> usize {
    if items.is_empty() {
        return 0;
    }
    let mut pt = POINT::default();
    GetCursorPos(&mut pt);
    rail::popup(main, items, pt)
}
#[derive(Clone, Copy)]
struct Drag {
    btn: HWND,
    item: usize,
    start: POINT,
    moving: bool,
}
thread_local! {
    pub(super) static FRAME_BUTTON:std::cell::Cell<HWND>=const{std::cell::Cell::new(null_mut())};
    static PRESS:std::cell::Cell<Option<Drag>>=const{std::cell::Cell::new(None)};
    static FRAME:std::cell::Cell<Option<(HWND,POINT)>>=const{std::cell::Cell::new(None)};
    pub(super) static HOT:std::cell::Cell<HWND>=const{std::cell::Cell::new(null_mut())};
    pub(super) static DROP:std::cell::Cell<Option<usize>>=const{std::cell::Cell::new(None)};
}
pub(super) unsafe fn drag_frame(frame: HWND, _main: HWND, l: isize) {
    let mut corner = POINT::default();
    ClientToScreen(frame, &mut corner);
    let mut r = RECT::default();
    GetWindowRect(frame, &mut r);
    let pt = unpack(l);
    SetCapture(frame);
    FRAME.set(Some((
        frame,
        POINT {
            x: pt.x + corner.x - r.left,
            y: pt.y + corner.y - r.top,
        },
    )));
}
pub(super) unsafe fn moving(w: HWND, main: HWND, m: u32, l: isize) {
    let Some((frame, delta)) = FRAME.get() else {
        return;
    };
    if frame != w {
        return;
    }
    if m == WM_CAPTURECHANGED {
        FRAME.set(None);
        return;
    }
    let mut pt = unpack(l);
    ClientToScreen(w, &mut pt);
    let mut target = pt;
    ScreenToClient(main, &mut target);
    let over = IsWindowVisible(main) != 0
        && IsIconic(main) == 0
        && target.y >= 0
        && target.y < paint::px(main, 54)
        && target.x >= rail::width(main)
        && target.x < paint::client(main).right;
    if m == WM_LBUTTONUP {
        FRAME.set(None);
        ReleaseCapture();
        if over {
            enqueue(main, FLOAT_DOCK, 0, w as isize);
        }
    } else {
        SetCursor(LoadCursorW(
            null_mut(),
            if over { IDC_HAND } else { IDC_SIZEALL },
        ));
        SetWindowPos(
            w,
            null_mut(),
            pt.x - delta.x,
            pt.y - delta.y,
            0,
            0,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOSIZE,
        );
    }
}
pub(super) unsafe fn wheel(main: HWND, m: u32, p: usize, l: isize) -> bool {
    let mut pt = unpack(l);
    ScreenToClient(main, &mut pt);
    if pt.x < rail::width(main) || pt.y < 0 || pt.y >= paint::px(main, 52) {
        return false;
    }
    let earlier = ((p >> 16) as i16 > 0) ^ (m == WM_MOUSEHWHEEL);
    enqueue(main, ACT, if earlier { EARLIER } else { LATER }, 0);
    true
}
pub(super) unsafe extern "system" fn subclass(
    w: HWND,
    m: u32,
    p: usize,
    l: isize,
    _sub: usize,
    _data: usize,
) -> isize {
    let main = GetParent(w);
    let id = GetDlgCtrlID(w) as usize;
    let tab = (TAB..ROW).contains(&id);
    let at = id.saturating_sub(TAB) / 2;
    match m {
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(null_mut(), IDC_HAND));
            return 1;
        }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL if tab => {
            wheel(main, m, p, l);
            return 0;
        }
        WM_MBUTTONUP if tab => {
            enqueue(main, TAB_OP, at << 8 | 1, 0);
            return 0;
        }
        WM_RBUTTONUP if tab => {
            let mut items = vec![
                (1, "关闭标签".into()),
                (2, "关闭其他标签".into()),
                (3, "关闭右侧标签".into()),
                (4, "关闭全部标签".into()),
            ];
            if paint::ready(at) {
                items.push((6, "弹出为独立窗口".into()));
            }
            let n = menu(main, &items);
            if n != 0 {
                enqueue(main, TAB_OP, at << 8 | n, 0);
            }
            return 0;
        }
        // The focus of an inactive top-level window can move to the
        // foreign child during activation. Track pointer ownership for the
        // two frame buttons independently of the BUTTON focus state.
        WM_LBUTTONDOWN if matches!(id, POP | RETURN) => {
            SetFocus(w);
            SetCapture(w);
            FRAME_BUTTON.set(w);
            InvalidateRect(w, null(), 0);
            return 0;
        }
        WM_LBUTTONUP if matches!(id, POP | RETURN) && FRAME_BUTTON.get() == w => {
            FRAME_BUTTON.set(null_mut());
            ReleaseCapture();
            InvalidateRect(w, null(), 0);
            let pt = unpack(l);
            let mut r = RECT::default();
            GetClientRect(w, &mut r);
            if pt.x >= 0 && pt.y >= 0 && pt.x < r.right && pt.y < r.bottom {
                if id == RETURN {
                    let owner = GetWindowLongPtrW(main, GWLP_USERDATA) as HWND;
                    if !owner.is_null() {
                        enqueue(owner, FLOAT_DOCK, 0, main as isize);
                    }
                } else {
                    enqueue(main, ACT, id, 0);
                }
            }
            return 0;
        }
        WM_LBUTTONDOWN if tab && id % 2 == 0 => {
            SetCapture(w);
            SetFocus(w);
            PRESS.set(Some(Drag {
                btn: w,
                item: at,
                start: unpack(l),
                moving: false,
            }));
            InvalidateRect(w, null(), 0);
            return 0;
        }
        WM_MOUSEMOVE => {
            if HOT.replace(w) != w {
                let mut e = TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: w,
                    ..Default::default()
                };
                TrackMouseEvent(&mut e);
                InvalidateRect(w, null(), 0);
            }
            if let Some(mut d) = PRESS.get().filter(|d| d.btn == w) {
                let mut pt = unpack(l);
                if (pt.x - d.start.x).abs().max((pt.y - d.start.y).abs()) >= paint::px(main, 6) {
                    d.moving = true;
                    PRESS.set(Some(d));
                }
                if d.moving {
                    MapWindowPoints(w, main, &mut pt, 1);
                    let slot = paint::slot(main, pt);
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if slot.is_some() {
                            IDC_SIZEWE
                        } else {
                            IDC_SIZEALL
                        },
                    ));
                    if DROP.replace(slot) != slot {
                        paint::invalidate_tabs(main);
                    }
                }
                return 0;
            }
        }
        WM_LBUTTONUP if tab && id % 2 == 0 => {
            if let Some(d) = PRESS.take().filter(|d| d.btn == w) {
                let mut screen = unpack(l);
                ClientToScreen(w, &mut screen);
                let mut pt = screen;
                ScreenToClient(main, &mut pt);
                DROP.set(None);
                ReleaseCapture();
                paint::invalidate_tabs(main);
                if d.moving {
                    if let Some(slot) = paint::slot(main, pt) {
                        enqueue(main, TAB_OP, d.item << 8 | 5, slot as isize);
                    } else if paint::ready(d.item) {
                        enqueue(main, TAB_OP, d.item << 8 | 6, packed(screen));
                    }
                } else {
                    enqueue(main, ACT, id, 0);
                }
                return 0;
            }
        }
        WM_MOUSELEAVE | WM_NCDESTROY => {
            if HOT.get() == w {
                HOT.set(null_mut());
                InvalidateRect(w, null(), 0);
            }
        }
        WM_CAPTURECHANGED => {
            if FRAME_BUTTON.get() == w {
                FRAME_BUTTON.set(null_mut());
                InvalidateRect(w, null(), 0);
            }
            if PRESS.get().is_some_and(|d| d.btn == w) {
                PRESS.set(None);
                DROP.set(None);
                paint::invalidate_tabs(main);
            }
        }
        _ => {}
    }
    DefSubclassProc(w, m, p, l)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drag_slots_are_between_tabs() {
        let mut v = vec!["a".to_string(), "b".into(), "c".into()];
        move_tab(&mut v, 0, 3);
        assert_eq!(v, ["b", "c", "a"]);
        move_tab(&mut v, 2, 0);
        assert_eq!(v, ["a", "b", "c"]);
        move_tab(&mut v, 1, 2);
        assert_eq!(v, ["a", "b", "c"]);
    }
    #[test]
    fn stale_completion_cannot_fail_a_retry() {
        let a = Opening {
            id: "sample".into(),
            since: Instant::now(),
            deferred: false,
            capture: false,
            args: vec![],
            stage: Arc::default(),
            milestone: 0,
            error: None,
        };
        let old = a.launch();
        a.stage.store(CANCELLED, Ordering::Relaxed);
        let retry = Opening {
            stage: Arc::default(),
            ..a
        };
        assert!(!old.matches(&retry));
        assert!(old.cancelled());
        assert!(!retry.launch().cancelled());
    }
}
