//! Native controls share the same data-only theme and icon grid as plugin views.
use super::*;
use dj_visual::Tokens;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::UI::Controls::{
    TTF_IDISHWND, TTF_SUBCLASS, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
thread_local! {
    static STYLE:Cell<Tokens>=Cell::new(Tokens::default());
    static SCENE:RefCell<Scene>=RefCell::new(Scene::default());
    static FONTS:RefCell<FontPool>=RefCell::new(FontPool::default());
}
#[derive(Default)]
struct FontPool(Vec<(i32, bool, HFONT)>);
impl Drop for FontPool {
    fn drop(&mut self) {
        self.clear();
    }
}
impl FontPool {
    fn clear(&mut self) {
        for (_, _, font) in self.0.drain(..) {
            unsafe {
                DeleteObject(font);
            }
        }
    }
    fn get(&mut self, height: i32, bold: bool) -> HFONT {
        if let Some((_, _, f)) = self.0.iter().find(|(h, b, _)| *h == height && *b == bold) {
            return *f;
        }
        if self.0.len() > 64 {
            self.clear();
        }
        let f = unsafe {
            CreateFontW(
                -height,
                0,
                0,
                0,
                if bold { 620 } else { 400 },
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
        self.0.push((height, bold, f));
        f
    }
}
pub(super) fn tokens() -> Tokens {
    STYLE.get()
}
pub(super) fn set_theme(t: Tokens) {
    STYLE.set(t);
}
fn color(n: u32) -> u32 {
    (n & 255) << 16 | (n & 0xff00) | n >> 16
}
#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(w: HWND, attr: u32, data: *const std::ffi::c_void, len: u32) -> i32;
}
pub(super) unsafe fn decorate(w: HWND) {
    let t = tokens();
    for (attr, val) in [
        (20, t.dark as u32),
        (35, color(t.sidebar)),
        (36, color(t.text)),
        (34, color(t.border)),
    ] {
        DwmSetWindowAttribute(w, attr, (&val as *const u32).cast(), 4);
    }
}
pub(super) fn icon(dc: HDC, r: RECT, name: &str, n: u32) {
    let side = (r.right - r.left).min(r.bottom - r.top).max(1);
    let x = (r.left + r.right - side) / 2;
    let y = (r.top + r.bottom - side) / 2;
    unsafe {
        let pen = CreatePen(PS_SOLID, (side + 6) / 12, color(n));
        let old = SelectObject(dc, pen);
        for path in dj_visual::icons::paths(name) {
            let mut points = [POINT::default(); 48];
            for (dst, (a, b)) in points.iter_mut().zip(path.iter()) {
                *dst = POINT {
                    x: x + (*a as i32 * side + 12) / 24,
                    y: y + (*b as i32 * side + 12) / 24,
                };
            }
            Polyline(dc, points.as_ptr(), path.len().min(points.len()) as i32);
        }
        SelectObject(dc, old);
        DeleteObject(pen);
    }
}
#[derive(Clone)]
struct Tab {
    name: String,
    icon: String,
    dirty: bool,
    pending: bool,
    loading: bool,
    slow: bool,
    error: bool,
    stage: String,
}
#[derive(Default)]
struct Scene {
    rows: Vec<Row>,
    rail: i32,
    current: Option<String>,
    tabs: Vec<String>,
    popped: Vec<String>,
    headers: Vec<Tab>,
    cards: Vec<(usize, RECT, i32)>,
    note: String,
    page: usize,
    visible_rows: usize,
    filter: Filter,
    match_count: usize,
    list_top: i32,
    filter_area: RECT,
    resources: std::collections::BTreeMap<String, resources::Usage>,
    profile: String,
    waiting: bool,
    transfer: bool,
    progress: Option<(String, u8)>,
    online: bool,
    offset: usize,
    count: usize,
    step: i32,
    x: i32,
    top: i32,
}
pub(super) fn card_index(pt: POINT) -> Option<usize> {
    SCENE.with_borrow(|s| {
        s.cards
            .iter()
            .find(|(_, r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom)
            .map(|v| v.0)
    })
}
pub(super) fn ready(i: usize) -> bool {
    SCENE.with_borrow(|s| s.headers.get(i).is_some_and(|tab| !tab.pending))
}
pub(super) fn slot(w: HWND, pt: POINT) -> Option<usize> {
    SCENE.with_borrow(|s| {
        if pt.y < -px(w, 8)
            || pt.y > s.top + px(w, 10)
            || pt.x < s.rail - px(w, 10)
            || pt.x > client(w).right + px(w, 8)
        {
            return None;
        }
        Some(s.offset + (((pt.x - s.x + s.step / 2).max(0) / s.step.max(1)) as usize).min(s.count))
    })
}
pub(super) unsafe fn invalidate_tabs(w: HWND) {
    let (start, end) = SCENE.with_borrow(|s| (s.offset, s.offset + s.count));
    for i in start * 2..end * 2 {
        let b = GetDlgItem(w, (TAB + i) as i32);
        if !b.is_null() {
            InvalidateRect(b, null(), 0);
        }
    }
}
pub(super) unsafe fn tick(w: HWND) {
    let r = SCENE.with_borrow(|s| {
        let mut r = vec![];
        for (i, tab) in s.headers.iter().enumerate().skip(s.offset).take(s.count) {
            if tab.loading {
                r.push(i);
            }
        }
        r
    });
    for i in r {
        let b = GetDlgItem(w, (TAB + 2 * i) as i32);
        if !b.is_null() {
            InvalidateRect(b, null(), 0);
        }
    }
}
pub fn px(w: HWND, n: i32) -> i32 {
    (n * unsafe { GetDpiForWindow(w) } as i32 + 48) / 96
}
fn rect(x: i32, y: i32, width: i32, height: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: x + width,
        bottom: y + height,
    }
}
pub fn client(w: HWND) -> RECT {
    let mut r = RECT::default();
    unsafe {
        GetClientRect(w, &mut r);
    }
    r
}
struct Ink {
    dc: HDC,
    w: HWND,
}
impl Ink {
    fn p(&self, n: i32) -> i32 {
        px(self.w, n)
    }
    fn fill(&self, r: RECT, n: u32) {
        unsafe {
            let b = CreateSolidBrush(color(n));
            FillRect(self.dc, &r, b);
            DeleteObject(b);
        }
    }
    fn pill(&self, r: RECT, n: u32, radius: i32) {
        unsafe {
            let b = CreateSolidBrush(color(n));
            let prior = SelectObject(self.dc, b);
            let line = SelectObject(self.dc, GetStockObject(NULL_PEN));
            RoundRect(
                self.dc,
                r.left,
                r.top,
                r.right + 1,
                r.bottom + 1,
                self.p(radius * 2),
                self.p(radius * 2),
            );
            SelectObject(self.dc, line);
            SelectObject(self.dc, prior);
            DeleteObject(b);
        }
    }
    fn measure(&self, text: &str, size: i32, bold: bool) -> i32 {
        unsafe {
            let font = FONTS.with_borrow_mut(|pool| {
                pool.get(self.p((tokens().font_size + size - 14).max(11)), bold)
            });
            let old = SelectObject(self.dc, font);
            let utf16 = wide(text);
            let mut extent = windows_sys::Win32::Foundation::SIZE::default();
            GetTextExtentPoint32W(self.dc, utf16.as_ptr(), utf16.len() as i32 - 1, &mut extent);
            SelectObject(self.dc, old);
            extent.cx
        }
    }
    fn text(&self, s: &str, mut r: RECT, n: u32, size: i32, bold: bool, center: bool) {
        if r.right <= r.left || s.is_empty() {
            return;
        }
        unsafe {
            let f = FONTS.with_borrow_mut(|fonts| {
                fonts.get(self.p((tokens().font_size + size - 14).max(11)), bold)
            });
            let prev = SelectObject(self.dc, f);
            SetBkMode(self.dc, TRANSPARENT as i32);
            SetTextColor(self.dc, color(n));
            DrawTextW(
                self.dc,
                wide(s).as_ptr(),
                -1,
                &mut r,
                DT_SINGLELINE
                    | DT_VCENTER
                    | DT_NOPREFIX
                    | DT_END_ELLIPSIS
                    | if center { DT_CENTER } else { 0 },
            );
            SelectObject(self.dc, prev);
        }
    }
    fn draw(&self, s: &Scene, r: RECT, floating: bool) {
        let t = tokens();
        let p = |n| self.p(n);
        let width = r.right;
        self.fill(r, t.background);
        if floating {
            self.fill(rect(0, 0, width, p(46)), t.sidebar);
            icon(
                self.dc,
                rect(p(16), p(13), p(20), p(20)),
                "external",
                t.accent,
            );
            self.text(
                "独立窗口   ·   拖动此处到主窗口标签栏可合并",
                rect(p(48), 0, width - p(204), p(45)),
                t.muted,
                13,
                false,
                false,
            );
            self.fill(rect(0, p(45), width, 1), t.border);
            return;
        }
        let rail = s.rail;
        let top = s.top;
        self.fill(rect(rail, 0, width - rail, top), t.sidebar);
        self.fill(rect(rail, top - 1, width - rail, 1), t.border);
        if s.tabs.is_empty() {
            self.text(
                "插件中心",
                rect(rail + p(28), 0, width - rail - p(40), top),
                t.text,
                15,
                true,
                false,
            );
        }
        if let Some(id) = &s.current {
            if let Some(tab) = s
                .tabs
                .iter()
                .position(|v| v == id)
                .and_then(|n| s.headers.get(n))
                .filter(|h| h.pending && (h.loading || h.error))
            {
                let center = (rail + width) / 2;
                let y = top + (r.bottom - top) / 2 - p(24);
                icon(
                    self.dc,
                    rect(center - p(19), y - p(63), p(38), p(38)),
                    if tab.error { "alert" } else { &tab.icon },
                    if tab.error { t.danger } else { t.accent },
                );
                self.text(
                    &format!(
                        "{}{}",
                        if tab.error {
                            "无法打开"
                        } else {
                            "正在打开"
                        },
                        tab.name
                    ),
                    rect(rail + p(20), y - p(12), width - rail - p(40), p(35)),
                    t.text,
                    19,
                    true,
                    true,
                );
                self.text(
                    if tab.error {
                        "可查看具体原因，处理后重新打开"
                    } else if tab.slow {
                        &tab.stage
                    } else {
                        "正在准备工作区…"
                    },
                    rect(rail + p(20), y + p(26), width - rail - p(40), p(32)),
                    t.muted,
                    14,
                    false,
                    true,
                );
            }
            return;
        }
        let x = rail + p(24);
        let w = width - x - p(28);
        self.text(
            "插件中心",
            rect(x, top + p(16), p(135), p(t.row_height - 6)),
            t.text,
            21,
            true,
            false,
        );
        self.pill(s.filter_area, t.border_subtle(), t.radius);
        let mut track = s.filter_area;
        unsafe {
            InflateRect(&mut track, -1, -1);
        }
        self.pill(track, t.surface_subtle(), t.radius.saturating_sub(1));
        if s.cards.is_empty() {
            let caption = match s.filter {
                Filter::All => "从文件安装签名的 .djn 插件包",
                Filter::Running => "当前没有正在运行的插件",
                Filter::Disabled => "当前没有已停用的插件",
                Filter::Installed => "尚未安装插件，请从全部插件中选择",
                Filter::Updates => "当前目录没有可用更新",
            };
            self.text(
                caption,
                rect(x, s.list_top, w, p(90)),
                t.muted,
                16,
                false,
                true,
            );
        }
        for &(i, card, right) in &s.cards {
            let row = &s.rows[i];
            let usage = s.resources.get(&row.app.id);
            let has_usage = usage.is_some();
            let y = (card.top + card.bottom) / 2;
            let left = card.left + p(68);
            let room = right - left - p(4);
            self.pill(card, t.border, t.radius + 2);
            self.pill(
                rect(
                    card.left + 1,
                    card.top + 1,
                    card.right - card.left - 2,
                    card.bottom - card.top - 2,
                ),
                t.panel,
                t.radius + 1,
            );
            if let Some((_, percent)) = s.progress.as_ref().filter(|(id, _)| *id == row.app.id) {
                let mut bar = rect(left, card.bottom - p(10), room.max(0), p(4));
                self.pill(bar, t.surface_subtle(), 2);
                if *percent > 0 {
                    bar.right = left + room.max(0) * i32::from(*percent) / 100;
                    self.pill(bar, t.accent, 2);
                }
            }
            let mark = rect(card.left + p(14), y - p(20), p(40), p(40));
            self.pill(
                mark,
                if row.enabled {
                    t.selected
                } else {
                    t.surface_subtle()
                },
                t.radius,
            );
            icon(
                self.dc,
                rect(mark.left + p(9), mark.top + p(9), p(22), p(22)),
                &row.app.icon,
                if row.enabled { t.on_selected } else { t.muted },
            );
            let download;
            let (state, bg, fg) = if let Some(o) = &row.remote {
                download = if row.installed {
                    format!("可升级至 {}", o.app.version)
                } else {
                    format!("{:.1} MiB", o.size as f64 / 1048576.)
                };
                (download.as_str(), t.selected, t.on_selected)
            } else if !row.installed {
                ("未安装", t.surface_subtle(), t.muted)
            } else if !row.enabled {
                ("已停用", t.surface_subtle(), t.muted)
            } else if let Some(usage) = usage {
                match usage.state {
                    "后台服务" | "独立窗口" => (usage.state, t.selected, t.on_selected),
                    "视图休眠" | "深度节省" => (usage.state, t.surface_subtle(), t.muted),
                    _ => ("运行中", t.success_bg(), t.on_success_bg()),
                }
            } else if s.popped.contains(&row.app.id) {
                ("独立窗口", t.selected, t.on_selected)
            } else if dj_native::system_plugin(&row.app.id) {
                ("系统插件", t.selected, t.on_selected)
            } else {
                ("已启用", t.surface_subtle(), t.muted)
            };
            let line = p(t.font_size + 9);
            let y0 = if has_usage { y - line } else { y - line / 2 };
            let badge_width = self.measure(state, 12, true) + p(18);
            let version = self
                .measure(&row.app.version, 12, false)
                .min(p(112))
                .min((room - badge_width) / 3);
            let name_width = self
                .measure(&row.app.title, 16, true)
                .min((room - version - badge_width - p(22)).max(p(8)));
            self.text(
                &row.app.title,
                rect(left, y0 - line / 2, name_width + p(2), line),
                if row.enabled || row.remote.is_some() {
                    t.text
                } else {
                    t.muted
                },
                16,
                true,
                false,
            );
            let vx = left + name_width + p(10);
            self.text(
                &row.app.version,
                rect(vx, y0 - line / 2, version + p(2), line),
                t.muted,
                12,
                false,
                false,
            );
            let badge = rect(vx + version + p(9), y0 - line / 2, badge_width, line);
            self.pill(badge, bg, t.radius.min(7));
            self.text(state, badge, fg, 12, true, true);
            self.text(
                &row.app.summary,
                rect(left, y0 + line / 2 + p(3), room, line),
                t.muted,
                13,
                false,
                false,
            );
            if let Some(sample) = usage {
                self.text(
                    &sample.detail,
                    rect(left, y0 + line * 3 / 2 + p(3), room, line),
                    t.muted,
                    12,
                    false,
                    false,
                );
            }
        }
        if !s.transfer {
            self.text(
                &format!("配置  {}", s.profile),
                rect(x + w - p(150), r.bottom - p(45), p(150), p(36)),
                t.muted,
                12,
                false,
                true,
            );
        }
        let note = if s.online && s.note == tip() {
            "在左侧搜索插件，或选择多个插件一起安装。"
        } else if !s.resources.is_empty() && s.note == tip() {
            "资源快照包含窗口和控制器的私有提交量。休眠仅释放缓存和空闲计算进程。"
        } else {
            &s.note
        };
        self.text(
            &note,
            rect(
                x,
                r.bottom - p(45),
                w - p(if s.transfer { 182 } else { 160 }),
                p(36),
            ),
            if s.waiting { t.accent } else { t.muted },
            13,
            false,
            false,
        );
    }
}
pub unsafe fn paint(w: HWND, floating: bool) {
    let mut paint = PAINTSTRUCT::default();
    let dc = BeginPaint(w, &mut paint);
    let r = client(w);
    if r.right > 0 && r.bottom > 0 {
        let mem = CreateCompatibleDC(dc);
        let buffer = CreateCompatibleBitmap(dc, r.right, r.bottom);
        let old = SelectObject(mem, buffer);
        SCENE.with(|s| Ink { dc: mem, w }.draw(&s.borrow(), r, floating));
        BitBlt(dc, 0, 0, r.right, r.bottom, mem, 0, 0, SRCCOPY);
        SelectObject(mem, old);
        DeleteObject(buffer);
        DeleteDC(mem);
    }
    EndPaint(w, &paint);
}

pub unsafe fn draw(w: HWND, item: &DRAWITEMSTRUCT) {
    let pen = Ink { dc: item.hDC, w };
    let t = tokens();
    let r = item.rcItem;
    let p = |n| pen.p(n);
    let id = item.CtlID as usize;
    let hot = tabs::HOT.get() == item.hwndItem;
    let pressed = item.itemState & ODS_SELECTED != 0 || tabs::FRAME_BUTTON.get() == item.hwndItem;
    let is_tab = (TAB..ROW).contains(&id);
    let filter = (FILTER_ALL..=FILTER_UPDATES).contains(&id);
    let menu = id >= ROW && id % 10 == ROW_MENU;
    let chrome = is_tab || matches!(id, POP | RETURN | EARLIER | LATER | MORE);
    let mut buf = [0; 180];
    let n = GetWindowTextW(item.hwndItem, buf.as_mut_ptr(), 180);
    let label = String::from_utf16_lossy(&buf[..n as usize]);
    let height = r.bottom - r.top;
    let width = r.right - r.left;
    SCENE.with_borrow(|s| {
        let canvas = if filter {
            t.surface_subtle()
        } else if chrome {
            t.sidebar
        } else if id >= ROW {
            t.panel
        } else {
            t.background
        };
        pen.fill(r, canvas);
        let active = if is_tab {
            s.tabs.get((id - TAB) / 2) == s.current.as_ref()
        } else {
            false
        };
        let primary = matches!(id, BATCH | RETRY | ACCEPT)
            || (id == LOCAL && !s.online)
            || id >= ROW
                && (id % 10 == OPEN
                    || id % 10 == STATE
                    || (id % 10 == ADD
                        && s.rows
                            .get((id - ROW) / 10)
                            .is_some_and(|row| !row.installed)));
        let danger = id >= ROW && id % 10 == REMOVE;
        let (bg, fg) = if pressed {
            (t.pressed, t.on_selected)
        } else if primary {
            (
                if hot {
                    dj_visual::mix(t.button, t.on_button, 9)
                } else {
                    t.button
                },
                t.on_button,
            )
        } else if danger {
            (
                dj_visual::mix(t.panel, t.danger, if hot { 19 } else { 8 }),
                t.danger,
            )
        } else if active {
            (
                if hot {
                    dj_visual::mix(t.selected, t.on_selected, 7)
                } else {
                    t.selected
                },
                t.on_selected,
            )
        } else if hot {
            (t.hover, t.text)
        } else if chrome && id != RETURN {
            (t.sidebar, t.muted)
        } else {
            (t.panel, t.text)
        };
        if filter {
            let selected = id == s.filter.command();
            if selected || hot || pressed {
                if selected {
                    pen.pill(r, t.border, t.radius.saturating_sub(2));
                }
                pen.pill(
                    rect(1, 1, width - 2, height - 2),
                    if pressed {
                        t.pressed
                    } else if selected {
                        t.panel
                    } else {
                        t.hover
                    },
                    t.radius.saturating_sub(2),
                );
            }
            pen.text(
                &label,
                r,
                if selected || hot { t.text } else { t.muted },
                13,
                selected,
                true,
            );
        } else if is_tab {
            let i = (id - TAB) / 2;
            let Some(tab) = s.headers.get(i) else { return };
            let close = id % 2 == 1;
            let shape = if close {
                rect(-p(12), 0, width + p(12), height)
            } else {
                rect(0, 0, width + p(12), height)
            };
            pen.pill(shape, bg, t.radius);
            if close {
                let glyph = if tab.dirty && !hot { "" } else { "close" };
                if glyph.is_empty() {
                    pen.pill(
                        rect((width - p(7)) / 2, (height - p(7)) / 2, p(7), p(7)),
                        fg,
                        4,
                    );
                } else {
                    icon(
                        item.hDC,
                        rect((width - p(14)) / 2, (height - p(14)) / 2, p(14), p(14)),
                        glyph,
                        fg,
                    );
                }
            } else {
                let mark = rect(p(10), (height - p(18)) / 2, p(18), p(18));
                if tab.loading {
                    spinner(&pen, mark, t.accent);
                } else {
                    icon(
                        item.hDC,
                        mark,
                        if tab.error { "alert" } else { &tab.icon },
                        if tab.error { t.danger } else { fg },
                    );
                }
                pen.text(
                    &label,
                    rect(p(36), 0, width - p(37), height),
                    fg,
                    14,
                    active,
                    false,
                );
            }
            if (tabs::DROP.get() == Some(i) && !close) || (tabs::DROP.get() == Some(i + 1) && close)
            {
                pen.fill(
                    rect(if close { width - p(3) } else { 0 }, 0, p(3), height),
                    t.focus,
                );
            }
        } else {
            if !primary && !chrome && !danger && !hot && !menu {
                pen.pill(r, t.border, t.radius);
                pen.pill(
                    rect(1, 1, width - 2, height - 2),
                    bg,
                    t.radius.saturating_sub(1),
                );
            } else {
                pen.pill(r, bg, t.radius);
            }
            let symbol = match id {
                EARLIER => "arrow-left",
                LATER => "arrow-right",
                MORE => "chevron-down",
                POP => "external",
                _ if menu => "more",
                _ => "",
            };
            if symbol.is_empty() {
                pen.text(&label, r, fg, 14, primary, true);
            } else {
                icon(
                    item.hDC,
                    rect((width - p(18)) / 2, (height - p(18)) / 2, p(18), p(18)),
                    symbol,
                    fg,
                );
            }
        }
        if item.itemState & ODS_FOCUS != 0 {
            let mut focus = r;
            InflateRect(&mut focus, -p(2), -p(2));
            DrawFocusRect(item.hDC, &focus);
        }
    });
}
fn spinner(pen: &Ink, r: RECT, n: u32) {
    let elapsed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let phase = (elapsed / 85 % 8) as usize;
    let t = tokens();
    for (i, (x, y)) in [
        (0, -6),
        (4, -4),
        (6, 0),
        (4, 4),
        (0, 6),
        (-4, 4),
        (-6, 0),
        (-4, -4),
    ]
    .into_iter()
    .enumerate()
    {
        let w = pen.p(3).max(2);
        pen.pill(
            rect(
                (r.left + r.right - w) / 2 + pen.p(x),
                (r.top + r.bottom - w) / 2 + pen.p(y),
                w,
                w,
            ),
            dj_visual::mix(t.panel, n, 100 - ((phase + 8 - i) % 8) as u32 * 11),
            2,
        );
    }
}
unsafe fn hint(w: HWND, b: HWND, label: &str) {
    let tip = CreateWindowExW(
        WS_EX_TOPMOST,
        wide("tooltips_class32").as_ptr(),
        null(),
        WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
        0,
        0,
        0,
        0,
        b,
        null_mut(),
        GetModuleHandleW(null()),
        null(),
    );
    if !tip.is_null() {
        let mut txt = wide(label);
        let info = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            uFlags: TTF_IDISHWND | TTF_SUBCLASS,
            hwnd: w,
            uId: b as usize,
            lpszText: txt.as_mut_ptr(),
            ..Default::default()
        };
        SendMessageW(tip, TTM_ADDTOOLW, 0, &info as *const _ as isize);
        decorate(tip);
    }
}
unsafe fn position(w: HWND, r: RECT) {
    SetWindowPos(
        w,
        null_mut(),
        r.left,
        r.top,
        r.right - r.left,
        r.bottom - r.top,
        SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW,
    );
    InvalidateRect(w, null(), 0);
}
unsafe fn button(w: HWND, id: usize, label: &str, r: RECT) {
    let mut b = GetDlgItem(w, id as i32);
    if b.is_null() {
        b = CreateWindowExW(
            0,
            wide("BUTTON").as_ptr(),
            wide(label).as_ptr(),
            WS_CHILD | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            0,
            0,
            0,
            w,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        if !b.is_null() {
            SetWindowSubclass(b, Some(tabs::subclass), 1, 0);
            let help = match id {
                POP => "弹出到独立窗口  Ctrl+Shift+Enter",
                RETURN => "收回到主窗口  Ctrl+Shift+Enter",
                MORE => "全部标签",
                EARLIER => "向左滚动标签",
                LATER => "向右滚动标签",
                _ if id >= ROW && id % 10 == ROW_MENU => "更多操作",
                _ => "",
            };
            if !help.is_empty() {
                hint(w, b, help);
            }
        }
    } else {
        SetWindowTextW(b, wide(label).as_ptr());
    }
    position(b, r);
}
pub unsafe fn floating(pane: &Pane, focus: bool) {
    let w = pane.frame;
    if w.is_null() || IsIconic(w) != 0 {
        return;
    }
    let p = |v| px(w, v);
    let c = client(w);
    button(
        w,
        RETURN,
        "收回主窗口",
        rect(c.right - p(142), p(6), p(128), p(32)),
    );
    pane.show(true, rect(0, p(46), c.right, c.bottom - p(46)), focus);
    InvalidateRect(w, null(), 0);
}
pub unsafe fn layout(ui: &mut Manager, focus: bool) {
    let w = ui.w;
    if IsIconic(w) != 0 {
        return;
    }
    let p = |v| px(w, v);
    let c = client(w);
    let width = c.right;
    let height = c.bottom;

    let t = tokens();
    let rail = rail::width(w);
    let top = p(t.row_height + 10);
    let choices = ui.space.visible();
    let panes = &ui.space.panes;
    let home = ui.space.active.is_none() && ui.selected.is_none();
    let current = ui.selected.clone().or_else(|| ui.space.active.clone());
    let mut scene = Scene {
        rows: ui.rows.clone(),
        rail,
        current: current.clone(),
        tabs: ui.tab_order.clone(),
        popped: panes
            .iter()
            .filter(|p| p.floating())
            .map(|p| p.id.clone())
            .collect(),
        note: ui.note.clone(),
        resources: if home {
            ui.resources.labels.clone()
        } else {
            Default::default()
        },
        profile: ui.host.profile.clone(),
        waiting: ui.job.is_some() || ui.market.busy(),
        transfer: ui.market.busy() || ui.market.queued() > 0,
        progress: ui
            .market
            .queue
            .front()
            .map(|o| (o.app.id.clone(), ui.market.percent)),
        online: ui.market.enabled,
        top,
        ..Default::default()
    };
    let mut buttons = vec![];
    let mut put = |id: usize, label: &str, r: RECT| buttons.push((id, label.to_string(), r));
    let room = (width - rail - p(70)).max(p(140));
    let overflow = (scene.tabs.len() as i32) * p(140) > room;
    let space = room - if overflow { p(108) } else { 0 };
    let count = (space / p(140)).max(1) as usize;
    let step = (space / scene.tabs.len().clamp(1, count) as i32).clamp(p(100), p(185));
    if current != ui.last_active {
        if let Some(pos) = current
            .as_ref()
            .and_then(|id| scene.tabs.iter().position(|x| x == id))
        {
            if pos < ui.offset {
                ui.offset = pos;
            } else if pos >= ui.offset + count {
                ui.offset = pos + 1 - count;
            }
        }
        ui.last_active = current.clone();
    }
    ui.offset = ui.offset.min(scene.tabs.len().saturating_sub(count));
    scene.count = count.min(scene.tabs.len());
    scene.offset = ui.offset;
    scene.step = step;
    scene.x = rail + p(10);
    let h = top - p(14);
    for (k, id) in scene.tabs.iter().enumerate() {
        let pending = ui.opening.iter().find(|a| a.id == *id);
        let error = pending.is_some_and(|a| a.error.is_some());
        let header = Tab {
            name: ui.title(id),
            icon: ui
                .rows
                .iter()
                .find(|r| r.app.id == *id)
                .map(|r| r.app.icon.clone())
                .unwrap_or_default(),
            dirty: ui.dirty.contains(id),
            pending: pending.is_some(),
            error,
            loading: !error
                && pending.is_some_and(|a| a.since.elapsed() >= Duration::from_millis(150)),
            slow: pending.is_some_and(|a| a.since.elapsed() >= Duration::from_secs(3)),
            stage: pending.map(|a| a.description()).unwrap_or_default().into(),
        };
        if k >= ui.offset && k < ui.offset + count {
            let x = scene.x + (k - ui.offset) as i32 * step;
            put(TAB + 2 * k, &header.name, rect(x, p(7), step - p(34), h));
            put(
                TAB + 2 * k + 1,
                if header.dirty {
                    "未保存 · 关闭"
                } else {
                    "关闭"
                },
                rect(x + step - p(34), p(7), p(30), h),
            );
        }
        if header.pending && current.as_ref() == Some(id) {
            let mid = (width + rail) / 2;
            let y = (height + top) / 2 + p(48);
            if header.error {
                put(RETRY, "重试", rect(mid - p(134), y, p(72), p(36)));
                put(DETAILS, "查看详情", rect(mid - p(52), y, p(102), p(36)));
                put(CANCEL, "关闭", rect(mid + p(60), y, p(74), p(36)));
            } else if header.slow {
                put(CANCEL, "取消打开", rect(mid - p(55), y, p(110), p(36)));
            }
        }
        scene.headers.push(header);
    }
    if overflow {
        for (k, (id, title)) in [(EARLIER, "向左"), (LATER, "向右"), (MORE, "所有标签")]
            .iter()
            .enumerate()
        {
            put(
                *id,
                title,
                rect(width - p(157) + k as i32 * p(34), p(7), p(32), h),
            );
        }
    }
    if !home && ui.selected.is_none() {
        put(POP, "弹出窗口", rect(width - p(46), p(7), p(36), h));
    }
    if home {
        let left = rail + p(24);
        let right = width - p(28);
        let usable = right - left;
        let online = ui.market.enabled;
        let wide = usable >= p((if online { 1060 } else { 805 }) + (t.font_size - 14).max(0) * 40);
        let actions_y = top + p(16);
        let button_height = p(t.row_height - 6);
        let install_width = p(116 + (t.font_size - 14).max(0) * 6);
        put(
            LOCAL,
            if online {
                "离线安装"
            } else {
                "从文件安装"
            },
            rect(
                right - install_width,
                actions_y,
                install_width,
                button_height,
            ),
        );
        if !online {
            put(
                REFRESH,
                "刷新",
                rect(
                    right - install_width - p(78),
                    actions_y,
                    p(68),
                    button_height,
                ),
            );
        }
        let actions_end = right - install_width - p(10);
        let action_w = p(106 + (t.font_size - 14).max(0) * 5);
        if online {
            put(
                SYNC,
                if ui.market.syncing() {
                    "同步中…"
                } else {
                    "同步目录"
                },
                rect(actions_end - action_w, actions_y, action_w, button_height),
            );
            let x = actions_end - 2 * action_w - p(10);
            if !ui.market.picked.is_empty() {
                put(
                    BATCH,
                    &format!("安装 ({})", ui.market.picked.len()),
                    rect(x, actions_y, action_w, button_height),
                );
            } else {
                let count = ui.market.queued() + usize::from(ui.market.installing.is_some());
                let name = if !ui.market.failed.is_empty() {
                    format!("失败 ({})", ui.market.failed.len())
                } else if count > 0 {
                    format!("下载 ({count})")
                } else {
                    "下载管理".to_owned()
                };
                put(QUEUE, &name, rect(x, actions_y, action_w, button_height));
            }
            if scene.transfer {
                let h = p(32);
                let y = height - p(43);
                if !ui.market.syncing() && ui.market.installing.is_none() && ui.market.queued() > 0
                {
                    let label = if ui.market.queue.is_empty() {
                        "重试"
                    } else if ui.market.paused {
                        "继续"
                    } else {
                        "暂停"
                    };
                    put(PAUSE, label, rect(right - p(154), y, p(72), h));
                }
                if ui.market.installing.is_none() || ui.market.queued() > 0 {
                    put(STOP_DOWNLOAD, "取消", rect(right - p(72), y, p(72), h));
                }
            }
        } else {
            put(
                SYNC,
                "在线目录",
                rect(
                    actions_end - p(78) - action_w,
                    actions_y,
                    action_w,
                    button_height,
                ),
            );
        }
        let mut filtered = Vec::with_capacity(ui.rows.len());
        let mut running = 0;
        let mut disabled = 0;
        for (i, row) in ui.rows.iter().enumerate() {
            let active = scene.resources.contains_key(&row.app.id)
                || panes
                    .iter()
                    .any(|pane| pane.id == row.app.id && pane.alive());
            if Filter::Running.includes(row, active) {
                running += 1
            }
            if Filter::Disabled.includes(row, active) {
                disabled += 1
            }
            if ui.filter.includes(row, active) {
                filtered.push(i)
            }
        }
        scene.filter = ui.filter;
        scene.match_count = filtered.len();
        let fx = if wide { left + p(138) } else { left };
        let fy = if wide {
            actions_y
        } else {
            actions_y + button_height + p(10)
        };
        let mut next = fx + p(3);
        let mut filters = vec![(FILTER_ALL, "全部", ui.rows.len())];
        if online {
            filters.push((
                FILTER_INSTALLED,
                "已安装",
                ui.rows.iter().filter(|r| r.installed).count(),
            ));
            filters.push((
                FILTER_UPDATES,
                "可更新",
                ui.rows
                    .iter()
                    .filter(|r| Filter::Updates.includes(r, false))
                    .count(),
            ));
        }
        filters.extend([
            (FILTER_RUNNING, "运行中", running),
            (FILTER_DISABLED, "已停用", disabled),
        ]);
        let span =
            p(104 + (t.font_size - 14).max(0) * 6).min((right - fx - p(20)) / filters.len() as i32);
        for (cmd, title, total) in filters {
            put(
                cmd,
                &format!("{title} {total}"),
                rect(next, fy + p(3), span, button_height - p(6)),
            );
            next += span + p(2);
        }
        scene.filter_area = rect(fx, fy, next - fx + p(1), button_height);
        let start = fy + button_height + p(16);
        scene.list_top = start;
        let list_height = (height - start - p(48)).max(p(90));
        let min_step = p(103 + (t.font_size - 14).max(0) * 4);
        let n = (list_height / min_step).max(1) as usize;
        let step = (list_height / filtered.len().clamp(1, n) as i32).min(min_step + p(16));
        scene.visible_rows = n;
        ui.page = ui.page.min(filtered.len().saturating_sub(n));
        scene.page = ui.page;
        for (j, &i) in filtered.iter().skip(ui.page).take(n).enumerate() {
            let row = &ui.rows[i];
            let card = rect(left, start + j as i32 * step, usable, step - p(9));
            let y = (card.bottom + card.top - button_height) / 2;
            let mut x = card.right - p(14);
            let mut add = |id, label: &str, w: i32| {
                x -= p(w);
                put(ROW + i * 10 + id, label, rect(x, y, p(w), button_height));
                x -= p(7);
            };
            add(ROW_MENU, "更多操作", 36);
            if row.remote.is_some() && ui.market.pending(&row.app.id) {
                let label = if ui.market.is_failed(&row.app.id) {
                    "重新下载".into()
                } else if ui
                    .market
                    .installing
                    .as_ref()
                    .is_some_and(|o| o.app.id == row.app.id)
                {
                    "安装中".into()
                } else if ui
                    .market
                    .queue
                    .front()
                    .is_some_and(|o| o.app.id == row.app.id)
                {
                    if ui.market.paused {
                        "已暂停".into()
                    } else {
                        format!("下载 {}%", ui.market.percent)
                    }
                } else {
                    "等待中".into()
                };
                add(ADD, &label, 104);
            } else if row.remote.is_some() {
                add(ADD, if row.installed { "升级" } else { "安装" }, 64);
                if !dj_native::system_plugin(&row.app.id) {
                    let picked = ui.market.selected(&row.app.id);
                    add(PICK, if picked { "已选" } else { "选择" }, 64);
                }
            } else if row.available.is_some() {
                add(ADD, if row.installed { "升级" } else { "安装" }, 64);
            }
            if row.enabled {
                add(OPEN, "打开", 64);
            } else if row.installed && !dj_native::system_plugin(&row.app.id) {
                add(STATE, "启用", 64);
            }
            scene.cards.push((i, card, x));
        }
    }
    let mut bar = GetDlgItem(w, 27);
    if home && scene.match_count > scene.visible_rows {
        if bar.is_null() {
            bar = CreateWindowExW(
                0,
                wide("SCROLLBAR").as_ptr(),
                null(),
                WS_CHILD | SBS_VERT as u32,
                0,
                0,
                0,
                0,
                w,
                27 as _,
                GetModuleHandleW(null()),
                null(),
            );
        }
        if !bar.is_null() {
            SetWindowPos(
                bar,
                HWND_TOP,
                width - p(22),
                scene.list_top,
                p(16),
                (height - scene.list_top - p(48)).max(p(90)),
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let info = SCROLLINFO {
                cbSize: size_of::<SCROLLINFO>() as u32,
                fMask: SIF_PAGE | SIF_RANGE | SIF_POS,
                nMin: 0,
                nMax: scene.match_count as i32 - 1,
                nPage: scene.visible_rows as u32,
                nPos: scene.page as i32,
                nTrackPos: 0,
            };
            windows_sys::Win32::UI::Controls::SetScrollInfo(bar, SB_CTL, &info, 1);
        }
    } else if !bar.is_null() {
        ShowWindow(bar, SW_HIDE);
    }
    SCENE.with(|s| s.replace(scene));
    rail::layout(ui);
    for id in ui.controls.drain(..) {
        if !buttons.iter().any(|(n, _, _)| *n == id) {
            DestroyWindow(GetDlgItem(w, id as i32));
        }
    }
    for (id, title, r) in buttons {
        button(w, id, &title, r);
        ui.controls.push(id);
    }
    // A returning tab can be earlier in the list than the old selection.
    // Always hide the old child before giving the new one focus.
    let bounds = rect(rail, top, width - rail, height - top);
    let active = ui.space.current().filter(|_| ui.selected.is_none());
    for &i in &choices {
        if Some(i) != active {
            panes[i].show(false, bounds, false);
        }
    }
    if let Some(i) = active.filter(|&i| !panes[i].floating()) {
        panes[i].show(true, bounds, focus);
    }
    InvalidateRect(w, null(), 0);
}

// Modal management prompts keep native keyboard and focus traversal. Long
// diagnostics are selectable and scroll in a read-only edit, never clipped.
const ACCEPT: usize = 272;
const DISMISS: usize = 273;
const CONTENT: i32 = 274;
struct Prompt<'a> {
    title: &'a str,
    action: Option<&'a str>,
    result: Cell<Option<bool>>,
}
unsafe extern "system" fn dialog(w: HWND, m: u32, p: usize, l: isize) -> isize {
    if m == WM_NCCREATE {
        SetWindowLongPtrW(
            w,
            GWLP_USERDATA,
            (*(l as *const CREATESTRUCTW)).lpCreateParams as isize,
        );
    }
    let ptr = GetWindowLongPtrW(w, GWLP_USERDATA) as *const Prompt<'_>;
    if ptr.is_null() {
        return DefWindowProcW(w, m, p, l);
    }
    let state = &*ptr;
    let t = tokens();
    let u = |n| px(w, n);
    match m {
        WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
            SetDCBrushColor(p as HDC, color(t.background));
            SetBkColor(p as HDC, color(t.background));
            SetTextColor(p as HDC, color(t.text));
            return GetStockObject(DC_BRUSH) as isize;
        }
        WM_DRAWITEM => {
            draw(w, &*(l as *const DRAWITEMSTRUCT));
            return 1;
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(w, &mut ps);
            let pen = Ink { dc, w };
            let r = client(w);
            pen.fill(r, t.background);
            icon(
                dc,
                rect(u(22), u(21), u(22), u(22)),
                if state.action.is_some() {
                    "info"
                } else {
                    "alert"
                },
                if state.action.is_some() {
                    t.accent
                } else {
                    t.danger
                },
            );
            pen.text(
                state.title,
                rect(u(55), u(11), r.right - u(75), u(41)),
                t.text,
                18,
                true,
                false,
            );
            pen.fill(rect(0, r.bottom - u(65), r.right, 1), t.border);
            EndPaint(w, &ps);
        }
        WM_COMMAND if p & 65535 == ACCEPT || p & 65535 == DISMISS => {
            state
                .result
                .set(Some(state.action.is_some() && (p & 65535) == ACCEPT));
        }
        WM_CLOSE => state.result.set(Some(false)),
        WM_DPICHANGED => {
            let r = &*(l as *const RECT);
            SetWindowPos(
                w,
                null_mut(),
                r.left,
                r.top,
                r.right - r.left,
                r.bottom - r.top,
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            arrange_dialog(w, state.action);
        }
        WM_NCDESTROY => {
            SetWindowLongPtrW(w, GWLP_USERDATA, 0);
            return DefWindowProcW(w, m, p, l);
        }
        _ => return DefWindowProcW(w, m, p, l),
    }
    0
}
unsafe fn arrange_dialog(w: HWND, action: Option<&str>) {
    let ask = action.is_some();
    let r = client(w);
    let u = |n| px(w, n);
    let body = GetDlgItem(w, CONTENT);
    if !body.is_null() {
        let font = FONTS.with_borrow_mut(|cache| cache.get(u(tokens().font_size), false));
        SendMessageW(body, WM_SETFONT, font as usize, 1);
        position(body, rect(u(22), u(62), r.right - u(44), r.bottom - u(142)));
    }
    let y = r.bottom - u(50);
    let width = if action.is_some_and(|s| s.chars().count() > 3) {
        132
    } else {
        93
    };
    if let Some(label) = action {
        button(
            w,
            ACCEPT,
            label,
            rect(r.right - u(22 + width), y, u(width), u(36)),
        );
    }
    button(
        w,
        DISMISS,
        if ask { "取消" } else { "关闭" },
        rect(
            r.right - u(if ask { 125 + width } else { 115 }),
            y,
            u(93),
            u(36),
        ),
    );
}
pub(super) unsafe fn prompt(owner: HWND, title: &str, message: &str, ask: bool) -> bool {
    prompt_action(owner, title, message, ask.then_some("确认"))
}
pub(super) unsafe fn prompt_action(
    owner: HWND,
    title: &str,
    message: &str,
    action: Option<&str>,
) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetActiveWindow};
    let ask = action.is_some();
    let state = Prompt {
        title,
        action,
        result: Cell::new(None),
    };
    let name = wide("Doujiao2.Prompt");
    let instance = GetModuleHandleW(null());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(dialog),
        hInstance: instance,
        lpszClassName: name.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    });
    let mut r = RECT::default();
    GetWindowRect(owner, &mut r);
    let width = px(owner, 496);
    let height = px(
        owner,
        if message.chars().count() > 135 {
            375
        } else {
            273
        },
    );
    let w = CreateWindowExW(
        WS_EX_DLGMODALFRAME,
        name.as_ptr(),
        wide("豆角").as_ptr(),
        WS_POPUP | WS_CAPTION | WS_SYSMENU | WS_CLIPCHILDREN,
        (r.left + r.right - width) / 2,
        (r.top + r.bottom - height) / 2,
        width,
        height,
        owner,
        null_mut(),
        instance,
        (&state as *const Prompt<'_>).cast(),
    );
    if w.is_null() {
        super::alert(message);
        return false;
    }
    decorate(w);
    let body = CreateWindowExW(
        0,
        wide("EDIT").as_ptr(),
        wide(&message.replace("\r\n", "\n").replace('\n', "\r\n")).as_ptr(),
        WS_CHILD
            | WS_VISIBLE
            | WS_TABSTOP
            | WS_VSCROLL
            | ES_MULTILINE as u32
            | ES_READONLY as u32
            | ES_AUTOVSCROLL as u32,
        0,
        0,
        1,
        1,
        w,
        CONTENT as HMENU,
        instance,
        null(),
    );
    if body.is_null() {
        DestroyWindow(w);
        super::alert(message);
        return false;
    }
    arrange_dialog(w, action);
    let old = GetFocus();
    EnableWindow(owner, 0);
    ShowWindow(w, SW_SHOW);
    SetFocus(GetDlgItem(w, DISMISS as i32));
    let mut msg = MSG::default();
    while state.result.get().is_none() && IsWindow(w) != 0 {
        let status = GetMessageW(&mut msg, null_mut(), 0, 0);
        if status <= 0 {
            if status == 0 {
                PostQuitMessage(msg.wParam as i32);
            }
            break;
        }
        if msg.message == WM_KEYDOWN && GetAncestor(msg.hwnd, GA_ROOT) == w {
            if msg.wParam == 27 {
                break;
            }
            if msg.wParam == 13 {
                state
                    .result
                    .set(Some(ask && GetFocus() == GetDlgItem(w, ACCEPT as i32)));
                break;
            }
            if msg.wParam == 9 || msg.wParam == 37 || msg.wParam == 39 {
                let id = if ask && GetFocus() != GetDlgItem(w, ACCEPT as i32) {
                    ACCEPT
                } else {
                    DISMISS
                };
                SetFocus(GetDlgItem(w, id as i32));
                continue;
            }
        }
        TranslateMessage(&msg);
        DispatchMessageW(&msg);
    }
    EnableWindow(owner, 1);
    DestroyWindow(w);
    SetActiveWindow(owner);
    if !old.is_null() && IsWindow(old) != 0 {
        SetFocus(old);
    }
    state.result.get().unwrap_or(false)
}

