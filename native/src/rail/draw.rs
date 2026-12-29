use super::*;
use std::cell::RefCell;
#[derive(Default)]
struct Fonts(Vec<(i32, bool, HFONT)>);
impl Drop for Fonts {
    fn drop(&mut self) {
        for (_, _, f) in self.0.drain(..) {
            unsafe {
                DeleteObject(f);
            }
        }
    }
}
thread_local! {static FONTS: RefCell<Fonts>=RefCell::new(Fonts::default());}
pub(super) unsafe fn font(size: i32, bold: bool) -> HFONT {
    FONTS.with_borrow_mut(|cache| {
        if let Some(row) = cache.0.iter().find(|(n, b, _)| *n == size && *b == bold) {
            return row.2;
        }
        let f = CreateFontW(
            -size,
            0,
            0,
            0,
            if bold { 600 } else { 400 },
            0,
            0,
            0,
            DEFAULT_CHARSET.into(),
            0,
            0,
            CLEARTYPE_QUALITY.into(),
            0,
            wide(dj_visual::FONT).as_ptr(),
        );
        cache.0.push((size, bold, f));
        f
    })
}
fn rgb(n: u32) -> u32 {
    n.swap_bytes() >> 8
}
pub(super) unsafe fn edit_color(dc: HDC) -> isize {
    let t = paint::tokens();
    SetTextColor(dc, rgb(t.text));
    SetBkColor(dc, rgb(t.panel));
    SetDCBrushColor(dc, rgb(t.panel));
    GetStockObject(DC_BRUSH) as isize
}
pub(super) unsafe fn measure(w: HWND, text: &str) -> i32 {
    let dc = GetDC(w);
    let old = SelectObject(dc, font(px(w, paint::tokens().font_size), false));
    let mut s = SIZE::default();
    let text = wide(text);
    GetTextExtentPoint32W(dc, text.as_ptr(), text.len() as i32 - 1, &mut s);
    SelectObject(dc, old);
    ReleaseDC(w, dc);
    s.cx
}
fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}
unsafe fn fill(dc: HDC, r: RECT, c: u32, rad: i32) {
    if r.left >= r.right || r.top >= r.bottom {
        return;
    }
    let b = GetStockObject(DC_BRUSH);
    SetDCBrushColor(dc, rgb(c));
    if rad <= 0 {
        FillRect(dc, &r, b);
    } else {
        let old = SelectObject(dc, b);
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(
            dc,
            r.left,
            r.top,
            r.right + 1,
            r.bottom + 1,
            rad * 2,
            rad * 2,
        );
        SelectObject(dc, old);
        SelectObject(dc, pen);
    }
}
unsafe fn text(dc: HDC, s: &str, r: RECT, c: u32, size: i32, bold: bool) {
    text_aligned(
        dc,
        s,
        r,
        c,
        size,
        bold,
        DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS,
    );
}
unsafe fn text_aligned(dc: HDC, s: &str, mut r: RECT, c: u32, size: i32, bold: bool, flags: u32) {
    let old = SelectObject(dc, font(size, bold));
    SetBkMode(dc, TRANSPARENT as i32);
    SetTextColor(dc, rgb(c));
    DrawTextW(dc, wide(s).as_ptr(), -1, &mut r, flags);
    SelectObject(dc, old);
}
unsafe fn render(dc: HDC, w: HWND, s: &State, area: RECT) {
    let t = paint::tokens();
    if w == s.tip {
        fill(dc, area, t.border, 0);
        fill(dc, rect(1, 1, area.right - 1, area.bottom - 1), t.panel, 0);
        text(
            dc,
            &s.hint,
            rect(px(w, 12), 0, area.right - px(w, 8), area.bottom),
            t.text,
            px(w, t.font_size),
            false,
        );
        return;
    }
    let v = s.view(w);
    let u = |n| v.u(n);
    let width = v.width;
    let h = v.height;
    let fg = GetFocus();
    let focused = fg == w || fg == v.edit;
    let base = if v.popup { t.background } else { t.sidebar };
    let small = u(t.font_size - 2);
    let regular = u(t.font_size);
    let radius = u(t.radius);
    fill(dc, area, base, 0);
    let icon = |name: &str, x: i32, y: i32, size: i32, c: u32| {
        paint::icon(
            dc,
            rect(
                x - size / 2,
                y - size / 2,
                x - size / 2 + size,
                y - size / 2 + size,
            ),
            name,
            c,
        )
    };
    if !v.popup {
        if !v.compact {
            text(
                dc,
                "豆角",
                rect(u(18), u(2), width - u(48), u(46)),
                t.text,
                u(t.font_size + 3),
                true,
            );
        }
        let cx = if v.compact { width / 2 } else { width - u(26) };
        if v.hover == Hit::Toggle {
            fill(
                dc,
                rect(cx - u(16), u(8), cx + u(16), u(40)),
                if v.press == Hit::Toggle {
                    t.pressed
                } else {
                    t.hover
                },
                radius,
            );
        }
        icon(
            if v.compact { "expand" } else { "collapse" },
            cx,
            u(24),
            u(20),
            t.muted,
        );
    }
    let cy = u(if v.popup { 30 } else { 67 });
    let gap = u(t.gap).min(u(10));
    let edge = if fg == v.edit { t.focus } else { t.border };
    fill(
        dc,
        rect(gap, cy - u(18), width - gap, cy + u(18)),
        edge,
        radius,
    );
    let b = if fg == v.edit { u(2) } else { 1 };
    fill(
        dc,
        rect(gap + b, cy - u(18) + b, width - gap - b, cy + u(18) - b),
        if v.compact && v.hover == Hit::Search {
            t.hover
        } else {
            t.panel
        },
        (radius - b).max(0),
    );
    icon("search", u(26), cy, u(18), t.muted);
    if v.popup {
        text(
            dc,
            "↑ ↓  选择      Enter  打开      Esc  取消",
            rect(u(18), v.bottom, width - u(10), h),
            t.muted,
            small,
            false,
        );
    }
    fill(
        dc,
        rect(gap, v.bottom, width - gap, v.bottom + 1),
        t.border,
        0,
    );
    for line in &v.lines {
        let y = line.y;
        let end = y + line.h;
        let cy = y + line.h / 2;
        if !line.fixed && (end <= v.top || y >= v.bottom) {
            continue;
        }
        let saved = SaveDC(dc);
        if !line.fixed {
            IntersectClipRect(dc, 0, v.top, width, v.bottom);
        }
        if let Some(i) = line.entry {
            let item = &s.items[i];
            let hot = v.hover == Hit::Entry(i);
            let down = v.press == Hit::Entry(i);
            let focus = focused && v.cursor == Some(i);
            let active = if v.popup { focus } else { item.active };
            let bg = if down && item.enabled() {
                t.pressed
            } else if active {
                t.selected
            } else if hot && item.enabled() {
                t.hover
            } else {
                base
            };
            let ink = if !item.enabled() {
                t.disabled
            } else if active && !down {
                t.on_selected
            } else {
                t.text
            };
            let r = rect(gap, y + u(2), width - gap, end - u(2));
            if focus {
                fill(dc, r, t.focus, radius);
                let d = u(2);
                fill(
                    dc,
                    rect(r.left + d, r.top + d, r.right - d, r.bottom - d),
                    bg,
                    (radius - d).max(0),
                );
            } else if bg != base {
                fill(dc, r, bg, radius);
            }
            if active && !v.popup {
                fill(dc, rect(u(2), cy - u(9), u(5), cy + u(9)), t.accent, u(2));
            }
            icon(
                &item.icon,
                u(28),
                cy,
                u(20),
                if active || !item.enabled() {
                    ink
                } else {
                    t.muted
                },
            );
            let show_update = !v.popup && item.id == dj_native::SETTINGS && v.host_update;
            let update_badge = if show_update {
                v.update_badge_rect(y, line.h, !matches!(item.status, Status::Closed))
            } else {
                None
            };
            if !v.compact {
                let title_right =
                    update_badge.map_or(width - u(38), |b| (b.left - u(6)).max(u(48)));
                text(
                    dc,
                    &item.title,
                    rect(u(48), y, title_right, end),
                    ink,
                    regular,
                    active,
                );
            }
            let (x, mid) = if v.compact {
                (width - u(11), cy - u(10))
            } else {
                (width - u(24), cy)
            };
            match item.status {
                Status::Detached => {
                    icon("external", x, mid, u(if v.compact { 12 } else { 16 }), ink)
                }
                Status::Loading => {
                    for n in 0..3 {
                        let cx = x + (n - 1) * u(5);
                        let d = if n == s.pulse as i32 { u(2) } else { u(1) };
                        fill(dc, rect(cx - d, mid - d, cx + d, mid + d), t.accent, d);
                    }
                }
                Status::Failed => text(
                    dc,
                    "!",
                    rect(x - u(3), mid - u(10), x + u(8), mid + u(10)),
                    t.danger,
                    regular,
                    true,
                ),
                Status::Open => fill(
                    dc,
                    rect(x - u(3), mid - u(3), x + u(3), mid + u(3)),
                    t.accent,
                    u(3),
                ),
                Status::Disabled => fill(
                    dc,
                    rect(x - u(4), mid - u(1), x + u(4), mid + u(1)),
                    t.disabled,
                    0,
                ),
                _ => {}
            }
            if show_update {
                if let Some(b) = update_badge {
                    let pill_r = (b.bottom - b.top) / 2;
                    fill(dc, b, t.accent, pill_r);
                    fill(
                        dc,
                        rect(b.left + 1, b.top + 1, b.right - 1, b.bottom - 1),
                        t.selected,
                        (pill_r - 1).max(0),
                    );
                    text_aligned(
                        dc,
                        "更新",
                        b,
                        t.on_selected,
                        u(t.font_size - 3).max(1),
                        true,
                        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
                    );
                } else if v.compact {
                    let bx = u(28) + u(8);
                    let by = cy - u(8);
                    let halo = u(5);
                    fill(
                        dc,
                        rect(bx - halo, by - halo, bx + halo, by + halo),
                        base,
                        halo,
                    );
                    let dot = u(3);
                    fill(
                        dc,
                        rect(bx - dot, by - dot, bx + dot, by + dot),
                        t.accent,
                        dot,
                    );
                }
            }
        } else if v.compact {
            fill(dc, rect(u(14), cy, width - u(14), cy + 1), t.border, 0);
        } else {
            if line.pinned {
                icon("pin", u(24), cy, u(14), t.muted);
            }
            text(
                dc,
                line.label,
                rect(u(if line.pinned { 36 } else { 18 }), y, width - gap, end),
                t.muted,
                small,
                true,
            );
        }
        RestoreDC(dc, saved);
    }
    if let Some((_, _, y)) = v.drop_slot() {
        let y = y.clamp(v.top, v.bottom);
        fill(
            dc,
            rect(gap, y - u(1), width - gap, y + u(1)),
            t.accent,
            u(1),
        );
    }
    if v.max > 0 && v.bottom > v.top {
        let span = v.bottom - v.top;
        let len = ((span as i64 * span as i64 / (span + v.max) as i64) as i32)
            .max(u(24))
            .min(span);
        let top = v.top + ((span - len) as i64 * v.scroll as i64 / v.max as i64) as i32;
        fill(
            dc,
            rect(width - u(6), top, width - u(3), top + len),
            if focused || v.hover != Hit::None {
                t.muted
            } else {
                t.border
            },
            u(2),
        );
    }
    if !v.popup {
        let hot = v.hover == Hit::Resize || v.press == Hit::Resize;
        fill(
            dc,
            rect(width - if hot { u(2) } else { 1 }, 0, width, h),
            if hot { t.focus } else { t.border },
            0,
        );
    }
}
pub(super) unsafe fn paint_window(w: HWND) {
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(w, &mut ps);
    let area = client(w);
    let buf = CreateCompatibleDC(dc);
    let bitmap = CreateCompatibleBitmap(dc, area.right, area.bottom);
    let old = SelectObject(buf, bitmap);
    read(|s| render(buf, w, s, area));
    BitBlt(dc, 0, 0, area.right, area.bottom, buf, 0, 0, SRCCOPY);
    SelectObject(buf, old);
    DeleteObject(bitmap);
    DeleteDC(buf);
    EndPaint(w, &ps);
}

