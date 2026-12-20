use super::*;
use std::time::Instant;

struct Drawer {
    owner: WeakEntity<Desktop>,
    generation: u64,
    focused: FocusHandle,
    collapsed: bool,
    moving: bool,
    can_drop: bool,
    over: bool,
    changed: Instant,
}
impl Desktop {
    pub(crate) fn toggle_stash(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.stash_panel;
        if p.floating {
            p.collapsed = !p.collapsed;
            cx.notify();
            return;
        }
        p.floating = true;
        p.collapsed = false;
        p.generation += 1;
        let generation = p.generation;
        let owner = cx.weak_entity();
        let bounds = Bounds::centered(None, size(px(366.), px(468.)), cx);
        let task = gpui_kit::open_window(
            WindowOptions {
                kind: WindowKind::PopUp,
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                focus: true,
                is_resizable: false,
                ..Default::default()
            },
            cx,
            move |w, cx| {
                w.set_window_title("豆角 · 文件暂存岛");
                cx.new(|cx| Drawer::start(owner, generation, w, cx))
            },
        );
        cx.spawn(async move |this, cx| {
            if task.await.is_err() {
                let _ = this.update(cx, |s, cx| {
                    if generation == s.desk.stash_panel.generation {
                        s.desk.stash_panel.floating = false;
                    }
                    s.alert("无法打开暂存浮窗", cx)
                });
            }
        })
        .detach();
        cx.notify();
    }
}
impl Drawer {
    fn start(
        owner: WeakEntity<Desktop>,
        generation: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focused = cx.focus_handle();
        w.focus(&focused, cx);
        native::pin(w, false);
        let can_drop = owner
            .upgrade()
            .is_some_and(|d| receive::attach(w, d.read(cx).desk.stash_panel.drops.clone()));
        if let Some(d) = owner.upgrade() {
            cx.observe(&d, |_, _, cx| cx.notify()).detach();
        }
        let weak = cx.weak_entity();
        w.on_window_should_close(cx, move |_, cx| {
            let _ = weak.update(cx, |s, cx| s.close(cx));
            true
        });
        cx.spawn_in(w, async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(160))
                .await;
            if this
                .update_in(cx, |s, w, cx| {
                    let valid = s
                        .owner
                        .update(cx, |d, cx| {
                            let p = &mut d.desk.stash_panel;
                            if !p.floating || p.generation != s.generation {
                                return false;
                            }
                            let delay = d.desk.stash.delay;
                            if s.moving && !native::moving() {
                                native::pin(w, p.collapsed);
                                s.moving = false;
                                s.changed = Instant::now();
                            }
                            if !s.moving
                                && s.collapsed
                                && s.over
                                && s.changed.elapsed() >= Duration::from_millis(280)
                            {
                                p.collapsed = false;
                                cx.notify()
                            } else if !s.moving
                                && !s.over
                                && !p.collapsed
                                && !s.collapsed
                                && delay > 0
                                && !d.busy
                                && s.changed.elapsed() >= Duration::from_secs(delay.into())
                            {
                                p.collapsed = true;
                                cx.notify()
                            }
                            if p.collapsed != s.collapsed {
                                s.collapsed = p.collapsed;
                                s.changed = Instant::now();
                                s.over = false;
                                native::pin(w, p.collapsed);
                                cx.notify()
                            }
                            true
                        })
                        .unwrap_or(false);
                    if !valid {
                        w.remove_window()
                    }
                    !valid
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach();
        Self {
            can_drop,
            owner,
            generation,
            focused,
            collapsed: false,
            moving: false,
            over: false,
            changed: Instant::now(),
        }
    }
    fn close(&mut self, cx: &mut Context<Self>) {
        let _ = self.owner.update(cx, |d, cx| {
            let p = &mut d.desk.stash_panel;
            if p.generation == self.generation {
                p.floating = false;
                cx.notify()
            }
        });
    }
    fn control(
        &self,
        id: String,
        text: &'static str,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Desktop, &mut Ctx) + 'static,
    ) -> impl IntoElement {
        kit::control(id, text, kit::Kind::Tab(false)).on_click(cx.listener(move |s, _, _, cx| {
            s.changed = Instant::now();
            let _ = s.owner.update(cx, |d, cx| {
                if !d.busy {
                    action(d, cx)
                }
            });
        }))
    }
}
impl Render for Drawer {
    fn render(&mut self, _w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut page = col()
            .id("drawer")
            .font_family(dj_visual::FONT)
            .text_size(kit::font(0.))
            .size_full()
            .track_focus(&self.focused)
            .border_1()
            .border_color(rgb(kit::tokens().border))
            .bg(rgb(kit::tokens().panel))
            .text_color(rgb(kit::tokens().text))
            .overflow_hidden()
            .on_hover(cx.listener(|s, over, _, _| {
                s.over = *over;
                s.changed = Instant::now()
            }))
            .on_drop(cx.listener(|s, p: &ExternalPaths, _, cx| {
                s.changed = Instant::now();
                let _ = s.owner.update(cx, |d, cx| d.stash_add(paths(p), cx));
            }))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if e.keystroke.modifiers.control && e.keystroke.key == "v" {
                    w.prevent_default();
                    let _ = s.owner.update(cx, |d, cx| d.stash_paste(cx));
                }
            }));
        let Some(owner) = self.owner.upgrade() else {
            return page;
        };
        let d = owner.read(cx);
        let v = d.desk.stash.clone();
        let status = if !self.can_drop {
            "无法注册拖放，可选择文件或粘贴".into()
        } else if d.busy {
            "处理中…".into()
        } else if d.warning {
            d.notice.clone()
        } else {
            format!(
                "{}  ·  {}",
                file_size(v.bytes),
                if v.copy {
                    "独立副本"
                } else {
                    "引用原路径"
                }
            )
        };
        let n = v.items.len();
        let handle = col()
            .id("grip")
            .cursor_pointer()
            .tab_index(0)
            .focus_visible(|d| d.border_2().border_color(gpui::rgb(kit::tokens().focus)))
            .justify_center()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, _| {
                    s.moving = true;
                    s.changed = Instant::now();
                    native::move_window(w)
                }),
            );
        if self.collapsed {
            return page
                .items_center()
                .justify_center()
                .bg(rgb(kit::tokens().selected))
                .child(
                    handle
                        .size_full()
                        .items_center()
                        .gap_1()
                        .child(label("暂").text_color(gpui::rgb(kit::tokens().accent)))
                        .child(label("存").text_color(gpui::rgb(kit::tokens().accent)))
                        .child(label("岛").text_color(gpui::rgb(kit::tokens().accent)))
                        .child(title(n.to_string())),
                );
        }
        page = page
            .p_3()
            .gap_2()
            .child(
                row()
                    .flex_none()
                    .child(
                        handle
                            .flex_1()
                            .child(title(format!("暂存岛  ·  {n}")).text_size(kit::font(3.))),
                    )
                    .child(self.control("fold".into(), "收起", cx, |d, cx| d.toggle_stash(cx)))
                    .child(self.control("close".into(), "关闭", cx, |d, cx| {
                        d.desk.stash_panel.floating = false;
                        cx.notify()
                    })),
            )
            .child(
                row()
                    .flex_none()
                    .gap_1()
                    .child(self.control("pick".into(), "选文件", cx, |d, cx| d.stash_pick(cx)))
                    .child(self.control("paste".into(), "粘贴", cx, |d, cx| d.stash_paste(cx)))
                    .child(self.control("copy".into(), "复制路径", cx, |d, cx| {
                        d.stash_copy_list(cx)
                    }))
                    .child(self.control("zip".into(), "导出 ZIP", cx, |d, cx| d.stash_export(cx))),
            );
        let mut list = col()
            .id("drop-list")
            .gap_1()
            .flex_1()
            .overflow_y_scrollbar();
        if v.items.is_empty() {
            list = list.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .bg(rgb(kit::tokens().selected))
                    .rounded(kit::radius())
                    .child(label("拖入文件或按 Ctrl + V 粘贴"))
                    .child(hint("拖动标题可切换停靠位置")),
            );
        }
        for i in &v.items {
            let id = i.id;
            let owned = i.owned;
            list = list.child(
                row()
                    .flex_none()
                    .border_b_1()
                    .border_color(rgb(kit::tokens().border))
                    .py_2()
                    .gap_1()
                    .child(
                        col()
                            .id(format!("open-{id}"))
                            .flex_1()
                            .gap_1()
                            .cursor_pointer()
                            .tab_index(0)
                            .focus_visible(|d| {
                                d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                            })
                            .child(
                                div()
                                    .text_size(kit::font(0.))
                                    .truncate()
                                    .child(i.title.clone()),
                            )
                            .child(hint(format!("{} · {}", i.kind, file_size(i.bytes))))
                            .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                                if e.click_count() == 2 {
                                    let _ = s
                                        .owner
                                        .update(cx, |d, cx| d.stash_dispatch(Action::Open(id), cx));
                                }
                            })),
                    )
                    .child(native::drag(
                        format!("drag-{id}"),
                        "拖出",
                        vec![i.path.clone()],
                    ))
                    .child(
                        self.control(format!("remove-{id}"), "移除", cx, move |d, cx| {
                            d.stash_remove(id, owned, cx)
                        }),
                    ),
            );
        }
        page = page.child(list);
        if n > 0 {
            page = page.child(
                row()
                    .flex_none()
                    .child(native::drag(
                        "all".into(),
                        "全部拖出",
                        v.items.into_iter().map(|i| i.path).collect(),
                    ))
                    .child(div().flex_1())
                    .child(self.control("clear".into(), "清空", cx, |d, cx| d.stash_clear(cx))),
            );
        }
        page.child(hint(status).line_clamp(2))
    }
}

use gpui::component::scroll::ScrollableElement as _;
