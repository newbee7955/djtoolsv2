//! Theme-matched Win32 progress dialog for host update handoff.
//! Zero GPUI or HTTP dependencies.
use super::wide;
use dj_visual::Tokens;
use std::{
    cell::RefCell,
    mem::size_of,
    path::Path,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::{
        Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
        HiDpi::{GetDpiForSystem, GetDpiForWindow},
        WindowsAndMessaging::*,
    },
};

const CLASS_NAME: &str = "Doujiao2.UpdateProgress";
const LOGICAL_W: i32 = 420;
const LOGICAL_H: i32 = 176;
const ID_PRIMARY: usize = 1;
const ID_SECONDARY: usize = 2;
const TIMER_MARQUEE: usize = 1;
const MARQUEE_INTERVAL_MS: u32 = 40;
const MARQUEE_SPAN: u32 = 120;

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(w: HWND, attr: u32, data: *const std::ffi::c_void, len: u32) -> i32;
}

fn colorref(rgb: u32) -> u32 {
    (rgb & 0xff) << 16 | (rgb & 0xff00) | (rgb >> 16)
}

fn scale(dpi: i32, n: i32) -> i32 {
    (n * dpi + 48) / 96
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Progress,
    Retry,
    Error,
}

struct ButtonLayout {
    primary_btn: HWND,
    secondary_btn: HWND,
    show_primary: bool,
    show_secondary: bool,
    primary_rect: RECT,
    secondary_rect: RECT,
    primary_label: String,
    secondary_label: String,
}

unsafe fn apply_button_layout(layout: &ButtonLayout) {
    if !layout.primary_btn.is_null() {
        if layout.show_primary {
            let r = layout.primary_rect;
            SetWindowTextW(layout.primary_btn, wide(&layout.primary_label).as_ptr());
            MoveWindow(
                layout.primary_btn,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                1,
            );
            ShowWindow(layout.primary_btn, SW_SHOW);
            InvalidateRect(layout.primary_btn, null(), 0);
        } else {
            ShowWindow(layout.primary_btn, SW_HIDE);
        }
    }
    if !layout.secondary_btn.is_null() {
        if layout.show_secondary {
            let r = layout.secondary_rect;
            SetWindowTextW(layout.secondary_btn, wide(&layout.secondary_label).as_ptr());
            MoveWindow(
                layout.secondary_btn,
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                1,
            );
            ShowWindow(layout.secondary_btn, SW_SHOW);
            InvalidateRect(layout.secondary_btn, null(), 0);
        } else {
            ShowWindow(layout.secondary_btn, SW_HIDE);
        }
    }
}

struct State {
    tokens: Tokens,
    dpi: i32,
    mode: Mode,
    title: String,
    detail: String,
    percent: Option<u8>,
    show_cancel: bool,
    marquee: u32,
    cancelled: bool,
    decision: Option<bool>,
    primary_label: String,
    secondary_label: String,
    primary_btn: HWND,
    secondary_btn: HWND,
    icon: HICON,
    title_font: HFONT,
    body_font: HFONT,
    btn_font: HFONT,
    btn_bold_font: HFONT,
}

impl State {
    fn p(&self, n: i32) -> i32 {
        scale(self.dpi, n)
    }

    fn bar_rect(&self) -> RECT {
        rect(
            self.p(20),
            self.p(114),
            self.p(LOGICAL_W - 40),
            self.p(6).max(4),
        )
    }

    fn primary_rect(&self) -> RECT {
        let w = if self.mode == Mode::Error { 112 } else { 96 };
        rect(
            self.p(LOGICAL_W - 20 - w),
            self.p(130),
            self.p(w),
            self.p(30),
        )
    }

    fn secondary_rect(&self) -> RECT {
        let pw = 96;
        let sw = 96;
        rect(
            self.p(LOGICAL_W - 20 - pw - 8 - sw),
            self.p(130),
            self.p(sw),
            self.p(30),
        )
    }

    fn button_layout(&self) -> ButtonLayout {
        let show_primary = match self.mode {
            Mode::Progress => self.show_cancel,
            Mode::Retry | Mode::Error => true,
        };
        ButtonLayout {
            primary_btn: self.primary_btn,
            secondary_btn: self.secondary_btn,
            show_primary,
            show_secondary: self.mode == Mode::Retry,
            primary_rect: self.primary_rect(),
            secondary_rect: self.secondary_rect(),
            primary_label: self.primary_label.clone(),
            secondary_label: self.secondary_label.clone(),
        }
    }

