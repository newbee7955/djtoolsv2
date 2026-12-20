//! A capture is one temporary editor window. The host only routes the normal
//! capture command, and receives neither the display nor its annotations.
use super::*;
use capture::MinimizedHost;
use pixels::{Area, Sheet};

pub(crate) mod native;
mod output;
mod pixels;
mod render;

type Ui<'a> = Context<'a, Overlay>;
const COLORS: [u32; 8] = [
    0xeb3c39, 0xf7901e, 0xffdd25, 0x18b77a, 0x2084ee, 0x8955de, 0xffffff, 0x151b23,
];

#[derive(Clone, Copy)]
enum Drag {
    Select(XY),
    Move(Area, XY),
    Resize(Area, XY),
    Draw,
}
#[derive(Clone, Copy, PartialEq)]
enum Action {
    Undo,
    Redo,
    Reset,
    Full,
    Copy,
    Done,
    Save,
    Pin,
    Cancel,
}

struct Overlay {
    owner: WeakEntity<Desktop>,
    serial: u64,
    host: Option<MinimizedHost>,
    focus: FocusHandle,
    sheet: Sheet,
    origin: XY,
    selection: Option<Area>,
    drag: Option<Drag>,
    points: Vec<XY>,
    cursor: XY,
    tool: T,
    color: u32,
    width: u32,
    text: Entity<TextareaState>,
    writing: Option<XY>,
    busy: bool,
    hidden: bool,
    warning: String,
}

fn options(bounds: Bounds<Pixels>) -> WindowOptions {
    WindowOptions {
        kind: WindowKind::PopUp,
        titlebar: None,
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        is_resizable: false,
        is_minimizable: false,
        is_movable: false,
        focus: true,
        ..Default::default()
    }
}

pub(super) fn open(
    screen: native::Screen,
    host: Option<MinimizedHost>,
    serial: u64,
    full: bool,
    cx: &mut Ctx,
) {
    let owner = cx.weak_entity();
    let bounds = Bounds::centered(None, size(px(800.), px(560.)), cx);
    let task = gpui_kit::open_window(options(bounds), cx, move |w, cx| {
        w.set_window_title("豆角 · 截图标注");
        let origin = screen.origin;
        native::place(
            w,
            origin,
            screen.pixels.width() as _,
            screen.pixels.height() as _,
        );
        cx.new(|cx: &mut Ui| {
            let focus = cx.focus_handle();
            focus.focus(w, cx);
            if let Some(parent) = owner.upgrade() {
                cx.observe_release_in(&parent, w, |_, _, w, _| w.remove_window())
                    .detach();
                cx.observe_in(&parent, w, move |_, parent, w, cx| {
                    if parent.read(cx).desk.picture_panel.shot != Some(serial) {
                        w.remove_window()
                    }
                })
                .detach();
            }
            cx.on_release(|s, cx| s.clear_owner(cx)).detach();
            let text = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .submit_on_enter(true)
                    .placeholder("输入标注文字，Shift + Enter 换行")
            });
            cx.subscribe_in(&text, w, |s, _, event: &InputEvent, w, cx| {
                if matches!(event, InputEvent::PressEnter { shift: false, .. })
                    && s.writing.is_some()
                {
                    cx.defer_in(w, |s, w, cx| s.commit_text(w, cx));
                }
            })
            .detach();
            let sheet = Sheet::new(screen.pixels);
            Overlay {
                owner,
                serial,
                host,
                focus,
                origin,
                selection: full.then_some(sheet.base.area),
                sheet,
                drag: None,
                points: Vec::new(),
                cursor: (0, 0),
                tool: T::Rect,
                color: COLORS[0],
                width: 4,
                text,
                writing: None,
                busy: false,
                hidden: false,
                warning: String::new(),
            }
        })
    });
    cx.spawn(async move |this, cx| {
        if task.await.is_err() {
            let _ = this.update(cx, |s, cx| s.snip_error(serial, "无法打开截图标注窗口", cx));
        }
    })
    .detach();
}

