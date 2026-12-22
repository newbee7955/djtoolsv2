//! Native plugin navigation. Search only reads the manifest snapshot.
//! Release all mutable borrows before calls that can dispatch window messages.
use super::*;
use paint::{client, px};
use windows_sys::Win32::UI::{
    Controls::WM_MOUSELEAVE,
    Input::KeyboardAndMouse::{
        ReleaseCapture, SetCapture, TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT,
    },
};
#[path = "rail/draw.rs"]
mod draw;
pub(super) use draw::{popup, popup_with_danger};
#[path = "rail/model.rs"]
mod model;
#[path = "rail/view.rs"]
mod view;
use model::*;
use view::*;
const EDIT_ID: i32 = 101;
const SCROLL: usize = 1;
const HINT: usize = 2;
const PULSE: usize = 3;
#[derive(Default)]
struct State {
    main: HWND,
    path: PathBuf,
    prefs: Preferences,
    items: Vec<Item>,
    bar: View,
    panel: View,
    tip: HWND,
    hint: String,
    restore: HWND,
    pulse: u8,
}
impl State {
    fn view(&self, w: HWND) -> &View {
        if w == self.panel.hwnd {
            &self.panel
        } else {
            &self.bar
        }
    }
    fn view_mut(&mut self, w: HWND) -> &mut View {
        if w == self.panel.hwnd {
            &mut self.panel
        } else {
            &mut self.bar
        }
    }
    fn save(&self) {
        if let Err(e) = self.prefs.write(&self.path) {
            eprintln!("无法保存侧栏配置 {e}")
        }
    }
    fn rebuild(&mut self, w: HWND) {
        let v = if w == self.panel.hwnd {
            &mut self.panel
        } else {
            &mut self.bar
        };
        v.build(
            &self.items,
            &self.prefs,
            client(w),
            unsafe { GetDpiForWindow(w) } as i32,
        );
    }
}
thread_local! {static UI:std::cell::RefCell<State>=std::cell::RefCell::new(State::default());}
fn read<T>(f: impl FnOnce(&State) -> T) -> T {
    UI.with_borrow(f)
}
fn change<T>(f: impl FnOnce(&mut State) -> T) -> T {
    UI.with_borrow_mut(f)
}

