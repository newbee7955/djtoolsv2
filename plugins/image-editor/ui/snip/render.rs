use super::*;
use gpui_kit::component::tooltip::Tooltip;

fn place(x: f32, y: f32, width: f32, height: f32) -> Div {
    div()
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(width.max(0.)))
        .h(px(height.max(0.)))
}
fn picture(p: &pixels::Patch, (sx, sy): (f32, f32), offset: XY) -> Div {
    let a = p.area;
    place(
        (a.x - offset.0) as f32 * sx,
        (a.y - offset.1) as f32 * sy,
        a.w() as f32 * sx,
        a.h() as f32 * sy,
    )
    .child(img(p.image.clone()).size_full().object_fit(ObjectFit::Fill))
}
fn button(
    name: &'static str,
    icon: &'static str,
    tip: &'static str,
    kind: kit::Kind,
    compact: bool,
) -> Stateful<Div> {
    let t = kit::tokens();
    let color = match kind {
        kit::Kind::Primary => t.on_button,
        kit::Kind::Tab(true) => t.on_selected,
        _ => t.text,
    };
    kit::control(name, if compact { "" } else { name }, kind)
        .flex_row_reverse()
        .gap_1()
        .h(kit::height(-10))
        .px_1()
        .flex_1()
        .min_w_0()
        .when(!icon.is_empty(), |d| d.child(kit::glyph(icon, color, 16.)))
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
}
impl Overlay {
    fn controls(&self, cx: &mut Ui, compact: bool) -> Div {
        let t = kit::tokens();
        let mut row = kit::row().w_full().gap_1();
        for (tool, name, icon, tip) in [
            (T::Pan, "移动", "pan", "移动选区  V"),
            (T::Rect, "矩形", "rect", "矩形  R"),
            (T::Arrow, "箭头", "arrow", "箭头  A"),
            (T::Pen, "画笔", "pen", "画笔  P"),
            (T::Text, "文字", "text", "文字  T"),
            (T::Block, "马赛克", "grid", "马赛克  M"),
        ] {
            row = row.child(
                button(name, icon, tip, kit::Kind::Tab(tool == self.tool), compact).on_click(
                    cx.listener(move |s, _, w, cx| {
                        if s.busy {
                            return;
                        }
                        s.tool = tool;
                        s.focus.focus(w, cx);
                        s.warning.clear();
                        cx.notify()
                    }),
                ),
            );
        }
        for (a, name, icon, tip, enabled) in [
            (
                Action::Undo,
                "撤销",
                "undo",
                "撤销  Ctrl + Z",
                !self.sheet.layers.is_empty(),
            ),
            (
                Action::Redo,
                "重做",
                "redo",
                "重做  Ctrl + Y",
                !self.sheet.redo.is_empty(),
            ),
        ] {
            row = row.child(
                button(name, icon, tip, kit::button(false), compact)
                    .when(!enabled, |b| b.opacity(0.46).tab_stop(false))
                    .when(enabled, |b| {
                        b.on_click(cx.listener(move |s, _, w, cx| s.action(a, w, cx)))
                    }),
            );
        }
        let mut palette = kit::row().gap_1().flex_none();
        for color in COLORS {
            let active = self.color == color;
            palette = palette.child(
                div()
                    .id(("color", color as usize))
                    .size(px(20.))
                    .rounded_full()
                    .cursor_pointer()
                    .border_2()
                    .p(px(1.))
                    .border_color(rgb(if active { t.accent } else { t.panel }))
                    .hover(|d| d.border_color(rgb(t.focus)))
                    .child(
                        div()
                            .size_full()
                            .rounded_full()
                            .bg(rgb(color))
                            .border_1()
                            .border_color(rgb(t.border)),
                    )
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.color = color;
                        s.focus.focus(w, cx);
                        cx.notify()
                    })),
            );
        }
        for n in [2, 4, 7] {
            palette = palette.child(
                kit::control(format!("size-{n}"), "", kit::Kind::Tab(self.width == n))
                    .size(px(24.))
                    .p_0()
                    .gap_0()
                    .child(div().rounded_full().size(px(n as f32 + 1.)).bg(rgb(
                        if self.width == n {
                            t.on_selected
                        } else {
                            t.text
                        },
                    )))
                    .tooltip(move |w, cx| Tooltip::new(format!("粗细 {n}")).build(w, cx))
                    .on_click(cx.listener(move |s, _, w, cx| {
                        s.width = n;
                        s.focus.focus(w, cx);
                        cx.notify()
                    })),
            );
        }
        let mut actions = kit::row().flex_1().gap_1();
        for (a, name, icon, tip) in [
            (Action::Reset, "重选", "crop", "清空标注并重新框选"),
            (Action::Save, "另存", "save", "另存为 PNG  Ctrl + S"),
            (Action::Pin, "贴图", "pin", "贴到屏幕  F3 · 右键关闭贴图"),
            (Action::Copy, "复制", "copy", "仅复制选区  Ctrl + C"),
            (Action::Cancel, "取消", "close", "取消截图  Esc"),
            (Action::Done, "完成", "check", "复制并载入编辑器  Enter"),
        ] {
            actions = actions.child(
                button(name, icon, tip, kit::button(a == Action::Done), false)
                    .on_click(cx.listener(move |s, _, w, cx| s.action(a, w, cx))),
            );
        }
        let body = kit::card().occlude().p_2().gap_1().shadow_lg().child(row);
        if compact {
            body.child(palette).child(actions.w_full().flex_none())
        } else {
            body.child(kit::row().gap_2().w_full().child(palette).child(actions))
        }
    }
    fn magnifier(&self, x: f32, y: f32, vw: f32, vh: f32) -> Div {
        let (mx, my) = self.cursor;
        let x = if x + 206. <= vw {
            x + 19.
        } else {
            (x - 205.).max(0.)
        };
        let y = if y + 208. <= vh {
            y + 19.
        } else {
            (y - 207.).max(0.)
        };
        let color = self.sheet.pixel(self.cursor);
        let cells: Vec<_> = (0..11)
            .flat_map(|j| (0..15).map(move |i| self.sheet.pixel((mx + i - 7, my + j - 5))))
            .collect();
        kit::card()
            .absolute()
            .left(px(x))
            .top(px(y))
            .shadow_lg()
            .w(px(184.))
            .p_2()
            .gap_1()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, w, _| {
                        for (i, c) in cells.iter().enumerate() {
                            let p = point(
                                bounds.origin.x + px((i % 15) as f32 * 11.),
                                bounds.origin.y + px((i / 15) as f32 * 11.),
                            );
                            let b = Bounds::new(p, size(px(11.), px(11.)));
                            w.paint_quad(fill(b, rgb(*c)));
                            if i == 82 {
                                w.paint_quad(outline(b, rgb(kit::readable(*c)), BorderStyle::Solid))
                            }
                        }
                    },
                )
                .w(px(165.))
                .h(px(121.)),
            )
            .child(
                kit::row()
                    .child(div().rounded_full().size(px(14.)).bg(rgb(color)))
                    .child(format!("#{color:06X}")),
            )
            .child(kit::label("C 复制色值 · ⇧ C 复制 RGB"))
    }
    fn preview(&self, (sx, sy): (f32, f32), a: Area) -> impl IntoElement {
        let pts = self.points.clone();
        let tool = self.tool;
        let ink = if tool == T::Block {
            kit::tokens().accent
        } else {
            self.color
        };
        let width = self.width as f32;
        canvas(
            |_, _, _| (),
            move |bounds, _, w, _| {
                if pts.len() < 2 {
                    return;
                }
                let pos = |(x, y): XY| {
                    point(
                        bounds.origin.x + px((x - a.x) as f32 * sx),
                        bounds.origin.y + px((y - a.y) as f32 * sy),
                    )
                };
                let mut path = PathBuilder::stroke(px(if tool == T::Block {
                    2.
                } else {
                    (width * sx).max(1.)
                }));
                let first = pts[0];
                let last = *pts.last().unwrap();
                path.move_to(pos(first));
                match tool {
                    T::Block | T::Rect => {
                        if tool == T::Block {
                            let b = Area::between(first, last);
                            w.paint_quad(fill(
                                Bounds::new(
                                    pos((b.x, b.y)),
                                    size(px(b.w() as f32 * sx), px(b.h() as f32 * sy)),
                                ),
                                rgba(0x151b2380),
                            ));
                        }
                        for p in [(first.0, last.1), last, (last.0, first.1), first] {
                            path.line_to(pos(p))
                        }
                    }
                    T::Arrow => {
                        path.line_to(pos(last));
                        let angle = ((last.1 - first.1) as f32).atan2((last.0 - first.0) as f32);
                        let len = (width * 4.).max(12.);
                        for theta in [angle - 0.48, angle + 0.48] {
                            path.move_to(pos(last));
                            path.line_to(pos((
                                last.0 - (len * theta.cos()) as i32,
                                last.1 - (len * theta.sin()) as i32,
                            )))
                        }
                    }
                    _ => {
                        for &p in &pts[1..] {
                            path.line_to(pos(p))
                        }
                    }
                }
                if let Ok(p) = path.build() {
                    w.paint_path(p, rgb(ink))
                }
            },
        )
        .size_full()
        .absolute()
    }
    fn editor(&self, (x, y): XY, (sx, sy): (f32, f32), vw: f32, vh: f32, cx: &mut Ui) -> Div {
        let width = vw.min(360.);
        let left = (x as f32 * sx).min(vw - width);
        let top = (y as f32 * sy).min((vh - 154.).max(0.));
        kit::card()
            .occlude()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .shadow_lg()
            .border_color(rgb(self.color))
            .p_2()
            .gap_1()
            .child(kit::textarea(&self.text).h(px(80.)))
            .child(
                kit::row()
                    .child(kit::label("Shift + Enter 换行"))
                    .child(div().flex_1())
                    .child(
                        kit::control("discard", "取消", kit::button(false)).on_click(cx.listener(
                            |s, _, w, cx| {
                                s.writing = None;
                                s.focus.focus(w, cx);
                                cx.notify()
                            },
                        )),
                    )
                    .child(
                        kit::control("commit", "写入", kit::button(true))
                            .on_click(cx.listener(|s, _, w, cx| s.commit_text(w, cx))),
                    ),
            )
    }
}

