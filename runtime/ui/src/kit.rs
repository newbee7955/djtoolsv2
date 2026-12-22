//! Shared by API 2's surface renderer and every API 3 view. No plugin routes.
//! Stateful widgets keep their entity / scroll identity across theme changes.
#![allow(dead_code)]
use super::*;
use dj_visual::{mix, Tokens};
use gpui::component::{
    button::{Button, ButtonVariants as _},
    menu::{DropdownMenu, PopupMenu, PopupMenuItem},
    resizable::{h_resizable, resizable_panel},
    tooltip::Tooltip,
};
use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

thread_local! { static TOKENS: Cell<Tokens> = Cell::new(Tokens::default()); }
pub fn tokens() -> Tokens {
    TOKENS.get()
}
/// Use the actual plugin pane, including when popped out or moved to another display.
pub fn compact_pane(size: gpui::Size<Pixels>) -> bool {
    let extra = (tokens().font_size - 14).max(0) as f32;
    size.width < px(910. + 38. * extra) || size.height < px(520. + 14. * extra)
}

pub fn radius() -> Pixels {
    px(tokens().radius as f32)
}
pub fn font(delta: f32) -> Pixels {
    px((tokens().font_size as f32 + delta).max(11.))
}
pub fn space(factor: f32) -> Pixels {
    px(tokens().gap as f32 * factor)
}
pub fn height(delta: i32) -> Pixels {
    let t = tokens();
    px((t.row_height + delta).max(t.font_size + 14) as f32)
}
pub fn warning_bg() -> u32 {
    tokens().warning_bg()
}
pub fn readable(color: u32) -> u32 {
    let t = tokens();
    if dj_visual::contrast(color, t.background).min(dj_visual::contrast(color, t.panel)) >= 4.5 {
        color
    } else {
        t.text
    }
}

