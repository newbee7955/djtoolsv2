use super::{layout::*, *};
use dj_studio::clips::Op as Action;

pub(crate) struct Panel {
    search: Entity<InputState>,
    exclude: Entity<InputState>,
    limit: Entity<InputState>,
    configured: bool,
    settings: bool,
    kind: u8,
    days: u32,
    history: UniformListScrollHandle,
    rows: Vec<dj_studio::clips::Item>,
    query: String,
    epoch: u64,
    load: Option<usize>,
    missing: std::collections::HashSet<u64>,
    thumbs: kit::ImageLru<u64>,
    detail: Option<Arc<Image>>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        cx.observe_window_activation(w, |s, w, cx| {
            if w.is_window_active() {
                s.refresh_clips(cx);
            }
        })
        .detach();
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("搜索文字、来源应用"));
        cx.subscribe(&search, |s, _, event: &InputEvent, cx| {
            if !s.busy && matches!(event, InputEvent::PressEnter { .. }) {
                s.find_clip(0, true, cx)
            }
        })
        .detach();
        Self {
            search,
            exclude: cx.new(|cx| {
                InputState::new(w, cx).placeholder("排除应用，例如 KeePass.exe, Bitwarden.exe")
            }),
            limit: cx.new(|cx| InputState::new(w, cx).placeholder("未置顶数量")),
            configured: false,
            settings: false,
            kind: 0,
            days: 7,
            history: Default::default(),
            rows: vec![],
            query: String::new(),
            epoch: 0,
            load: None,
            missing: Default::default(),
            thumbs: kit::ImageLru::new(4 << 20),
            detail: None,
        }
    }
}
fn when(t: i64) -> String {
    chrono::DateTime::from_timestamp(t, 0)
        .map(|x| {
            x.with_timezone(&chrono::Local)
                .format("%m-%d  %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
fn image_png(body: &str) -> Option<Arc<Image>> {
    STANDARD
        .decode(body)
        .ok()
        .map(|b| Arc::new(Image::from_bytes(ImageFormat::Png, b)))
}
impl Desktop {
    pub(crate) fn received_clips(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &mut self.desk.clips;
        let p = &mut self.desk.clips_panel;
        if !p.configured {
            p.days = v.days;
            p.limit
                .update(cx, |i, cx| i.set_value(v.limit.to_string(), w, cx));
            p.exclude
                .update(cx, |i, cx| i.set_value(v.excluded.join(", "), w, cx));
            p.configured = true;
        }
        let requested = p.load.take();
        let first_changed = (requested.is_some_and(|offset| offset != v.offset))
            || v.offset == 0
                && v.entries
                    .iter()
                    .zip(&p.rows)
                    .any(|(a, b)| a.id != b.id || a.pinned != b.pinned);
        if first_changed
            || v.total < p.rows.len()
            || v.offset > p.rows.len()
            || v.entries
                .iter()
                .zip(p.rows.iter().skip(v.offset))
                .any(|(a, b)| a.id != b.id)
        {
            p.epoch += 1;
            p.history = Default::default();
            p.rows.clear();
            p.thumbs.clear(cx);
            p.missing.clear();
            if v.offset != 0 {
                self.find_clip(0, false, cx);
                return;
            }
        }
        for (i, mut entry) in std::mem::take(&mut v.entries).into_iter().enumerate() {
            let id = entry.id;
            if !self.resting && entry.image && p.thumbs.get(&id).is_none() {
                if let Some(image) =
                    image_png(&entry.thumbnail).filter(|_| !entry.thumbnail.is_empty())
                {
                    p.thumbs.insert(id, image, 104 * 70 * 4, cx)
                } else {
                    p.missing.insert(id);
                }
            }
            entry.thumbnail = String::new();
            if i + v.offset == p.rows.len() {
                p.rows.push(entry);
            } else {
                p.rows[i + v.offset] = entry;
            }
        }
        kit::release_image(&mut p.detail, cx);
        if let Some((e, body)) = &mut v.detail {
            if e.image {
                p.detail = image_png(&std::mem::take(body));
            }
        }
        if requested.is_none() {
            self.notice = v.notice.clone();
        }
    }
    pub(crate) fn refresh_clips(&mut self, cx: &mut Ctx) {
        if !self.busy && self.desk.started && self.desk.clips.detail.is_none() {
            self.clips_dispatch(Action::Refresh, cx)
        }
    }
    pub(crate) fn clips_idle(&mut self, hidden: bool, cx: &mut Ctx) {
        if hidden {
            self.desk.clips_panel.thumbs.clear(cx);
        }
    }
    fn find_clip(&mut self, off: usize, reset: bool, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let p = &mut self.desk.clips_panel;
        if reset {
            p.epoch += 1;
            p.history = Default::default();
            p.rows.clear();
            p.query = p.search.read(cx).value().to_string();
            p.thumbs.clear(cx);
            p.missing.clear();
        }
        p.load = Some(off);
        let op = Action::Search {
            offset: off,
            kind: p.kind,
            query: p.query.clone(),
        };
        self.clips_dispatch(op, cx);
    }
    pub(crate) fn clips_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.clips;
        let p = &self.desk.clips_panel;
        let enabled = v.enabled;
        let pause = v.paused_until > chrono::Utc::now().timestamp();
        let mut head = row()
            .flex_none()
            .flex_wrap()
            .gap_2()
            .child(title("剪贴板历史"))
            .child(badge(if !enabled {
                "记录已关闭".into()
            } else if pause {
                format!("暂停至 {}", when(v.paused_until))
            } else {
                "正在记录".into()
            }))
            .child(div().flex_1())
            .child(small(
                cx,
                "preferences",
                "记录设置",
                p.settings,
                |s, _, cx| {
                    s.desk.clips_panel.settings = !s.desk.clips_panel.settings;
                    cx.notify()
                },
            ))
            .child(small(cx, "reload", "刷新", false, |s, _, cx| {
                s.refresh_clips(cx)
            }));
        if enabled {
            for (min, t) in [(15, "暂停 15 分钟"), (60, "暂停 1 小时"), (0, "立即恢复")]
            {
                if (min == 0) == pause {
                    head = head.child(small(
                        cx,
                        format!("pause-{min}"),
                        t,
                        false,
                        move |s, _, cx| s.clips_dispatch(Action::Pause(min), cx),
                    ))
                }
            }
        }
        head=head.child(btn(cx,"enable",if enabled{"关闭记录"}else{"开启记录"},!enabled,move|s,_,cx|{
        if enabled {s.clips_dispatch(Action::Enable(false),cx)}
        else{s.confirm("开启后，将在本机记录此后复制的文字和图片，关闭标签后继续。剪贴板可能包含密码，请先在记录设置排除敏感应用。确认开启？",cx,|s,_,cx|s.clips_dispatch(Action::Enable(true),cx))}
    }));
        let mut page = col().relative().flex_1().gap_3().p_4().child(head);
        if p.settings {
            let mut days = row().flex_wrap().gap_1().child(label("保留期限"));
            for n in [0, 1, 7, 30, 90] {
                days = days.child(small(
                    cx,
                    format!("days-{n}"),
                    if n == 0 {
                        "不限".into()
                    } else {
                        format!("{n} 天")
                    },
                    p.days == n,
                    move |s, _, cx| {
                        s.desk.clips_panel.days = n;
                        cx.notify()
                    },
                ))
            }
            page=page.child(card().flex_none().gap_2().p_3().child(days)
           .child(row().flex_wrap().child(label("未置顶上限")).child(div().w(px(92.)).child(kit::input(&p.limit)))
           .child(div().flex_1().child(kit::input(&p.exclude)))
           .child(btn(cx,"save-rules","保存规则",true,|s,_,cx|{
                let p=&s.desk.clips_panel;
                let Ok(limit)=p.limit.read(cx).value().trim().parse::<usize>()else{return s.alert("上限应为 1 到 2000",cx)};
                let excluded=p.exclude.read(cx).value().split([',','，',';','；','\n']).map(|v|v.trim().to_owned()).filter(|v|!v.is_empty()).collect();
                let op=Action::Preferences{days:p.days,limit,excluded};
                s.confirm("保存后立即清理超出天数和数量限制的未置顶项。继续？",cx,move|s,_,cx|s.clips_dispatch(op,cx))
           }))).child(hint("按应用程序名排除。文字上限 1 MiB，PNG 上限 4 MiB。已置顶记录不受自动清理影响。")));
        }
        let mut filters = row()
            .flex_wrap()
            .flex_none()
            .gap_1()
            .child(div().flex_1().min_w(px(120.)).child(kit::search(&p.search)))
            .child(btn(cx, "query", "搜索", true, |s, _, cx| {
                s.find_clip(0, true, cx)
            }));
        for (k, name) in [(0, "全部"), (1, "文字"), (2, "图片"), (3, "置顶")] {
            filters = filters.child(small(
                cx,
                format!("kind-{k}"),
                name,
                p.kind == k,
                move |s, _, cx| {
                    s.desk.clips_panel.kind = k;
                    s.find_clip(0, true, cx)
                },
            ))
        }
        page = page.child(filters);
        let list = col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list(
                    "clip-list",
                    p.rows.len() + 1,
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| s.clip_row(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .w_full()
                .min_h_0()
                .track_scroll(&p.history),
            )
            .vertical_scrollbar(&p.history);
        page = page.child(list).child(
            row()
                .flex_none()
                .child(hint(format!("共 {} 条", v.total)))
                .child(div().flex_1())
                .child(small(
                    cx,
                    "clear",
                    "清空未置顶记录",
                    false,
                    |s, _, cx| {
                        s.confirm(
                            "永久清空所有未置顶记录，包括当前筛选范围外的记录？",
                            cx,
                            |s, _, cx| s.clips_dispatch(Action::Clear, cx),
                        )
                    },
                )),
        );
        if let Some((e, body)) = &v.detail {
            let id = e.id;
            let mut modal = card().absolute().inset_4().shadow_lg().occlude().child(
                row()
                    .child(title("记录详情"))
                    .child(hint(when(e.when)))
                    .child(div().flex_1())
                    .child(btn(cx, "copy", "复制", true, move |s, _, cx| {
                        s.clips_dispatch(Action::Copy(id), cx)
                    }))
                    .child(btn(cx, "close", "关闭", false, |s, _, cx| {
                        s.clips_dispatch(Action::Refresh, cx)
                    })),
            );
            if e.image {
                if let Some(pic) = p.detail.clone() {
                    modal = modal.child(
                        img(pic)
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .object_fit(ObjectFit::Contain),
                    )
                }
            } else {
                modal = modal.child(
                    div()
                        .id("full-text")
                        .flex_1()
                        .overflow_y_scrollbar()
                        .child(body.clone()),
                )
            }
            page = page.child(modal)
        }
        page
    }
    fn clip_row(&self, idx: usize, cx: &mut Ctx) -> AnyElement {
        let p = &self.desk.clips_panel;
        let v = &self.desk.clips;
        let epoch = p.epoch;
        let loaded = p.rows.len();
        let failed = !self.busy && p.load.is_some();
        let height = kit::height(52) + px((kit::tokens().font_size - 14).max(0) as f32 * 4.);
        let Some(e) = p.rows.get(idx) else {
            if !self.busy && !failed && v.total == 0 {
                return col()
                    .h(height)
                    .child(kit::empty(
                        if v.enabled {
                            "没有符合条件的记录"
                        } else {
                            "仅记录开启后新复制的内容"
                        },
                        false,
                    ))
                    .child(hint(
                        "记录由当前 Windows 用户加密保存。不会导入已有的系统剪贴板历史。",
                    ))
                    .into_any_element();
            }
            return col()
                .h(height)
                .child(kit::more(
                    cx,
                    "clip-end",
                    loaded,
                    Some(v.total),
                    self.busy || v.detail.is_some(),
                    failed,
                    move |s, _, cx| {
                        let p = &s.desk.clips_panel;
                        if !s.resting
                            && !s.busy
                            && p.epoch == epoch
                            && p.rows.len() == loaded
                            && s.desk.clips.detail.is_none()
                        {
                            s.find_clip(p.load.unwrap_or(loaded), false, cx)
                        }
                    },
                ))
                .into_any_element();
        };
        let id = e.id;
        let pinned = e.pinned;
        let mut line = row()
            .id(format!("item-{id}"))
            .w_full()
            .min_w_0()
            .flex_none()
            .h(height)
            .overflow_hidden()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(rgb(kit::tokens().border))
            .bg(rgb(if pinned {
                kit::tokens().selected
            } else {
                kit::tokens().panel
            }))
            .hover(|d| d.bg(rgb(kit::tokens().hover)));
        if e.image {
            if let Some(pic) = p.thumbs.get(&id) {
                line = line.child(
                    img(pic.clone())
                        .w(px(68.))
                        .h(px(62.))
                        .flex_none()
                        .cursor_pointer()
                        .id(format!("clip-picture-{id}"))
                        .on_click(
                            cx.listener(move |s, _, _, cx| s.clips_dispatch(Action::Open(id), cx)),
                        )
                        .object_fit(ObjectFit::Contain),
                )
            } else if !self.busy && !failed && !p.missing.contains(&id) && v.detail.is_none() {
                line = line
                    .relative()
                    .child(kit::visible(cx, 140., move |s, _, cx| {
                        let p = &s.desk.clips_panel;
                        if !s.resting
                            && !s.busy
                            && p.epoch == epoch
                            && p.load.is_none()
                            && p.thumbs.get(&id).is_none()
                            && s.desk.clips.detail.is_none()
                        {
                            s.find_clip(idx / 24 * 24, false, cx)
                        }
                    }));
            }
        }
        let meta = format!(
            "{}   ·   {}   ·   {} 字节",
            when(e.when),
            if e.app.is_empty() {
                "未知应用"
            } else {
                &e.app
            },
            e.size
        );
        let text = col()
            .id(format!("item-body-{id}"))
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
            .flex_1()
            .min_w_0()
            .gap_1()
            .child(div().line_clamp(2).child(e.preview.clone()))
            .child(hint(meta).truncate())
            .on_click(cx.listener(move |s, _, _, cx| s.clips_dispatch(Action::Open(id), cx)));
        let owner = cx.weak_entity();
        line = line
            .child(text)
            .when(pinned, |d| {
                d.child(kit::glyph("pin", kit::tokens().on_selected, 16.))
            })
            .child(btn(
                cx,
                format!("copy-{id}"),
                "复制",
                false,
                move |s, _, cx| s.clips_dispatch(Action::Copy(id), cx),
            ));
        kit::row_actions(
            line,
            format!("clip-actions-{id}"),
            "记录操作",
            move |menu, _, _| {
                let ingest = owner.clone();
                let remove = owner.clone();
                let open = owner.clone();
                let copy = owner.clone();
                let pin = owner.clone();
                menu.item(kit::menu_item("查看详情", move |_, _, cx| {
                    let _ = open.update(cx, |s, cx| s.clips_dispatch(Action::Open(id), cx));
                }))
                .item(kit::menu_item("复制", move |_, _, cx| {
                    let _ = copy.update(cx, |s, cx| s.clips_dispatch(Action::Copy(id), cx));
                }))
                .item(kit::menu_item(
                    if pinned { "取消置顶" } else { "置顶" },
                    move |_, _, cx| {
                        let _ = pin.update(cx, |s, cx| s.clips_dispatch(Action::Pin(id), cx));
                    },
                ))
                .item(kit::menu_item("收录到知识库…", move |_, _, cx| {
                    let _ = ingest.update(cx, |s, cx| {
                        s.confirm(
                            "将这条内容交给知识库复核？",
                            cx,
                            move |s, _, cx| s.clips_dispatch(Action::Ingest(id), cx),
                        )
                    });
                }))
                .separator()
                .item(kit::menu_item("删除记录…", move |_, _, cx| {
                    let _ = remove.update(cx, |s, cx| {
                        s.confirm("删除这条本机记录？", cx, move |s, _, cx| {
                            s.clips_dispatch(Action::Remove(id), cx)
                        })
                    });
                }))
            },
        )
        .into_any_element()
    }
}

use gpui::component::scroll::ScrollableElement as _;
