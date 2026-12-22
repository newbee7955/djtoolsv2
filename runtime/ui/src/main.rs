#![windows_subsystem = "windows"]
// The runtime consumes generic controls. It has no plugin IDs, data stores,
// command implementations, model access or application routes.
extern crate gpui_kit as gpui;
#[path = "../../dock.rs"]
mod dock;
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_surface::{Button as Control, Event as Action, Message, Screen, API};
use gpui_kit::{
    component::{
        input::{Input, InputEvent, InputState, Textarea, TextareaState},
        Theme, ThemeMode,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    collections::HashMap,
    sync::{mpsc, Arc},
};
#[path = "../../../plugins/runtime-window/src/dialog.rs"]
mod dialog;
use dialog::Pick;
#[cfg(feature = "perf")]
#[path = "../../../tests/perf/paired14.rs"]
mod paired14;
#[cfg(feature = "perf")]
#[path = "../../../tests/perf/frame.rs"]
mod timing;

mod kit;
use gpui::component::{
    menu::{ContextMenuExt as _, PopupMenu},
    scroll::ScrollableElement as _,
};
use kit::{col, heading, label, row};
struct Desktop {
    handle: AnyWindowHandle,
    pending: Option<dialog::Confirmation>,
    list_scroll: UniformListScrollHandle,
    desk: Box<Screen>,
    tx: mpsc::Sender<Action>,
    seq: u64,
    fields: HashMap<String, Entity<InputState>>,
    search: Entity<InputState>,
    body: Entity<TextareaState>,
    extra: Entity<TextareaState>,
    result: Entity<TextareaState>,
    image: Option<Arc<Image>>,
    busy: bool,
    busy_seq: u64,
    busy_visible: bool,
    running: bool,
    dirty: bool,
    choice: Option<String>,
    paused: bool,
    revision: u64,
    submitted: u64,
    error: String,
}
type Ctx<'a> = Context<'a, Desktop>;
impl Desktop {
    fn new(
        w: &mut Window,
        cx: &mut Ctx,
        desk: Box<Screen>,
        seq: u64,
        tx: mpsc::Sender<Action>,
        rx: async_channel::Receiver<Message>,
    ) -> Self {
        let root = std::env::var("DOUJIAO_PROFILE")
            .ok()
            .and_then(|p| dj_native::profile_dir(&p).ok());
        kit::watch(root, w, cx, |_| {});
        let search = cx.new(|cx| InputState::new(w, cx).placeholder("搜索名称或关键词"));
        cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();
        let mut s = Self {
            pending: None,
            list_scroll: Default::default(),
            desk: Box::default(),
            handle: w.window_handle(),
            tx,
            seq,
            search,
            fields: HashMap::new(),
            body: cx.new(|cx| TextareaState::new(w, cx)),
            extra: cx.new(|cx| TextareaState::new(w, cx)),
            result: cx.new(|cx| TextareaState::new(w, cx)),
            image: None,
            busy: false,
            busy_seq: 0,
            busy_visible: false,
            running: false,
            dirty: false,
            choice: None,
            paused: false,
            revision: 0,
            submitted: 0,
            error: String::new(),
        };
        for field in [&s.body, &s.extra] {
            cx.subscribe_in(field, w, |s, _, e: &InputEvent, w, cx| {
                if matches!(e, InputEvent::Change) {
                    s.revision = s.revision.wrapping_add(1);
                    if s.desk.editor.as_ref().is_some_and(|ed| ed.live) {
                        s.schedule(false, cx);
                    }
                    if !s.dirty {
                        s.dirty = true;
                        kit::release_image(&mut s.image, cx);
                        s.result.update(cx, |f, cx| f.set_value("", w, cx));
                    }
                    cx.notify()
                }
            })
            .detach();
        }
        s.receive(seq, desk, w, cx);
        cx.spawn_in(w, async move |this, cx| {
            while let Ok(msg) = rx.recv().await {
                if this
                    .update_in(cx, |s, w, cx| match msg {
                        Message::View {
                            seq,
                            screen,
                            api: API,
                        } if seq > s.seq => s.receive(seq, screen, w, cx),
                        Message::View { screen, seq, .. }
                            if screen.idle && seq == s.seq && dock::hidden() && !s.busy =>
                        {
                            if let Some(image) = &s.image {
                                image.clone().remove_asset(cx)
                            }
                            dock::release_free_blocks();
                        }
                        // The profile watcher owns cosmetics, including legacy theme patches.
                        Message::Focus => dock::activate(w),
                        Message::Quit => w.remove_window(),
                        _ => {}
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update_in(cx, |_, w, _| w.remove_window());
        })
        .detach();
        s
    }
    fn receive(&mut self, seq: u64, mut screen: Box<Screen>, w: &mut Window, cx: &mut Ctx) {
        let changed = self.submitted != self.revision;
        self.busy = false;
        self.busy_seq = self.busy_seq.wrapping_add(1);
        self.busy_visible = false;
        self.running = false;
        self.seq = seq;
        self.error.clear();
        if let Some(cursor) = &screen.cursor {
            if self
                .desk
                .cursor
                .as_ref()
                .is_some_and(|old| old.epoch == cursor.epoch)
            {
                if cursor.offset <= self.desk.rows.len()
                    && cursor.offset.saturating_add(screen.rows.len()) <= cursor.total
                {
                    let mut retained = std::mem::take(&mut self.desk.rows);
                    if let Some(i) = self.desk.cursor.as_ref().and_then(|c| c.selected) {
                        if let Some(row) = retained.get_mut(i) {
                            row.active = false;
                        }
                    }
                    let end = (cursor.offset + screen.rows.len()).min(retained.len());
                    retained.splice(cursor.offset..end, screen.rows.drain(..));
                    if let Some(row) = cursor.selected.and_then(|i| retained.get_mut(i)) {
                        row.active = true;
                    }
                    screen.rows = retained;
                } else {
                    self.error = "列表已更新，请刷新".into();
                    cx.notify();
                    return;
                }
            } else {
                self.list_scroll = Default::default()
            }
        } else if self.desk.cursor.is_some() {
            self.list_scroll = Default::default()
        }
        w.set_window_title(&format!(
            "豆角 2.0   /   {}   ·   {}",
            screen.title,
            include_str!("../../../release-version.txt").trim()
        ));
        for (spec, _) in &screen.filters {
            if !self.fields.contains_key(&spec.id) {
                let field = cx.new(|cx| InputState::new(w, cx).placeholder(spec.hint.clone()));
                let id = spec.id.clone();
                cx.subscribe_in(&field, w, move |s, _, e: &InputEvent, _, cx| {
                    if !s.busy && matches!(e, InputEvent::PressEnter { .. }) {
                        if let Some((f, _)) = s.desk.filters.iter().find(|(f, _)| f.id == id) {
                            let cmd = f.enter.clone();
                            if !cmd.is_empty() {
                                s.fire(cmd, None, cx)
                            }
                        }
                    }
                })
                .detach();
                self.fields.insert(spec.id.clone(), field);
            }
            self.fields[&spec.id].update(cx, |f, cx| {
                if let Some(value) = &spec.set {
                    f.set_value(value.clone(), w, cx)
                }
                if spec.focus {
                    f.focus(w, cx);
                    if let Some(v) = &spec.set {
                        f.set_selected_range(v.rfind('/').map_or(0, |i| i + 1)..v.len(), cx);
                    }
                }
            });
        }
        if let Some(ed) = screen.editor.as_mut() {
            if let Some((body, extra)) = ed.reset.take() {
                self.body.update(cx, |f, cx| {
                    f.set_placeholder(ed.hint.clone(), w, cx);
                    f.set_value(body, w, cx)
                });
                self.extra.update(cx, |f, cx| f.set_value(extra, w, cx));
                kit::release_image(&mut self.image, cx);
                self.dirty = true;
                self.result.update(cx, |f, cx| f.set_value("", w, cx));
            }
            if let Some(value) = ed.result.take() {
                if changed {
                    self.error = "输入已变更，请重新运行".into();
                } else {
                    kit::release_image(&mut self.image, cx);
                    self.image = value
                        .strip_prefix("data:image/png;base64,")
                        .and_then(|v| STANDARD.decode(v).ok())
                        .map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png)));
                    self.result.update(cx, |f, cx| f.set_value(value, w, cx));
                    self.dirty = false;
                }
            }
        } else if self.desk.editor.is_some() {
            kit::release_image(&mut self.image, cx);
            for field in [&self.body, &self.extra, &self.result] {
                field.update(cx, |f, cx| f.set_value("", w, cx));
            }
        }
        if let Some(encoded) = screen.image.take() {
            kit::release_image(&mut self.image, cx);
            self.image = STANDARD
                .decode(encoded)
                .ok()
                .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes)));
        } else if screen.editor.is_none() {
            kit::release_image(&mut self.image, cx);
        }
        if !changed {
            if let Some(bytes) = screen
                .clipboard_png
                .take()
                .and_then(|s| STANDARD.decode(s).ok())
            {
                cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
                    ImageFormat::Png,
                    bytes,
                )));
            }
        }
        if let Some(text) = screen.clipboard.take() {
            if !changed {
                cx.write_to_clipboard(ClipboardItem::new_string(text))
            } else {
                self.error = "输入已变更，已取消复制".into();
            }
        }
        self.choice = None;
        let switch = self.desk.heading != screen.heading;
        self.desk = screen;
        if switch {
            self.paused = false;
        }
        if self.desk.editor.as_ref().is_some_and(|ed| ed.periodic) && !self.paused {
            self.schedule(true, cx);
        } else if changed && self.desk.editor.as_ref().is_some_and(|ed| ed.live) {
            self.schedule(false, cx);
        }
        cx.notify()
    }
    fn schedule(&self, periodic: bool, cx: &mut Ctx) {
        let (rev, seq) = (self.revision, self.seq);
        cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_millis(if periodic {
                    1000
                } else {
                    280
                }))
                .await;
            let _ = view.update(cx, |s, cx| {
                let Some(ed) = s.desk.editor.as_ref() else {
                    return;
                };
                if s.busy
                    || seq != s.seq
                    || (periodic && (s.paused || !ed.periodic))
                    || (!periodic && (!ed.live || rev != s.revision))
                {
                    return;
                }
                s.fire(ed.run.clone(), None, cx)
            });
        })
        .detach();
    }
    fn fire(&mut self, id: String, path: Option<String>, cx: &mut Ctx) {
        if self.busy || id.is_empty() {
            return;
        }
        let mut e = Action {
            seq: self.seq,
            id,
            path,
            ..Default::default()
        };
        if let Some(choice) = &self.choice {
            e.values.insert("$choice".into(), choice.clone());
        }
        for (field, _) in &self.desk.filters {
            e.values.insert(
                field.id.clone(),
                self.fields[&field.id].read(cx).value().to_string(),
            );
        }
        self.submitted = self.revision;
        if let Some(ed) = &self.desk.editor {
            if e.id == ed.run
                || e.id == "$swap"
                || e.path.is_some() && ed.commands.iter().any(|b| b.id == e.id)
            {
                self.running = true;
                if e.path.is_none() {
                    e.values
                        .insert("input".into(), self.body.read(cx).value().to_string());
                    if e.id == "$swap" {
                        e.values
                            .insert("result".into(), self.result.read(cx).value().to_string());
                    }
                }
                e.values
                    .insert("extra".into(), self.extra.read(cx).value().to_string());
                if e.values.values().map(String::len).sum::<usize>() > 256 * 1024 {
                    self.error = "文本总长度不能超过 256 KiB".into();
                    self.running = false;
                    cx.notify();
                    return;
                }
            }
        }
        self.busy = self.tx.send(e).is_ok();
        if self.busy {
            self.busy_seq = self.busy_seq.wrapping_add(1);
            let seq = self.busy_seq;
            self.busy_visible = false;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(200))
                    .await;
                let _ = this.update(cx, |s, cx| {
                    if s.busy && s.busy_seq == seq && !s.busy_visible {
                        s.busy_visible = true;
                        cx.notify();
                    }
                });
            })
            .detach();
        }
        if self.running {
            cx.notify()
        }
    }
    fn trigger(&mut self, b: Control, w: &mut Window, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        match b.id.as_str() {
            "$copy-image" if self.desk.image_copy => {
                if let Some(image) = &self.image {
                    cx.write_to_clipboard(ClipboardItem::new_image(image));
                    self.desk.notice = "已复制图片".into();
                    cx.notify();
                }
                return;
            }
            "$paste" | "$paste-extra" | "$paste-run" => {
                if let Some(text) = cx
                    .read_from_clipboard()
                    .and_then(|v| v.text())
                    .filter(|s| s.len() <= 256 * 1024)
                {
                    let field = if b.id == "$paste-extra" {
                        &self.extra
                    } else {
                        &self.body
                    };
                    field.update(cx, |f, cx| f.set_value(text, w, cx));
                    self.error.clear();
                    if b.id == "$paste-run" {
                        cx.defer_in(w, |s, _, cx| {
                            if let Some(ed) = &s.desk.editor {
                                s.fire(ed.run.clone(), None, cx)
                            }
                        });
                    }
                } else {
                    self.error = "请复制 256 KiB 以内的文本后重试".into();
                }
                cx.notify();
                return;
            }
            "$timer" => {
                self.paused = !self.paused;
                if !self.paused {
                    self.schedule(true, cx);
                }
                cx.notify();
                return;
            }
            "$color" => {
                use windows_sys::Win32::UI::Controls::Dialogs::*;
                let mut colors = [0u32; 16];
                let mut pick = CHOOSECOLORW::default();
                pick.lStructSize = std::mem::size_of::<CHOOSECOLORW>() as u32;
                pick.lpCustColors = colors.as_mut_ptr();
                pick.Flags = CC_FULLOPEN | CC_RGBINIT;
                if let Ok(hex) = u32::from_str_radix(
                    self.body.read(cx).value().trim().trim_start_matches('#'),
                    16,
                ) {
                    pick.rgbResult = hex.swap_bytes() >> 8;
                }
                if unsafe { ChooseColorW(&mut pick) } != 0 {
                    let hex = format!("#{:06x}", pick.rgbResult.swap_bytes() >> 8);
                    self.body.update(cx, |f, cx| f.set_value(hex, w, cx));
                    cx.notify();
                }
                return;
            }
            _ => (),
        }
        // Selection is acknowledged by the controller even if no tool runs.
        // It persists only the command ID, never the contents of the editor.
        self.activate(b, cx)
    }
    fn activate(&mut self, mut b: Control, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        if let Some(msg) = b.confirm.take() {
            self.confirm(msg, cx, move |s, _, cx| s.activate(b, cx));
            return;
        }
        if let Some(pick) = b.pick.take() {
            let kind = match pick.as_str() {
                "folder" => Pick::Directory,
                "open" => Pick::Open,
                _ => Pick::Save(pick),
            };
            self.pick(kind, cx, move |s, path, _, cx| s.fire(b.id, Some(path), cx));
            return;
        }
        self.fire(b.id, None, cx)
    }
    fn button(&self, b: &Control, rail: bool, cx: &Ctx) -> impl IntoElement {
        let action = b.clone();
        let kind = if rail {
            kit::Kind::Navigation(b.primary)
        } else {
            kit::button(b.primary)
        };
        kit::control(b.id.clone(), b.label.clone(), kind)
            .on_click(cx.listener(move |s, _, w, cx| s.trigger(action.clone(), w, cx)))
    }
    fn action_menu(
        &self,
        items: Vec<Control>,
        cx: &Ctx,
    ) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let weak = cx.weak_entity();
        move |mut menu, _, _| {
            for item in &items {
                let weak = weak.clone();
                let item = item.clone();
                menu = menu.item(kit::menu_item(item.label.clone(), move |_, w, cx| {
                    let _ = weak.update(cx, |s, cx| s.trigger(item.clone(), w, cx));
                }));
            }
            menu
        }
    }
    fn controls(&self, buttons: &[Control], cx: &Ctx) -> Div {
        let mut line = row().flex_wrap();
        for b in buttons {
            line = line.child(self.button(b, false, cx));
        }
        line
    }
    fn rail(&self, compact: bool, cx: &Ctx) -> impl IntoElement {
        let query = self.search.read(cx).value().trim().to_lowercase();
        let mut rail = col()
            .w(px(if compact { 180. } else { 216. }))
            .max_w(relative(0.31))
            .h_full()
            .p(px(if compact { 8. } else { 16. }))
            .gap_3()
            .flex_none()
            .border_r_1()
            .border_color(rgb(kit::tokens().border))
            .bg(rgb(kit::tokens().sidebar));
        if !dock::managed() {
            rail = rail.child(
                row()
                    .py_2()
                    .child(
                        row()
                            .justify_center()
                            .rounded(kit::radius())
                            .size(px(34.))
                            .bg(rgb(kit::tokens().accent))
                            .text_color(rgb(kit::tokens().on_accent))
                            .child("豆"),
                    )
                    .child(heading("豆角"))
                    .child(label("2.0")),
            );
        }
        if self.desk.search {
            rail = rail.child(kit::search(&self.search));
        }
        let mut options = col().id("options").overflow_y_scrollbar().gap_1().flex_1();
        for b in &self.desk.nav {
            if b.id.is_empty() {
                options = options.child(label(b.label.clone()).mt_3().mb_1());
                continue;
            }
            if !self.desk.search
                || query.is_empty()
                || b.filter.is_empty()
                || b.filter.contains(&query)
            {
                options = options.child(self.button(b, true, cx))
            }
        }
        rail.child(options)
    }
    fn list(&self, cx: &Ctx) -> AnyElement {
        if self.desk.rows.is_empty() {
            return kit::empty(
                if self.busy {
                    "正在处理…".into()
                } else {
                    self.desk.note.clone()
                },
                self.busy,
            )
            .into_any_element();
        }
        col()
            .flex_1()
            .relative()
            .child(
                uniform_list(
                    "visible-rows",
                    self.desk.rows.len() + usize::from(self.desk.cursor.is_some()),
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range.map(|i| s.line(i, cx)).collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .w_full()
                .min_h_0()
                .track_scroll(&self.list_scroll),
            )
            .vertical_scrollbar(&self.list_scroll)
            .into_any_element()
    }
    fn line(&self, i: usize, cx: &Ctx) -> AnyElement {
        let Some(item) = self.desk.rows.get(i) else {
            if let Some(cursor) = &self.desk.cursor {
                let seq = self.seq;
                let id = cursor.next.clone();
                return div()
                    .h(px(58.))
                    .child(kit::more(
                        cx,
                        "rows-continue",
                        i,
                        Some(cursor.total),
                        self.busy,
                        self.desk.warning,
                        move |s, _, cx| {
                            if seq == s.seq && !id.is_empty() {
                                s.fire(id.clone(), None, cx);
                                cx.notify()
                            }
                        },
                    ))
                    .into_any_element();
            }
            return div().h(px(58.)).into_any_element();
        };
        let id = item.id.clone();
        let mut line = kit::table_row(("line", i), item.active);
        if !item.badge.is_empty() {
            line = line.child(kit::badge(item.badge.clone()));
        }
        line = line.child(
            col()
                .id(("title", i))
                .flex_1()
                .gap_1()
                .when(!id.is_empty(), |d| {
                    kit::interactive(d)
                        .hover(|d| d.text_color(rgb(kit::tokens().accent)))
                        .on_click(cx.listener(move |s, _, _, cx| s.fire(id.clone(), None, cx)))
                })
                .child(div().line_clamp(1).child(item.label.clone()))
                .when(!item.detail.is_empty(), |d| {
                    d.child(label(item.detail.clone()).line_clamp(1))
                }),
        );
        if !item.meta.is_empty() {
            line = line.child(label(item.meta.clone()));
        }
        if !item.actions.is_empty() {
            line = line.child(self.controls(&item.actions, cx));
        }
        let line = line
            .h(kit::height(16) + px((kit::tokens().font_size - 14).max(0) as f32 * 3.))
            .overflow_hidden();
        let mut items: Vec<_> = item.right.iter().cloned().collect();
        items.extend(item.actions.clone());
        if items.is_empty() {
            line.into_any_element()
        } else {
            line.context_menu(self.action_menu(items, cx))
                .into_any_element()
        }
    }

    fn editor(&self, e: &dj_surface::Editor, compact: bool, cx: &Ctx) -> impl IntoElement {
        let mut input = col()
            .flex_1()
            .gap_2()
            .child(
                row()
                    .justify_between()
                    .min_h(kit::height(-7))
                    .child("输入")
                    .child(self.controls(&e.commands, cx)),
            )
            .child(
                col()
                    .flex_1()
                    .child(kit::textarea(&self.body).h(relative(1.))),
            );
        if let Some((name, items)) = e
            .extra_choices
            .as_ref()
            .filter(|(_, v)| (2..=4).contains(&v.len()))
        {
            let value = self.extra.read(cx).value();
            let selected = items
                .iter()
                .position(|s| s.as_str() == value.as_ref())
                .unwrap_or(0);
            let choices = items.clone();
            input = input.child(
                row()
                    .flex_none()
                    .flex_wrap()
                    .child(label(name.clone()))
                    .child(kit::segmented(
                        cx,
                        "editor-extra",
                        items.clone(),
                        selected,
                        move |s, i, w, cx| {
                            s.extra
                                .update(cx, |f, cx| f.set_value(choices[i].clone(), w, cx));
                            cx.notify();
                        },
                    )),
            );
        } else if !e.extra.is_empty() {
            input = input
                .child(label(e.extra.clone()).line_clamp(2).flex_none())
                .child(kit::textarea(&self.extra).h(px(if compact { 60. } else { 96. })));
        }
        let mut output = col().flex_1().gap_2().child(
            row()
                .min_h(kit::height(-7))
                .justify_between()
                .child("结果")
                .when(!self.dirty, |d| d.child(self.controls(&e.output, cx))),
        );
        if e.periodic {
            input = input.child(self.button(
                &dj_surface::btn("$timer", if self.paused { "继续" } else { "暂停" }),
                false,
                cx,
            ));
        }
        if let Some(color) = e.swatch.filter(|_| !self.dirty) {
            output = output.child(
                div()
                    .w_full()
                    .h(px(42.))
                    .rounded(kit::radius())
                    .bg(rgb(color)),
            );
        }
        if !self.dirty && !e.colored.is_empty() {
            let mut block = div()
                .id("colored-result")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_2();
            use dj_surface::Ink;
            let t = kit::tokens();
            for (i, (text, fallback)) in e.colored.iter().enumerate() {
                let ink = match e.ink.get(i) {
                    Some(Ink::Positive) => t.success,
                    Some(Ink::Negative) => t.danger,
                    Some(Ink::Emphasis) => t.accent,
                    Some(Ink::Muted) => t.muted,
                    None => kit::readable(*fallback),
                };
                block = block.child(div().text_color(rgb(ink)).child(text.clone()));
            }
            output = output.child(block);
        } else if let Some(image) = &self.image {
            output = output.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(img(image.clone()).size(px(264.))),
            );
        } else {
            output = output.child(
                col()
                    .flex_1()
                    .child(kit::textarea(&self.result).readonly(true).h(relative(1.))),
            );
        }
        col()
            .gap(if compact { kit::space(0.75) } else { px(16.) })
            .flex_1()
            .min_h_0()
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .child(kit::split("surface-split", input, output)),
            )
            .child(
                row()
                    .child(label("本次窗口"))
                    .child(self.controls(&e.footer, cx)),
            )
    }
    #[cfg(feature = "perf")]
    fn measure_ready(&self) -> bool {
        self.desk.editor.is_some() || self.desk.rows.len() == 120
    }
    #[cfg(feature = "perf")]
    fn measure_event(&mut self, index: usize, w: &mut Window, cx: &mut Ctx) {
        let cmd = if self.desk.editor.is_some() {
            format!("select-{}", (index + 1) % 2)
        } else {
            "refresh-folder".into()
        };
        self.trigger(dj_surface::btn(cmd, ""), w, cx)
    }
}
impl Render for Desktop {
    fn render(&mut self, _window: &mut Window, cx: &mut Ctx) -> impl IntoElement {
        #[cfg(feature = "perf")]
        self.measure(_window, cx);
        let compact = kit::compact_pane(_window.viewport_size());
        let mut top = row()
            .flex_wrap()
            .justify_between()
            .flex_none()
            .child(heading(self.desk.heading.clone()));
        if self.running {
            top = top.child(
                kit::control("cancel", "取消运行", kit::Kind::Primary).on_click(cx.listener(
                    |s, _, _, _| {
                        let _ = s.tx.send(Action {
                            seq: s.seq,
                            id: "$cancel".into(),
                            ..Default::default()
                        });
                    },
                )),
            );
        } else if compact && self.desk.toolbar.len() > 2 {
            let (primary, rest): (Vec<_>, Vec<_>) =
                self.desk.toolbar.iter().cloned().partition(|b| b.primary);
            top = top.child(row().flex_wrap().child(self.controls(&primary, cx)).when(
                !rest.is_empty(),
                |r| {
                    r.child(kit::dropdown(
                        "surface-actions",
                        "更多操作",
                        self.action_menu(rest, cx),
                    ))
                },
            ));
        } else {
            top = top.child(self.controls(&self.desk.toolbar, cx))
        }
        let mut content = col()
            .flex_1()
            .min_w_0()
            .gap(if compact { kit::space(0.75) } else { px(12.) })
            .p(kit::space(if compact { 1.25 } else { 2. }))
            .child(top)
            .when(!compact || self.desk.editor.is_none(), |el| {
                el.child(label(self.desk.subtitle.clone()).line_clamp(2))
            });
        for (field, buttons) in &self.desk.filters {
            content = content.child(
                row()
                    .child(
                        div()
                            .flex_1()
                            .child(kit::input(&self.fields[&field.id]).cleanable(true)),
                    )
                    .child(self.controls(buttons, cx)),
            );
        }
        if !self.desk.menu.is_empty() {
            if self.desk.menu.len() > 4 {
                content =
                    content.child(row().child(self.controls(&self.desk.menu[..3], cx)).child(
                        kit::dropdown(
                            "more-actions",
                            "更多操作 ▾",
                            self.action_menu(self.desk.menu[3..].to_vec(), cx),
                        ),
                    ));
            } else {
                content = content.child(self.controls(&self.desk.menu, cx));
            }
        }
        if let Some(e) = &self.desk.editor {
            content = content.child(self.editor(e, compact, cx));
        } else {
            if let Some(image) = &self.image {
                content = content.child(
                    row()
                        .h(px(218.))
                        .gap_3()
                        .child(
                            img(image.clone())
                                .flex_1()
                                .h_full()
                                .object_fit(ObjectFit::Contain),
                        )
                        .when(self.desk.image_copy, |d| {
                            d.child(self.button(
                                &dj_surface::btn("$copy-image", "复制原图"),
                                false,
                                cx,
                            ))
                        }),
                );
            }
            content = content.child(self.list(cx))
        }
        let msg = if self.busy {
            "正在处理…"
        } else if !self.error.is_empty() {
            &self.error
        } else if !self.desk.notice.is_empty() {
            &self.desk.notice
        } else {
            &self.desk.note
        };
        let bottom = kit::status(
            msg.to_string(),
            self.busy,
            self.desk.warning || !self.error.is_empty(),
        );
        let framed = div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(content)
            .when(self.busy && self.busy_visible, |v| {
                v.child(kit::progress_bar(None))
            });
        let body = kit::root()
            .flex()
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if dock::shortcut(w, e) {
                    w.prevent_default();
                    return;
                }
                if e.keystroke.modifiers.control && e.keystroke.key == "enter" {
                    if let Some(ed) = &s.desk.editor {
                        s.fire(ed.run.clone(), None, cx)
                    }
                }
            }))
            .child(self.rail(compact, cx))
            .child(col().h_full().flex_1().child(framed).child(bottom));
        self.dialog_frame(body, _window, cx)
    }
}
// Rich plugins own a signed view module. The same renderer process and GPUI
// image serve both the surface protocol and native modules, one UI per process.
fn native_view() -> Result<(), String> {
    use std::{env, os::windows::ffi::OsStrExt, path::PathBuf};
    use windows_sys::Win32::System::LibraryLoader::*;
    let dir = PathBuf::from(env::var_os("DOUJIAO_VIEW_DIR").ok_or("缺少插件目录")?);
    let id = env::var("DOUJIAO_ID").map_err(|_| "缺少插件 ID")?;
    let runner = env::current_exe().map_err(|e| e.to_string())?;
    let check = std::time::Instant::now();
    let (path, _pin) = dj_native::lock_view(&dir, &id, runner.parent().ok_or("运行时目录错误")?)
        .map_err(|e| format!("{e:#}"))?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    // SAFETY: signed view.dll, pinned through load, fixed C entry without values
    // crossing the boundary. Keep the module loaded until this process exits.
    unsafe {
        let module = LoadLibraryExW(
            wide.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32 | LOAD_LIBRARY_SEARCH_APPLICATION_DIR,
        );
        if module.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        dj_native::timing::current("view_check_load", check);
        let entry =
            GetProcAddress(module, c"dj_open_view_v1".as_ptr().cast()).ok_or("缺少界面入口")?;
        let open: unsafe extern "C" fn() = std::mem::transmute(entry);
        open();
    }
    Ok(())
}
fn main() {
    #[cfg(feature = "perf")]
    if let Some(mode) = paired14::requested() {
        return paired14::run(mode);
    }
    if std::env::args().nth(1).as_deref() == Some("--native-view-v1") {
        if let Err(error) = native_view() {
            eprintln!("{error}");
            std::process::exit(4)
        }
        return;
    }
    if std::env::args().nth(1).as_deref() != Some("--surface-v1") {
        std::process::exit(2)
    }
    let probe = std::env::var("DOUJIAO_WINDOW_PROBE").as_deref() == Ok("1");
    let mut src = std::io::stdin();
    let Ok(Message::View {
        api: API,
        screen,
        seq,
    }) = dj_surface::read::<Message>(&mut src)
    else {
        std::process::exit(3)
    };
    let (tx, events) = mpsc::channel::<Action>();
    std::thread::spawn(move || {
        let mut out = std::io::stdout().lock();
        for event in events {
            if dj_surface::write(&mut out, &event).is_err() {
                break;
            }
        }
    });
    let (inbox, rx) = async_channel::bounded(6);
    std::thread::spawn(move || {
        let mut src = src.lock();
        while let Ok(m) = dj_surface::read::<Message>(&mut src) {
            if !m.supported() || inbox.send_blocking(m).is_err() {
                break;
            }
        }
    });
    let began = std::time::Instant::now();
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            let options = dock::options(cx, probe);
            dj_native::timing::current("gpui_init", began);
            let task = gpui_kit::open_window(options, cx, move |w, cx| {
                cx.new(move |cx| {
                    let s = Desktop::new(w, cx, screen, seq, tx, rx);
                    dj_native::timing::current("gpui_view", began);
                    dock::register(w);
                    if probe {
                        let ack = s.tx.clone();
                        cx.spawn(async move |_, cx| {
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(180))
                                .await;
                            let _ = ack.send(Action {
                                seq,
                                id: "$ready".into(),
                                ..Default::default()
                            });
                        })
                        .detach()
                    }
                    s
                })
            });
            cx.spawn(async move |cx| {
                if task.await.is_err() {
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        })
}