fn apply(t: Tokens, w: &mut Window, cx: &mut App) {
    TOKENS.set(t);
    let mode = if t.dark {
        ThemeMode::Dark
    } else {
        ThemeMode::Light
    };
    if Theme::global(cx).mode != mode {
        Theme::change(mode, Some(w), cx);
    }
    Theme::update(cx, |theme| {
        theme.font_family = dj_visual::FONT.into();
        theme.font_size = font(0.);
        theme.mono_font_size = font(0.);
        theme.radius = radius();
        theme.radius_lg = radius();
        theme.focus_ring = true;
        let c = &mut theme.colors;
        macro_rules! role {
            ($value:expr => $($field:ident),+) => {{$(c.$field = gpui::rgb($value).into();)+}};
        }
        role!(t.panel => background, list, table, popover, group_box, tab, button);
        role!(t.text => foreground, caret, table_head_foreground, tab_foreground,
            button_foreground, popover_foreground, sidebar_foreground, group_box_foreground);
        role!(t.muted => muted_foreground, scrollbar_thumb);
        role!(t.sidebar => sidebar, muted, list_head, table_head, scrollbar, status_bar);
        role!(t.background => table_even, list_even, tab_bar);
        role!(t.border => border, input, sidebar_border, table_row_border, status_bar_border);
        role!(t.focus => ring, drag_border, table_active_border, list_active_border);
        role!(t.accent => link, progress_bar, scrollbar_thumb_hover, list_highlight_foreground);
        role!(t.button => primary, button_primary);
        role!(t.on_button => primary_foreground, button_primary_foreground);
        role!(mix(t.button,t.on_button,6) => primary_hover, button_primary_hover);
        role!(mix(t.button,t.on_button,12) => primary_active, button_primary_active);
        role!(t.selected => accent, list_active, table_active, sidebar_accent, tab_active);
        role!(t.on_selected => accent_foreground, sidebar_accent_foreground, tab_active_foreground);
        role!(t.hover => list_hover, table_hover, button_hover);
        role!(t.pressed => button_active);
        role!(t.warning => warning);
        role!(t.danger => danger);
        role!(t.success => success);
        c.selection = gpui::rgba((t.accent << 8) | 0x44).into();
        c.overlay = scrim().into();
    });
    cx.refresh_windows();
}
/// One watcher per rendering process, including its auxiliary windows. No
/// refresh, entity update or animation on an unchanged poll.
pub fn watch(
    root: Option<PathBuf>,
    w: &mut Window,
    cx: &mut Context<Desktop>,
    on_change: fn(Tokens),
) {
    let mut watcher = dj_visual::Watcher::default();
    let first = root
        .as_deref()
        .and_then(|p| watcher.poll(p))
        .unwrap_or_default();
    apply(first, w, cx);
    on_change(first);
    let Some(root) = root else { return };
    cx.spawn_in(w, async move |view, cx| loop {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        if view.upgrade().is_none() {
            break;
        }
        if let Some(next) = watcher.poll(&root) {
            if next != tokens()
                && view
                    .update_in(cx, |_, w, cx| {
                        apply(next, w, cx);
                        on_change(next);
                        cx.notify();
                    })
                    .is_err()
            {
                break;
            }
        }
    })
    .detach();
}
pub fn root() -> Div {
    div()
        .size_full()
        .tab_group()
        .bg(gpui::rgb(tokens().background))
        .text_color(gpui::rgb(tokens().text))
        .text_size(font(0.))
        .font_family(dj_visual::FONT)
        .capture_key_down(|e, w, cx| {
            if crate::dock::shortcut(w, e) {
                w.prevent_default();
                cx.stop_propagation();
            }
        })
}
pub fn row() -> Div {
    div().flex().items_center().min_w_0().gap(space(1.))
}
pub fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub fn label(s: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_color(gpui::rgb(tokens().muted))
        .text_size(font(-1.))
        .child(s.into())
}
pub fn heading(s: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_size(font(7.))
        .font_weight(FontWeight::BOLD)
        .line_clamp(1)
        .child(s.into())
}
pub fn card() -> Div {
    col()
        .border_1()
        .border_color(gpui::rgb(tokens().border))
        .rounded(radius())
        .p(space(2.))
        .gap(space(1.5))
        .bg(gpui::rgb(tokens().panel))
}
pub fn card_divider() -> Div {
    div()
        .w_full()
        .h(px(1.))
        .flex_none()
        .bg(gpui::rgb(tokens().border_subtle()))
}
pub fn section_title(s: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .text_size(font(2.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui::rgb(tokens().text))
        .line_clamp(1)
        .child(s.into())
}
/// Keep the preset color visible inside a theme-aware selection and focus ring.
pub fn swatch(
    id: impl Into<SharedString>,
    tip: impl Into<SharedString>,
    color: u32,
    checked: bool,
) -> Stateful<Div> {
    let t = tokens();
    let tip = tip.into();
    row()
        .id(id.into())
        .flex_none()
        .size(px(32.))
        .rounded_full()
        .border_2()
        .border_color(gpui::rgb(if checked { t.text } else { t.panel }))
        .justify_center()
        .cursor_pointer()
        .tab_index(0)
        .hover(|s| s.border_color(gpui::rgb(t.muted)))
        .focus_visible(|s| s.border_color(gpui::rgb(t.focus)))
        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        .child(div().size(px(24.)).rounded_full().bg(gpui::rgb(color)))
}
pub fn page_container(max_width: f32) -> Div {
    col()
        .w_full()
        .max_w(px(max_width.max(320.)))
        .mx_auto()
        .gap(space(2.))
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BadgeTone {
    Neutral,
    Accent,
    Success,
    Warning,
    Danger,
}
fn tone_colors(tone: BadgeTone) -> (u32, u32, u32) {
    let t = tokens();
    match tone {
        BadgeTone::Neutral => (t.surface_subtle(), t.muted, t.border_subtle()),
        BadgeTone::Accent => (t.selected, t.on_selected, t.selected),
        BadgeTone::Success => (t.success_bg(), t.on_success_bg(), mix(t.border_subtle(), t.success, 24)),
        BadgeTone::Warning => (t.warning_bg(), t.on_warning_bg(), mix(t.border_subtle(), t.warning, 28)),
        BadgeTone::Danger => (t.danger_bg(), t.on_danger_bg(), mix(t.border_subtle(), t.danger, 28)),
    }
}
pub fn badge_tone(s: impl Into<SharedString>, tone: BadgeTone) -> Div {
    let (bg, fg, border) = tone_colors(tone);
    label(s)
        .flex_none()
        .text_size(font(-2.))
        .font_weight(FontWeight::MEDIUM)
        .px(space(1.))
        .py(px(2.))
        .line_clamp(1)
        .bg(gpui::rgb(bg))
        .text_color(gpui::rgb(fg))
        .border_1()
        .border_color(gpui::rgb(border))
        .rounded(radius())
}
pub fn badge(s: impl Into<SharedString>) -> Div {
    badge_tone(s, BadgeTone::Accent)
}
pub fn banner(tone: BadgeTone, msg: impl Into<SharedString>) -> Div {
    let (bg, fg, border) = tone_colors(tone);
    let icon = match tone {
        BadgeTone::Success => "check",
        BadgeTone::Warning | BadgeTone::Danger => "alert",
        BadgeTone::Accent | BadgeTone::Neutral => "info",
    };
    row()
        .flex_none()
        .w_full()
        .px(space(1.5))
        .py(space(1.))
        .gap(space(1.))
        .rounded(radius())
        .bg(gpui::rgb(bg))
        .border_1()
        .border_color(gpui::rgb(border))
        .child(glyph(icon, fg, 16.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(font(-1.))
                .text_color(gpui::rgb(fg))
                .child(msg.into()),
        )
}
pub fn glyph(name: &'static str, ink: u32, size: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, w, _| {
            let mut path = PathBuilder::stroke(px((size / 11.).max(1.25)));
            for points in dj_visual::icons::paths(name) {
                for (n, &(x, y)) in points.iter().enumerate() {
                    let pt =
                        bounds.origin + point(px(x as f32 * size / 24.), px(y as f32 * size / 24.));
                    if n == 0 {
                        path.move_to(pt)
                    } else {
                        path.line_to(pt)
                    }
                }
            }
            if let Ok(path) = path.build() {
                w.paint_path(path, gpui::rgb(ink));
            }
        },
    )
    .size(px(size))
    .flex_none()
}
pub fn input(field: &Entity<InputState>) -> Input {
    Input::new(field)
        .focus_bordered(true)
        .min_w_0()
        .text_size(font(0.))
        .rounded(radius())
        .h(height(-8))
}
pub fn search(field: &Entity<InputState>) -> Input {
    input(field)
        .cleanable(true)
        .prefix(glyph("search", tokens().muted, 16.))
}
pub fn textarea(field: &Entity<TextareaState>) -> Textarea {
    Textarea::new(field)
        .min_w_0()
        .text_size(font(0.))
        .rounded(radius())
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Button,
    Tab(bool),
    Navigation(bool),
    Ghost,
    Danger,
    Disabled,
}
pub fn interactive(el: Stateful<Div>) -> Stateful<Div> {
    el.cursor_pointer()
        .tab_index(0)
        .focus_visible(|s| s.border_color(gpui::rgb(tokens().focus)))
        .hover(|s| {
            s.bg(gpui::rgb(tokens().hover))
                .text_color(gpui::rgb(tokens().text))
        })
        .active(|s| {
            s.bg(gpui::rgb(tokens().pressed))
                .text_color(gpui::rgb(tokens().text))
        })
}
pub fn control(
    id: impl Into<SharedString>,
    caption: impl Into<SharedString>,
    kind: Kind,
) -> Stateful<Div> {
    let t = tokens();
    let caption = caption.into();
    let hint = caption.clone();
    let nav = matches!(kind, Kind::Navigation(_));
    let small = matches!(kind, Kind::Tab(_));
    let selected = matches!(kind, Kind::Navigation(true) | Kind::Tab(true));
    let show_tip = nav || caption.chars().count() > 8;
    let mut el = row()
        .id(id.into())
        .flex_none()
        .max_w_full()
        .rounded(radius())
        .border_1()
        .border_color(gpui::rgba(0))
        .h(height(if nav {
            -6
        } else if small {
            -13
        } else {
            -8
        }))
        .px(space(if small { 1. } else { 1.5 }))
        .text_size(font(if small { -1. } else { 0. }))
        .when(!nav, |d| d.justify_center())
        .when(selected, |d| {
            d.bg(gpui::rgb(t.selected))
                .text_color(gpui::rgb(t.on_selected))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(matches!(kind, Kind::Button | Kind::Tab(false)), |d| {
            d.bg(gpui::rgb(t.panel))
                .border_color(gpui::rgb(t.border))
        })
        .when(kind == Kind::Ghost, |d| d.text_color(gpui::rgb(t.text)))
        .when(kind == Kind::Danger, |d| {
            d.bg(gpui::rgb(t.danger_bg()))
                .text_color(gpui::rgb(t.on_danger_bg()))
                .border_color(gpui::rgb(mix(t.border, t.danger, 40)))
        })
        .when(kind == Kind::Disabled, |d| {
            d.bg(gpui::rgb(t.surface_subtle()))
                .text_color(gpui::rgb(t.disabled))
                .border_color(gpui::rgb(t.border_subtle()))
        })
        .when(show_tip, |d| {
            d.tooltip(move |w, cx| Tooltip::new(hint.clone()).build(w, cx))
        });
    el = match kind {
        Kind::Primary => el
            .cursor_pointer()
            .tab_index(0)
            .bg(gpui::rgb(t.button))
            .text_color(gpui::rgb(t.on_button))
            .border_color(gpui::rgb(t.button))
            .focus_visible(|s| s.border_color(gpui::rgb(t.on_button)))
            .hover(|s| s.bg(gpui::rgb(mix(t.button, t.on_button, 6))))
            .active(|s| s.bg(gpui::rgb(mix(t.button, t.on_button, 12)))),
        Kind::Danger => el
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|s| s.border_color(gpui::rgb(t.danger)))
            .hover(|s| {
                s.bg(gpui::rgb(mix(t.danger_bg(), t.danger, 12)))
                    .border_color(gpui::rgb(t.danger))
            })
            .active(|s| s.bg(gpui::rgb(mix(t.danger_bg(), t.danger, 20)))),
        Kind::Ghost => el
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|s| s.border_color(gpui::rgb(t.focus)))
            .hover(|s| {
                s.bg(gpui::rgb(t.surface_subtle()))
                    .border_color(gpui::rgb(t.border_subtle()))
            })
            .active(|s| s.bg(gpui::rgb(t.pressed))),
        Kind::Disabled => el,
        _ => interactive(el),
    };
    el.child(div().min_w_0().truncate().child(caption))
}
pub fn button(primary: bool) -> Kind {
    if primary {
        Kind::Primary
    } else {
        Kind::Button
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ActionStyle {
    Primary,
    Normal,
    Selected,
    Ghost,
    Disabled,
    Danger,
}
impl ActionStyle {
    pub fn toggle(active: bool) -> Self {
        if active {
            Self::Selected
        } else {
            Self::Normal
        }
    }
    pub fn enabled(active: bool) -> Self {
        if active {
            Self::Normal
        } else {
            Self::Disabled
        }
    }
}
pub fn toolbar() -> Div {
    row().flex_wrap().flex_none().gap(space(1.5))
}
pub fn group() -> Div {
    row().flex_wrap().flex_none().max_w_full().gap(space(0.5))
}
/// Toolbar buttons share click, focus and tooltip semantics. Disability
/// removes the click handler and the tab stop, even when the owner is busy.
pub fn tool(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    icon: &'static str,
    caption: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    style: ActionStyle,
    action: impl Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    use ActionStyle::*;
    let t = tokens();
    let ghost = style == Ghost;
    let (ink, bg, border) = match style {
        Primary => (t.on_button, t.button, t.button),
        Selected => (t.on_selected, t.selected, mix(t.border, t.accent, 50)),
        Normal => (t.text, t.panel, t.border),
        Ghost => (t.text, t.panel, t.border_subtle()),
        Disabled => (t.disabled, t.surface_subtle(), t.border_subtle()),
        Danger => (
            t.on_danger_bg(),
            t.danger_bg(),
            mix(t.border, t.danger, 38),
        ),
    };
    let caption = caption.into();
    let hint = hint.into();
    let show_tip = !hint.is_empty() || caption.is_empty() || caption.chars().count() > 8;
    let tip: SharedString = if hint.is_empty() {
        caption.clone()
    } else if caption.is_empty() {
        hint
    } else {
        format!("{}   ·   {}", caption, hint).into()
    };
    let mut el = row()
        .id(id.into())
        .h(height(-8))
        .flex_none()
        .max_w_full()
        .gap(space(0.6))
        .px(space(1.))
        .rounded(radius())
        .text_size(font(-1.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(gpui::rgb(ink))
        .border_1()
        .when(!ghost, |d| d.border_color(gpui::rgb(border)).bg(gpui::rgb(bg)))
        .when(ghost, |d| d.border_color(gpui::rgba(0)))
        .when(show_tip, |d| {
            d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        })
        .child(glyph(icon, ink, 16.))
        .when(!caption.is_empty(), |d| {
            d.child(div().truncate().child(caption))
        });
    if style != Disabled {
        let hover = match style {
            Primary | Selected => mix(bg, ink, 6),
            Danger => mix(bg, t.danger, 12),
            Ghost => t.surface_subtle(),
            _ => t.hover,
        };
        let hover_border = match style {
            Primary => hover,
            Danger => t.danger,
            Ghost => t.border_subtle(),
            _ => mix(t.border, t.accent, 45),
        };
        let pressed = match style {
            Normal | Ghost => t.pressed,
            Danger => mix(bg, t.danger, 20),
            _ => mix(bg, ink, 12),
        };
        el = el
            .tab_index(0)
            .cursor_pointer()
            .hover(move |d| {
                d.bg(gpui::rgb(hover))
                    .border_color(gpui::rgb(hover_border))
            })
            .active(move |d| d.bg(gpui::rgb(pressed)))
            .focus_visible(move |d| {
                d.border_color(gpui::rgb(if style == Primary { ink } else { t.focus }))
            })
            .on_click(cx.listener(move |s, _, w, cx| {
                if !s.busy {
                    action(s, w, cx)
                }
            }));
    }
    el
}
/// Recessed segmented control for 2–4 mutually exclusive options or sub-tabs.
pub fn segmented(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    items: impl IntoIterator<Item = impl Into<SharedString>>,
    active: usize,
    on_change: impl Fn(&mut Desktop, usize, &mut Window, &mut Context<Desktop>) + 'static,
) -> Div {
    let t = tokens();
    let prefix = id.into();
    let inner_radius = px((t.radius - 2).max(2) as f32);
    let cb = Rc::new(on_change);
    let mut track = row()
        .flex_wrap()
        .flex_none()
        .max_w_full()
        .p(px(3.))
        .gap(px(2.))
        .rounded(radius())
        .bg(gpui::rgb(t.surface_subtle()))
        .border_1()
        .border_color(gpui::rgb(t.border_subtle()));
    for (i, label_item) in items.into_iter().enumerate() {
        let selected = i == active;
        let text = label_item.into();
        let cb = cb.clone();
        let item = row()
            .id(SharedString::from(format!("{prefix}-{i}")))
            .flex_none()
            .justify_center()
            .h(height(-12))
            .px(space(1.25))
            .rounded(inner_radius)
            .text_size(font(-1.))
            .border_1()
            .cursor_pointer()
            .tab_index(0)
            .when(selected, |d| {
                d.bg(gpui::rgb(t.panel))
                    .border_color(gpui::rgb(t.border))
                    .text_color(gpui::rgb(t.text))
                    .font_weight(FontWeight::SEMIBOLD)
            })
            .when(!selected, |d| {
                d.border_color(gpui::rgba(0))
                    .text_color(gpui::rgb(t.muted))
                    .hover(|s| {
                        s.bg(gpui::rgb(t.hover))
                            .text_color(gpui::rgb(t.text))
                    })
                    .active(|s| s.bg(gpui::rgb(t.pressed)))
            })
            .focus_visible(|s| s.border_color(gpui::rgb(t.focus)))
            .on_click(cx.listener(move |s, _, w, cx| {
                if !s.busy {
                    cb(s, i, w, cx)
                }
            }))
            .child(div().min_w_0().truncate().child(text));
        track = track.child(item);
    }
    track
}
/// Pill boolean toggle switch.
pub fn switch(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut Desktop, bool, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    let t = tokens();
    let track_bg = if disabled {
        t.surface_subtle()
    } else if checked {
        t.button
    } else {
        t.surface_subtle()
    };
    let track_border = if disabled {
        t.border_subtle()
    } else if checked {
        t.button
    } else {
        t.border
    };
    let thumb_bg = if disabled {
        t.disabled
    } else if checked {
        t.on_button
    } else {
        t.muted
    };
    let mut el = row()
        .id(id.into())
        .flex_none()
        .w(px(40.))
        .h(px(22.))
        .p(px(2.))
        .rounded_full()
        .border_1()
        .bg(gpui::rgb(track_bg))
        .border_color(gpui::rgb(track_border))
        .when(checked, |d| d.justify_end())
        .when(!checked, |d| d.justify_start())
        .child(div().size(px(16.)).rounded_full().bg(gpui::rgb(thumb_bg)));
    if !disabled {
        let next = !checked;
        let hover_bg = if checked {
            mix(t.button, t.on_button, 8)
        } else {
            t.hover
        };
        el = el
            .cursor_pointer()
            .tab_index(0)
            .hover(move |s| s.bg(gpui::rgb(hover_bg)))
            .focus_visible(|s| s.border_color(gpui::rgb(t.focus)))
            .on_click(cx.listener(move |s, _, w, cx| {
                if !s.busy {
                    on_toggle(s, next, w, cx)
                }
            }));
    }
    el
}
/// Standard checkbox with clickable label.
pub fn checkbox(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    caption: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut Desktop, bool, &mut Window, &mut Context<Desktop>) + 'static,
) -> Stateful<Div> {
    let t = tokens();
    let box_bg = if disabled {
        t.surface_subtle()
    } else if checked {
        t.button
    } else {
        t.panel
    };
    let box_border = if disabled {
        t.border_subtle()
    } else if checked {
        t.button
    } else {
        t.border
    };
    let indicator = row()
        .flex_none()
        .justify_center()
        .size(px(18.))
        .rounded(px((t.radius / 2).clamp(3, 5) as f32))
        .border_1()
        .bg(gpui::rgb(box_bg))
        .border_color(gpui::rgb(box_border))
        .when(checked, |d| {
            d.child(glyph(
                "check",
                if disabled { t.disabled } else { t.on_button },
                12.,
            ))
        });
    let mut el = row()
        .id(id.into())
        .flex_none()
        .max_w_full()
        .gap(space(1.))
        .px(space(0.5))
        .py(px(3.))
        .rounded(radius())
        .border_1()
        .border_color(gpui::rgba(0))
        .text_size(font(0.))
        .text_color(gpui::rgb(if disabled { t.disabled } else { t.text }))
        .child(indicator)
        .child(div().min_w_0().truncate().child(caption.into()));
    if !disabled {
        let next = !checked;
        el = el
            .cursor_pointer()
            .tab_index(0)
            .hover(|s| s.bg(gpui::rgb(t.hover)))
            .focus_visible(|s| s.border_color(gpui::rgb(t.focus)))
            .on_click(cx.listener(move |s, _, w, cx| {
                if !s.busy {
                    on_toggle(s, next, w, cx)
                }
            }));
    }
    el
}
/// Compact numeric stepper: [ - | value | + ].
pub fn stepper(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    value: impl Into<SharedString>,
    can_dec: bool,
    can_inc: bool,
    on_step: impl Fn(&mut Desktop, i32, &mut Window, &mut Context<Desktop>) + 'static,
) -> Div {
    let t = tokens();
    let prefix = id.into();
    let cb = Rc::new(on_step);
    let step_btn = |suffix: &str, icon: &'static str, delta: i32, enabled: bool| {
        let cb = cb.clone();
        let ink = if enabled { t.text } else { t.disabled };
        let mut el = row()
            .id(SharedString::from(format!("{prefix}-{suffix}")))
            .flex_none()
            .justify_center()
            .h_full()
            .w(height(-10))
            .child(glyph(icon, ink, 14.));
        if enabled {
            el = el
                .cursor_pointer()
                .tab_index(0)
                .hover(|s| s.bg(gpui::rgb(t.hover)))
                .active(|s| s.bg(gpui::rgb(t.pressed)))
                .on_click(cx.listener(move |s, _, w, cx| {
                    if !s.busy {
                        cb(s, delta, w, cx)
                    }
                }));
        }
        el
    };
    row()
        .flex_none()
        .gap_0()
        .h(height(-10))
        .rounded(radius())
        .border_1()
        .border_color(gpui::rgb(t.border))
        .bg(gpui::rgb(t.panel))
        .overflow_hidden()
        .child(step_btn("dec", "minus", -1, can_dec))
        .child(
            row()
                .flex_none()
                .justify_center()
                .h_full()
                .min_w(px(56.))
                .px(space(1.))
                .border_l_1()
                .border_r_1()
                .border_color(gpui::rgb(t.border_subtle()))
                .text_size(font(-1.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(gpui::rgb(t.text))
                .child(value.into()),
        )
        .child(step_btn("inc", "add", 1, can_inc))
}
/// Standard setting row: title + optional description on left, control on right.
pub fn setting_row(
    title: impl Into<SharedString>,
    desc: impl Into<SharedString>,
    trailing: impl IntoElement,
) -> Div {
    let desc = desc.into();
    row()
        .flex_wrap()
        .w_full()
        .justify_between()
        .py(space(1.))
        .gap(space(1.5))
        .child(
            col()
                .flex_1()
                .min_w(px(180.))
                .gap(px(2.))
                .child(
                    div()
                        .min_w_0()
                        .text_size(font(0.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui::rgb(tokens().text))
                        .child(title.into()),
                )
                .when(!desc.is_empty(), |d| {
                    d.child(label(desc).text_size(font(-2.)))
                }),
        )
        .child(div().flex_none().max_w_full().child(trailing))
}
/// Component / service status list row. Returns `Stateful<Div>` so callers can
/// optionally wrap it with `kit::row_actions(...)` for a trailing overflow menu.
pub fn status_row(
    id: impl Into<ElementId>,
    name: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    tone: BadgeTone,
    status_text: impl Into<SharedString>,
    action: Option<AnyElement>,
) -> Stateful<Div> {
    let t = tokens();
    let detail = detail.into();
    let status_text = status_text.into();
    let dot = match tone {
        BadgeTone::Success => t.success,
        BadgeTone::Warning => t.warning,
        BadgeTone::Danger => t.danger,
        BadgeTone::Accent => t.accent,
        BadgeTone::Neutral => t.muted,
    };
    row()
        .id(id)
        .w_full()
        .flex_none()
        .py(space(1.15))
        .px(space(1.))
        .gap(space(1.25))
        .border_b_1()
        .border_color(gpui::rgb(t.border_subtle()))
        .child(div().size(px(8.)).flex_none().rounded_full().bg(gpui::rgb(dot)))
        .child(
            col()
                .flex_1()
                .min_w(px(140.))
                .gap(px(2.))
                .child(
                    div()
                        .min_w_0()
                        .text_size(font(0.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui::rgb(t.text))
                        .line_clamp(1)
                        .child(name.into()),
                )
                .when(!detail.is_empty(), |d| {
                    d.child(label(detail).text_size(font(-2.)).line_clamp(2))
                }),
        )
        .when(!status_text.is_empty(), |d| {
            d.child(badge_tone(status_text, tone))
        })
        .when_some(action, |d, el| d.child(el))
}
pub fn table_row(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    let t = tokens();
    row()
        .id(id)
        .w_full()
        .flex_none()
        .border_b_1()
        .border_color(gpui::rgb(t.border))
        .px(space(1.))
        .py_1()
        .when(active, |d| {
            d.bg(gpui::rgb(t.selected))
                .text_color(gpui::rgb(t.on_selected))
        })
        .hover(|d| d.bg(gpui::rgb(t.hover)).text_color(gpui::rgb(t.text)))
}
pub fn status(msg: impl Into<SharedString>, busy: bool, warning: bool) -> Div {
    let t = tokens();
    let (name, color) = if warning {
        ("alert", t.danger)
    } else if busy {
        ("loader", t.accent)
    } else {
        ("info", t.muted)
    };
    row()
        .flex_none()
        .border_t_1()
        .border_color(gpui::rgb(t.border))
        .bg(gpui::rgb(t.panel))
        .py(space(1.))
        .px(space(2.))
        .child(glyph(name, color, 16.))
        .child(
            label(msg)
                .flex_1()
                .line_clamp(2)
                .text_color(gpui::rgb(color)),
        )
}
pub fn progress_bar(percent: Option<u8>) -> Div {
    let t = tokens();
    let track = div()
        .relative()
        .w_full()
        .h(px(6.))
        .rounded_full()
        .bg(gpui::rgb(t.surface_subtle()))
        .border_1()
        .border_color(gpui::rgb(t.border_subtle()))
        .overflow_hidden();
    match percent {
        Some(pct) => {
            let ratio = (pct.min(100) as f32) / 100.0;
            track.child(
                div()
                    .h_full()
                    .w(relative(ratio))
                    .rounded_full()
                    .bg(gpui::rgb(t.accent)),
            )
        }
        None => track.child(
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(relative(0.15))
                .w(relative(0.4))
                .rounded_full()
                .bg(gpui::rgb(mix(t.accent, t.panel, 25))),
        ),
    }
}
pub fn busy_banner(msg: impl Into<SharedString>, percent: Option<u8>) -> Div {
    let t = tokens();
    col()
        .flex_none()
        .gap(space(0.6))
        .px(space(1.5))
        .py(space(1.))
        .min_w(px(260.))
        .max_w(px(520.))
        .rounded(radius())
        .bg(gpui::rgb(t.panel))
        .border_1()
        .border_color(gpui::rgb(mix(t.border, t.accent, 45)))
        .shadow_md()
        .child(
            row()
                .gap(space(1.))
                .child(glyph("loader", t.accent, 15.))
                .child(
                    label(msg)
                        .flex_1()
                        .line_clamp(2)
                        .text_color(gpui::rgb(t.text)),
                )
                .when_some(percent, |d, pct| d.child(badge(format!("{pct}%")))),
        )
        .child(progress_bar(percent))
}
pub fn empty(msg: impl Into<SharedString>, busy: bool) -> Div {
    col()
        .items_center()
        .justify_center()
        .flex_1()
        .p_3()
        .gap_2()
        .child(glyph(
            if busy { "loader" } else { "folder" },
            tokens().muted,
            24.,
        ))
        .child(label(msg))
}
pub fn scrim() -> Rgba {
    gpui::rgba((tokens().shadow << 8) | if tokens().dark { 0x99 } else { 0x66 })
}
pub fn modal() -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .justify_center()
        .items_center()
        .bg(scrim())
        .occlude()
}
pub fn split(
    id: &'static str,
    left: impl IntoElement,
    right: impl IntoElement,
) -> impl IntoElement {
    h_resizable(id)
        .child(
            resizable_panel()
                .size_range(px(156.)..px(8000.))
                .child(col().size_full().pr_2().child(left)),
        )
        .child(
            resizable_panel()
                .size_range(px(156.)..px(8000.))
                .child(col().size_full().pl_2().child(right)),
        )
}
/// Keep row actions discoverable without making a secondary press trigger the row.
/// Bind the primary action on a child of the row, beside this independent trigger.
pub fn row_actions(
    row: Stateful<Div>,
    id: impl Into<ElementId>,
    tip: impl Into<SharedString>,
    build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    use gpui::component::menu::ContextMenuExt as _;
    let build = Rc::new(build);
    let button = build.clone();
    row.child(
        Button::new(id)
            .ghost()
            .child(glyph("more", tokens().text, 20.))
            .compact()
            .tooltip(tip)
            .cursor_pointer()
            .dropdown_menu_with_anchor(gpui::Anchor::TopRight, move |m, w, c| button(m, w, c)),
    )
    .context_menu(move |m, w, c| build(m, w, c))
}

pub fn dropdown(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    build: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> impl IntoElement {
    Button::new(id)
        .label(label)
        .compact()
        .cursor_pointer()
        .dropdown_menu(build)
}
/// Standard dropdown selector with chevron indicator and checked popup menu items.
pub fn select(
    cx: &Context<Desktop>,
    id: impl Into<ElementId>,
    current: impl Into<SharedString>,
    items: impl IntoIterator<Item = impl Into<SharedString>>,
    active: Option<usize>,
    on_select: impl Fn(&mut Desktop, usize, &mut Window, &mut Context<Desktop>) + 'static,
) -> impl IntoElement {
    let t = tokens();
    let entries: Rc<Vec<SharedString>> = Rc::new(items.into_iter().map(Into::into).collect());
    let cb = Rc::new(on_select);
    let weak = cx.weak_entity();
    Button::new(id)
        .outline()
        .compact()
        .cursor_pointer()
        .h(height(-8))
        .min_w(px(136.))
        .px(space(1.25))
        .child(
            row()
                .w_full()
                .justify_between()
                .gap(space(1.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(font(-1.))
                        .text_color(gpui::rgb(t.text))
                        .child(current.into()),
                )
                .child(glyph("chevron-down", t.muted, 14.)),
        )
        .dropdown_menu(move |mut menu, _, _| {
            for (i, label) in entries.iter().enumerate() {
                let weak = weak.clone();
                let cb = cb.clone();
                menu = menu.item(
                    PopupMenuItem::new(label.clone())
                        .checked(active == Some(i))
                        .on_click(move |_, w, cx| {
                            let _ = weak.update(cx, |s, cx| {
                                if !s.busy {
                                    cb(s, i, w, cx)
                                }
                            });
                        }),
                );
            }
            menu
        })
}
pub fn menu_item(
    label: impl Into<SharedString>,
    action: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> PopupMenuItem {
    PopupMenuItem::new(label).on_click(action)
}

#[cfg(test)]
mod tests {
    use super::{compact_pane, font, height, px, readable, tokens, Tokens, TOKENS};
    #[test]
    fn compact_pane_respects_window_and_type_scale() {
        let old = tokens();
        assert!(compact_pane(gpui::size(px(736.), px(447.))));
        assert!(!compact_pane(gpui::size(px(1196.), px(779.))));
        TOKENS.set(Tokens {
            font_size: 18,
            ..old
        });
        assert!(compact_pane(gpui::size(px(960.), px(680.))));
        assert!(!compact_pane(gpui::size(px(1196.), px(779.))));
        TOKENS.set(old);
    }

    #[test]
    fn density_and_text_have_lower_bounds() {
        let saved = tokens();
        for size in 12..=18 {
            for row in [40, 42, 44] {
                TOKENS.set(Tokens {
                    font_size: size,
                    row_height: row,
                    ..saved
                });
                assert!(height(-13) >= font(0.) + px(14.));
                assert!(font(-2.) >= px(11.));
                assert!(dj_visual::contrast(readable(saved.background), saved.background) >= 4.5);
            }
        }
        TOKENS.set(saved);
    }
}

/// A visibility probe belongs to its nearest actual clip. It runs after the
/// layout, including first paint, resize, scrollbar drags and keyboard scroll.
pub(crate) fn visible(
    cx: &Context<Desktop>,
    margin: f32,
    f: impl FnOnce(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
) -> impl IntoElement {
    let weak = cx.weak_entity();
    canvas(
        move |bounds, w, cx| {
            let mut clip = w.content_mask().bounds;
            let pad = px(margin.max(0.));
            clip.origin.y -= pad;
            clip.size.height += pad * 2.;
            if !crate::dock::hidden() && bounds.intersects(&clip) {
                w.defer(cx, move |w, cx| {
                    let _ = weak.update(cx, |s, cx| f(s, w, cx));
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full()
}

/// A failed cursor is retried only by the user. Each plugin checks its own
/// cursor/generation before sending the request, including after a deferred paint.
pub(crate) fn more(
    cx: &Context<Desktop>,
    id: impl Into<SharedString>,
    loaded: usize,
    total: Option<usize>,
    busy: bool,
    failed: bool,
    f: impl Fn(&mut Desktop, &mut Window, &mut Context<Desktop>) + 'static,
) -> impl IntoElement {
    let retry = failed && !busy;
    let done = total.is_some_and(|n| loaded >= n);
    let footer = row()
        .relative()
        .flex_none()
        .w_full()
        .justify_center()
        .py(space(1.))
        .text_color(rgb(tokens().muted))
        .text_size(font(-1.));
    if done && !retry {
        footer.child(if loaded == 0 {
            "暂无结果".into()
        } else {
            format!("已显示全部 {loaded} 项")
        })
    } else if retry {
        footer
            .child("加载失败")
            .child(
                control(id, "重试", Kind::Button).on_click(cx.listener(move |s, _, w, cx| {
                    if !s.busy {
                        f(s, w, cx)
                    }
                })),
            )
    } else if busy {
        footer.child("正在加载…")
    } else {
        footer
            .child(total.map_or_else(
                || format!("已加载 {loaded} 项"),
                |n| format!("已加载 {loaded} / {n} 项"),
            ))
            .child(visible(cx, 160., move |s, w, cx| {
                if !s.busy {
                    f(s, w, cx)
                }
            }))
    }
}

pub(crate) fn release_image(image: &mut Option<Arc<Image>>, cx: &mut Context<Desktop>) {
    if let Some(old) = image.take() {
        old.remove_asset(cx)
    }
}
struct CachedImage {
    value: Arc<Image>,
    bytes: usize,
    touched: Cell<u64>,
}
pub(crate) struct ImageLru<K> {
    budget: usize,
    bytes: usize,
    tick: Cell<u64>,
    items: std::collections::HashMap<K, CachedImage>,
}
impl<K: Eq + std::hash::Hash + Clone> ImageLru<K> {
    pub fn new(budget: usize) -> Self {
        Self {
            budget,
            bytes: 0,
            tick: Cell::new(0),
            items: Default::default(),
        }
    }
    fn stamp(&self) -> u64 {
        let next = self.tick.get().wrapping_add(1);
        self.tick.set(next);
        next
    }
    pub fn get(&self, key: &K) -> Option<&Arc<Image>> {
        let i = self.items.get(key)?;
        i.touched.set(self.stamp());
        Some(&i.value)
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn contains_key(&self, key: &K) -> bool {
        self.items.contains_key(key)
    }
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn set_budget(&mut self, budget: usize, cx: &mut Context<Desktop>) {
        self.budget = budget;
        while self.bytes > budget {
            let Some(old) = self
                .items
                .iter()
                .min_by_key(|(_, i)| i.touched.get())
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.remove(&old, cx);
        }
    }
    pub fn insert(
        &mut self,
        key: K,
        value: Arc<Image>,
        decoded_bytes: usize,
        cx: &mut Context<Desktop>,
    ) {
        let bytes = decoded_bytes.max(4096).saturating_add(value.bytes.len());
        self.remove(&key, cx);
        if bytes > self.budget {
            value.remove_asset(cx);
            return;
        }
        while self.bytes > self.budget - bytes {
            let Some(old) = self
                .items
                .iter()
                .min_by_key(|(_, i)| i.touched.get())
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            self.remove(&old, cx);
        }
        self.bytes += bytes;
        let touched = Cell::new(self.stamp());
        self.items.insert(
            key,
            CachedImage {
                value,
                bytes,
                touched,
            },
        );
    }
    pub fn remove(&mut self, key: &K, cx: &mut Context<Desktop>) {
        if let Some(old) = self.items.remove(key) {
            self.bytes -= old.bytes;
            old.value.remove_asset(cx);
        }
    }
    /// Keep only an explicitly bounded first-paint set when hiding a view.
    pub fn retain_keys(&mut self, keys: &[K], cx: &mut Context<Desktop>) {
        if keys.is_empty() {
            return self.clear(cx);
        }
        let expired: Vec<_> = self
            .items
            .keys()
            .filter(|k| !keys.contains(k))
            .cloned()
            .collect();
        for key in expired {
            self.remove(&key, cx);
        }
    }
    pub fn clear(&mut self, cx: &mut Context<Desktop>) {
        for (_, old) in self.items.drain() {
            old.value.remove_asset(cx)
        }
        self.bytes = 0;
    }
}