    fn recreate_fonts(&mut self) {
        self.free_fonts();
        let dpi = self.dpi;
        let mk = |logical_px: i32, weight: i32| unsafe {
            CreateFontW(
                -scale(dpi, logical_px),
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET.into(),
                0,
                0,
                CLEARTYPE_QUALITY.into(),
                0,
                wide(dj_visual::FONT).as_ptr(),
            )
        };
        let base = self.tokens.font_size.clamp(12, 16);
        self.title_font = mk(base + 1, 620);
        self.body_font = mk(base - 1, 400);
        self.btn_font = mk(base - 1, 400);
        self.btn_bold_font = mk(base - 1, 600);
    }

    fn free_fonts(&mut self) {
        for f in [
            &mut self.title_font,
            &mut self.body_font,
            &mut self.btn_font,
            &mut self.btn_bold_font,
        ] {
            if !f.is_null() {
                unsafe { DeleteObject(*f) };
                *f = null_mut();
            }
        }
    }
}

pub struct ProgressWindow {
    hwnd: HWND,
    state: Box<RefCell<State>>,
}

impl ProgressWindow {
    pub fn open(profile_root: &Path, title: &str) -> Self {
        let tokens = dj_visual::load(profile_root);
        let init_dpi = unsafe { GetDpiForSystem() as i32 }.max(96);
        let hinst = unsafe { GetModuleHandleW(null()) };

        let icon = unsafe {
            let sz = scale(init_dpi, 24);
            LoadImageW(
                hinst,
                std::ptr::without_provenance(1),
                IMAGE_ICON,
                sz,
                sz,
                LR_DEFAULTCOLOR,
            ) as HICON
        };

        let mut state = Box::new(RefCell::new(State {
            tokens,
            dpi: init_dpi,
            mode: Mode::Progress,
            title: title.to_owned(),
            detail: "正在准备更新…".to_owned(),
            percent: None,
            show_cancel: true,
            marquee: 0,
            cancelled: false,
            decision: None,
            primary_label: "取消升级".to_owned(),
            secondary_label: "取消升级".to_owned(),
            primary_btn: null_mut(),
            secondary_btn: null_mut(),
            icon,
            title_font: null_mut(),
            body_font: null_mut(),
            btn_font: null_mut(),
            btn_bold_font: null_mut(),
        }));
        state.get_mut().recreate_fonts();

        let class_w = wide(CLASS_NAME);
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst,
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            lpszClassName: class_w.as_ptr(),
            hIcon: unsafe { LoadIconW(hinst, std::ptr::without_provenance(1)) },
            ..Default::default()
        };
        unsafe { RegisterClassW(&wc) };