pub(super) unsafe fn print_client(w: HWND, dc: HDC) {
    let saved = SaveDC(dc);
    read(|s| render(dc, w, s, client(w)));
    RestoreDC(dc, saved);
}
pub(super) unsafe fn placeholder(edit: HWND, dc: HDC, panel: bool) {
    let t = paint::tokens();
    let r = client(edit);
    let n = px(edit, t.font_size);
    let label = if panel {
        "搜索插件或快捷动作，支持拼音和首字母"
    } else if r.right >= n * 8 {
        "搜索 · Ctrl+K"
    } else {
        "搜索"
    };
    fill(dc, r, t.panel, 0);
    text(dc, label, r, t.muted, n, false);
}
use windows_sys::Win32::UI::Controls::{MEASUREITEMSTRUCT, ODS_DISABLED, ODS_GRAYED, ODT_MENU};
struct Popup<'a> {
    danger: Option<usize>,
    rows: &'a [(usize, String)],
    width: i32,
}
// Only use a label from the active native menu. itemData holds its one-based index.
unsafe extern "system" fn menu_proc(
    w: HWND,
    m: u32,
    p: usize,
    l: isize,
    _: usize,
    data: usize,
) -> isize {
    let popup = &*(data as *const Popup<'_>);
    let t = paint::tokens();
    let u = |n| px(w, n);
    match m {
        WM_MEASUREITEM if p == 0 && l != 0 => {
            let item = &mut *(l as *mut MEASUREITEMSTRUCT);
            if item.CtlType == ODT_MENU && (1..=popup.rows.len()).contains(&item.itemData) {
                item.itemWidth = popup.width as u32;
                item.itemHeight = u((t.row_height - 6).max(t.font_size + 12)) as u32;
                return 1;
            }
        }
        WM_DRAWITEM if p == 0 && l != 0 => {
            let item = &*(l as *const DRAWITEMSTRUCT);
            if item.CtlType == ODT_MENU && (1..=popup.rows.len()).contains(&item.itemData) {
                let (id, label) = &popup.rows[item.itemData - 1];
                let disabled = *id == 0 || item.itemState & (ODS_DISABLED | ODS_GRAYED) != 0;
                let hot = !disabled && item.itemState & ODS_SELECTED != 0;
                let destructive = popup.danger == Some(*id);
                let ink = if disabled {
                    t.disabled
                } else if destructive {
                    if hot {
                        t.on_danger_bg()
                    } else {
                        t.danger
                    }
                } else if hot {
                    t.on_selected
                } else {
                    t.text
                };
                let dc = item.hDC;
                let r = item.rcItem;
                let save = SaveDC(dc);
                fill(dc, r, t.panel, 0);
                if hot {
                    fill(
                        dc,
                        rect(r.left + u(3), r.top + u(2), r.right - u(3), r.bottom - u(2)),
                        if destructive {
                            t.danger_bg()
                        } else {
                            t.selected
                        },
                        u(t.radius),
                    );
                }
                let (name, hint) = label.split_once('\t').unwrap_or((label, ""));
                let mut right = r.right - u(14);
                if !hint.is_empty() {
                    let x = right - measure(w, hint);
                    text(
                        dc,
                        hint,
                        rect(x, r.top, right, r.bottom),
                        if hot { ink } else { t.muted },
                        u(t.font_size - 1),
                        false,
                    );
                    right = x - u(14);
                }
                text(
                    dc,
                    name,
                    rect(r.left + u(14), r.top, right, r.bottom),
                    ink,
                    u(t.font_size),
                    false,
                );
                RestoreDC(dc, save);
                return 1;
            }
        }
        WM_MENUSELECT => {
            let flags = (p >> 16) as u32;
            SetCursor(LoadCursorW(
                null_mut(),
                if flags & (MF_DISABLED | MF_GRAYED | MF_SEPARATOR) == 0 {
                    IDC_HAND
                } else {
                    IDC_ARROW
                },
            ));
        }
        _ => {}
    }
    DefSubclassProc(w, m, p, l)
}
/// Native modal menu, with owner-drawn rows and native dismissal/key handling.
/// A zero command denotes a disabled row, or a separator when its label is empty.
pub(in super::super) unsafe fn popup(owner: HWND, items: &[(usize, String)], pt: POINT) -> usize {
    popup_with_danger(owner, items, pt, None)
}
pub(in super::super) unsafe fn popup_with_danger(
    owner: HWND,
    items: &[(usize, String)],
    pt: POINT,
    danger: Option<usize>,
) -> usize {
    if items.is_empty() {
        return 0;
    }
    let menu = CreatePopupMenu();
    if menu.is_null() {
        return 0;
    }
    let rows = Popup {
        danger,
        rows: items,
        width: items
            .iter()
            .map(|(_, s)| s.split('\t').map(|part| measure(owner, part)).sum::<i32>())
            .max()
            .unwrap_or(0)
            .saturating_add(px(owner, 42))
            .clamp(px(owner, 138), px(owner, 380)),
    };
    // Stack reference is valid only for the synchronous TrackPopupMenu call.
    let cookie = (&rows as *const Popup<'_>) as usize;
    let custom = SetWindowSubclass(owner, Some(menu_proc), cookie, cookie) != 0;
    let brush = CreateSolidBrush(rgb(paint::tokens().panel));
    if custom {
        SetMenuInfo(
            menu,
            &MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND,
                hbrBack: brush,
                ..Default::default()
            },
        );
    }
    for (i, (id, label)) in items.iter().enumerate() {
        let flags = if *id == 0 { MF_GRAYED } else { 0 };
        if *id == 0 && label.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, null());
        } else if custom {
            AppendMenuW(menu, MF_OWNERDRAW | flags, *id, (i + 1) as *const u16);
        } else {
            AppendMenuW(
                menu,
                MF_STRING | flags,
                *id,
                wide(&label.replace('&', "&&")).as_ptr(),
            );
        }
    }
    let choice = TrackPopupMenu(
        menu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON,
        pt.x,
        pt.y,
        0,
        owner,
        null(),
    );
    if custom {
        RemoveWindowSubclass(owner, Some(menu_proc), cookie);
    }
    DestroyMenu(menu);
    DeleteObject(brush);
    choice as usize
}
