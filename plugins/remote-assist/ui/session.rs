use super::*;

fn picture_box(bounds: Bounds<Pixels>, width: u32, height: u32) -> Option<projection::Picture> {
    projection::Picture::fit(
        f32::from(bounds.size.width),
        f32::from(bounds.size.height),
        width,
        height,
    )
}
fn normalized(
    bounds: Bounds<Pixels>,
    width: u32,
    height: u32,
    pt: Point<Pixels>,
) -> Option<(u16, u16)> {
    picture_box(bounds, width, height)?.normalize(
        f32::from(pt.x - bounds.origin.x),
        f32::from(pt.y - bounds.origin.y),
    )
}
fn jpeg(encoded: String) -> Option<Arc<RenderImage>> {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use image::{codecs::jpeg::JpegDecoder, ImageDecoder};
    if encoded.len() > 2 * 1024 * 1024 {
        return None;
    }
    let data = STANDARD.decode(encoded).ok()?;
    let decoder = JpegDecoder::new(std::io::Cursor::new(data)).ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0 || h == 0 || w > 3840 || h > 3840 || w * h > 3840 * 2160 {
        return None;
    }
    let mut rgba = image::DynamicImage::from_decoder(decoder)
        .ok()?
        .into_rgba8();
    for px in rgba.chunks_exact_mut(4) {
        px.swap(0, 2)
    }
    Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
}
impl Desktop {
    pub(super) fn assist_decode(&mut self, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.assist_panel;
        if p.decoding {
            return;
        }
        let Some((data, width, height)) = p.latest.take() else {
            return;
        };
        let session = p.session.clone();
        let stream_id = p.stream_id;
        let mut reader = p.reader.take();
        p.decoding = true;
        let job = cx.background_executor().spawn(async move {
            if let Some(token) = data.strip_prefix('@') {
                if !reader
                    .as_ref()
                    .is_some_and(|r| r.matches(token, width, height))
                {
                    // Drop any old mapping before opening the replacement session/size.
                    drop(reader.take());
                    reader = surface::Reader::open(token, width, height);
                }
                let bgra = match reader.as_ref().and_then(surface::Reader::copy) {
                    Some(pixels) => pixels,
                    None => {
                        drop(reader);
                        return (None, None);
                    }
                };
                let image = image::RgbaImage::from_raw(width, height, bgra)
                    .map(|img| Arc::new(RenderImage::new(vec![image::Frame::new(img)])));
                (image, reader)
            } else {
                (jpeg(data), None)
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let (image, reader) = job.await;
            let _ = this.update_in(cx, |s, w, cx| {
                let p = &mut s.desk.assist_panel;
                p.decoding = false;
                if p.session == session
                    && p.stream_id == stream_id
                    && viewer(&s.desk.assist)
                    && (width, height) == (s.desk.assist.width, s.desk.assist.height)
                {
                    p.reader = reader;
                    p.decode_error = image.is_none();
                    if let Some(img) = image {
                        // Route local shortcuts here on first frame. Control still
                        // requires the user to explicitly click the picture.
                        if p.image.is_none() && !p.full && !p.options {
                            p.focus.focus(w, cx);
                        }
                        if let Some(old) = p.image.replace(img) {
                            cx.drop_image(old, Some(w))
                        }
                    } else {
                        s.assist_release(cx);
                    }
                    cx.notify();
                } else {
                    drop(reader);
                }
                s.assist_decode(w, cx);
            });
        })
        .detach();
    }
    pub(super) fn assist_release(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.assist_panel;
        if !p.armed {
            return;
        }
        p.armed = false;
        p.modifiers = [false; 3];
        p.buttons = [false; 3];
        p.events.clear();
        if viewer(&self.desk.assist) && self.desk.assist.control {
            p.events.push(Event::Release);
            self.assist_flush(cx);
        }
        cx.notify();
    }
    fn assist_live(&self, w: &Window) -> bool {
        let p = &self.desk.assist_panel;
        role(&self.desk.assist).input(
            p.focus.is_focused(w) && windows::foreground(w),
            p.armed,
            p.image.is_some() && !p.decode_error,
            p.closing,
        )
    }
    fn assist_point(&self, pt: Point<Pixels>) -> Option<(u16, u16)> {
        let v = &self.desk.assist;
        normalized(self.desk.assist_panel.bounds.get(), v.width, v.height, pt)
    }
    fn assist_event(&mut self, event: Event, cx: &mut Ctx) {
        let p = &mut self.desk.assist_panel;
        if p.events.len() >= 96 {
            return self.assist_release(cx);
        }
        if matches!(event, Event::Move(..)) && matches!(p.events.last(), Some(Event::Move(..))) {
            p.events.pop();
        }
        p.events.push(event);
        self.assist_flush(cx);
    }
    fn assist_key(&mut self, key: &Keystroke, down: bool, w: &mut Window, cx: &mut Ctx) {
        if key.key == "f11" || key.key == "escape" {
            if down {
                if key.key == "f11" || self.desk.assist_panel.full {
                    self.assist_full(w, cx)
                } else {
                    self.assist_release(cx)
                }
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        if !self.assist_live(w) {
            return;
        }
        let m = &key.modifiers;
        if m.platform
            || (m.control && matches!(key.key.as_str(), "k" | "w" | "tab"))
            || (m.alt && key.key == "f4")
        {
            self.assist_release(cx);
            return;
        }
        let p = &mut self.desk.assist_panel;
        let now = [m.shift, m.control, m.alt];
        for (i, name) in ["shift", "ctrl", "alt"].iter().enumerate() {
            if now[i] && !p.modifiers[i] {
                p.events.push(Event::Key((*name).into(), true))
            }
        }
        if !matches!(
            key.key.as_str(),
            "shift" | "ctrl" | "control" | "alt" | "meta"
        ) {
            p.events.push(Event::Key(key.key.clone(), down));
        }
        for (i, name) in ["shift", "ctrl", "alt"].iter().enumerate() {
            if p.modifiers[i] && !now[i] {
                p.events.push(Event::Key((*name).into(), false))
            }
        }
        p.modifiers = now;
        if p.events.len() > 96 {
            self.assist_release(cx)
        } else {
            self.assist_flush(cx);
        }
        cx.stop_propagation();
        w.prevent_default();
    }
    fn assist_screen(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.assist_panel;
        let v = &self.desk.assist;
        let cell = p.bounds.clone();
        let entity = cx.weak_entity();
        let mut surface = div()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .relative()
            .overflow_hidden()
            .bg(rgb(kit::tokens().sidebar))
            .track_focus(&p.focus)
            .when(!p.full || p.armed, |el| el.border_2())
            .border_color(rgb(if p.armed {
                kit::tokens().focus
            } else {
                kit::tokens().border
            }))
            .cursor(match v.cursor.as_str() {
                "hand" => CursorStyle::PointingHand,
                "text" => CursorStyle::IBeam,
                "cross" => CursorStyle::Crosshair,
                _ => CursorStyle::Arrow,
            })
            .on_key_down(
                cx.listener(|s, e: &KeyDownEvent, w, cx| s.assist_key(&e.keystroke, true, w, cx)),
            )
            .on_key_up(
                cx.listener(|s, e: &KeyUpEvent, w, cx| s.assist_key(&e.keystroke, false, w, cx)),
            )
            .on_modifiers_changed(cx.listener(|s, e: &ModifiersChangedEvent, w, cx| {
                if !s.assist_live(w) {
                    return;
                }
                let p = &mut s.desk.assist_panel;
                let now = [e.modifiers.shift, e.modifiers.control, e.modifiers.alt];
                for (i, name) in ["shift", "ctrl", "alt"].iter().enumerate() {
                    if p.modifiers[i] && !now[i] {
                        p.events.push(Event::Key((*name).into(), false));
                        p.modifiers[i] = false;
                    }
                }
                s.assist_flush(cx);
            }))
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, w, cx| {
                let p = &mut s.desk.assist_panel;
                if p.full
                    && e.position.y - p.bounds.get().origin.y
                        < px(if p.show_controls { 48. } else { 5. })
                {
                    p.interacted = Instant::now();
                    if !p.show_controls {
                        p.show_controls = true;
                        cx.notify()
                    }
                }
                if s.assist_live(w) {
                    if let Some((x, y)) = s.assist_point(e.position) {
                        s.assist_event(Event::Move(x, y), cx)
                    }
                }
            }))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, w, cx| {
                if s.assist_live(w) {
                    if let Some((x, y)) = s.assist_point(e.position) {
                        let d = f32::from(e.delta.pixel_delta(px(16.)).y);
                        if d != 0. {
                            s.assist_event(Event::Wheel(x, y, if d > 0. { 120 } else { -120 }), cx);
                            cx.stop_propagation()
                        }
                    }
                }
            }));
        for (n, button) in [
            (0, MouseButton::Left),
            (1, MouseButton::Middle),
            (2, MouseButton::Right),
        ] {
            surface = surface
                .on_mouse_down(
                    button,
                    cx.listener(move |s, e: &MouseDownEvent, w, cx| {
                        let Some((x, y)) = s.assist_point(e.position) else {
                            return;
                        };
                        if !s.assist_live(w) {
                            let p = &mut s.desk.assist_panel;
                            p.focus.focus(w, cx);
                            if n == 0
                                && viewer(&s.desk.assist)
                                && s.desk.assist.control
                                && p.image.is_some()
                                && !p.decode_error
                            {
                                p.armed = true;
                                cx.notify()
                            }
                            return;
                        }
                        s.desk.assist_panel.buttons[n as usize] = true;
                        s.assist_event(Event::Button(x, y, n, true), cx);
                    }),
                )
                .on_mouse_up(
                    button,
                    cx.listener(move |s, e: &MouseUpEvent, w, cx| {
                        if s.desk.assist_panel.buttons[n as usize] {
                            s.desk.assist_panel.buttons[n as usize] = false;
                            if s.assist_live(w) {
                                if let Some((x, y)) = s.assist_point(e.position) {
                                    s.assist_event(Event::Button(x, y, n, false), cx);
                                    return;
                                }
                            }
                            s.assist_release(cx)
                        }
                    }),
                )
                .on_mouse_up_out(
                    button,
                    cx.listener(move |s, _: &MouseUpEvent, _, cx| {
                        if s.desk.assist_panel.buttons[n as usize] {
                            s.assist_release(cx)
                        }
                    }),
                );
        }
        if let Some(image) = &p.image {
            surface = surface.child(
                img(image.clone())
                    .absolute()
                    .size_full()
                    .object_fit(ObjectFit::Contain),
            );
            if v.cursor != "hidden" {
                if let Some(area) = picture_box(cell.get(), v.width, v.height) {
                    let (x, y) = area.pointer(v.pointer);
                    let icon = match v.cursor.as_str() {
                        "text" => "Ⅰ",
                        "hand" => "☝",
                        "wait" => "◷",
                        "cross" => "＋",
                        _ => "↖",
                    };
                    surface = surface.child(
                        div()
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .text_color(rgb(kit::tokens().on_accent))
                            .bg(rgb(kit::tokens().accent))
                            .rounded(kit::radius())
                            .child(icon),
                    );
                }
            }
        } else {
            surface = surface.child(kit::empty("正在等待伙伴画面…", true))
        }
        surface.child(
            canvas(
                move |bounds, _, cx| {
                    if cell.replace(bounds) != bounds {
                        cx.defer(move |cx| {
                            let _ = entity.update(cx, |_, cx| cx.notify());
                        })
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
    }
    pub(super) fn assist_session(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.assist_panel;
        let v = &self.desk.assist;
        let msg = if p.decode_error {
            "画面解码失败，已暂停输入"
        } else if !v.control {
            "仅查看"
        } else if p.armed {
            "正在控制 · Esc 释放"
        } else {
            "点击画面聚焦后控制"
        };
        let mut top = toolbar()
            .p_2()
            .bg(rgb(kit::tokens().panel))
            .child(disconnect(cx))
            .child(button(
                cx,
                "session-full",
                if p.full { "退出全屏" } else { "全屏 F11" },
                Kind::Button,
                |s, w, cx| s.assist_full(w, cx),
            ));
        if !p.full || p.show_controls || p.options {
            top = top.child(badge(msg));
            if !v.mobile {
                top = top.child(button(
                    cx,
                    "session-quality",
                    format!("{} · {} 帧", sidebar::tier(v.quality), v.fps),
                    Kind::Tab(p.options && p.pane == 3),
                    |s, _, cx| {
                        s.assist_release(cx);
                        let p = &mut s.desk.assist_panel;
                        p.options = !p.options || p.pane != 3;
                        p.pane = 3;
                        cx.notify();
                    },
                ));
                top = top.child(button(
                    cx,
                    "toggle-side",
                    if p.options && p.pane != 3 {
                        "收起侧栏"
                    } else {
                        "消息与文件"
                    },
                    Kind::Tab(p.options && p.pane != 3),
                    |s, _, cx| {
                        s.assist_release(cx);
                        let p = &mut s.desk.assist_panel;
                        p.options = !p.options || p.pane == 3;
                        if p.pane == 3 {
                            p.pane = 0;
                        }
                        cx.notify()
                    },
                ));
            }
            top = top.child(hint(v.peer.clone()));
        }
        let mut center = row()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .items_stretch()
            .child(self.assist_screen(cx));
        if !v.mobile && p.options {
            center = center.child(
                col()
                    .w(px(308.))
                    .max_w_full()
                    .min_h_0()
                    .id("assist-side")
                    .overflow_y_scrollbar()
                    .child(self.assist_side(cx)),
            )
        }
        let root = col()
            .relative()
            .flex_1()
            .min_h_0()
            .capture_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.key == "f11"
                    || (e.keystroke.key == "escape" && s.desk.assist_panel.full)
                {
                    if !e.is_held {
                        s.assist_full(w, cx);
                    }
                    cx.stop_propagation();
                    w.prevent_default();
                }
            }));
        if p.full {
            root.child(center).when(p.show_controls || p.options, |e| {
                e.child(top.absolute().top_0().left_0().max_w_full().occlude())
            })
        } else {
            root.child(top)
                .child(kit::status(
                    format!(
                        "{}  {} × {}  {}  {}  {}",
                        v.route, v.width, v.height, v.media, v.stats, v.message
                    ),
                    false,
                    p.decode_error,
                ))
                .child(center)
        }
    }
}
