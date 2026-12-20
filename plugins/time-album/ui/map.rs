use super::*;
type Tile = (u32, u32, u32);

const SIDE: f64 = 256.;
#[derive(Default)]
pub(super) struct Atlas {
    center: Option<(f64, f64)>,
    zoom: u32,
    drag: Option<gpui::Point<gpui::Pixels>>,
    missing: HashSet<Tile>,
    requested: HashSet<Tile>,
    online: bool,
    selected: Option<usize>,
    point: Option<(f64, f64)>,
    shown: usize,
    width: f64,
    height: f64,
    places: ScrollHandle,
    points: ScrollHandle,
}

fn wrapped(x: f64, m: &Atlas) -> f64 {
    let center = m.width / 2.;
    x + ((center - x) / m.scale()).round() * m.scale()
}
fn project(lat: f64, lng: f64) -> (f64, f64) {
    (
        (lng + 180.) / 360.,
        (1. - lat
            .clamp(-85.05112878, 85.05112878)
            .to_radians()
            .tan()
            .asinh()
            / std::f64::consts::PI)
            * 0.5,
    )
}
impl Atlas {
    pub(super) fn forget_requests(&mut self) {
        self.requested.clear();
        self.missing.clear();
    }
    fn scale(&self) -> f64 {
        SIDE * (1 << self.zoom) as f64
    }
    fn origin(&self) -> (f64, f64) {
        let (x, y) = self.center.unwrap_or((0.5, 0.5));
        (
            x * self.scale() - self.width / 2.,
            y * self.scale() - self.height / 2.,
        )
    }
    fn tiles(&self) -> Vec<(Tile, f32, f32)> {
        let (x, y) = self.origin();
        let n = 1_i32 << self.zoom;
        let mut out = vec![];
        for i in (x / SIDE).floor() as i32..((x + self.width) / SIDE).ceil() as i32 {
            for j in (y / SIDE).floor() as i32..((y + self.height) / SIDE).ceil() as i32 {
                if j >= 0 && j < n {
                    out.push((
                        (self.zoom, i.rem_euclid(n) as u32, j as u32),
                        (i as f64 * SIDE - x) as f32,
                        (j as f64 * SIDE - y) as f32,
                    ));
                }
            }
        }
        out
    }
    pub(super) fn failed(&mut self, key: Tile) {
        self.missing.insert(key);
    }
}
impl Desktop {
    pub(crate) fn album_layout(&mut self, size: Size<Pixels>) {
        let p = &mut self.desk.album_panel;
        let w = f32::from(size.width);
        let h = f32::from(size.height);
        p.viewport = (w, h);
        if p.tab != AlbumTab::Memories {
            return;
        }
        let side = if w < 720. {
            0.
        } else {
            (w * 0.23).clamp(218., 340.) + 16.
        };
        let width = (w - 74. - side).floor().max(210.) as f64;
        let height = if w < 720. {
            266.
        } else {
            (h - 370.).clamp(290., 840.)
        } as f64;
        let m = &mut p.atlas;
        if m.width != width || m.height != height {
            m.width = width;
            m.height = height;
            self.atlas_sync();
        }
    }