        let (x, y, w, h) = centered_bounds(init_dpi);
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_APPWINDOW,
                class_w.as_ptr(),
                wide(title).as_ptr(),
                WS_POPUP | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                x,
                y,
                w,
                h,
                null_mut(),
                null_mut(),
                hinst,
                null(),
            )
        };

        if !hwnd.is_null() {
            unsafe {
                let state_ptr: *const RefCell<State> = &*state;
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);

                let actual_dpi = GetDpiForWindow(hwnd) as i32;
                let resize_to = if actual_dpi >= 96 && actual_dpi != init_dpi {
                    let mut st = state.borrow_mut();
                    st.dpi = actual_dpi;
                    st.recreate_fonts();
                    Some(centered_bounds(actual_dpi))
                } else {
                    None
                };
                if let Some((nx, ny, nw, nh)) = resize_to {
                    SetWindowPos(hwnd, HWND_TOPMOST, nx, ny, nw, nh, SWP_NOACTIVATE);
                }

                // Apply matching DWM theme attributes and subtle rounded corners.
                let dark = tokens.dark as u32;
                let border = colorref(tokens.border);
                let round: u32 = 2; // DWMWCP_ROUND
                DwmSetWindowAttribute(hwnd, 20, (&dark as *const u32).cast(), 4);
                DwmSetWindowAttribute(hwnd, 34, (&border as *const u32).cast(), 4);
                DwmSetWindowAttribute(hwnd, 33, (&round as *const u32).cast(), 4);

                let primary_btn = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide("取消升级").as_ptr(),
                    WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    std::ptr::without_provenance_mut(ID_PRIMARY),
                    hinst,
                    null(),
                );
                let secondary_btn = CreateWindowExW(
                    0,
                    wide("BUTTON").as_ptr(),
                    wide("取消升级").as_ptr(),
                    WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
                    0,
                    0,
                    0,
                    0,
                    hwnd,
                    std::ptr::without_provenance_mut(ID_SECONDARY),
                    hinst,
                    null(),
                );
                let layout = {
                    let mut st = state.borrow_mut();
                    st.primary_btn = primary_btn;
                    st.secondary_btn = secondary_btn;
                    st.button_layout()
                };
                apply_button_layout(&layout);

                SetTimer(hwnd, TIMER_MARQUEE, MARQUEE_INTERVAL_MS, None);
                ShowWindow(hwnd, SW_SHOW);
                UpdateWindow(hwnd);
            }
        }

        let win = Self { hwnd, state };
        win.pump();
        win
    }

    pub fn set_stage(&self, text: &str, percent: Option<u8>) {
        self.update_stage(text, percent, true);
    }

    /// Progress stage used during non-cancellable atomic file replacement.
    pub fn set_swapping_stage(&self, text: &str, percent: Option<u8>) {
        self.update_stage(text, percent, false);
    }

    fn update_stage(&self, text: &str, percent: Option<u8>, show_cancel: bool) {
        if self.hwnd.is_null() {
            return;
        }
        let (percent_changed_kind, layout) = {
            let mut st = self.state.borrow_mut();
            let was_marquee = st.percent.is_none() && st.mode == Mode::Progress;
            st.mode = Mode::Progress;
            st.detail = text.to_owned();
            st.percent = percent.map(|p| p.min(100));
            st.show_cancel = show_cancel;
            st.primary_label = "取消升级".to_owned();
            let is_marquee = st.percent.is_none();
            ((was_marquee, is_marquee), st.button_layout())
        };
        unsafe {
            apply_button_layout(&layout);
            match percent_changed_kind {
                (false, true) => {
                    SetTimer(self.hwnd, TIMER_MARQUEE, MARQUEE_INTERVAL_MS, None);
                }
                (true, false) => {
                    KillTimer(self.hwnd, TIMER_MARQUEE);
                }
                _ => {}
            }
            if IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            InvalidateRect(self.hwnd, null(), 0);
            UpdateWindow(self.hwnd);
        }
        self.pump();
    }

    pub fn prompt_retry(&self, title: &str, detail: &str, retry_label: &str) -> bool {
        if self.hwnd.is_null() {
            return false;
        }
        let layout = {
            let mut st = self.state.borrow_mut();
            st.mode = Mode::Retry;
            st.title = title.to_owned();
            st.detail = detail.to_owned();
            st.primary_label = retry_label.to_owned();
            st.secondary_label = "取消升级".to_owned();
            st.decision = None;
            st.cancelled = false;
            st.button_layout()
        };
        unsafe {
            KillTimer(self.hwnd, TIMER_MARQUEE);
            apply_button_layout(&layout);
            SetWindowTextW(self.hwnd, wide(title).as_ptr());
            if IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            SetForegroundWindow(self.hwnd);
            InvalidateRect(self.hwnd, null(), 0);
            UpdateWindow(self.hwnd);
        }
        let retry = self.wait_decision();
        if retry {
            let (is_marquee, layout) = {
                let mut st = self.state.borrow_mut();
                st.mode = Mode::Progress;
                st.show_cancel = true;
                st.primary_label = "取消升级".to_owned();
                st.decision = None;
                (st.percent.is_none(), st.button_layout())
            };
            unsafe {
                apply_button_layout(&layout);
                if is_marquee {
                    SetTimer(self.hwnd, TIMER_MARQUEE, MARQUEE_INTERVAL_MS, None);
                }
                InvalidateRect(self.hwnd, null(), 0);
            }
        } else {
            self.state.borrow_mut().cancelled = true;
        }
        retry
    }

    pub fn show_error(&self, title: &str, detail: &str, primary_label: &str) {
        if self.hwnd.is_null() {
            return;
        }
        let layout = {
            let mut st = self.state.borrow_mut();
            st.mode = Mode::Error;
            st.title = title.to_owned();
            st.detail = detail.to_owned();
            st.primary_label = primary_label.to_owned();
            st.decision = None;
            st.button_layout()
        };
        unsafe {
            KillTimer(self.hwnd, TIMER_MARQUEE);
            apply_button_layout(&layout);
            SetWindowTextW(self.hwnd, wide(title).as_ptr());
            if IsWindowVisible(self.hwnd) == 0 {
                ShowWindow(self.hwnd, SW_SHOW);
            }
            SetForegroundWindow(self.hwnd);
            InvalidateRect(self.hwnd, null(), 0);
            UpdateWindow(self.hwnd);
        }
        let _ = self.wait_decision();
    }

    pub fn hide(&self) {
        if self.hwnd.is_null() {
            return;
        }
        unsafe {
            KillTimer(self.hwnd, TIMER_MARQUEE);
            ShowWindow(self.hwnd, SW_HIDE);
        }
        self.pump();
    }

    pub fn pump(&self) {
        if self.hwnd.is_null() {
            return;
        }
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                if msg.message == WM_QUIT {
                    self.state.borrow_mut().cancelled = true;
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    pub fn cancelled(&self) -> bool {
        self.state.borrow().cancelled
    }

    fn wait_decision(&self) -> bool {
        unsafe {
            let mut msg = MSG::default();
            loop {
                if let Some(d) = self.state.borrow().decision {
                    return d;
                }
                if IsWindow(self.hwnd) == 0 {
                    return false;
                }
                let r = GetMessageW(&mut msg, null_mut(), 0, 0);
                if r <= 0 {
                    return false;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

impl Drop for ProgressWindow {
    fn drop(&mut self) {
        unsafe {
            if !self.hwnd.is_null() {
                KillTimer(self.hwnd, TIMER_MARQUEE);
                SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
                DestroyWindow(self.hwnd);
                self.hwnd = null_mut();
            }
            let mut st = self.state.borrow_mut();
            st.free_fonts();
            if !st.icon.is_null() {
                DestroyIcon(st.icon);
                st.icon = null_mut();
            }
        }
    }
}

fn centered_bounds(dpi: i32) -> (i32, i32, i32, i32) {
    let w = scale(dpi, LOGICAL_W);
    let h = scale(dpi, LOGICAL_H);
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    let ok = unsafe {
        let mon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        !mon.is_null() && GetMonitorInfoW(mon, &mut mi) != 0
    };
    if ok {
        let work = mi.rcWork;
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.top + (work.bottom - work.top - h) / 2;
        (x, y, w, h)
    } else {
        (100, 100, w, h)
    }
}

unsafe fn state_of(hwnd: HWND) -> Option<&'static RefCell<State>> {
    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<State>;
    ptr.as_ref()
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => {
            let hit = DefWindowProcW(hwnd, msg, wparam, lparam);
            if hit == HTCLIENT as isize {
                let caption_h = state_of(hwnd).map(|cell| cell.borrow().p(48));
                if let Some(h) = caption_h {
                    let mut pt = POINT {
                        x: (lparam & 0xffff) as i16 as i32,
                        y: ((lparam >> 16) & 0xffff) as i16 as i32,
                    };
                    ScreenToClient(hwnd, &mut pt);
                    if pt.y < h {
                        return HTCAPTION as isize;
                    }
                }
            }
            hit
        }
        WM_TIMER if wparam == TIMER_MARQUEE => {
            let bar = state_of(hwnd).and_then(|cell| {
                let mut st = cell.borrow_mut();
                if st.mode == Mode::Progress && st.percent.is_none() {
                    st.marquee = (st.marquee + 3) % MARQUEE_SPAN;
                    Some(st.bar_rect())
                } else {
                    None
                }
            });
            if let Some(bar) = bar {
                InvalidateRect(hwnd, &bar, 0);
            }
            0
        }
        WM_COMMAND => {
            let id = wparam & 0xffff;
            let should_hide = state_of(hwnd)
                .map(|cell| {
                    let mut st = cell.borrow_mut();
                    match (st.mode, id) {
                        (Mode::Progress, ID_PRIMARY) if st.show_cancel => {
                            st.cancelled = true;
                            true
                        }
                        (Mode::Retry, ID_PRIMARY) => {
                            st.decision = Some(true);
                            false
                        }
                        (Mode::Retry, ID_SECONDARY) => {
                            st.decision = Some(false);
                            false
                        }
                        (Mode::Error, ID_PRIMARY) => {
                            st.decision = Some(false);
                            false
                        }
                        _ => false,
                    }
                })
                .unwrap_or(false);
            if should_hide {
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_CLOSE => {
            let should_hide = state_of(hwnd)
                .map(|cell| {
                    let mut st = cell.borrow_mut();
                    match st.mode {
                        Mode::Progress if st.show_cancel => {
                            st.cancelled = true;
                            true
                        }
                        Mode::Progress => false,
                        Mode::Retry | Mode::Error => {
                            st.decision = Some(false);
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if should_hide {
                ShowWindow(hwnd, SW_HIDE);
            }
            0
        }
        WM_DRAWITEM => {
            if let Some(cell) = state_of(hwnd) {
                let item = &*(lparam as *const DRAWITEMSTRUCT);
                draw_button(&cell.borrow(), item);
            }
            1
        }
        WM_PAINT => {
            if let Some(cell) = state_of(hwnd) {
                paint_window(hwnd, &cell.borrow());
            } else {
                let mut ps = PAINTSTRUCT::default();
                BeginPaint(hwnd, &mut ps);
                EndPaint(hwnd, &ps);
            }
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

unsafe fn fill_rect(dc: HDC, r: RECT, rgb: u32) {
    let br = CreateSolidBrush(colorref(rgb));
    FillRect(dc, &r, br);
    DeleteObject(br);
}

unsafe fn round_pill(dc: HDC, r: RECT, rgb: u32, radius: i32) {
    let br = CreateSolidBrush(colorref(rgb));
    let old_br = SelectObject(dc, br);
    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let d = radius * 2;
    RoundRect(dc, r.left, r.top, r.right + 1, r.bottom + 1, d, d);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_br);
    DeleteObject(br);
}

unsafe fn draw_button(st: &State, item: &DRAWITEMSTRUCT) {
    let dc = item.hDC;
    let r = item.rcItem;
    let t = st.tokens;
    let id = item.CtlID as usize;
    let pressed = (item.itemState & ODS_SELECTED) != 0;
    let primary = matches!(st.mode, Mode::Retry | Mode::Error) && id == ID_PRIMARY;

    fill_rect(dc, r, t.panel);
    let radius = st.p(t.radius.min(8));
    let (bg, fg, font) = if primary {
        let bg = if pressed {
            dj_visual::mix(t.button, t.on_button, 16)
        } else {
            t.button
        };
        (bg, t.on_button, st.btn_bold_font)
    } else {
        let bg = if pressed { t.pressed } else { t.panel };
        (bg, t.text, st.btn_font)
    };

    if !primary {
        round_pill(dc, r, t.border, radius);
        let mut inner = r;
        InflateRect(&mut inner, -1, -1);
        round_pill(dc, inner, bg, (radius - 1).max(1));
    } else {
        round_pill(dc, r, bg, radius);
    }

    let label = if id == ID_PRIMARY {
        &st.primary_label
    } else {
        &st.secondary_label
    };
    let old_font = SelectObject(dc, font);
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, colorref(fg));
    let mut tr = r;
    DrawTextW(
        dc,
        wide(label).as_ptr(),
        -1,
        &mut tr,
        DT_SINGLELINE | DT_VCENTER | DT_CENTER | DT_NOPREFIX,
    );
    SelectObject(dc, old_font);

    if (item.itemState & ODS_FOCUS) != 0 {
        let mut focus = r;
        InflateRect(&mut focus, -st.p(3), -st.p(3));
        DrawFocusRect(dc, &focus);
    }
}

unsafe fn paint_window(hwnd: HWND, st: &State) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut cr = RECT::default();
    GetClientRect(hwnd, &mut cr);
    if cr.right <= 0 || cr.bottom <= 0 {
        EndPaint(hwnd, &ps);
        return;
    }

    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, cr.right, cr.bottom);
    let old_bmp = SelectObject(mem, bmp);
    let t = st.tokens;

    // Frame and panel surface.
    fill_rect(mem, cr, t.border);
    let mut inner = cr;
    InflateRect(&mut inner, -1, -1);
    fill_rect(mem, inner, t.panel);

    // Header icon + title.
    let icon_sz = st.p(24);
    let icon_x = st.p(20);
    let icon_y = st.p(18);
    let title_x = if !st.icon.is_null() {
        DrawIconEx(
            mem,
            icon_x,
            icon_y,
            st.icon,
            icon_sz,
            icon_sz,
            0,
            null_mut(),
            DI_NORMAL,
        );
        icon_x + icon_sz + st.p(10)
    } else {
        icon_x
    };

    SetBkMode(mem, TRANSPARENT as i32);
    let old_font = SelectObject(mem, st.title_font);
    let title_color = match st.mode {
        Mode::Error => t.danger,
        Mode::Retry => t.warning,
        Mode::Progress => t.text,
    };
    SetTextColor(mem, colorref(title_color));
    let mut title_rc = rect(title_x, icon_y, cr.right - title_x - st.p(20), icon_sz);
    DrawTextW(
        mem,
        wide(&st.title).as_ptr(),
        -1,
        &mut title_rc,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
    );

    // Body detail copy.
    SelectObject(mem, st.body_font);
    SetTextColor(
        mem,
        colorref(if st.mode == Mode::Progress {
            t.muted
        } else {
            t.text
        }),
    );
    let body_h = if st.mode == Mode::Progress { 54 } else { 68 };
    let mut body_rc = rect(st.p(20), st.p(52), cr.right - st.p(40), st.p(body_h));
    DrawTextW(
        mem,
        wide(&st.detail).as_ptr(),
        -1,
        &mut body_rc,
        DT_WORDBREAK | DT_EDITCONTROL | DT_NOPREFIX,
    );
    SelectObject(mem, old_font);

    // Progress bar (only in Progress mode).
    if st.mode == Mode::Progress {
        let bar = st.bar_rect();
        let rad = (bar.bottom - bar.top) / 2;
        round_pill(mem, bar, t.border_subtle(), rad);
        let total_w = bar.right - bar.left;
        if let Some(pct) = st.percent {
            let fill_w =
                (total_w * i32::from(pct.min(100)) / 100).max(if pct > 0 { rad * 2 } else { 0 });
            if fill_w > 0 {
                let mut fill = bar;
                fill.right = (bar.left + fill_w).min(bar.right);
                round_pill(mem, fill, t.accent, rad);
            }
        } else {
            let seg_w = (total_w * 30 / 100).max(st.p(48)).min(total_w);
            let travel = (total_w - seg_w).max(0);
            let half = MARQUEE_SPAN / 2;
            let pos = if st.marquee < half {
                st.marquee
            } else {
                MARQUEE_SPAN - st.marquee
            };
            let offset = travel * pos as i32 / half as i32;
            let fill = RECT {
                left: bar.left + offset,
                top: bar.top,
                right: (bar.left + offset + seg_w).min(bar.right),
                bottom: bar.bottom,
            };
            round_pill(mem, fill, t.accent, rad);
        }
    }

    BitBlt(dc, 0, 0, cr.right, cr.bottom, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old_bmp);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_state() -> State {
        State {
            tokens: Tokens::default(),
            dpi: 96,
            mode: Mode::Progress,
            title: "正在更新".into(),
            detail: "测试".into(),
            percent: None,
            show_cancel: true,
            marquee: 0,
            cancelled: false,
            decision: None,
            primary_label: "取消升级".into(),
            secondary_label: "取消升级".into(),
            primary_btn: null_mut(),
            secondary_btn: null_mut(),
            icon: null_mut(),
            title_font: null_mut(),
            body_font: null_mut(),
            btn_font: null_mut(),
            btn_bold_font: null_mut(),
        }
    }

    #[test]
    fn button_layout_snapshots_match_mode_and_cancel_flag() {
        let mut st = sample_state();
        let l = st.button_layout();
        assert!(l.show_primary);
        assert!(!l.show_secondary);

        st.show_cancel = false;
        let l = st.button_layout();
        assert!(!l.show_primary);
        assert!(!l.show_secondary);

        st.mode = Mode::Retry;
        let l = st.button_layout();
        assert!(l.show_primary);
        assert!(l.show_secondary);
        assert!(l.secondary_rect.right < l.primary_rect.left);

        st.mode = Mode::Error;
        let l = st.button_layout();
        assert!(l.show_primary);
        assert!(!l.show_secondary);
        assert_eq!(l.primary_rect.right - l.primary_rect.left, 112);
    }
}
