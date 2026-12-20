use super::*;
use dj_studio::album::{Op as AlbumOp, PhotoFilter};

impl Desktop {
    pub(super) fn album_memories_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let cur_gen = a.source_gen;
        let mut page = col().flex_none().gap_4();

        // Map & GPS Backfill (AL-042, AL-043)
        let osm_on = a.osm_tiles_enabled;
        page = page.child(
            card()
                .flex_none()
                .gap_3()
                .child(
                    row()
                        .flex_wrap()
                        .gap_2()
                        .child(title("照片地图与离线足迹"))
                        .child(badge(format!("已有足迹地点 {} 个", a.map_pins.len())))
                        .child(hint(format!("待补全 GPS 照片 {} 张", a.missing_gps_count)))
                        .child(div().flex_1())
                        .child(small(
                            cx,
                            "mem-osm-toggle",
                            if osm_on {
                                "关闭在线底图"
                            } else {
                                "开启在线底图"
                            },
                            osm_on,
                            move |s, _, cx| {
                                s.album_dispatch(AlbumOp::ToggleOsmTiles(!osm_on), cx);
                            },
                        ))
                        .child(btn(
                            cx,
                            "mem-backfill-gps",
                            "补读缺失 GPS 信息",
                            true,
                            move |s, _, cx| {
                                s.album_dispatch(
                                    AlbumOp::BackfillMissingGps {
                                        source_gen: cur_gen,
                                    },
                                    cx,
                                );
                            },
                        )),
                )
                .when(a.map_pins.is_empty(), |d| {
                    d.child(label("暂无带经纬度坐标的照片。"))
                })
                .child(hint(
                    "离线可查看拍摄点和地名。开启在线底图会向 OpenStreetMap 请求可见区域的地图，可能暴露大致位置，不会上传照片。",
                ))
                .child(self.album_map(cx)),
        );

        page
    }

    pub(super) fn album_trips_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let mut page = col().flex_none().gap_3();
        // Trips (AL-044)
        let mut trips_col = col().gap_2();
        for trip in &a.trips {
            let ids = trip.photo_ids.clone();
            trips_col = trips_col.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(badge(format!("{} 张", trip.count)))
                    .flex_none()
                    .py_2()
                    .px_3()
                    .rounded(kit::radius())
                    .bg(rgb(kit::tokens().sidebar))
                    .child(
                        col()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(trip.title.clone()),
                            )
                            .child(hint(format!("{}   —   {}", trip.start_day, trip.end_day))),
                    )
                    .child(small(
                        cx,
                        format!("trip-{}", trip.trip_id),
                        "查看此旅行照片",
                        false,
                        move |s, _, cx| {
                            s.desk.album_panel.tab = dj_studio::album::Tab::Timeline;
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
        page = page.child(
            card()
                .flex_none()
                .gap_2()
                .child(title(format!("旅行分组 ({})", a.trips.len())))
                .when(a.trips.is_empty(), |d| {
                    d.child(label(
                        "在同一城市/区域 48 小时内拍摄多张带 GPS 的照片将自动聚合为旅行。",
                    ))
                })
                .child(trips_col),
        );

        page
    }

    pub(super) fn album_growth_view(&self, cx: &mut Ctx) -> Div {
        let a = &self.desk.album;
        let page = col().flex_none();
        // Family growth timeline (AL-045)
        let mut growth_col = col().gap_2();
        for m in &a.growth {
            let pid = m.person_id;
            let ids = m.photo_ids.clone();
            growth_col = growth_col.child(
                row()
                    .flex_wrap()
                    .gap_2()
                    .child(badge(m.person_name.clone()))
                    .child(label(format!("{} · {} 张", m.age_label, m.count)).flex_1())
                    .child(small(
                        cx,
                        format!("grow-{}-{}", pid, m.age_label),
                        "查看记录",
                        false,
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
        page.child(
            card()
                .flex_none()
                .gap_2()
                .child(title("家庭成员成长时间轴"))
                .when(a.growth.is_empty(), |d| {
                    d.child(label(
                        "在「人物」页中勾选「设为家庭成员」并填写生日即可生成成长时间轴。",
                    ))
                })
                .child(growth_col),
        )
    }
}