pub(super) unsafe fn init(w: HWND, root: &Path) -> Result<()> {
    let class = wide("Doujiao2.Rail");
    let instance = GetModuleHandleW(null());
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc),
        hInstance: instance,
        lpszClassName: class.as_ptr(),
        hCursor: LoadCursorW(null_mut(), IDC_ARROW),
        ..Default::default()
    });
    let create = |ex, style, id, title: &str| {
        CreateWindowExW(
            ex,
            class.as_ptr(),
            wide(title).as_ptr(),
            style,
            0,
            0,
            0,
            0,
            w,
            id as HMENU,
            instance,
            null(),
        )
    };
    let bar = create(
        0,
        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_CLIPCHILDREN,
        LIST,
        "插件导航",
    );
    let panel = create(
        WS_EX_TOOLWINDOW | WS_EX_DLGMODALFRAME,
        WS_POPUP | WS_CLIPCHILDREN,
        0,
        "快捷启动",
    );
    let tip = create(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
        WS_POPUP,
        0,
        "导航提示",
    );
    ensure!(
        !bar.is_null() && !panel.is_null() && !tip.is_null(),
        "无法创建插件导航"
    );
    let path = root.join("rail.json");
    change(|s| {
        *s = State {
            main: w,
            prefs: Preferences::read(&path),
            path,
            tip,
            bar: View {
                hwnd: bar,
                ..Default::default()
            },
            panel: View {
                hwnd: panel,
                popup: true,
                ..Default::default()
            },
            ..Default::default()
        }
    });
    for parent in [bar, panel] {
        let edit = CreateWindowExW(
            0,
            wide("EDIT").as_ptr(),
            null(),
            WS_CHILD | WS_TABSTOP | ES_AUTOHSCROLL as u32,
            0,
            0,
            0,
            0,
            parent,
            EDIT_ID as HMENU,
            instance,
            null(),
        );
        ensure!(
            !edit.is_null() && SetWindowSubclass(edit, Some(edit_proc), 1, 0) != 0,
            "无法创建导航搜索框"
        );
        change(|s| s.view_mut(parent).edit = edit);
    }
    Ok(())
}
pub(super) fn width(w: HWND) -> i32 {
    px(
        w,
        read(|s| {
            if s.prefs.collapsed {
                56
            } else {
                s.prefs.width.max(168)
            }
        }),
    )
}
unsafe fn position(w: HWND) {
    change(|s| s.rebuild(w));
    let (edit, compact, left, center, right) = read(|s| {
        let v = s.view(w);
        (
            v.edit,
            v.compact,
            v.u(42),
            v.u(if v.popup { 30 } else { 67 }),
            v.width - v.u(16),
        )
    });
    if compact {
        ShowWindow(edit, SW_HIDE);
    } else {
        let h = px(w, paint::tokens().font_size + 9);
        SendMessageW(
            edit,
            WM_SETFONT,
            draw::font(px(w, paint::tokens().font_size), false) as usize,
            0,
        );
        SetWindowPos(
            edit,
            null_mut(),
            left,
            center - h / 2,
            (right - left).max(1),
            h,
            SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
        InvalidateRect(edit, null(), 0);
    }
    InvalidateRect(w, null(), 0);
}
unsafe fn position_popup(main: HWND, panel: HWND) {
    let r = client(main);
    let mut pt = POINT { x: 0, y: 0 };
    ClientToScreen(main, &mut pt);
    let width = px(main, 540).min(r.right);
    let height = px(main, 450).min(r.bottom);
    SetWindowPos(
        panel,
        null_mut(),
        pt.x + (r.right - width) / 2,
        pt.y + (r.bottom - height) / 4,
        width,
        height,
        SWP_NOACTIVATE | SWP_NOZORDER,
    );
    position(panel)
}
pub(super) unsafe fn layout(ui: &Manager) {
    let items = snapshot(ui);
    let loading = items.iter().any(|i| i.status == Status::Loading);
    let (bar, panel, was_loading) = change(|s| {
        let was_loading = s.items.iter().any(|i| i.status == Status::Loading);
        if s.items
            .iter()
            .map(|i| (&i.id, &i.command))
            .ne(items.iter().map(|i| (&i.id, &i.command)))
        {
            for v in [&mut s.bar, &mut s.panel] {
                v.press = Hit::None;
                v.hover = Hit::None;
                v.cursor = None;
                v.dragging = false;
            }
        }
        s.items = items;
        s.prefs.ensure_order(&s.items);
        (s.bar.hwnd, s.panel.hwnd, was_loading)
    });
    if bar.is_null() {
        return;
    }
    if loading != was_loading {
        if loading {
            SetTimer(bar, PULSE, 165, None);
        } else {
            KillTimer(bar, PULSE);
        }
    }
    SetWindowPos(
        bar,
        null_mut(),
        0,
        0,
        width(ui.w),
        client(ui.w).bottom,
        SWP_NOZORDER | SWP_NOACTIVATE,
    );
    position(bar);
    if IsWindowVisible(panel) != 0 {
        position_popup(ui.w, panel)
    }
}
pub(super) unsafe fn toggle(w: HWND) {
    let (bar, edit, tip) = change(|s| {
        s.prefs.collapsed = !s.prefs.collapsed;
        s.save();
        (s.bar.hwnd, s.bar.edit, s.tip)
    });
    ShowWindow(tip, SW_HIDE);
    if GetFocus() == edit {
        SetFocus(bar);
    }
    SetWindowTextW(edit, wide("").as_ptr());
    PostMessageW(w, LAYOUT, 0, w as isize);
}
pub(super) unsafe fn palette(w: HWND) {
    let (panel, edit, tip) = read(|s| (s.panel.hwnd, s.panel.edit, s.tip));
    if IsWindowVisible(panel) != 0 {
        dismiss(true);
        return;
    }
    let focus = GetFocus();
    change(|s| {
        s.restore = focus;
        s.panel.cursor = None;
        s.panel.scroll = 0;
        s.panel.hover = Hit::None;
    });
    ShowWindow(tip, SW_HIDE);
    SetWindowTextW(edit, wide("").as_ptr());
    paint::decorate(panel);
    position_popup(w, panel);
    ShowWindow(panel, SW_SHOW);
    SetForegroundWindow(panel);
    SetFocus(edit);
}
unsafe fn dismiss(restore: bool) {
    let (panel, main, target) = read(|s| (s.panel.hwnd, s.main, s.restore));
    ShowWindow(panel, SW_HIDE);
    if restore {
        SetForegroundWindow(main);
        if target == main || IsChild(main, target) != 0 {
            SetFocus(target);
        }
    }
}
pub(super) fn recent(id: &str) {
    change(|s| {
        if !s.path.as_os_str().is_empty() {
            s.prefs.remember(id);
            s.save();
        }
    })
}
unsafe fn activate(w: HWND, i: usize) {
    let (main, popup, edit, target) = read(|s| {
        (
            s.main,
            s.view(w).popup,
            s.view(w).edit,
            s.items
                .get(i)
                .filter(|x| x.enabled())
                .map(|x| x.command.clone()),
        )
    });
    let Some(target) = target else { return };
    if popup {
        dismiss(false)
    } else {
        SetWindowTextW(edit, wide("").as_ptr());
    }
    match target {
        Target::Home => enqueue(main, ACT, HOME, 0),
        Target::Open(i) => enqueue(main, ACT, ROW + i * 10 + OPEN, 0),
        Target::Install(i) => {
            enqueue(main, ACT, HOME, 0);
            enqueue(main, ACT, ROW + i * 10 + ADD, 0);
        }
        Target::Action(i, j) => enqueue(main, QUICK, i, j as isize),
    }
}
unsafe fn key(w: HWND, k: usize, editing: bool) -> bool {
    let (popup, edit, compact) = read(|s| {
        let v = s.view(w);
        (v.popup, v.edit, v.compact)
    });
    match k {
        38 | 40 | 35 | 36 if !editing || k == 38 || k == 40 => {
            change(|s| {
                let v = if popup { &mut s.panel } else { &mut s.bar };
                v.navigate(&s.items, k)
            });
            InvalidateRect(w, null(), 0);
        }
        13 | 32 if !editing || k == 13 => {
            if let Some(i) = read(|s| s.view(w).cursor) {
                activate(w, i)
            }
        }
        27 if popup => dismiss(true),
        27 => {
            SetWindowTextW(edit, wide("").as_ptr());
            SetFocus(w);
        }
        9 => {
            SetFocus(if editing || compact { w } else { edit });
        }
        93 if !popup => {
            if let Some(i) = read(|s| s.bar.cursor) {
                menu(
                    w,
                    Hit::Entry(i),
                    12,
                    read(|s| {
                        s.bar
                            .lines
                            .iter()
                            .find(|l| l.entry == Some(i))
                            .map_or(0, |l| l.y + l.h)
                    }),
                )
            }
        }
        _ => return false,
    }
    true
}
unsafe extern "system" fn edit_proc(
    e: HWND,
    m: u32,
    p: usize,
    l: isize,
    _: usize,
    _: usize,
) -> isize {
    let w = GetParent(e);
    if m == WM_KEYDOWN && key(w, p, true) || m == WM_CHAR && matches!(p, 9 | 13 | 27) {
        return 0;
    }
    if matches!(m, WM_SETFOCUS | WM_KILLFOCUS) {
        InvalidateRect(w, null(), 0);
    }
    let result = DefSubclassProc(e, m, p, l);
    if matches!(m, WM_PAINT | WM_PRINTCLIENT) && GetWindowTextLengthW(e) == 0 && GetFocus() != e {
        let dc = if m == WM_PAINT { GetDC(e) } else { p as HDC };
        if !dc.is_null() {
            let save = SaveDC(dc);
            draw::placeholder(e, dc, read(|s| w == s.panel.hwnd));
            RestoreDC(dc, save);
            if m == WM_PAINT {
                ReleaseDC(e, dc);
            }
        }
    }
    result
}

unsafe fn menu(w: HWND, hit: Hit, x: i32, y: i32) {
    let item = read(|s| {
        if let Hit::Entry(i) = hit {
            if let Some(a) = s.items.get(i).filter(|a| a.movable()) {
                return Some((a.id.clone(), s.prefs.pinned.contains(&a.id)));
            }
        }
        None
    });
    let mut rows = vec![];
    if let Some((_, pinned)) = &item {
        rows.push((
            1,
            if *pinned {
                "取消置顶"
            } else {
                "置顶到常用"
            }
            .into(),
        ));
        rows.push((0, String::new()));
    }
    rows.push((2, "恢复默认排序".into()));
    rows.push((3, "折叠 / 展开\tCtrl+Shift+L".into()));
    let mut pt = POINT { x, y };
    ClientToScreen(w, &mut pt);
    KillTimer(w, HINT);
    ShowWindow(read(|s| s.tip), SW_HIDE);
    let cmd = popup(w, &rows, pt);
    if cmd == 3 {
        toggle(read(|s| s.main));
        return;
    }
    if cmd == 0 {
        return;
    }
    change(|s| {
        if cmd == 1 {
            if let Some((id, pinned)) = item {
                s.prefs.place(&id, !pinned, None)
            }
        } else if cmd == 2 {
            s.prefs.pinned.clear();
            s.prefs.order.clear();
            s.prefs.ensure_order(&s.items);
        }
        s.bar.scroll = 0;
        s.save();
        s.rebuild(w);
    });
    InvalidateRect(w, null(), 0);
}
unsafe fn show_hint(w: HWND) {
    let (tip, hint, y, width) = read(|s| {
        let v = &s.bar;
        let hint = match v.hover {
            Hit::Toggle => if v.compact {
                "展开侧栏 · Ctrl+Shift+L"
            } else {
                "折叠侧栏 · Ctrl+Shift+L"
            }
            .into(),
            Hit::Search if v.compact => "快捷启动 · Ctrl+K".into(),
            Hit::Entry(i) => s
                .items
                .get(i)
                .map(|a| {
                    let suffix = match a.status {
                        Status::Disabled => " · 未安装或已停用",
                        Status::Failed => " · 加载失败",
                        Status::Detached => " · 独立窗口",
                        Status::Open => " · 已打开",
                        Status::Loading => " · 加载中",
                        _ => "",
                    };
                    format!("{}{suffix}", a.title)
                })
                .unwrap_or_default(),
            _ => String::new(),
        };
        (s.tip, hint, v.mouse.1, v.width)
    });
    if hint.is_empty() || GetForegroundWindow() != read(|s| s.main) {
        return;
    }
    let mut pt = POINT {
        x: width + px(w, 4),
        y: y - px(w, 16),
    };
    ClientToScreen(w, &mut pt);
    let length = draw::measure(w, &hint).min(px(w, 440)) + px(w, 24);
    change(|s| s.hint = hint);
    SetWindowPos(
        tip,
        HWND_TOP,
        pt.x,
        pt.y,
        length,
        px(w, 34),
        SWP_SHOWWINDOW | SWP_NOACTIVATE,
    );
    InvalidateRect(tip, null(), 0);
}
unsafe fn mouse_move(w: HWND, x: i32, y: i32) {
    let mut tracking = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: w,
        ..Default::default()
    };
    TrackMouseEvent(&mut tracking);
    let (main, tip, dirty, resize, dragging, edge, popup, cursor) = change(|s| {
        let v = s.view_mut(w);
        v.mouse = (x, y);
        let old = v.hover;
        v.hover = v.hit(x, y);
        let resize = v.press == Hit::Resize;
        let (sx, sy) = v.start;
        if v.can_drag() && (x.abs_diff(sx).max(y.abs_diff(sy)) >= v.u(5) as u32) {
            v.dragging = true
        }
        let drag = v.dragging;
        let edge = drag && (y <= v.top + v.u(18) || y >= v.bottom - v.u(18));
        let hover = v.hover;
        let popup = v.popup;
        let cursor = match hover {
            _ if resize || hover == Hit::Resize => IDC_SIZEWE,
            Hit::Entry(i) if s.items.get(i).is_some_and(Item::enabled) => IDC_HAND,
            Hit::Toggle | Hit::Search => IDC_HAND,
            _ => IDC_ARROW,
        };
        (
            s.main,
            s.tip,
            old != hover || drag,
            resize,
            drag,
            edge,
            popup,
            cursor,
        )
    });
    SetCursor(LoadCursorW(null_mut(), cursor));
    if resize {
        let logical = (x * 96 / GetDpiForWindow(w).max(1) as i32).clamp(168, 360);
        if change(|s| {
            if s.prefs.width == logical && !s.prefs.collapsed {
                return false;
            }
            s.prefs.collapsed = false;
            s.prefs.width = logical;
            true
        }) {
            PostMessageW(main, LAYOUT, 0, main as isize);
        }
    }
    if dirty {
        InvalidateRect(w, null(), 0);
        ShowWindow(tip, SW_HIDE);
        KillTimer(w, HINT);
        if !popup && !dragging && !resize {
            SetTimer(w, HINT, 520, None);
        }
    }
    if edge {
        SetTimer(w, SCROLL, 45, None);
    } else {
        KillTimer(w, SCROLL);
    }
}
unsafe fn release(w: HWND, x: i32, y: i32) {
    let (main, hit, edit, compact) = change(|s| {
        let v = s.view_mut(w);
        v.mouse = (x, y);
        let press = std::mem::take(&mut v.press);
        let drag = v.dragging;
        let dest = v.drop_slot();
        v.dragging = false;
        let travel = x.abs_diff(v.start.0).max(y.abs_diff(v.start.1));
        let hit = if !drag && travel < v.u(5) as u32 && v.hit(x, y) == press {
            press
        } else {
            Hit::None
        };
        let (edit, compact) = (v.edit, v.compact);
        if press == Hit::Resize {
            s.save()
        }
        if let (Hit::Entry(i), Some((pinned, before, _))) = (press, dest) {
            let id = &s.items[i].id;
            s.prefs
                .place(id, pinned, before.map(|j| s.items[j].id.as_str()));
            s.save();
            s.rebuild(w);
        }
        (s.main, hit, edit, compact)
    });
    KillTimer(w, SCROLL);
    ReleaseCapture();
    InvalidateRect(w, null(), 0);
    match hit {
        Hit::Entry(i) => activate(w, i),
        Hit::Toggle => toggle(main),
        Hit::Search if compact => palette(main),
        Hit::Search => {
            SetFocus(edit);
        }
        _ => {}
    }
}
unsafe extern "system" fn proc(w: HWND, m: u32, p: usize, l: isize) -> isize {
    let x = l as i16 as i32;
    let y = (l >> 16) as i16 as i32;
    match m {
        WM_ERASEBKGND => return 1,
        WM_PAINT => draw::paint_window(w),
        WM_PRINTCLIENT if p != 0 => draw::print_client(w, p as HDC),
        WM_CTLCOLOREDIT => return draw::edit_color(p as HDC),
        WM_COMMAND if p & 65535 == EDIT_ID as usize && p >> 16 == EN_CHANGE as usize => {
            let mut buf = [0u16; 512];
            let len = GetWindowTextW(l as HWND, buf.as_mut_ptr(), buf.len() as i32);
            let query = String::from_utf16_lossy(&buf[..len as usize])
                .trim()
                .to_lowercase();
            change(|s| {
                let v = s.view_mut(w);
                v.query = query;
                v.cursor = None;
                v.scroll = 0;
                v.hover = Hit::None;
                s.rebuild(w)
            });
            InvalidateRect(w, null(), 0);
        }
        WM_ACTIVATE if p & 65535 == 0 && read(|s| w == s.panel.hwnd) && IsWindowVisible(w) != 0 => {
            dismiss(false)
        }
        WM_CLOSE if read(|s| w == s.panel.hwnd) => dismiss(true),
        WM_KEYDOWN if key(w, p, false) => {}
        WM_SETFOCUS | WM_KILLFOCUS => {
            InvalidateRect(w, null(), 0);
        }
        WM_MOUSEMOVE => mouse_move(w, x, y),
        WM_MOUSELEAVE => {
            let tip = change(|s| {
                s.view_mut(w).hover = Hit::None;
                s.tip
            });
            KillTimer(w, HINT);
            ShowWindow(tip, SW_HIDE);
            InvalidateRect(w, null(), 0);
        }
        WM_LBUTTONDOWN => {
            let tip = change(|s| {
                let v = s.view_mut(w);
                v.press = v.hit(x, y);
                v.start = (x, y);
                v.mouse = (x, y);
                if let Hit::Entry(i) = v.press {
                    v.cursor = Some(i)
                }
                s.tip
            });
            KillTimer(w, HINT);
            ShowWindow(tip, SW_HIDE);
            SetFocus(w);
            SetCapture(w);
            InvalidateRect(w, null(), 0);
        }
        WM_CAPTURECHANGED | WM_CANCELMODE => {
            change(|s| {
                let v = s.view_mut(w);
                v.press = Hit::None;
                v.dragging = false;
            });
            KillTimer(w, SCROLL);
            InvalidateRect(w, null(), 0);
        }
        WM_LBUTTONUP => release(w, x, y),
        WM_RBUTTONUP if read(|s| w == s.bar.hwnd) => menu(w, read(|s| s.bar.hit(x, y)), x, y),
        WM_MOUSEWHEEL => {
            let delta = -((p >> 16) as i16 as i32) * px(w, paint::tokens().row_height) * 2 / 120;
            if change(|s| {
                let v = s.view_mut(w);
                v.hover = Hit::None;
                v.move_scroll(delta)
            }) {
                ShowWindow(read(|s| s.tip), SW_HIDE);
                InvalidateRect(w, null(), 0);
            }
        }
        WM_TIMER if p == PULSE => {
            let panel = change(|s| {
                s.pulse = (s.pulse + 1) % 3;
                s.panel.hwnd
            });
            for target in [w, panel] {
                if IsWindowVisible(target) != 0 {
                    InvalidateRect(target, null(), 0);
                }
            }
        }
        WM_TIMER if p == HINT => {
            KillTimer(w, HINT);
            show_hint(w);
        }
        WM_TIMER if p == SCROLL => {
            if change(|s| {
                let v = s.view_mut(w);
                v.dragging
                    && v.move_scroll(v.u(if v.mouse.1 <= v.top + v.u(18) {
                        -10
                    } else {
                        10
                    }))
            }) {
                InvalidateRect(w, null(), 0);
            } else {
                KillTimer(w, SCROLL);
            }
        }
        _ => return DefWindowProcW(w, m, p, l),
    }
    0
}