    pub(super) fn atlas_sync(&mut self) {
        if self.resting || self.desk.album_panel.tab != AlbumTab::Memories {
            return;
        }
        let p = &mut self.desk.album_panel;
        let m = &mut p.atlas;
        let a = &self.desk.album;
        if m.width == 0. {
            return;
        }
        if m.center.is_none() {
            let (mut west, mut east, mut north, mut south) = (1_f64, 0_f64, 1_f64, 0_f64);
            for pin in &a.map_pins {
                let (x, y) = project(pin.lat, pin.lng);
                west = west.min(x);
                east = east.max(x);
                north = north.min(y);
                south = south.max(y);
            }
            m.center = Some(((west + east) * 0.5, (north + south) * 0.5));
            m.zoom = if a.map_pins.is_empty() {
                1
            } else {
                (1..=10)
                    .rev()
                    .find(|&level| {
                        let scale = SIDE * (1 << level) as f64;
                        (east - west) * scale < m.width - 48.
                            && (south - north) * scale < m.height - 48.
                    })
                    .unwrap_or(1)
            };
        }
        if m.online != a.osm_tiles_enabled {
            m.online = a.osm_tiles_enabled;
            m.requested.clear();
            m.missing.clear();
        }
        let keys: HashSet<_> = m
            .tiles()
            .into_iter()
            .map(|t| t.0)
            .filter(|key| !p.map_tiles.contains_key(key) && !m.missing.contains(key))
            .collect();
        if keys.is_empty() || keys.is_subset(&m.requested) {
            return;
        }
        m.requested = keys.clone();
        let _ = self.tx.send(Client::Studio(Box::new(Op::Album(Box::new(
            AlbumOp::RequestMapTiles(keys.into_iter().collect()),
        )))));
    }
    fn atlas_zoom(&mut self, delta: i32, cx: &mut Ctx) {
        let m = &mut self.desk.album_panel.atlas;
        m.zoom = (m.zoom as i32 + delta).clamp(1, 14) as u32;
        self.atlas_sync();
        cx.notify();
    }
    fn atlas_focus(&mut self, i: usize, cx: &mut Ctx) {
        if let Some(pin) = self.desk.album.map_pins.get(i) {
            let m = &mut self.desk.album_panel.atlas;
            m.center = Some(project(pin.lat, pin.lng));
            m.selected = Some(i);
            m.points = ScrollHandle::default();
            m.point = None;
            m.shown = 40;
            m.zoom = m.zoom.max(9);
            self.atlas_sync();
            cx.notify();
        }
    }
    pub(super) fn album_map(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.album_panel;
        let m = &p.atlas;
        let pins = &self.desk.album.map_pins;
        let mut controls = row()
            .flex_wrap()
            .gap_2()
            .child(small(cx, "map-minus", "−", false, |s, _, cx| {
                s.atlas_zoom(-1, cx)
            }))
            .child(badge(format!("{} 级", m.zoom)))
            .child(small(cx, "map-plus", "＋", false, |s, _, cx| {
                s.atlas_zoom(1, cx)
            }))
            .child(small(cx, "map-home", "全部照片", false, |s, _, cx| {
                s.desk.album_panel.atlas = Atlas::default();
                s.atlas_sync();
                cx.notify();
            }))
            .child(small(cx, "map-world", "全球", false, |s, _, cx| {
                s.desk.album_panel.atlas = Atlas {
                    center: Some((0.5, 0.5)),
                    zoom: 1,
                    ..Default::default()
                };
                s.atlas_sync();
                cx.notify();
            }))
            .child(hint("拖动平移 · 滚轮缩放 · 点击地点查看照片"));
        let mut map = div()
            .relative()
            .flex_none()
            .rounded(kit::radius())
            .w(px(m.width as f32))
            .h(px(m.height as f32))
            .overflow_hidden()
            .bg(rgb(kit::tokens().selected))
            .on_scroll(cx.listener(|s, e: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                s.atlas_zoom(
                    if e.delta.pixel_delta(px(20.)).y > px(0.) {
                        1
                    } else {
                        -1
                    },
                    cx,
                );
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, e: &MouseDownEvent, _, _| {
                    s.desk.album_panel.atlas.drag = Some(e.position)
                }),
            )
            .on_mouse_move(cx.listener(|s, e: &MouseMoveEvent, _, cx| {
                let m = &mut s.desk.album_panel.atlas;
                if !e.dragging() {
                    m.drag = None;
                    return;
                }
                if let Some(prev) = m.drag.replace(e.position) {
                    let (x, y) = m.center.unwrap_or((0.5, 0.5));
                    m.center = Some((
                        (x - f32::from(e.position.x - prev.x) as f64 / m.scale()).rem_euclid(1.),
                        (y - f32::from(e.position.y - prev.y) as f64 / m.scale()).clamp(0., 1.),
                    ));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|s, _, _, cx| {
                    s.desk.album_panel.atlas.drag = None;
                    s.atlas_sync();
                    cx.notify();
                }),
            );
        let mut missing = false;
        for (key, left, top) in m.tiles() {
            let mut tile = div().absolute().left(px(left)).top(px(top)).size(px(256.));
            if let Some(im) = p.map_tiles.get(&key) {
                tile = tile.child(img(im.clone()).size_full());
            } else {
                missing |= m.missing.contains(&key);
                tile = tile
                    .border_1()
                    .border_color(rgb(kit::tokens().border))
                    .child(hint(format!(
                        "{:.1}°",
                        key.1 as f64 * 360. / (1 << key.0) as f64 - 180.
                    )));
            }
            map = map.child(tile);
        }
        if missing {
            controls = controls
                .child(hint(if m.online {
                    "底图加载失败，坐标仍可用"
                } else {
                    "离线区域暂无缓存"
                }))
                .child(small(cx, "map-retry", "重试", false, |s, _, cx| {
                    let m = &mut s.desk.album_panel.atlas;
                    m.missing.clear();
                    m.requested.clear();
                    s.atlas_sync();
                    cx.notify();
                }));
        }
        let (ox, oy) = m.origin();
        if !m.online || missing {
            // The same population-ordered GeoNames snapshot as the offline geocoder.
            static LABELS: std::sync::LazyLock<Vec<(String, f64, f64)>> =
                std::sync::LazyLock::new(|| {
                    let rows: Vec<(String, f64, f64)> = serde_json::from_str(include_str!(
                        "../../../crates/time-album/assets/places.json"
                    ))
                    .unwrap_or_default();
                    rows.into_iter()
                        .map(|(name, lat, lng)| {
                            let (x, y) = project(lat, lng);
                            (name, x, y)
                        })
                        .collect()
                });
            let mut used: Vec<(f64, f64)> = Vec::new();
            for (name, x, y) in LABELS.iter() {
                let left = wrapped(x * m.scale() - ox, m);
                let top = y * m.scale() - oy;
                if left >= 0.
                    && left < m.width - 98.
                    && (0.0..m.height - 20.).contains(&top)
                    && !used
                        .iter()
                        .any(|&(x, y)| (left - x).abs() < 98. && (top - y).abs() < 22.)
                {
                    used.push((left, top));
                    map = map.child(
                        hint(format!("· {}", short(name, 8)))
                            .absolute()
                            .left(px(left as f32))
                            .top(px(top as f32)),
                    );
                }
            }
        }
        use gpui::component::scroll::{Scrollbar, ScrollbarMode};
        let selected_pin = m.selected.and_then(|i| pins.get(i));
        let scroll = if selected_pin.is_some() {
            &m.points
        } else {
            &m.places
        };
        let mut list = col()
            .id("pin-list")
            .flex_1()
            .pr_3()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .gap_1();
        for (i, pin) in pins.iter().enumerate() {
            let (x, y) = project(pin.lat, pin.lng);
            let left = wrapped(x * m.scale() - ox, m);
            let top = y * m.scale() - oy;

            if (0.0..m.width).contains(&left) && (0.0..m.height).contains(&top) {
                map = map.child(
                    div()
                        .absolute()
                        .left(px((left - 14.).clamp(0., m.width - 40.) as f32))
                        .top(px((top - 14.).clamp(0., m.height - 30.) as f32))
                        .child(small(
                            cx,
                            format!("marker-{i}"),
                            pin.count.to_string(),
                            true,
                            move |s, _, cx| s.atlas_focus(i, cx),
                        )),
                );
            }
            if selected_pin.is_none() {
                list = list.child(
                    row()
                        .id(format!("pin-{i}"))
                        .flex_none()
                        .h(px(40.))
                        .px_3()
                        .gap_2()
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|d| {
                            d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                        })
                        .rounded(kit::radius())
                        .hover(|d| d.bg(rgb(kit::tokens().selected)))
                        .on_click(cx.listener(move |s, _, _, cx| s.atlas_focus(i, cx)))
                        .child(
                            div()
                                .size(px(7.))
                                .rounded_full()
                                .bg(rgb(kit::tokens().accent)),
                        )
                        .child(
                            div()
                                .text_size(kit::font(0.))
                                .font_weight(FontWeight::MEDIUM)
                                .flex_1()
                                .truncate()
                                .child(pin.place_name.clone()),
                        )
                        .child(badge(format!("{} 张", pin.count)))
                        .child(hint("›")),
                );
            }
        }
        if let Some(pin) = m.selected.and_then(|i| pins.get(i)) {
            list = col()
                .id("point-list")
                .flex_1()
                .pr_3()
                .overflow_y_scroll()
                .track_scroll(scroll)
                .gap_1();
            for &(id, lat, lng, ref name) in pin.points.iter().take(m.shown) {
                let pos = project(lat, lng);
                let left = wrapped(pos.0 * m.scale() - ox, m);
                let top = pos.1 * m.scale() - oy;
                if (0.0..m.width).contains(&left) && (0.0..m.height).contains(&top) {
                    map = map.child(
                        div()
                            .absolute()
                            .left(px(left as f32))
                            .top(px(top as f32))
                            .size(px(10.))
                            .rounded_full()
                            .bg(rgb(kit::tokens().danger))
                            .cursor_pointer()
                            .tab_index(0)
                            .focus_visible(|d| {
                                d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                            })
                            .id(format!("gps-{id}"))
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.album_dispatch(AlbumOp::OpenPhoto(id), cx)
                            })),
                    );
                }
                list = list.child(
                    row()
                        .flex_none()
                        .flex_wrap()
                        .rounded(kit::radius())
                        .gap_1()
                        .child(small(
                            cx,
                            format!("locate-{id}"),
                            "定位",
                            m.point == Some((lat, lng)),
                            move |s, _, cx| {
                                let m = &mut s.desk.album_panel.atlas;
                                m.center = Some(pos);
                                m.point = Some((lat, lng));
                                m.zoom = 14;
                                s.atlas_sync();
                                cx.notify();
                            },
                        ))
                        .child(small(
                            cx,
                            format!("preview-{id}"),
                            short(name, if p.viewport.0 < 1170. { 10 } else { 16 }),
                            false,
                            move |s, _, cx| s.album_dispatch(AlbumOp::OpenPhoto(id), cx),
                        )),
                );
            }
            let limit = m.shown;
            let selected = m.selected;
            list = list.child(kit::more(
                cx,
                "map-points",
                limit.min(pin.points.len()),
                Some(pin.points.len()),
                self.busy,
                false,
                move |s, _, cx| {
                    let m = &mut s.desk.album_panel.atlas;
                    if m.shown == limit && m.selected == selected {
                        m.shown += 40;
                        cx.notify()
                    }
                },
            ));
        }
        let caption = if let Some(pin) = selected_pin {
            row()
                .flex_none()
                .child(small(cx, "map-clear", "‹ 地点", true, |s, _, cx| {
                    let m = &mut s.desk.album_panel.atlas;
                    m.selected = None;
                    m.point = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .truncate()
                        .flex_1()
                        .text_size(kit::font(0.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(pin.place_name.clone()),
                )
        } else {
            row()
                .flex_none()
                .h(px(29.))
                .px_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).child("拍摄地点"))
                .child(div().flex_1())
                .child(hint(format!("{} 个地点", pins.len())))
        };
        let panel = col()
            .h(px(m.height as f32))
            .gap_1()
            .bg(rgb(kit::tokens().sidebar))
            .border_1()
            .border_color(rgb(kit::tokens().border))
            .rounded(kit::radius())
            .p_2()
            .child(caption)
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .child(
                col().relative().flex_1().child(list).child(
                    div().absolute().inset_0().child(
                        Scrollbar::vertical(scroll)
                            .id("places-scrollbar")
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout()
                            .styles(|s| {
                                s.track(|s| s.bg(rgb(kit::tokens().background).into()))
                                    .thumb(|s| s.bg(rgb(kit::tokens().focus)))
                                    .thumb_hover(|s| s.bg(rgb(kit::tokens().accent)))
                            }),
                    ),
                ),
            );
        let content = if p.viewport.0 < 720. {
            col()
                .flex_none()
                .gap_3()
                .child(map)
                .child(panel.flex_none())
        } else {
            row().flex_none().gap_4().child(map).child(panel.flex_1())
        };
        let mut page = col()
            .flex_none()
            .gap_2()
            .child(controls)
            .child(content)
            .child(hint(
                "GeoNames CC BY 4.0 · © OpenStreetMap contributors · openstreetmap.org/copyright",
            ));
        if let Some(pin) = m.selected.and_then(|i| pins.get(i)) {
            let ids = pin.photo_ids.clone();
            let (lat, lng) = m.point.unwrap_or((pin.lat, pin.lng));
            page = page.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(label(format!(
                        "{} · {:.4}°, {:.4}°",
                        pin.place_name, lat, lng
                    )))
                    .child(btn(
                        cx,
                        "pin-copy",
                        "复制坐标",
                        false,
                        move |_, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(format!(
                                "{lat:.6}, {lng:.6}"
                            )))
                        },
                    ))
                    .child(btn(
                        cx,
                        "pin-photos",
                        format!("查看 {} 张照片", ids.len()),
                        true,
                        move |s, _, cx| {
                            s.desk.album_panel.tab = AlbumTab::Timeline;
                            s.apply_album_filter(
                                PhotoFilter {
                                    photo_ids: ids.clone(),
                                    ..Default::default()
                                },
                                cx,
                            );
                        },
                    )),
            );
        }
        page
    }
}