pub(super) fn track_index(command: usize) -> Option<usize> {
    SCENE.with_borrow(|s| {
        if s.visible_rows == 0 {
            return None;
        }
        let max = s.match_count.saturating_sub(s.visible_rows);
        let pos = match command & 0xffff {
            0 => s.page.saturating_sub(1),
            1 => s.page + 1,
            2 => s.page.saturating_sub(s.visible_rows),
            3 => s.page + s.visible_rows,
            4 | 5 => (command >> 16) & 0xffff,
            6 => 0,
            7 => max,
            _ => return None,
        };
        Some(pos.min(max))
    })
}
pub(super) unsafe fn wheel(w: HWND, msg: u32, p: usize, l: isize) -> bool {
    if msg != WM_MOUSEWHEEL {
        return false;
    }
    let mut pt = POINT {
        x: l as i16 as i32,
        y: (l >> 16) as i16 as i32,
    };
    ScreenToClient(w, &mut pt);
    if SCENE.with_borrow(|s| s.visible_rows > 0 && pt.x >= s.rail && pt.y >= s.top) {
        enqueue(
            w,
            ACT,
            if (p >> 16) as i16 > 0 {
                SCROLL_UP
            } else {
                SCROLL_DOWN
            },
            0,
        );
        true
    } else {
        false
    }
}
