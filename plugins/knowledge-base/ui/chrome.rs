//! Knowledge-base local presentation helpers layered strictly on `kit`.
use super::*;
use gpui::component::tooltip::Tooltip;

pub(super) fn status_tone(c: &kb::Card) -> BadgeTone {
    if c.trashed {
        BadgeTone::Danger
    } else if c.archived || c.paused {
        BadgeTone::Neutral
    } else if c.private {
        BadgeTone::Accent
    } else if c.review {
        BadgeTone::Warning
    } else if c.published == Some(c.version) {
        BadgeTone::Success
    } else {
        BadgeTone::Neutral
    }
}

pub(super) fn status_badge(c: &kb::Card) -> Div {
    badge_tone(status(c), status_tone(c))
}

pub(super) fn event_tone(label: &str) -> BadgeTone {
    if label.contains("发布") || label.contains("恢复") {
        BadgeTone::Success
    } else if label.contains("待审") || label.contains("冲突") || label.contains("暂停") {
        BadgeTone::Warning
    } else if label.contains("回收")
        || label.contains("移除")
        || label.contains("驳回")
        || label.contains("失败")
        || label.contains("撤销")
    {
        BadgeTone::Danger
    } else {
        BadgeTone::Neutral
    }
}

pub(super) fn nav_tab(
    cx: &Ctx,
    id: impl Into<SharedString>,
    icon: &'static str,
    text: impl Into<SharedString>,
    active: bool,
    on_click: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    let t = kit::tokens();
    let ink = if active { t.on_selected } else { t.muted };
    row()
        .id(id.into())
        .flex_none()
        .h(kit::height(-10))
        .px(kit::space(1.))
        .gap(kit::space(0.5))
        .rounded(kit::radius())
        .text_size(kit::font(-1.))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|s| s.border_1().border_color(rgb(t.focus)))
        .when(active, |d| {
            d.bg(rgb(t.selected))
                .text_color(rgb(t.on_selected))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!active, |d| {
            d.text_color(rgb(t.muted))
                .hover(|s| s.bg(rgb(t.hover)).text_color(rgb(t.text)))
                .active(|s| s.bg(rgb(t.pressed)))
        })
        .child(kit::glyph(icon, ink, 15.))
        .child(div().flex_none().truncate().child(text.into()))
        .on_click(cx.listener(move |s, _, w, cx| {
            if !s.busy {
                on_click(s, w, cx)
            }
        }))
}