impl Overlay {
    fn clear_owner(&mut self, cx: &mut App) {
        self.host.take();
        let _ = self.owner.update(cx, |s, cx| {
            if s.desk.picture_panel.shot == Some(self.serial) {
                s.desk.picture_panel.shot = None;
                s.notice.clear();
                cx.notify();
            }
        });
    }
    fn scale(&self, w: &Window) -> (f32, f32) {
        let a = self.sheet.base.area;
        let s = w.viewport_size();
        (
            (f32::from(s.width) / a.w() as f32).max(0.01),
            (f32::from(s.height) / a.h() as f32).max(0.01),
        )
    }
    fn locate(&self, p: Point<Pixels>, w: &Window) -> XY {
        let (sx, sy) = self.scale(w);
        self.sheet.base.area.clip((
            (f32::from(p.x) / sx).round() as _,
            (f32::from(p.y) / sy).round() as _,
        ))
    }
    fn edge(&self, p: XY, w: &Window) -> Option<XY> {
        let a = self.selection?;
        let (sx, sy) = self.scale(w);
        let hit = |x: i32, lo: i32, hi: i32, z: f32| {
            if ((x - lo).abs().min((x - hi).abs()) as f32) * z > 5. {
                0
            } else if (x - lo).abs() < (x - hi).abs() {
                -1
            } else {
                1
            }
        };
        if (p.0 < a.x && (a.x - p.0) as f32 * sx > 5.)
            || (p.0 > a.r && (p.0 - a.r) as f32 * sx > 5.)
            || (p.1 < a.y && (a.y - p.1) as f32 * sy > 5.)
            || (p.1 > a.b && (p.1 - a.b) as f32 * sy > 5.)
        {
            return None;
        }
        let edge = (hit(p.0, a.x, a.r, sx), hit(p.1, a.y, a.b, sy));
        (edge != (0, 0)).then_some(edge)
    }
    fn press(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Ui) {
        if self.busy {
            return;
        }
        if self.writing.is_some() {
            self.commit_text(w, cx);
            return;
        }
        self.focus.focus(w, cx);
        self.warning.clear();
        let p = self.locate(e.position, w);
        self.cursor = p;
        self.points.clear();
        self.drag = match self.selection {
            None => Some(Drag::Select(p)),
            Some(a) if self.edge(p, w).is_some() => Some(Drag::Resize(a, self.edge(p, w).unwrap())),
            Some(a) if !a.contains(p) => None,
            Some(a) if e.click_count == 2 && self.tool != T::Text => {
                self.action(Action::Done, w, cx);
                None
            }
            Some(a) if self.tool == T::Pan => Some(Drag::Move(a, p)),
            Some(_) if self.tool == T::Text => {
                self.writing = Some(p);
                self.text.update(cx, |t, cx| t.set_value("", w, cx));
                // The field is mounted by the next render. Earlier focus is
                // lost to the initial pointer-down dispatch on the canvas.
                cx.on_next_frame(w, |s, w, cx| {
                    if s.writing.is_some() {
                        s.text.update(cx, |t, cx| t.focus(w, cx));
                        cx.notify()
                    }
                });
                None
            }
            Some(_) => {
                self.points.push(p);
                Some(Drag::Draw)
            }
        };
        cx.notify();
    }
    fn advance(&mut self, p: XY) {
        self.cursor = p;
        match self.drag {
            Some(Drag::Select(start)) => self.selection = Some(Area::between(start, p)),
            Some(Drag::Resize(a, edge)) => self.selection = Some(a.resize(edge, p)),
            Some(Drag::Move(a, start)) => {
                self.selection = Some(a.shift((p.0 - start.0, p.1 - start.1), self.sheet.base.area))
            }
            Some(Drag::Draw) => {
                let q = self.selection.unwrap().clip(p);
                if self.tool != T::Pen {
                    self.points.truncate(1)
                }
                if self.points.len() < 32768 && self.points.last() != Some(&q) {
                    self.points.push(q)
                }
            }
            None => {}
        }
    }
    fn release(&mut self, e: &MouseUpEvent, w: &mut Window, cx: &mut Ui) {
        if self.drag.is_none() {
            return;
        }
        self.advance(self.locate(e.position, w));
        let drag = self.drag.take();
        if self.selection.is_some_and(|a| a.w() < 2 || a.h() < 2) {
            self.selection = None
        }
        if matches!(drag, Some(Drag::Draw)) && !self.points.is_empty() {
            let points = std::mem::take(&mut self.points);
            let (x, y) = points[0];
            let (u, v) = *points.last().unwrap();
            if self.tool == T::Pen
                || (points.len() > 1 && (self.tool == T::Arrow || x != u && y != v))
            {
                self.mark(points, String::new());
            }
        }
        cx.notify()
    }
    fn mark(&mut self, points: Vec<XY>, text: String) {
        let Some(a) = self.selection else { return };
        let size = match self.tool {
            T::Text => 14 + self.width * 3,
            T::Block => self.width * 3,
            _ => self.width,
        };
        let m = Mark {
            tool: self.tool,
            points,
            text,
            size,
            fill: false,
            rgb: self.color,
        };
        self.warning = self
            .sheet
            .apply(a, m)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
    }
    fn commit_text(&mut self, w: &mut Window, cx: &mut Ui) {
        if let Some(p) = self.writing {
            let text = self.text.read(cx).value().to_string();
            if !text.trim().is_empty() {
                self.mark(vec![p], text);
                if !self.warning.is_empty() {
                    cx.notify();
                    return;
                }
            }
            self.writing = None;
            self.focus.focus(w, cx);
            cx.notify()
        }
    }
    fn keyboard(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Ui) {
        let key = e.keystroke.key.as_str();
        let m = e.keystroke.modifiers;
        if self.busy || e.is_held {
            return;
        }
        if self.writing.is_some() {
            match key {
                "escape" => {
                    self.writing = None;
                    self.warning.clear();
                    self.focus.focus(w, cx);
                    cx.notify()
                }
                "enter" if !m.shift => self.commit_text(w, cx),
                _ => return,
            }
        } else if key == "escape" {
            self.action(Action::Cancel, w, cx)
        } else if self.drag.is_some() {
            return;
        } else if key == "tab" && self.selection.is_some() {
            self.hidden = !self.hidden;
            cx.notify()
        } else if key == "space" {
            self.action(Action::Full, w, cx)
        } else if self.selection.is_none() {
            if key != "c" || m.control || m.alt {
                return;
            }
            let rgb = self.sheet.pixel(self.cursor);
            let value = if m.shift {
                format!("rgb({}, {}, {})", rgb >> 16, (rgb >> 8) & 255, rgb & 255)
            } else {
                format!("#{rgb:06X}")
            };
            #[cfg(not(feature = "snip-fixture"))]
            cx.write_to_clipboard(ClipboardItem::new_string(value));
            #[cfg(feature = "snip-fixture")]
            if let Ok(root) = crate::bridge::profile_root() {
                let _ = std::fs::write(root.join("SIMULATED-COLOR.txt"), value);
            }
            self.action(Action::Cancel, w, cx)
        } else if m.control {
            self.action(
                match key {
                    "z" if !m.shift => Action::Undo,
                    "y" | "z" => Action::Redo,
                    "c" => Action::Copy,
                    "s" => Action::Save,
                    _ => return,
                },
                w,
                cx,
            )
        } else {
            match key {
                "enter" => self.action(Action::Done, w, cx),
                "f3" => self.action(Action::Pin, w, cx),
                _ => {
                    let Some(&(tool, _, _)) = TOOLS.iter().find(|&&(t, _, k)| {
                        k == key
                            && matches!(
                                t,
                                T::Pan | T::Rect | T::Arrow | T::Pen | T::Text | T::Block
                            )
                    }) else {
                        return;
                    };
                    self.tool = tool;
                    cx.notify()
                }
            }
        }
        w.prevent_default();
        cx.stop_propagation();
    }
}