impl Render for Overlay {
    fn render(&mut self, w: &mut Window, cx: &mut Ui) -> impl IntoElement {
        let t = kit::tokens();
        let scale = self.scale(w);
        let (sx, sy) = scale;
        let (vw, vh) = (
            f32::from(w.viewport_size().width),
            f32::from(w.viewport_size().height),
        );
        let (mx, my) = (self.cursor.0 as f32 * sx, self.cursor.1 as f32 * sy);
        let accent = rgb(t.accent);
        let cursor = match self.edge(self.cursor, w) {
            Some((0, _)) => CursorStyle::ResizeUpDown,
            Some((_, 0)) => CursorStyle::ResizeLeftRight,
            Some((x, y)) if x == y => CursorStyle::ResizeUpLeftDownRight,
            Some(_) => CursorStyle::ResizeUpRightDownLeft,
            _ if self.selection.is_some() && self.tool == T::Pan => CursorStyle::OpenHand,
            _ if self.selection.is_some() && self.tool == T::Text => CursorStyle::IBeam,
            _ => CursorStyle::Crosshair,
        };
        let backdrop = self.sheet.baked.as_ref().unwrap_or(&self.sheet.base);
        let mut surface = div()
            .absolute()
            .inset_0()
            .overflow_hidden()
            .cursor(cursor)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e, w, cx| s.press(e, w, cx)),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                let p = s.locate(e.position, w);
                if !s.busy && s.cursor != p {
                    s.advance(p);
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e, w, cx| s.release(e, w, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e, w, cx| s.release(e, w, cx)),
            )
            .child(picture(backdrop, scale, (0, 0)));
        let mut root = div()
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(dj_visual::FONT)
            .text_size(kit::font(0.))
            .text_color(rgb(t.text))
            .track_focus(&self.focus)
            .capture_key_down(cx.listener(|s, e, w, cx| s.keyboard(e, w, cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, w, cx| s.action(Action::Cancel, w, cx)),
            );
        let shade = rgba(0x0813228c);
        if let Some(a) = self.selection {
            let (l, top, r, b) = (
                a.x as f32 * sx,
                a.y as f32 * sy,
                a.r as f32 * sx,
                a.b as f32 * sy,
            );
            let mut patch = place(l, top, r - l, b - top).overflow_hidden();
            for layer in &self.sheet.layers {
                patch = patch.child(picture(layer, scale, (a.x, a.y)));
            }
            if !self.points.is_empty() {
                patch = patch.child(self.preview(scale, a))
            }
            surface = surface
                .child(patch)
                .child(place(0., 0., vw, top).bg(shade))
                .child(place(0., b, vw, vh - b).bg(shade))
                .child(place(0., top, l, b - top).bg(shade))
                .child(place(r, top, vw - r, b - top).bg(shade))
                .child(
                    place(l - 1., top - 1., r - l + 2., b - top + 2.)
                        .border_2()
                        .border_color(accent),
                );
            for (x, y) in a.handles() {
                surface = surface.child(
                    place(x as f32 * sx - 4., y as f32 * sy - 4., 8., 8.)
                        .bg(rgb(t.panel))
                        .border_2()
                        .border_color(accent)
                        .rounded_sm(),
                );
            }
            let dimensions = format!("{} × {} px", a.w(), a.h());
            surface = surface.child(
                kit::badge(dimensions)
                    .absolute()
                    .left(px(l.min((vw - 140.).max(0.))))
                    .top(px(if top >= 34. { top - 32. } else { top + 8. })),
            );
            root = root.child(surface);
            if let Some(p) = self.writing {
                root = root.child(self.editor(p, scale, vw, vh, cx))
            } else if self.drag.is_none() && !self.busy && !self.hidden {
                let target = 724. + (t.font_size as f32 - 14.).max(0.) * 26.;
                let width = target.min((vw - 16.).max(1.));
                let compact = width < target - 2.;
                let height =
                    f32::from(kit::height(-10)) * 2. + 26. + if compact { 32. } else { 0. };
                let x = (r - width).clamp(8., (vw - width - 8.).max(8.));
                let y = if b + height + 16. <= vh {
                    b + 10.
                } else if top - height - 10. >= 8. {
                    top - height - 10.
                } else {
                    (vh - height - 8.).max(0.)
                };
                root = root.child(
                    self.controls(cx, compact)
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(width)),
                );
            }
        } else {
            surface = surface.child(div().absolute().inset_0().bg(shade));
            root =
                root.child(surface)
                    .child(
                        div()
                            .absolute()
                            .top(px(if my < 90. { (vh - 82.).max(0.) } else { 24. }))
                            .w_full()
                            .flex()
                            .justify_center()
                            .child(kit::card().shadow_lg().py_2().px_4().child(
                                "拖动框选并标注     空格 全屏     Tab 隐藏工具栏     Esc 取消",
                            )),
                    )
                    .child(self.magnifier(mx, my, vw, vh))
        }
        if self.busy || !self.warning.is_empty() {
            root = root.child(
                div()
                    .absolute()
                    .top(px(38.))
                    .w_full()
                    .flex()
                    .justify_center()
                    .child(kit::card().shadow_lg().child(if self.busy {
                        "正在处理截图…".to_string()
                    } else {
                        self.warning.clone()
                    })),
            )
        }
        root
    }
}
