use super::{layout::*, *};
use dj_studio::stash::Op as Action;
use gpui::component::scroll::{Scrollbar, ScrollbarMode};
mod drawer;
mod native;
mod receive;

pub(crate) struct Panel {
    focus: FocusHandle,
    search: Entity<InputState>,
    note: Entity<InputState>,
    key: Entity<InputState>,
    delay: Entity<InputState>,
    filter: &'static str,
    preferences: bool,
    init: bool,
    history: ScrollHandle,
    floating: bool,
    collapsed: bool,
    generation: u64,
    drops: async_channel::Sender<receive::Payload>,
    can_drop: bool,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("查找名称或路径"));
        cx.subscribe(&search, |s, _, _: &InputEvent, cx| {
            s.desk.stash_panel.history = ScrollHandle::default();
            cx.notify()
        })
        .detach();
        let (drops, rx) = async_channel::bounded(2);
        let can_drop = receive::attach(w, drops.clone());
        cx.spawn(async move |owner, cx| {
            while let Ok(payload) = rx.recv().await {
                let mut pending = Some(payload);
                while pending.is_some() {
                    if owner
                        .update(cx, |s, cx| {
                            if !s.busy && s.desk.stash_panel.init {
                                use receive::Payload;
                                s.desk.stash_panel.collapsed = false;
                                match pending.take().unwrap() {
                                    Payload::Files(p) => s.stash_add(p, cx),
                                    Payload::Text(t) => s.stash_dispatch(Action::Text(t), cx),
                                    Payload::Picture(pic) => {
                                        s.stash_dispatch(Action::Png(STANDARD.encode(pic)), cx)
                                    }
                                }
                            }
                        })
                        .is_err()
                    {
                        return;
                    }
                    if pending.is_some() {
                        cx.background_executor()
                            .timer(Duration::from_millis(120))
                            .await;
                    }
                }
            }
        })
        .detach();
        Self {
            focus,
            drops,
            can_drop,
            search,
            note: cx.new(|cx| InputState::new(w, cx).placeholder("输入一段文字，作为 TXT 暂存")),
            key: cx.new(|cx| InputState::new(w, cx).placeholder("例如 Ctrl+Alt+D，留空关闭")),
            delay: cx.new(|cx| InputState::new(w, cx).placeholder("秒")),
            filter: "全部",
            preferences: false,
            init: false,
            history: ScrollHandle::default(),
            floating: false,
            collapsed: false,
            generation: 0,
        }
    }
}
fn file_size(n: u64) -> String {
    if n < 1024 {
        return format!("{n} B");
    }
    let mut v = n as f64 / 1024.;
    for unit in ["KiB", "MiB", "GiB", "TiB"] {
        if v < 1024. {
            return format!("{v:.1} {unit}");
        }
        v /= 1024.;
    }
    format!("{n} B")
}
fn paths(p: &ExternalPaths) -> Vec<String> {
    p.paths().iter().map(|p| p.display().to_string()).collect()
}
impl Desktop {
    pub(crate) fn received_stash(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &self.desk.stash;
        let p = &mut self.desk.stash_panel;
        if !p.init {
            p.key
                .update(cx, |a, cx| a.set_value(v.hotkey.clone(), w, cx));
            p.delay
                .update(cx, |a, cx| a.set_value(v.delay.to_string(), w, cx));
            p.init = true;
        }
        self.notice = v.notice.clone();
    }
    fn stash_add(&mut self, files: Vec<String>, cx: &mut Ctx) {
        if !self.busy && !files.is_empty() {
            self.desk.stash_panel.collapsed = false;
            self.stash_dispatch(Action::Add(files, self.desk.stash.copy), cx);
        }
    }
    fn stash_pick(&mut self, cx: &mut Ctx) {
        self.modal(cx, native::choose, |s, p, _, cx| s.stash_add(p, cx))
    }
    fn stash_paste(&mut self, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        if let Some(clip) = cx.read_from_clipboard() {
            for e in clip.entries() {
                if let ClipboardEntry::ExternalPaths(p) = e {
                    return self.stash_add(paths(p), cx);
                }
                if let ClipboardEntry::Image(pic) = e {
                    if pic.bytes.len() > 7 << 20 {
                        return self.alert("图片超过 7 MiB，请使用文件暂存", cx);
                    }
                    return self.stash_dispatch(Action::Png(STANDARD.encode(&pic.bytes)), cx);
                }
            }
            if let Some(text) = clip.text().filter(|t| !t.trim().is_empty()) {
                return self.stash_dispatch(Action::Text(text), cx);
            }
        }
        self.alert("剪贴板中没有可以暂存的文件、图片或文字", cx)
    }
    fn stash_copy_list(&mut self, cx: &mut Ctx) {
        let text = self
            .desk
            .stash
            .items
            .iter()
            .map(|i| i.path.as_str())
            .collect::<Vec<_>>()
            .join("\r\n");
        if text.is_empty() {
            return self.alert("暂存岛为空", cx);
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.notice = "已复制全部路径".into();
        cx.notify()
    }
    fn stash_export(&mut self, cx: &mut Ctx) {
        self.pick(Pick::Save("zip".into()), cx, |s, p, _, cx| {
            s.stash_dispatch(Action::Export(p), cx)
        })
    }
    fn stash_clear(&mut self, cx: &mut Ctx) {
        self.confirm(
            "清空全部暂存项并删除暂存副本？引用的原文件会保留。",
            cx,
            |s, _, cx| s.stash_dispatch(Action::Clear, cx),
        )
    }
    fn stash_remove(&mut self, id: u64, owned: bool, cx: &mut Ctx) {
        if owned {
            self.confirm(
                "移除这项并删除暂存副本？",
                cx,
                move |s, _, cx| s.stash_dispatch(Action::Remove(id), cx),
            )
        } else {
            self.stash_dispatch(Action::Remove(id), cx)
        }
    }
    pub(crate) fn stash_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.stash_panel;
        let v = &self.desk.stash;
        let mut header = row()
            .flex_none()
            .flex_wrap()
            .child(title("文件暂存岛"))
            .child(badge(format!(
                "{} 项  ·  {}",
                v.items.len(),
                file_size(v.bytes)
            )))
            .child(div().flex_1())
            .child(small(cx, "options", "偏好", p.preferences, |s, _, cx| {
                s.desk.stash_panel.preferences = !s.desk.stash_panel.preferences;
                cx.notify()
            }));
        if p.floating {
            header = header.child(small(cx, "hide", "关闭浮窗", false, |s, _, cx| {
                s.desk.stash_panel.floating = false;
                cx.notify()
            }))
        }
        header = header.child(btn(
            cx,
            "pop",
            if !p.floating {
                "呼出浮窗"
            } else if p.collapsed {
                "展开浮窗"
            } else {
                "收起浮窗"
            },
            true,
            |s, _, cx| s.toggle_stash(cx),
        ));
        let mut page = col()
            .id("shelf")
            .track_focus(&p.focus)
            .p_4()
            .gap_3()
            .flex_1()
            .child(header)
            .on_drop(cx.listener(|s, files: &ExternalPaths, _, cx| s.stash_add(paths(files), cx)))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                let p = &s.desk.stash_panel;
                if e.keystroke.modifiers.control
                    && e.keystroke.key == "v"
                    && ![&p.note, &p.search, &p.key, &p.delay]
                        .iter()
                        .any(|i| i.focus_handle(cx).is_focused(w))
                {
                    w.prevent_default();
                    cx.stop_propagation();
                    s.stash_paste(cx)
                }
            }));
        if !p.can_drop {
            page = page.child(hint("本窗口未能注册增强拖放，可使用选择文件或粘贴。"));
        }
        if p.preferences {
            page = page.child(
                card()
                    .flex_none()
                    .p_3()
                    .gap_2()
                    .child(
                        row()
                            .flex_wrap()
                            .child(label("唤起快捷键"))
                            .child(div().min_w(px(190.)).flex_1().child(kit::input(&p.key)))
                            .child(label("自动收起（秒）"))
                            .child(div().w(px(76.)).child(kit::input(&p.delay)))
                            .child(btn(cx, "save", "保存", true, |s, _, cx| {
                                let p = &s.desk.stash_panel;
                                let Ok(delay) = p.delay.read(cx).value().trim().parse() else {
                                    return s.alert("请输入 0 到 120 秒", cx);
                                };
                                let hotkey = p.key.read(cx).value().trim().to_owned();
                                s.stash_dispatch(
                                    Action::Preferences {
                                        delay,
                                        hotkey,
                                        copy: s.desk.stash.copy,
                                    },
                                    cx,
                                )
                            })),
                    )
                    .child(hint(
                        "插件运行时可用。设为 0 保持展开，拖动浮窗标题可切换屏幕和停靠边。",
                    )),
            );
        }
        let add = row()
            .flex_wrap()
            .child(btn(cx, "pick", "选择文件", true, |s, _, cx| {
                s.stash_pick(cx)
            }))
            .child(btn(cx, "folder", "选择目录", false, |s, _, cx| {
                s.pick(Pick::Directory, cx, |s, p, _, cx| s.stash_add(vec![p], cx))
            }))
            .child(btn(cx, "paste", "从剪贴板粘贴", false, |s, _, cx| {
                s.stash_paste(cx)
            }))
            .child(div().flex_1())
            .child(
                row()
                    .flex_none()
                    .child(label("新加入的文件"))
                    .child(segmented(
                        cx,
                        "stash-copy",
                        ["独立副本", "引用原路径"],
                        usize::from(!v.copy),
                        |s, option, _, cx| {
                            let v = &s.desk.stash;
                            s.stash_dispatch(
                                Action::Preferences {
                                    copy: option == 0,
                                    delay: v.delay,
                                    hotkey: v.hotkey.clone(),
                                },
                                cx,
                            )
                        },
                    )),
            );
        page=page.child(card().p_3().gap_2().flex_none().child(add)
            .child(row().child(div().flex_1().child(kit::input(&p.note))).child(btn(cx,"note","暂存文字",false,|s,_,cx|{
                let text=s.desk.stash_panel.note.read(cx).value().to_string();
                s.stash_dispatch(Action::Text(text),cx)
            }))).child(hint("把文件拖到这里或边缘浮窗。文字和图片会生成本地文件，副本保存在插件数据目录，移除时删除。")));
        let mut filters = row().flex_none().flex_wrap().gap_1();
        for k in ["全部", "文件", "文件夹", "文字", "图片"] {
            filters = filters.child(small(
                cx,
                format!("type-{k}"),
                k,
                p.filter == k,
                move |s, _, cx| {
                    s.desk.stash_panel.filter = k;
                    s.desk.stash_panel.history = ScrollHandle::default();
                    cx.notify()
                },
            ))
        }
        let query = p.search.read(cx).value().trim().to_lowercase();
        let mut list = col()
            .id("items")
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, cx| w.focus(&s.desk.stash_panel.focus, cx)),
            )
            .flex_1()
            .pr_3()
            .gap_2()
            .track_scroll(&p.history)
            .overflow_y_scroll();
        let mut count = 0;
        for i in v.items.iter().filter(|i| {
            (p.filter == "全部" || p.filter == i.kind) && i.path.to_lowercase().contains(&query)
        }) {
            count += 1;
            let id = i.id;
            let owned = i.owned;
            let meta = format!(
                "{}  ·  {}  ·  {}",
                i.kind,
                file_size(i.bytes),
                if owned { "副本" } else { "引用" }
            );
            let mut entry = row()
                .flex_none()
                .p_3()
                .rounded(kit::radius())
                .border_1()
                .border_color(rgb(kit::tokens().border))
                .child(
                    col()
                        .id(format!("item-{id}"))
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|d| {
                            d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                        })
                        .flex_1()
                        .gap_1()
                        .child(
                            row()
                                .child(div().flex_1().truncate().child(i.title.clone()))
                                .child(badge(meta)),
                        )
                        .child(hint(i.path.clone()).truncate())
                        .on_click(cx.listener(move |s, e: &ClickEvent, _, cx| {
                            if e.click_count() == 2 {
                                s.stash_dispatch(Action::Open(id), cx)
                            }
                        })),
                )
                .child(native::drag(
                    format!("drag-{id}"),
                    "拖出",
                    vec![i.path.clone()],
                ));
            if !owned {
                entry = entry.child(small(
                    cx,
                    format!("snapshot-{id}"),
                    "转副本",
                    false,
                    move |s, _, cx| s.stash_dispatch(Action::Duplicate(id), cx),
                ))
            }
            list = list.child(
                entry
                    .child(small(
                        cx,
                        format!("open-{id}"),
                        "打开",
                        false,
                        move |s, _, cx| s.stash_dispatch(Action::Open(id), cx),
                    ))
                    .child(small(
                        cx,
                        format!("loc-{id}"),
                        "定位",
                        false,
                        move |s, _, cx| s.stash_dispatch(Action::Locate(id), cx),
                    ))
                    .child(small(
                        cx,
                        format!("remove-{id}"),
                        "移除",
                        false,
                        move |s, _, cx| s.stash_remove(id, owned, cx),
                    )),
            );
        }
        if count == 0 {
            list = list.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .child(title(if v.items.is_empty() {
                        "拖放文件到这里"
                    } else {
                        "没有匹配项"
                    }))
                    .child(hint("也可以在这里按 Ctrl + V 粘贴")),
            );
        }
        page = page
            .child(
                filters
                    .child(div().flex_1().min_w(px(120.)).child(kit::search(&p.search)))
                    .child(hint(format!("显示 {count} 项"))),
            )
            .child(
                col().flex_1().relative().child(list).child(
                    div().absolute().inset_0().child(
                        Scrollbar::vertical(&p.history)
                            .id("stash-scroll")
                            .mode(ScrollbarMode::Always)
                            .viewport_from_layout(),
                    ),
                ),
            );
        if !v.items.is_empty() {
            page = page.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .child(native::drag(
                        "drag-all".into(),
                        "全部拖出",
                        v.items.iter().map(|x| x.path.clone()).collect(),
                    ))
                    .child(btn(
                        cx,
                        "copy-paths",
                        "复制全部路径",
                        false,
                        |s, _, cx| s.stash_copy_list(cx),
                    ))
                    .child(btn(cx, "export", "导出 ZIP", true, |s, _, cx| {
                        s.stash_export(cx)
                    }))
                    .child(div().flex_1())
                    .child(small(cx, "clear", "清空全部", false, |s, _, cx| {
                        s.stash_clear(cx)
                    })),
            );
        }
        page
    }
}

use gpui::component::scroll::ScrollableElement as _;
