use super::*;
use dj_studio::picture::View as V;
impl Panel {
    pub(super) fn geometry(&self, v: &V) -> (f32, f32, f32) {
        let b = self.bounds.get();
        let (w, h) = (f32::from(b.size.width), f32::from(b.size.height));
        let (iw, ih) = (v.width as f32, v.height as f32);
        let z = self
            .zoom
            .unwrap_or_else(|| ((w - 20.) / iw).min((h - 20.) / ih).clamp(0.001, 1.));
        (
            z,
            (w - iw * z) / 2. + self.pan.0,
            (h - ih * z) / 2. + self.pan.1,
        )
    }
    fn point(&self, pos: Point<Pixels>, v: &V) -> XY {
        let b = self.bounds.get();
        let (z, x, y) = self.geometry(v);
        (
            (((f32::from(pos.x - b.origin.x) - x) / z).round() as i32).clamp(0, v.width as i32),
            (((f32::from(pos.y - b.origin.y) - y) / z).round() as i32).clamp(0, v.height as i32),
        )
    }
    fn advance(&mut self, pos: Point<Pixels>, v: &V) {
        let Some((x, y)) = self.drag else { return };
        if self.moving {
            let (a, b) = (f32::from(pos.x), f32::from(pos.y));
            self.pan.0 += a - x;
            self.pan.1 += b - y;
            self.drag = Some((a, b));
            return;
        }
        let mut end = self.point(pos, v);
        let start = self.points[0];
        if matches!(self.tool, T::Pen | T::Marker | T::Blur) {
            if self.points.len() < 32768 && self.points.last() != Some(&end) {
                self.points.push(end)
            }
            return;
        }
        if self.tool == T::Crop && self.ratio > 0. {
            let dx = end.0 - start.0;
            let dy = end.1 - start.1;
            let w = (dx.abs() as f32).min(dy.abs() as f32 * self.ratio);
            end = (
                start.0 + dx.signum() * w.round() as i32,
                start.1 + dy.signum() * (w / self.ratio).round() as i32,
            )
        }
        self.points.truncate(1);
        self.points.push(end)
    }
}
impl Desktop {
    fn picture_press(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let p = &mut self.desk.picture_panel;
        let v = &self.desk.picture;
        p.focus.focus(w, cx);
        p.drag = Some((e.position.x.into(), e.position.y.into()));
        p.moving = p.tool == T::Pan || p.space;
        if p.moving {
            return;
        }
        let at = p.point(e.position, v);
        if p.tool == T::Crop {
            if let [a, b] = p.points[..] {
                let z = p.geometry(v).0;
                for (pt, opposite) in [
                    (a, b),
                    (b, a),
                    ((a.0, b.1), (b.0, a.1)),
                    ((b.0, a.1), (a.0, b.1)),
                ] {
                    if (pt.0 - at.0).abs().max((pt.1 - at.1).abs()) as f32 * z <= 12. {
                        p.points = vec![opposite, pt];
                        return;
                    }
                }
            }
        }
        p.points = vec![at];
        cx.notify()
    }
    fn picture_release(&mut self, e: &MouseUpEvent, cx: &mut Ctx) {
        let p = &mut self.desk.picture_panel;
        if p.drag.is_none() {
            return;
        }
        p.advance(e.position, &self.desk.picture);
        p.drag = None;
        cx.notify();
        if p.moving || p.tool == T::Crop || self.busy {
            return;
        }
        let mark = Mark {
            points: std::mem::take(&mut p.points),
            tool: p.tool,
            rgb: p.color,
            size: p.size,
            fill: p.fill,
            text: if p.tool == T::Text {
                p.text.read(cx).value().to_string()
            } else {
                String::new()
            },
        };
        if mark.text.len() > 4096 {
            return self.alert("文字不能超过 4096 字节", cx);
        }
        self.picture_dispatch(P::Draw(mark), cx)
    }
    pub(super) fn picture_surface(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.picture_panel;
        let v = &self.desk.picture;
        let (z, x, y) = p.geometry(v);
        let mut surface = div()
            .flex_1()
            .min_h_0()
            .relative()
            .overflow_hidden()
            .bg(rgb(kit::tokens().border))
            .rounded(kit::radius())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, w, cx| s.picture_press(e, w, cx)),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                let p = &mut s.desk.picture_panel;
                if p.drag.is_some() {
                    p.advance(e.position, &s.desk.picture);
                    cx.notify()
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| s.picture_release(e, cx)),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|s, e: &MouseUpEvent, _, cx| s.picture_release(e, cx)),
            )
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                let p = &mut s.desk.picture_panel;
                let (z, _, _) = p.geometry(&s.desk.picture);
                let nz = (z * if e.delta.pixel_delta(px(16.)).y > px(0.) {
                    1.12
                } else {
                    1. / 1.12
                })
                .clamp(0.001, 16.);
                let b = p.bounds.get();
                let ax = f32::from(e.position.x - b.origin.x - b.size.width / 2.);
                let ay = f32::from(e.position.y - b.origin.y - b.size.height / 2.);
                p.pan = (ax - (ax - p.pan.0) * nz / z, ay - (ay - p.pan.1) * nz / z);
                p.zoom = Some(nz);
                cx.notify()
            }));
        if let Some(i) = &p.image {
            surface = surface.child(
                img(i.clone())
                    .absolute()
                    .left(px(x))
                    .top(px(y))
                    .w(px(v.width as f32 * z))
                    .h(px(v.height as f32 * z))
                    .object_fit(ObjectFit::Fill),
            )
        }
        let cell = p.bounds.clone();
        let entity = cx.entity().downgrade();
        let tool = p.tool;
        let dots = p.points.clone();
        let color = if tool == T::Crop { kit::tokens().accent } else { p.color };
        let size = p.size;
        surface.child(
            canvas(
                move |bounds, _, cx| {
                    if cell.replace(bounds) != bounds {
                        cx.defer(move |cx| {
                            let _ = entity.update(cx, |_, cx| cx.notify());
                        })
                    }
                },
                move |bounds, _, w, _| {
                    if dots.len() < 2 {
                        return;
                    }
                    let xy = |(u, v): XY| {
                        point(
                            bounds.origin.x + px(x + z * u as f32),
                            bounds.origin.y + px(y + z * v as f32),
                        )
                    };
                    let a = dots[0];
                    let b = *dots.last().unwrap();
                    let mut path = PathBuilder::stroke(px(if matches!(tool, T::Crop | T::Block) {
                        2.
                    } else {
                        (size as f32 * z).max(1.)
                    }));
                    path.move_to(xy(a));
                    match tool {
                        T::Rect | T::Block | T::Crop => {
                            for pt in [(a.0, b.1), b, (b.0, a.1), a] {
                                path.line_to(xy(pt));
                                if tool == T::Crop {
                                    let pt = xy(pt);
                                    w.paint_quad(fill(
                                        Bounds::new(
                                            point(pt.x - px(4.), pt.y - px(4.)),
                                            gpui::size(px(8.), px(8.)),
                                        ),
                                        rgb(color),
                                    ))
                                }
                            }
                        }
                        T::Oval => {
                            for j in 0..=64 {
                                let theta = j as f32 * std::f32::consts::TAU / 64.;
                                let pt = xy((
                                    (((a.0 + b.0) as f32 + (a.0 - b.0) as f32 * theta.cos()) / 2.)
                                        as _,
                                    (((a.1 + b.1) as f32 + (a.1 - b.1) as f32 * theta.sin()) / 2.)
                                        as _,
                                ));
                                if j == 0 {
                                    path.move_to(pt)
                                } else {
                                    path.line_to(pt)
                                }
                            }
                        }
                        _ => {
                            for &pt in &dots[1..] {
                                path.line_to(xy(pt))
                            }
                        }
                    }
                    if let Ok(path) = path.build() {
                        w.paint_path(path, rgb(color))
                    }
                },
            )
            .absolute()
            .size_full(),
        )
    }
}
