use super::{layout::*, *};
use dj_studio::picture::{Mark, Op as P, Tool as T, XY};
use kit::{group, tool, toolbar, ActionStyle as Style};
use std::{cell::Cell, rc::Rc};
mod capture;
mod snip;
mod surface;

const TOOLS: &[(T, &str, &str)] = &[
    (T::Pan, "平移", "v"),
    (T::Crop, "裁剪", "c"),
    (T::Rect, "矩形", "r"),
    (T::Oval, "椭圆", "o"),
    (T::Arrow, "箭头", "a"),
    (T::Line, "直线", "l"),
    (T::Pen, "画笔", "p"),
    (T::Marker, "荧光笔", "h"),
    (T::Number, "序号", "s"),
    (T::Text, "文字", "t"),
    (T::Block, "马赛克", "m"),
    (T::Blur, "涂抹打码", "b"),
];

pub(crate) struct Panel {
    pub(super) dirty: bool,
    pending_edit: Option<bool>,
    image: Option<Arc<Image>>,
    focus: FocusHandle,
    text: Entity<TextareaState>,
    tool: T,
    points: Vec<XY>,
    fill: bool,
    color: u32,
    size: u32,
    ratio: f32,
    zoom: Option<f32>,
    pan: (f32, f32),
    bounds: Rc<Cell<Bounds<Pixels>>>,
    drag: Option<(f32, f32)>,
    moving: bool,
    space: bool,
    gallery: bool,
    items: Vec<String>,
    thumbs: kit::ImageLru<String>,
    missing: std::collections::HashSet<String>,
    scroll: UniformListScrollHandle,
    epoch: u64,
    load: Option<usize>,
    hotkey: Option<std::sync::mpsc::Sender<()>>,
    hotkey_generation: u64,
    serial: u64,
    shot: Option<u64>,
    transfer: Option<tempfile::TempPath>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            dirty: false,
            pending_edit: None,
            image: None,
            focus: cx.focus_handle(),
            text: cx
                .new(|cx| TextareaState::new(w, cx).placeholder("输入多行文字，再点击画布放置")),
            tool: T::Arrow,
            points: vec![],
            fill: false,
            color: 0xeb3c39,
            size: 5,
            ratio: 0.,
            zoom: None,
            pan: (0., 0.),
            bounds: Default::default(),
            drag: None,
            moving: false,
            space: false,
            gallery: false,
            items: vec![],
            thumbs: kit::ImageLru::new(4 << 20),
            missing: Default::default(),
            scroll: Default::default(),
            epoch: 0,
            load: None,
            hotkey: None,
            hotkey_generation: 0,
            serial: 0,
            shot: None,
            transfer: None,
        }
    }
    // A failed export never clears the tab marker. Only a successful
    // picture response commits the operation's effect on the current canvas.
    pub(super) fn prepare_edit(&mut self, op: &P) {
        self.pending_edit = match op {
            P::Save | P::Export(_) | P::Open(_) | P::Reopen(_) | P::Close => Some(false),
            P::Blank
            | P::Paste(_)
            | P::Screen
            | P::Draw(_)
            | P::Rotate
            | P::Crop(..)
            | P::Flip
            | P::ClearMarks
            | P::Undo
            | P::Redo => Some(true),
            _ => None,
        };
    }
    fn select(&mut self, t: T) {
        self.points.clear();
        self.drag = None;
        self.tool = t;
        self.size = match t {
            T::Number => 20,
            T::Text => 32,
            T::Blur | T::Block => 12,
            T::Marker => 24,
            _ => 5,
        }
    }
    fn set_zoom(&mut self, z: Option<f32>) {
        self.pan = (0., 0.);
        self.zoom = z
    }
}
fn image_data(data: &str) -> Option<Arc<Image>> {
    if data.is_empty() {
        return None;
    }
    STANDARD
        .decode(data)
        .ok()
        .map(|b| Arc::new(Image::from_bytes(ImageFormat::Png, b)))
}
impl Desktop {
    pub(crate) fn picture_idle(&mut self, hidden: bool, cx: &mut Ctx) {
        let p = &mut self.desk.picture_panel;
        if hidden || !p.gallery {
            p.thumbs.clear(cx);
        }
    }
    pub(crate) fn received_picture(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &mut self.desk.picture;
        let p = &mut self.desk.picture_panel;
        p.transfer = None;
        if let Some(dirty) = p.pending_edit.take() {
            p.dirty = dirty && v.width > 0;
        }
        if v.width == 0 {
            kit::release_image(&mut p.image, cx)
        }
        if let Some(bytes) = v.preview.take() {
            kit::release_image(&mut p.image, cx);
            p.image = image_data(&bytes)
        }
        if v.fit {
            p.set_zoom(None);
            p.points.clear();
            p.gallery = false
        }
        let request = p.load.take();
        if !v.items.is_empty() || v.total == 0 {
            let changed = v.offset == 0
                && (request.is_none()
                    || p.items.len() > v.total
                    || v.items
                        .iter()
                        .zip(&p.items)
                        .any(|((name, _), old)| name != old));
            if changed {
                p.epoch += 1;
                p.items.clear();
                p.scroll = Default::default();
                p.thumbs.clear(cx);
                p.missing.clear();
            }
            if v.offset <= p.items.len() && p.gallery {
                for (index, (name, data)) in std::mem::take(&mut v.items).into_iter().enumerate() {
                    if v.offset + index == p.items.len() {
                        p.items.push(name.clone());
                    }
                    if p.items.get(v.offset + index) != Some(&name) {
                        continue;
                    }
                    if self.resting {
                        continue;
                    }
                    if let Some(image) = image_data(&data) {
                        p.thumbs.insert(name, image, 112 * 112 * 4, cx);
                    } else {
                        p.missing.insert(name);
                    }
                }
            }
        }
        if !p.gallery {
            p.thumbs.clear(cx);
            p.items.clear();
            p.missing.clear();
        }
        self.notice = v.message.clone();
        if request.is_none() {
            p.focus.focus(w, cx);
        }
        cx.notify()
    }
    fn import_picture(&mut self, op: P, cx: &mut Ctx) {
        self.desk.picture_panel.shot = None;
        if self.desk.picture.width > 0 {
            self.confirm(
                "替换当前画布？未保存的内容将丢失。",
                cx,
                move |s, _, cx| s.picture_dispatch(op, cx),
            )
        } else {
            self.picture_dispatch(op, cx)
        }
    }
    fn save_picture(&mut self, cx: &mut Ctx) {
        self.pick(Pick::Save("png".into()), cx, |s, path, _, cx| {
            s.picture_dispatch(P::Export(path), cx)
        })
    }
    fn picture_select(&mut self, t: T, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.picture_panel;
        p.select(t);
        if t == T::Text {
            p.text.update(cx, |f, cx| f.focus(w, cx))
        } else {
            p.focus.focus(w, cx)
        }
        cx.notify()
    }
    fn picture_keys(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.picture_panel;
        if self.busy || e.is_held {
            return;
        }
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if key == "escape" {
            p.gallery = false;
            p.thumbs.clear(cx);
            p.shot = None;
            p.space = false;
            p.select(T::Pan);
            p.focus.focus(w, cx);
            self.notice.clear();
            cx.notify();
        } else if !p.focus.is_focused(w) {
            return;
        } else if key == "a" && (m.alt || (m.control && m.shift && p.hotkey.is_none())) {
            self.picture_snip(cx)
        } else if m.control {
            match key {
                "z" if !m.shift => self.picture_dispatch(P::Undo, cx),
                "y" | "z" => self.picture_dispatch(P::Redo, cx),
                "c" => self.picture_dispatch(P::Copy, cx),
                "v" => self.picture_paste(cx),
                "s" if m.shift => self.save_picture(cx),
                "s" => self.picture_dispatch(P::Save, cx),
                _ => return,
            }
        } else if key == "space" {
            p.space = true
        } else if let Some(&(t, _, _)) = TOOLS.iter().find(|x| x.2 == key) {
            self.picture_select(t, w, cx)
        } else {
            return;
        }
        w.prevent_default();
        cx.stop_propagation()
    }
    pub(crate) fn picture_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.picture_panel;
        let v = &self.desk.picture;
        let source = group()
            .child(tool(
                cx,
                "open",
                "folder",
                "打开",
                "选择本地图片",
                if v.width == 0 {
                    Style::Primary
                } else {
                    Style::Normal
                },
                |s, _, cx| {
                    s.pick(Pick::Open, cx, |s, path, _, cx| {
                        s.import_picture(P::Open(path), cx)
                    })
                },
            ))
            .child(tool(
                cx,
                "blank",
                "add",
                "新建",
                "1920 × 1080 空白画布",
                Style::Normal,
                |s, _, cx| s.import_picture(P::Blank, cx),
            ))
            .child(tool(
                cx,
                "paste",
                "paste",
                "粘贴",
                "Ctrl + V",
                Style::Normal,
                |s, _, cx| s.picture_paste(cx),
            ));
        let capture = group()
            .child(tool(
                cx,
                "snip",
                "camera",
                if p.shot.is_some() {
                    "取消截图"
                } else {
                    "划选截图"
                },
                "框选后直接标注 · Alt + A 或 Ctrl + Shift + A",
                Style::toggle(p.shot.is_some()),
                |s, _, cx| {
                    if s.desk.picture_panel.shot.take().is_some() {
                        s.notice.clear();
                        cx.notify();
                    } else {
                        s.picture_snip(cx)
                    }
                },
            ))
            .child(tool(
                cx,
                "full",
                "display",
                "全屏截图",
                "选中鼠标所在的整个屏幕，支持直接标注",
                Style::Normal,
                |s, _, cx| s.picture_full(cx),
            ))
            .child(tool(
                cx,
                "global",
                "keyboard",
                if p.hotkey.is_some() {
                    "全局已开"
                } else {
                    "全局快捷键"
                },
                "切换全局 Ctrl + Shift + A",
                Style::toggle(p.hotkey.is_some()),
                |s, _, cx| s.picture_hotkey(cx),
            ));
        let mut output = group().child(tool(
            cx,
            "gallery",
            "photo",
            "图库",
            "浏览已保存图片",
            Style::toggle(p.gallery),
            |s, _, cx| {
                let p = &mut s.desk.picture_panel;
                p.gallery = !p.gallery;
                if p.gallery {
                    p.epoch += 1;
                    p.scroll = Default::default();
                    p.items.clear();
                    p.missing.clear();
                    p.thumbs.clear(cx);
                    p.load = Some(0);
                    s.picture_dispatch(P::Gallery(0), cx)
                } else {
                    p.thumbs.clear(cx);
                }
                cx.notify()
            },
        ));
        if v.width > 0 {
            output = output
                .child(tool(
                    cx,
                    "copy",
                    "copy",
                    "复制",
                    "Ctrl + C",
                    Style::Normal,
                    |s, _, cx| s.picture_dispatch(P::Copy, cx),
                ))
                .child(tool(
                    cx,
                    "export",
                    "external",
                    "另存为",
                    "Ctrl + Shift + S",
                    Style::Normal,
                    |s, _, cx| s.save_picture(cx),
                ))
                .child(tool(
                    cx,
                    "save",
                    "save",
                    "保存到图库",
                    "Ctrl + S",
                    Style::Primary,
                    |s, _, cx| s.picture_dispatch(P::Save, cx),
                ));
        }
        let header = toolbar().child(source).child(capture).child(output);
        let mut layout = col()
            .size_full()
            .gap_2()
            .p_3()
            .track_focus(&p.focus)
            .on_drop(cx.listener(|s, files: &ExternalPaths, _, cx| {
                if let [path] = files.paths() {
                    s.import_picture(P::Open(path.to_string_lossy().into_owned()), cx)
                } else {
                    s.alert("请拖入一张图片", cx)
                }
            }))
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| s.picture_keys(e, w, cx)))
            .on_key_up(cx.listener(|s, e: &KeyUpEvent, _, _| {
                if e.keystroke.key == "space" {
                    s.desk.picture_panel.space = false
                }
            }))
            .child(header);
        if p.gallery {
            return layout.child(self.picture_gallery(cx));
        }
        if v.width == 0 {
            return layout.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .rounded(kit::radius())
                    .bg(rgb(kit::tokens().sidebar))
                    .child(kit::glyph("photo",kit::tokens().accent,40.))
                    .child(title("拖入图片，或按 Ctrl + V 粘贴"))
                    .child(hint("应用内跨标签截图   Alt + A 或 Ctrl + Shift + A   ·   可在上方开启全局快捷键"))
                    .child(hint("PNG   ·   JPG   ·   WebP   ·   BMP   ·   GIF 首帧"))
                    .child(tool(
                        cx, "start", "folder", "打开本地图片", "", Style::Primary,
                        |s, _, cx| {
                            s.pick(Pick::Open, cx, |s, path, _, cx| {
                                s.import_picture(P::Open(path), cx)
                            })
                        },
                    )),
            );
        }
        let mut tools = toolbar();
        for range in [0..2, 2..6, 6..10, 10..12] {
            let mut section = group();
            for &(t, name, key) in &TOOLS[range] {
                let icon = match t {
                    T::Pan => "pan",
                    T::Crop => "crop",
                    T::Rect => "rect",
                    T::Oval => "oval",
                    T::Arrow => "arrow",
                    T::Line => "line",
                    T::Pen => "pen",
                    T::Marker => "marker",
                    T::Number => "number",
                    T::Text => "text",
                    T::Block => "grid",
                    T::Blur => "blur",
                };
                section = section.child(tool(
                    cx,
                    key,
                    icon,
                    name,
                    key.to_uppercase(),
                    Style::toggle(t == p.tool),
                    move |s, w, cx| s.picture_select(t, w, cx),
                ));
            }
            tools = tools.child(section);
        }
        layout = layout.child(tools).child(self.picture_options(cx));
        if p.tool == T::Text {
            layout = layout.child(kit::textarea(&p.text).h(px(68.)))
        }
        let zoom = p.geometry(v).0;
        let mut zooms = group().child(hint(format!(
            "{} × {}   {:.0}%",
            v.width,
            v.height,
            100. * zoom
        )));
        for (id, title, z) in [
            ("minus", "−", Some((zoom / 1.25).max(0.01))),
            ("plus", "＋", Some((zoom * 1.25).min(16.))),
            ("one", "原大", Some(1.)),
            ("fit", "适应", None),
        ] {
            zooms = zooms.child(small(cx, id, title, p.zoom == z, move |s, _, cx| {
                s.desk.picture_panel.set_zoom(z);
                cx.notify()
            }));
        }
        let mut history = group();
        for (name, icon, op, tip, style) in [
            ("撤销", "undo", P::Undo, "Ctrl + Z", Style::enabled(v.undo)),
            ("重做", "redo", P::Redo, "Ctrl + Y", Style::enabled(v.redo)),
            ("右转", "rotate", P::Rotate, "顺时针旋转 90°", Style::Normal),
            ("翻转", "flip", P::Flip, "水平翻转", Style::Normal),
        ] {
            history = history.child(tool(cx, name, icon, name, tip, style, move |s, _, cx| {
                s.desk.picture_panel.points.clear();
                s.picture_dispatch(op.clone(), cx)
            }));
        }
        let clear = group()
            .child(tool(
                cx,
                "clear",
                "trash",
                "清空标注",
                "保留底图",
                Style::Danger,
                |s, _, cx| {
                    s.desk.picture_panel.points.clear();
                    s.picture_dispatch(P::ClearMarks, cx)
                },
            ))
            .child(tool(
                cx,
                "close",
                "close",
                "清空画布",
                "移除当前图片",
                Style::Danger,
                |s, _, cx| s.import_picture(P::Close, cx),
            ));
        let footer = toolbar().child(zooms).child(history).child(clear);
        layout.child(self.picture_surface(cx)).child(footer)
    }
    fn picture_options(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.picture_panel;
        let mut line = row().flex_wrap().gap_1();
        if p.tool == T::Crop {
            for (name, r) in [
                ("自由", 0.),
                ("1:1", 1.),
                ("4:3", 4. / 3.),
                ("3:4", 0.75),
                ("16:9", 16. / 9.),
                ("9:16", 9. / 16.),
            ] {
                line = line.child(small(cx, name, name, r == p.ratio, move |s, _, cx| {
                    let p = &mut s.desk.picture_panel;
                    p.ratio = r;
                    p.points.clear();
                    cx.notify()
                }))
            }
            if let [a, b] = p.points[..] {
                line = line
                    .child(hint(format!(
                        "{} × {}",
                        (a.0 - b.0).abs(),
                        (a.1 - b.1).abs()
                    )))
                    .child(small(
                        cx,
                        "commit",
                        "确认裁剪",
                        true,
                        move |s, _, cx| s.picture_dispatch(P::Crop(a, b), cx),
                    ))
            }
            return line
                .child(small(cx, "cancel", "取消", false, |s, w, cx| {
                    s.picture_select(T::Pan, w, cx)
                }))
                .child(hint("拖动四角调整"));
        }
        if p.tool == T::Pan {
            return line.child(hint(
                "拖动画布平移   ·   滚轮缩放   ·   使用其他工具时按住空格平移",
            ));
        }
        if !matches!(p.tool, T::Block | T::Blur) {
            for color in [
                0xeb3c39, 0xf78a1f, 0xffdf20, 0x14b878, 0x2381ed, 0x8858e4, 0x151a23, 0xffffff,
            ] {
                line = line.child(
                    div()
                        .id(("color", color as usize))
                        .size(px(22.))
                        .rounded_full()
                        .bg(rgb(color))
                        .border_2()
                        .border_color(rgb(if color == p.color {
                            kit::tokens().accent
                        } else {
                            kit::tokens().border
                        }))
                        .cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|s| s.border_color(rgb(kit::tokens().focus)))
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.desk.picture_panel.color = color;
                            cx.notify()
                        })),
                )
            }
        }
        let sizes = match p.tool {
            T::Text | T::Number => [12, 16, 20, 24, 32, 48, 72, 96],
            T::Marker | T::Block | T::Blur => [4, 8, 12, 16, 24, 32, 48, 64],
            _ => [1, 2, 3, 5, 8, 12, 16, 32],
        };
        line = line.child(hint(match p.tool {
            T::Text => "字号",
            T::Number => "半径",
            T::Blur | T::Block => "粒度",
            _ => "线宽",
        }));
        let weak = cx.weak_entity();
        let size = p.size;
        line = line.child(kit::dropdown(
            "stroke-size",
            format!("{size} px  ▾"),
            move |mut menu, _, _| {
                for n in sizes {
                    let weak = weak.clone();
                    menu = menu.item(
                        kit::menu_item(format!("{n} px"), move |_, _, cx| {
                            let _ = weak.update(cx, |s, cx| {
                                s.desk.picture_panel.size = n;
                                cx.notify()
                            });
                        })
                        .checked(n == size),
                    );
                }
                menu
            },
        ));
        if matches!(p.tool, T::Rect | T::Oval) {
            line = line.child(small(
                cx,
                "fill",
                if p.fill { "填充" } else { "描边" },
                p.fill,
                |s, _, cx| {
                    let p = &mut s.desk.picture_panel;
                    p.fill = !p.fill;
                    cx.notify()
                },
            ))
        }
        if p.tool == T::Number {
            line = line.child(small(
                cx,
                "reset",
                format!("下一个 {} · 重置", self.desk.picture.next),
                false,
                |s, _, cx| s.picture_dispatch(P::ResetNumber, cx),
            ))
        }
        line
    }
    fn picture_gallery(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.picture_panel;
        let v = &self.desk.picture;

        let mut head = row()
            .gap_2()
            .child(badge(format!("本地图库 · {} 张", v.total)))
            .child(small(cx, "back", "返回画布", false, |s, _, cx| {
                s.desk.picture_panel.gallery = false;
                s.desk.picture_panel.thumbs.clear(cx);
                cx.notify()
            }));
        if v.total > 0 {
            let count = v.total;
            head = head.child(small(cx, "all", "清空图库", false, move |s, _, cx| {
                s.confirm(
                    format!("永久删除图库全部 {count} 张图片？"),
                    cx,
                    |s, _, cx| s.picture_dispatch(P::DeleteAll, cx),
                )
            }))
        }
        let list = col()
            .relative()
            .flex_1()
            .min_h_0()
            .child(
                uniform_list(
                    "pictures",
                    p.items.len() + 1,
                    cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                        range.map(|idx| s.gallery_row(idx, cx)).collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .w_full()
                .min_h_0()
                .track_scroll(&p.scroll),
            )
            .vertical_scrollbar(&p.scroll);
        col()
            .flex_1()
            .gap_3()
            .child(head.flex_wrap().flex_none())
            .child(list)
    }
    fn gallery_row(&self, idx: usize, cx: &mut Ctx) -> AnyElement {
        let p = &self.desk.picture_panel;
        let height = kit::height(54);
        let failed = !self.busy && p.load.is_some();
        let loaded = p.items.len();
        let epoch = p.epoch;
        let Some(name) = p.items.get(idx) else {
            return col()
                .h(height)
                .child(kit::more(
                    cx,
                    "gallery-end",
                    loaded,
                    Some(self.desk.picture.total),
                    self.busy,
                    failed,
                    move |s, _, cx| {
                        let p = &mut s.desk.picture_panel;
                        if !s.resting
                            && !s.busy
                            && p.gallery
                            && p.epoch == epoch
                            && p.items.len() == loaded
                        {
                            let off = p.load.unwrap_or(loaded);
                            p.load = Some(off);
                            s.picture_dispatch(P::Gallery(off), cx)
                        }
                    },
                ))
                .into_any_element();
        };
        let mut card = row()
            .gap_1()
            .h(height)
            .overflow_hidden()
            .flex_none()
            .p_2()
            .rounded(kit::radius())
            .bg(rgb(kit::tokens().sidebar));
        if let Some(i) = p.thumbs.get(name) {
            card = card.child(
                img(i.clone())
                    .w(px(78.))
                    .h(px(80.))
                    .object_fit(ObjectFit::Contain),
            )
        } else if !p.missing.contains(name) && !self.busy && !failed {
            let epoch = p.epoch;
            card = card
                .relative()
                .child(kit::visible(cx, 140., move |s, _, cx| {
                    let p = &mut s.desk.picture_panel;
                    if !s.resting
                        && !s.busy
                        && p.gallery
                        && p.epoch == epoch
                        && p.load.is_none()
                        && p.items
                            .get(idx)
                            .is_some_and(|n| p.thumbs.get(n).is_none() && !p.missing.contains(n))
                    {
                        let off = idx / 10 * 10;
                        p.load = Some(off);
                        s.picture_dispatch(P::Gallery(off), cx)
                    }
                }));
        }
        card = card.child(label(name.clone()).flex_1().truncate());
        let (a, b, c) = (name.clone(), name.clone(), name.clone());
        card.child(small(
            cx,
            format!("open{a}"),
            "重开",
            false,
            move |s, _, cx| s.import_picture(P::Reopen(a.clone()), cx),
        ))
        .child(small(
            cx,
            format!("find{b}"),
            "定位",
            false,
            move |s, _, cx| s.picture_dispatch(P::Locate(b.clone()), cx),
        ))
        .child(small(
            cx,
            format!("remove{c}"),
            "删除",
            false,
            move |s, _, cx| {
                let file = c.clone();
                s.confirm(format!("永久删除 {file}？"), cx, move |s, _, cx| {
                    s.picture_dispatch(P::Delete(file), cx)
                })
            },
        ))
        .into_any_element()
    }
}

use gpui::component::scroll::ScrollableElement as _;
