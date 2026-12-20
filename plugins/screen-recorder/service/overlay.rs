//! Native overlays live on the recording worker only. All HWNDs are created,
//! painted, pumped and destroyed on that same thread. No pointer to Rust state
//! crosses a window callback and no global keyboard or mouse hook is installed.
use super::*;
use dj_visual::Tokens;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

pub struct Dpi(DPI_AWARENESS_CONTEXT);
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl Area {
    fn rect(self) -> RECT {
        RECT {
            left: self.x,
            top: self.y,
            right: self.x + self.w,
            bottom: self.y + self.h,
        }
    }
    fn client(self) -> RECT {
        RECT {
            left: 0,
            top: 0,
            right: self.w,
            bottom: self.h,
        }
    }
    fn from(r: RECT) -> Self {
        Self {
            x: r.left,
            y: r.top,
            w: r.right - r.left,
            h: r.bottom - r.top,
        }
    }
}
pub fn screens() -> Vec<Area> {
    unsafe extern "system" fn collect(_: HMONITOR, _: HDC, r: *mut RECT, data: LPARAM) -> i32 {
        // EnumDisplayMonitors invokes this synchronously with our Vec.
        (*(data as *mut Vec<Area>)).push(Area::from(*r));
        1
    }
    let _dpi = Dpi::enter();
    let mut out = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect),
            (&mut out as *mut Vec<Area>) as isize,
        );
    }
    out.sort_by_key(|a: &Area| (a.x != 0 || a.y != 0, a.x, a.y));
    out
}
fn wide(t: &str) -> Vec<u16> {
    t.encode_utf16().chain([0]).collect()
}
fn color(rgb: u32) -> u32 {
    rgb.swap_bytes() >> 8
}
fn local(m: &MSG) -> POINT {
    POINT {
        x: m.lParam as i16 as i32,
        y: (m.lParam >> 16) as i16 as i32,
    }
}
fn cursor() -> POINT {
    let mut p = POINT::default();
    unsafe {
        GetCursorPos(&mut p);
    }
    p
}
struct Popup(HWND);
impl Drop for Popup {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
    }
}
impl Popup {
    unsafe fn new(rect: Area, flags: u32) -> Result<Self> {
        let module = GetModuleHandleW(null());
        let class = wide("Doujiao2RecorderOverlay");
        let wc = WNDCLASSW {
            hInstance: module,
            lpfnWndProc: Some(DefWindowProcW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | flags,
            class.as_ptr(),
            wide("豆角屏幕录制").as_ptr(),
            WS_POPUP,
            rect.x,
            rect.y,
            rect.w,
            rect.h,
            null_mut(),
            null_mut(),
            module,
            null(),
        );
        ensure!(!hwnd.is_null(), "无法创建录制浮层");
        Ok(Self(hwnd))
    }
    unsafe fn draw(&self, draw: impl FnOnce(HDC)) {
        let dc = GetDC(self.0);
        if !dc.is_null() {
            draw(dc);
            ReleaseDC(self.0, dc);
        }
        ValidateRect(self.0, null());
    }
    unsafe fn layer(&self, key: u32, alpha: u8, flags: u32) -> Result<()> {
        ensure!(
            SetLayeredWindowAttributes(self.0, color(key), alpha, flags) != 0,
            "无法设置画板透明度"
        );
        Ok(())
    }
}
unsafe fn fill(dc: HDC, r: RECT, c: u32) {
    let b = CreateSolidBrush(color(c));
    FillRect(dc, &r, b);
    DeleteObject(b);
}
unsafe fn text(dc: HDC, mut r: RECT, s: &str, c: u32, size: i32) {
    let f = CreateFontW(
        -size,
        0,
        0,
        0,
        FW_NORMAL as i32,
        0,
        0,
        0,
        DEFAULT_CHARSET as u32,
        0,
        0,
        CLEARTYPE_QUALITY as u32,
        0,
        wide(dj_visual::FONT).as_ptr(),
    );
    let old = SelectObject(dc, f);
    SetTextColor(dc, color(c));
    SetBkMode(dc, TRANSPARENT as i32);
    DrawTextW(
        dc,
        wide(s).as_ptr(),
        -1,
        &mut r,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
    );
    SelectObject(dc, old);
    DeleteObject(f);
}
const KEY: u32 = 0x010203;
fn selection(a: POINT, b: POINT, area: Area) -> Area {
    let x = a.x.min(b.x).clamp(0, area.w);
    let y = a.y.min(b.y).clamp(0, area.h);
    Area {
        x: area.x + x,
        y: area.y + y,
        w: a.x.max(b.x).clamp(0, area.w) - x,
        h: a.y.max(b.y).clamp(0, area.h) - y,
    }
}
pub fn select(root: &Path, state: &Shared) -> Result<Area> {
    let t = dj_visual::load(root);
    unsafe {
        let area = Area {
            x: GetSystemMetrics(SM_XVIRTUALSCREEN),
            y: GetSystemMetrics(SM_YVIRTUALSCREEN),
            w: GetSystemMetrics(SM_CXVIRTUALSCREEN),
            h: GetSystemMetrics(SM_CYVIRTUALSCREEN),
        };
        let mask = Popup::new(area, WS_EX_LAYERED)?;
        mask.layer(KEY, 145, LWA_ALPHA | LWA_COLORKEY)?;
        ShowWindow(mask.0, SW_SHOW);
        SetForegroundWindow(mask.0);
        let mut start = None;
        let mut focused = false;
        let mut dirty = true;
        loop {
            ensure!(!state.lock().unwrap().cancel, "已取消");
            let mut m = MSG::default();
            while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                match m.message {
                    WM_RBUTTONDOWN | WM_CLOSE | WM_QUIT => {
                        state.lock().unwrap().cancel = true;
                        bail!("已取消")
                    }
                    WM_KEYDOWN if m.wParam == VK_ESCAPE as usize => {
                        state.lock().unwrap().cancel = true;
                        bail!("已取消")
                    }
                    WM_LBUTTONDOWN => {
                        SetCapture(mask.0);
                        start = Some(local(&m));
                        dirty = true
                    }
                    WM_MOUSEMOVE => {
                        SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                        dirty = true
                    }
                    WM_LBUTTONUP => {
                        ReleaseCapture();
                        if let Some(p) = start.take() {
                            let r = selection(p, local(&m), area);
                            if r.w >= 16 && r.h >= 16 {
                                return Ok(r);
                            }
                        }
                        dirty = true;
                    }
                    WM_PAINT => {
                        ValidateRect(mask.0, null());
                        dirty = true
                    }
                    _ => {
                        DispatchMessageW(&m);
                    }
                }
            }
            // Windows can initially refuse foreground activation to the controller.
            // A mouse press activates the mask. Cancel if it then loses focus.
            focused |= GetForegroundWindow() == mask.0;
            if IsWindowVisible(mask.0) == 0 || (focused && GetForegroundWindow() != mask.0) {
                state.lock().unwrap().cancel = true;
                bail!("选区已取消")
            }
            if dirty {
                let p = cursor();
                let end = POINT {
                    x: p.x - area.x,
                    y: p.y - area.y,
                };
                let mut info = String::from("拖动框选，松开录制  ·  Esc 取消  ·  最小 16 × 16");
                mask.draw(|dc| {
                    fill(dc, area.client(), t.shadow);
                    if let Some(a) = start {
                        let r = selection(a, end, area);
                        fill(
                            dc,
                            Area {
                                x: r.x - area.x,
                                y: r.y - area.y,
                                ..r
                            }
                            .rect(),
                            KEY,
                        );
                        info = format!("{} × {}  ·  松开录制  ·  Esc 取消", r.w, r.h);
                    }
                    let x = (end.x + 16).clamp(0, (area.w - 480).max(0));
                    let y = (end.y + 20).clamp(0, (area.h - 48).max(0));
                    let b = Area {
                        x,
                        y,
                        w: 480,
                        h: 48,
                    }
                    .rect();
                    fill(dc, b, t.panel);
                    text(dc, b, &info, t.text, t.font_size + 2);
                });
                dirty = false;
            }
            thread::sleep(Duration::from_millis(12));
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Pointer,
    Pen,
    Marker,
    Rect,
    Arrow,
}
struct Stroke {
    tool: Tool,
    color: u32,
    width: i32,
    points: Vec<POINT>,
}
impl Stroke {
    unsafe fn draw(&self, dc: HDC) {
        let Some(a) = self.points.first() else { return };
        let b = self.points.last().unwrap();
        let pen = CreatePen(PS_SOLID, self.width, color(self.color));
        let old = SelectObject(dc, pen);
        let brush = SelectObject(dc, GetStockObject(NULL_BRUSH));
        match self.tool {
            Tool::Rect => {
                Rectangle(dc, a.x.min(b.x), a.y.min(b.y), a.x.max(b.x), a.y.max(b.y));
            }
            Tool::Arrow => {
                let angle = ((b.y - a.y) as f64).atan2((b.x - a.x) as f64);
                let head = |angle: f64| POINT {
                    x: b.x - ((self.width * 5) as f64 * angle.cos()) as i32,
                    y: b.y - ((self.width * 5) as f64 * angle.sin()) as i32,
                };
                Polyline(
                    dc,
                    [*a, *b, head(angle + 0.55), *b, head(angle - 0.55)].as_ptr(),
                    5,
                );
            }
            _ => {
                Polyline(dc, self.points.as_ptr(), self.points.len() as i32);
            }
        }
        SelectObject(dc, brush);
        SelectObject(dc, old);
        DeleteObject(pen);
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Drag,
    Stop,
    Cancel,
    Fold,
    System,
    Mic,
    Tools,
    Draw(Tool),
    Undo,
    Clear,
    Color(usize),
    Width,
}
struct Button {
    rect: RECT,
    label: String,
    action: Action,
    active: bool,
}
const COLORS: [u32; 5] = [0xef4444, 0xf59e0b, 0x10b981, 0x3b82f6, 0xffffff];

pub struct Bar {
    bar: Popup,
    canvas: Option<Canvas>,
    area: Area,
    shared: Shared,
    system: bool,
    mic: bool,
    folded: bool,
    tools: bool,
    confirm: bool,
    tool: Tool,
    color: usize,
    width: i32,
    strokes: Vec<Stroke>,
    drawing: bool,
    drag: Option<POINT>,
    buttons: Vec<Button>,
    hover: Option<usize>,
    focus: usize,
    pressed: Option<usize>,
    theme: Tokens,
    watch: dj_visual::Watcher,
    root: PathBuf,
    checked: Instant,
    shown: (Stage, u64, bool, bool),
}

// Delay screen-sized layered surfaces until the user opens the drawing tools.
struct Canvas {
    ink: Popup,
    marker: Popup,
    hit: Popup,
}
impl Canvas {
    unsafe fn new(area: Area) -> Result<Self> {
        let ink = Popup::new(area, WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)?;
        let marker = Popup::new(area, WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE)?;
        ink.layer(KEY, 255, LWA_COLORKEY)?;
        marker.layer(KEY, 100, LWA_ALPHA | LWA_COLORKEY)?;
        let hit = Popup::new(area, WS_EX_LAYERED)?;
        hit.layer(0, 1, LWA_ALPHA)?;
        hit.draw(|dc| fill(dc, area.client(), 0));
        Ok(Self { ink, marker, hit })
    }
}
impl Bar {
    pub fn new(root: &Path, area: Area, o: &Settings, shared: Shared) -> Result<Self> {
        unsafe {
            let bar = Popup::new(
                Area {
                    x: area.x + 12,
                    y: area.y + 12,
                    w: 320,
                    h: 48,
                },
                0,
            )?;
            ensure!(
                SetWindowDisplayAffinity(bar.0, WDA_EXCLUDEFROMCAPTURE) != 0,
                "无法从录制中排除控制栏，请检查桌面合成设置"
            );
            let mut b = Self {
                bar,
                canvas: None,
                area,
                shared,
                system: o.system,
                mic: o.mic,
                folded: o.compact,
                tools: false,
                confirm: false,
                tool: Tool::Pointer,
                color: 0,
                width: 3,
                strokes: vec![],
                drawing: false,
                drag: None,
                buttons: vec![],
                hover: None,
                focus: 0,
                pressed: None,
                theme: dj_visual::load(root),
                watch: Default::default(),
                root: root.into(),
                checked: Instant::now(),
                shown: Default::default(),
            };
            b.redraw();
            ShowWindow(b.bar.0, SW_SHOW);
            b.redraw();
            Ok(b)
        }
    }
    fn scale(&self, n: i32) -> i32 {
        unsafe { (n * GetDpiForWindow(self.bar.0).max(96) as i32 + 48) / 96 }
    }
    fn work(&self) -> Area {
        unsafe {
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let monitor = MonitorFromWindow(self.bar.0, MONITOR_DEFAULTTONEAREST);
            if GetMonitorInfoW(monitor, &mut info) != 0 {
                Area::from(info.rcWork)
            } else {
                self.area
            }
        }
    }
    fn rect(&self) -> Area {
        let mut rect = RECT::default();
        unsafe {
            GetWindowRect(self.bar.0, &mut rect);
        }
        Area::from(rect)
    }
    fn snapshot(&self) -> (Stage, u64, bool, bool) {
        let s = self.shared.lock().unwrap();
        let v = &s.view;
        (v.stage, v.elapsed, v.system_muted, v.mic_muted)
    }
    pub fn redraw(&mut self) {
        use Action::*;
        self.shown = self.snapshot();
        let (stage, secs, sys, mic) = self.shown;
        let t = self.theme;
        let work = self.work();
        let h = self.scale(t.row_height);
        let gap = self.scale(4);
        let font = self.scale(t.font_size);
        let mut buttons = Vec::new();
        let (mut x, mut y, mut width) = (gap, gap, 0);
        let mut add = |label: &str, action: Action, active: bool| {
            let units = label
                .chars()
                .map(|c| if c.is_ascii() { 6 } else { 10 })
                .sum::<i32>();
            let w = (units * font / 10 + gap * 5).min(work.w - gap * 2);
            if x + w + gap > work.w {
                x = gap;
                y += h + gap
            }
            let rect = Area { x, y, w, h }.rect();
            x += w + gap;
            width = width.max(x);
            buttons.push(Button {
                rect,
                label: label.into(),
                action,
                active,
            });
        };
        let prefix = match stage {
            Stage::Recording => "● 录制",
            Stage::Saving => "保存中",
            _ => "准备中",
        };
        add(
            &format!(
                "{prefix} {:02}:{:02}:{:02}",
                secs / 3600,
                secs / 60 % 60,
                secs % 60
            ),
            Drag,
            false,
        );
        add("停止保存", Stop, false);
        add(
            if self.confirm {
                "确认放弃"
            } else {
                "取消"
            },
            Cancel,
            self.confirm,
        );
        add(if self.folded { "展开" } else { "折叠" }, Fold, false);
        if !self.folded {
            if self.system {
                add(if sys { "系统静音" } else { "系统声音" }, System, !sys)
            }
            if self.mic {
                add(if mic { "麦克风静音" } else { "麦克风" }, Mic, !mic)
            }
            add("画板", Tools, self.tools);
            if self.tools {
                for (label, tool) in [
                    ("指针", Tool::Pointer),
                    ("画笔", Tool::Pen),
                    ("荧光笔", Tool::Marker),
                    ("矩形", Tool::Rect),
                    ("箭头", Tool::Arrow),
                ] {
                    add(label, Draw(tool), self.tool == tool)
                }
                for i in 0..COLORS.len() {
                    add("●", Color(i), self.color == i)
                }
                add(&format!("粗细 {}", self.width), Width, false);
                add("撤销", Undo, false);
                add("清屏", Clear, false);
            }
        }
        self.buttons = buttons;
        self.focus = self.focus.min(self.buttons.len() - 1);
        let mut r = self.rect();
        r.w = width;
        r.h = y + h + gap;
        r.x = r.x.clamp(work.x, work.x + (work.w - r.w).max(0));
        r.y = r.y.clamp(work.y, work.y + (work.h - r.h).max(0));
        unsafe {
            SetWindowPos(self.bar.0, HWND_TOPMOST, r.x, r.y, r.w, r.h, SWP_NOACTIVATE);
            self.bar.draw(|dc| {
                fill(dc, r.client(), t.panel);
                for (i, b) in self.buttons.iter().enumerate() {
                    let mut bg = if b.active { t.selected } else { t.panel };
                    let mut fg = if b.active { t.on_selected } else { t.text };
                    if matches!(b.action, Stop | Drag | Cancel) {
                        fg = t.danger;
                    }
                    if self.hover == Some(i) {
                        bg = t.hover;
                    }
                    if self.pressed == Some(i) {
                        bg = t.pressed;
                    }
                    if let Color(c) = b.action {
                        fg = COLORS[c];
                        bg = if c == 4 { t.shadow } else { bg }
                    }
                    let mut rect = b.rect;
                    if (self.focus == i && GetForegroundWindow() == self.bar.0) || b.active {
                        fill(dc, rect, t.focus);
                        InflateRect(&mut rect, -2, -2);
                    }
                    fill(dc, rect, bg);
                    text(dc, rect, &b.label, fg, font);
                }
            });
        }
    }
    fn board(&self) {
        let Some(canvas) = self.canvas.as_ref() else {
            return;
        };
        unsafe {
            for (popup, marker) in [(&canvas.ink, false), (&canvas.marker, true)] {
                if !self
                    .strokes
                    .iter()
                    .any(|s| (s.tool == Tool::Marker) == marker)
                {
                    ShowWindow(popup.0, SW_HIDE);
                    continue;
                }
                if IsWindowVisible(popup.0) == 0 {
                    SetWindowPos(
                        popup.0,
                        self.bar.0,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOSIZE | SWP_NOMOVE | SWP_SHOWWINDOW | SWP_NOACTIVATE,
                    );
                }
                popup.draw(|dc| {
                    fill(dc, self.area.client(), KEY);
                    for s in &self.strokes {
                        if (s.tool == Tool::Marker) == marker {
                            s.draw(dc)
                        }
                    }
                });
            }
        }
    }
    fn set_tool(&mut self, tool: Tool) {
        let Some(canvas) = self.canvas.as_ref() else {
            return;
        };
        self.tool = tool;
        self.drawing = false;
        unsafe {
            if tool == Tool::Pointer {
                ShowWindow(canvas.hit.0, SW_HIDE);
            } else {
                SetWindowPos(
                    canvas.hit.0,
                    self.bar.0,
                    0,
                    0,
                    0,
                    0,
                    SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
                SetForegroundWindow(canvas.hit.0);
                SetWindowPos(
                    self.bar.0,
                    HWND_TOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
    fn action(&mut self, a: Action) {
        use Action::*;
        if a != Cancel {
            self.confirm = false
        }
        match a {
            Drag => {}
            Stop => self.shared.lock().unwrap().stop = true,
            Cancel if self.confirm => self.shared.lock().unwrap().cancel = true,
            Cancel => self.confirm = true,
            Fold => {
                self.folded = !self.folded;
                if self.folded {
                    self.set_tool(Tool::Pointer);
                    self.tools = false;
                }
            }
            System => {
                let mut s = self.shared.lock().unwrap();
                s.view.system_muted = !s.view.system_muted;
            }
            Mic => {
                let mut s = self.shared.lock().unwrap();
                s.view.mic_muted = !s.view.mic_muted;
            }
            Tools => {
                if self.canvas.is_none() {
                    match unsafe { Canvas::new(self.area) } {
                        Ok(canvas) => self.canvas = Some(canvas),
                        Err(_) => {
                            self.shared.lock().unwrap().view.message =
                                "无法打开画板，录制仍在继续，请关闭部分窗口后重试。".into();
                            return;
                        }
                    }
                }
                self.tools = !self.tools;
                if !self.tools {
                    self.set_tool(Tool::Pointer);
                    if self.strokes.is_empty() {
                        self.canvas = None;
                    }
                }
            }
            Draw(t) => self.set_tool(t),
            Color(i) => self.color = i,
            Width => {
                self.width = match self.width {
                    3 => 5,
                    5 => 8,
                    _ => 3,
                }
            }
            Undo => {
                self.drawing = false;
                self.strokes.pop();
                self.board()
            }
            Clear => {
                self.drawing = false;
                self.strokes.clear();
                self.board()
            }
        }
        self.redraw();
    }
    pub fn pump(&mut self) -> Result<()> {
        unsafe {
            ensure!(
                IsWindowVisible(self.bar.0) != 0 && IsIconic(self.bar.0) == 0,
                "控制栏不可用，已中止录制"
            );
            let mut m = MSG::default();
            let mut board_dirty = false;
            let mut dirty = self.shown != self.snapshot();
            if self.checked.elapsed() > Duration::from_millis(500) {
                self.checked = Instant::now();
                if let Some(t) = self.watch.poll(&self.root) {
                    self.theme = t;
                    dirty = true;
                }
            }
            for _ in 0..96 {
                if PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) == 0 {
                    break;
                }
                let p = local(&m);
                let bar = m.hwnd == self.bar.0;
                let hit = self.canvas.as_ref().is_some_and(|c| m.hwnd == c.hit.0);
                let index = self.buttons.iter().position(|b| PtInRect(&b.rect, p) != 0);
                match m.message {
                    WM_PAINT => {
                        ValidateRect(m.hwnd, null());
                        if bar {
                            dirty = true
                        } else if !hit {
                            board_dirty = true
                        }
                    }
                    WM_CLOSE | WM_QUIT => self.action(Action::Cancel),
                    WM_KEYDOWN => match m.wParam as u16 {
                        VK_ESCAPE => {
                            if self.tools {
                                self.action(Action::Tools)
                            } else if self.confirm {
                                self.confirm = false;
                                dirty = true
                            } else {
                                self.action(Action::Cancel)
                            }
                        }
                        VK_TAB if bar => {
                            let n = self.buttons.len();
                            self.focus = (self.focus
                                + if GetKeyState(VK_SHIFT as i32) < 0 {
                                    n - 1
                                } else {
                                    1
                                })
                                % n;
                            dirty = true;
                        }
                        VK_RETURN | VK_SPACE if bar => self.action(self.buttons[self.focus].action),
                        VK_Z if GetKeyState(VK_CONTROL as i32) < 0 => self.action(Action::Undo),
                        _ => {}
                    },
                    WM_MOUSEMOVE if bar => {
                        if let Some(off) = self.drag {
                            let now = cursor();
                            SetWindowPos(
                                self.bar.0,
                                HWND_TOPMOST,
                                now.x - off.x,
                                now.y - off.y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOACTIVATE,
                            );
                            dirty = true;
                        }
                        if self.hover != index {
                            self.hover = index;
                            dirty = true
                        }
                        SetCursor(LoadCursorW(
                            null_mut(),
                            if index == Some(0) {
                                IDC_SIZEALL
                            } else {
                                IDC_HAND
                            },
                        ));
                    }
                    WM_LBUTTONDOWN if bar => {
                        SetCapture(self.bar.0);
                        self.pressed = index;
                        if let Some(i) = index {
                            self.focus = i;
                            if i == 0 {
                                self.drag = Some(p)
                            }
                        }
                        dirty = true;
                    }
                    WM_LBUTTONUP if bar => {
                        ReleaseCapture();
                        self.drag = None;
                        if let Some(i) = self.pressed.take().filter(|i| Some(*i) == index) {
                            self.action(self.buttons[i].action)
                        }
                        dirty = true;
                    }
                    WM_LBUTTONDOWN if hit && self.tool != Tool::Pointer => {
                        SetCapture(m.hwnd);
                        self.drawing = true;
                        if self.strokes.len() >= 512 {
                            self.strokes.remove(0);
                        }
                        self.strokes.push(Stroke {
                            tool: self.tool,
                            color: COLORS[self.color],
                            width: self
                                .scale(self.width * if self.tool == Tool::Marker { 4 } else { 1 }),
                            points: vec![p, p],
                        });
                    }
                    WM_MOUSEMOVE | WM_LBUTTONUP if hit => {
                        SetCursor(LoadCursorW(null_mut(), IDC_CROSS));
                        if self.drawing {
                            if let Some(s) = self.strokes.last_mut() {
                                if matches!(s.tool, Tool::Arrow | Tool::Rect) {
                                    s.points[1] = p
                                } else if s.points.len() < 16384 {
                                    s.points.push(p)
                                }
                            }
                            board_dirty = true;
                        }
                        if m.message == WM_LBUTTONUP {
                            self.drawing = false;
                            ReleaseCapture();
                        }
                    }
                    WM_RBUTTONDOWN if hit => self.action(Action::Draw(Tool::Pointer)),
                    _ => {
                        DispatchMessageW(&m);
                    }
                }
            }
            if board_dirty {
                self.board()
            }
            if dirty {
                self.redraw()
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ink_on_synthetic_memory_bitmap() {
        // No screen DC or real pixels. Use a private RGB bitmap as the drawing target.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            let bitmap = CreateBitmap(80, 80, 1, 32, null());
            assert!(!bitmap.is_null());
            let old = SelectObject(dc, bitmap);
            let rect = RECT {
                left: 0,
                top: 0,
                right: 80,
                bottom: 80,
            };
            let mut checked = Vec::new();
            for tool in [Tool::Pen, Tool::Marker, Tool::Rect, Tool::Arrow] {
                fill(dc, rect, KEY);
                let line = Stroke {
                    tool,
                    color: COLORS[0],
                    width: 3,
                    points: vec![POINT { x: 10, y: 10 }, POINT { x: 60, y: 60 }],
                };
                line.draw(dc);
                let actual = GetPixel(dc, 35, if tool == Tool::Rect { 10 } else { 35 });
                fill(dc, rect, KEY);
                checked.push((actual, GetPixel(dc, 35, 35)));
            }
            SelectObject(dc, old);
            DeleteObject(bitmap);
            DeleteDC(dc);
            assert!(
                checked.iter().all(|v| *v == (color(COLORS[0]), color(KEY))),
                "{checked:?}"
            );
        }
    }
    #[test]
    fn reverse_selection_clips_to_virtual_screen() {
        let screen = Area {
            x: -1920,
            y: -200,
            w: 3840,
            h: 1600,
        };
        assert_eq!(
            selection(POINT { x: 2401, y: 950 }, POINT { x: -40, y: 60 }, screen),
            Area {
                x: -1920,
                y: -140,
                w: 2401,
                h: 890
            }
        );
    }
}