pub(super) fn rail_section(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .w_full()
        .px_2()
        .pt_2()
        .pb_1()
        .text_size(kit::font(-2.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(kit::tokens().muted))
        .line_clamp(1)
        .child(text.into())
}

pub(super) fn rail_toggle(
    cx: &Ctx,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    expanded: bool,
    on_click: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    let t = kit::tokens();
    let icon = if expanded {
        "chevron-down"
    } else {
        "chevron-right"
    };
    row()
        .id(id.into())
        .flex_none()
        .w_full()
        .h(kit::height(-14))
        .px_2()
        .mt_1()
        .gap_1()
        .rounded(kit::radius())
        .text_size(kit::font(-2.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(t.muted))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|s| s.border_1().border_color(rgb(t.focus)))
        .hover(|s| s.bg(rgb(t.hover)).text_color(rgb(t.text)))
        .child(kit::glyph(icon, t.muted, 13.))
        .child(div().flex_1().min_w_0().truncate().child(text.into()))
        .on_click(cx.listener(move |s, _, w, cx| {
            if !s.busy {
                on_click(s, w, cx)
            }
        }))
}

pub(super) fn rail_item(
    cx: &Ctx,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    count: Option<usize>,
    active: bool,
    indent: f32,
    on_click: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    let t = kit::tokens();
    let caption: SharedString = text.into();
    let tip = caption.clone();
    let show_tip = caption.chars().count() > 12;
    row()
        .id(id.into())
        .flex_none()
        .w_full()
        .h(kit::height(-12))
        .px_2()
        .pl(px(8. + indent))
        .gap_1()
        .rounded(kit::radius())
        .justify_between()
        .text_size(kit::font(-1.))
        .cursor_pointer()
        .tab_index(0)
        .focus_visible(|s| s.border_1().border_color(rgb(t.focus)))
        .when(active, |d| {
            d.bg(rgb(t.selected))
                .text_color(rgb(t.on_selected))
                .font_weight(FontWeight::SEMIBOLD)
        })
        .when(!active, |d| {
            d.text_color(rgb(t.text))
                .hover(|s| s.bg(rgb(t.hover)))
                .active(|s| s.bg(rgb(t.pressed)))
        })
        .when(show_tip, |d| {
            d.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
        })
        .child(div().flex_1().min_w_0().truncate().child(caption))
        .when_some(count, |d, n| {
            d.child(
                div()
                    .flex_none()
                    .text_size(kit::font(-2.))
                    .text_color(rgb(if active { t.on_selected } else { t.muted }))
                    .child(n.to_string()),
            )
        })
        .on_click(cx.listener(move |s, _, w, cx| {
            if !s.busy {
                on_click(s, w, cx)
            }
        }))
}

pub(super) fn surface_card(id: impl Into<ElementId>, selected: bool) -> Stateful<Div> {
    let t = kit::tokens();
    row()
        .id(id)
        .w_full()
        .flex_none()
        .items_start()
        .gap(kit::space(1.25))
        .p(kit::space(1.75))
        .rounded(kit::radius())
        .border_1()
        .when(selected, |d| {
            d.bg(rgb(t.selected)).border_color(rgb(t.focus))
        })
        .when(!selected, |d| {
            d.bg(rgb(t.panel))
                .border_color(rgb(t.border_subtle()))
                .hover(|s| s.border_color(rgb(t.border)))
        })
}

pub(super) fn page_header(left: impl IntoElement, right: impl IntoElement) -> Div {
    row()
        .flex_wrap()
        .flex_none()
        .w_full()
        .justify_between()
        .gap(kit::space(1.5))
        .child(left)
        .child(right)
}

pub(super) fn meta_join(parts: impl IntoIterator<Item = String>) -> String {
    parts
        .into_iter()
        .filter(|s| !s.trim().is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn kb_card_body() -> Div {
    col().flex_1().min_w_0().gap(kit::space(0.75))
}

pub(super) fn kb_btn_bar() -> Div {
    row().flex_wrap().flex_none().gap(kit::space(0.75))
}

pub(super) fn filter_panel() -> Div {
    let t = kit::tokens();
    col()
        .flex_none()
        .w_full()
        .gap(kit::space(1.))
        .p(kit::space(1.5))
        .rounded(kit::radius())
        .bg(rgb(t.surface_subtle()))
        .border_1()
        .border_color(rgb(t.border_subtle()))
}

pub(super) fn soft_box() -> Div {
    let t = kit::tokens();
    div()
        .w_full()
        .min_w_0()
        .px_3()
        .py_2()
        .rounded(kit::radius())
        .bg(rgb(t.surface_subtle()))
        .border_1()
        .border_color(rgb(t.border_subtle()))
}

pub(super) fn full_cell(child: impl IntoElement) -> Div {
    div().w_full().min_w_0().pb_2().child(child)
}

pub(super) fn compact_divider() -> Div {
    div()
        .flex_none()
        .w(px(1.))
        .h(px(16.))
        .mx(px(2.))
        .bg(rgb(kit::tokens().border_subtle()))
}

pub(super) fn kb_empty(msg: impl Into<SharedString>, busy: bool) -> Div {
    col()
        .flex_none()
        .items_center()
        .justify_center()
        .p_3()
        .gap_2()
        .child(kit::glyph(
            if busy { "loader" } else { "folder" },
            kit::tokens().muted,
            24.,
        ))
        .child(label(msg))
}
