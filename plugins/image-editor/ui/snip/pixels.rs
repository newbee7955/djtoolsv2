//! All coordinates are physical pixels. The region is half-open, even at the
//! right/bottom monitor edge. Only the intersecting rows reach an export.
use anyhow::{bail, ensure, Context, Result};
use dj_studio::picture::{Mark, Tool, XY};
use gpui::RenderImage;
use image::{Rgba, RgbaImage};
use std::sync::Arc;

#[path = "../../service/draw.rs"]
mod draw;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Area {
    pub x: i32,
    pub y: i32,
    pub r: i32,
    pub b: i32,
}
impl Area {
    pub fn between((x, y): XY, (u, v): XY) -> Self {
        Self {
            x: x.min(u),
            y: y.min(v),
            r: x.max(u),
            b: y.max(v),
        }
    }
    pub fn w(self) -> i32 {
        self.r - self.x
    }
    pub fn h(self) -> i32 {
        self.b - self.y
    }
    pub fn clip(self, (x, y): XY) -> XY {
        (x.clamp(self.x, self.r), y.clamp(self.y, self.b))
    }
    pub fn contains(self, p: XY) -> bool {
        self.clip(p) == p
    }
    pub fn shift(self, (dx, dy): XY, screen: Self) -> Self {
        let x = (self.x + dx).clamp(0, screen.r - self.w());
        let y = (self.y + dy).clamp(0, screen.b - self.h());
        Self {
            x,
            y,
            r: x + self.w(),
            b: y + self.h(),
        }
    }
    pub fn resize(self, (i, j): XY, (x, y): XY) -> Self {
        let mut a = self;
        if i < 0 {
            a.x = x.min(a.r - 2)
        } else if i > 0 {
            a.r = x.max(a.x + 2)
        }
        if j < 0 {
            a.y = y.min(a.b - 2)
        } else if j > 0 {
            a.b = y.max(a.y + 2)
        }
        a
    }
    pub fn handles(self) -> [XY; 8] {
        let (u, v) = ((self.x + self.r) / 2, (self.y + self.b) / 2);
        [
            (self.x, self.y),
            (u, self.y),
            (self.r, self.y),
            (self.r, v),
            (self.r, self.b),
            (u, self.b),
            (self.x, self.b),
            (self.x, v),
        ]
    }
}

fn swap_rb(pixels: &mut [u8]) {
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2)
    }
}
pub(super) fn texture(mut img: RgbaImage) -> Arc<RenderImage> {
    // GPUI takes premultiplied BGRA. Desktop capture is always opaque.
    swap_rb(img.as_mut());
    Arc::new(RenderImage::new(vec![image::Frame::new(img)]))
}
pub(super) struct Patch {
    pub area: Area,
    pub image: Arc<RenderImage>,
}
impl Patch {
    fn bytes(&self) -> &[u8] {
        self.image.as_bytes(0).unwrap()
    }
    fn composite(&self, dest: &mut RgbaImage, a: Area) {
        let p = self.area;
        let (left, right) = (a.x.max(p.x), a.r.min(p.r));
        if left >= right {
            return;
        }
        let len = ((right - left) * 4) as usize;
        for y in a.y.max(p.y)..a.b.min(p.b) {
            let src = (((y - p.y) * p.w() + left - p.x) * 4) as usize;
            let dst = (((y - a.y) * a.w() + left - a.x) * 4) as usize;
            dest.as_flat_samples_mut().samples[dst..dst + len]
                .copy_from_slice(&self.bytes()[src..src + len]);
        }
    }
}
pub(super) struct Sheet {
    pub base: Patch,
    pub baked: Option<Patch>,
    pub layers: Vec<Patch>,
    pub redo: Vec<Patch>,
}
impl Sheet {
    pub fn new(img: RgbaImage) -> Self {
        let area = Area::between((0, 0), (img.width() as _, img.height() as _));
        Self {
            base: Patch {
                area,
                image: texture(img),
            },
            baked: None,
            layers: Vec::new(),
            redo: Vec::new(),
        }
    }
    pub fn pixel(&self, (x, y): XY) -> u32 {
        let a = self.base.area;
        let i = ((y.clamp(0, a.b - 1) * a.w() + x.clamp(0, a.r - 1)) * 4) as usize;
        let b = self.base.bytes();
        u32::from_le_bytes([b[i], b[i + 1], b[i + 2], 0])
    }
    pub fn crop(&self, a: Area) -> RgbaImage {
        let mut out = RgbaImage::new(a.w() as _, a.h() as _);
        self.baked
            .as_ref()
            .unwrap_or(&self.base)
            .composite(&mut out, a);
        for l in &self.layers {
            l.composite(&mut out, a);
        }
        swap_rb(out.as_mut());
        out
    }
    pub fn undo(&mut self) {
        if let Some(l) = self.layers.pop() {
            self.redo.push(l)
        }
    }
    pub fn redo(&mut self) {
        if let Some(l) = self.redo.pop() {
            self.layers.push(l)
        }
    }
    pub fn apply(&mut self, a: Area, mut m: Mark) -> Result<()> {
        ensure!(
            !m.points.is_empty()
                && m.points.iter().all(|&p| a.contains(p))
                && m.text.len() <= 4096
                && (1..=256).contains(&m.size),
            "标注超出范围或文字过长"
        );
        let (x, y) = m.points[0];
        let mut p = Area::between((x, y), (x, y));
        for &(u, v) in &m.points {
            p.x = p.x.min(u);
            p.y = p.y.min(v);
            p.r = p.r.max(u);
            p.b = p.b.max(v);
        }
        if m.tool == Tool::Text {
            p.r = a.r;
            p.b =
                a.b.min(y + (m.text.lines().count() as i32 + 1) * m.size as i32 * 2);
        } else if m.tool != Tool::Block {
            let pad = if m.tool == Tool::Arrow {
                (m.size as i32 * 5).max(14)
            } else {
                m.size as i32 + 2
            };
            p.x = (p.x - pad).max(a.x);
            p.y = (p.y - pad).max(a.y);
            p.r = (p.r + pad).min(a.r);
            p.b = (p.b + pad).min(a.b);
        }
        ensure!(p.w() > 0 && p.h() > 0, "请在选区内拖动画笔");
        for (x, y) in &mut m.points {
            *x -= p.x;
            *y -= p.y
        }
        let mut part = self.crop(p);
        draw::apply(&mut part, &m, 1)?;
        // Preserve earlier marks (especially redactions) when bounding history.
        let bytes = self.layers.iter().map(|p| p.bytes().len()).sum::<usize>() + part.len();
        if self.layers.len() >= 64 || bytes > 128 << 20 {
            let flat = self.crop(self.base.area);
            self.baked = Some(Self::new(flat).base);
            self.layers.clear();
        }
        self.redo.clear();
        self.layers.push(Patch {
            area: p,
            image: texture(part),
        });
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn image() -> RgbaImage {
        RgbaImage::from_fn(60, 40, |x, y| {
            Rgba([(x * 4) as u8, (y * 5) as u8, 137, 255])
        })
    }
    fn mark(tool: Tool, points: Vec<XY>) -> Mark {
        Mark {
            tool,
            points,
            rgb: 0xfa1700,
            size: 4,
            fill: false,
            text: String::new(),
        }
    }
    #[test]
    fn reverse_drag_and_resize_do_not_export_outer_pixels() {
        let a = Area::between((50, 32), (15, 2));
        assert_eq!(a.w(), 35);
        assert_eq!(a.handles()[4], (50, 32));
        let sheet = Sheet::new(image());
        let b = a.shift((-900, 900), sheet.base.area);
        assert_eq!(b, Area::between((0, 10), (35, 40)));
        let c = b.resize((1, -1), (60, 0));
        assert_eq!(sheet.crop(c), image());
        assert_eq!(sheet.pixel((59, 39)), 0xecc389);
        assert_eq!(sheet.pixel((60, 40)), 0xecc389);
        assert_eq!(
            sheet.crop(a),
            image::imageops::crop_imm(&image(), 15, 2, 35, 30).to_image()
        );
    }
    #[test]
    fn undo_redo_with_redaction_and_changed_bounds() -> Result<()> {
        let mut sheet = Sheet::new(image());
        let a = Area::between((7, 4), (45, 38));
        let before = sheet.crop(a);
        sheet.apply(a, mark(Tool::Block, vec![(25, 24), (8, 8)]))?;
        let redacted = sheet.crop(a);
        assert_eq!(redacted[(2, 5)], redacted[(4, 7)]);
        assert_ne!(redacted[(1, 4)], before[(1, 4)]);
        assert_eq!(before[(20, 18)], redacted[(20, 18)]);
        sheet.apply(a, mark(Tool::Arrow, vec![(8, 8), (34, 34)]))?;
        let with_arrow = sheet.crop(a);
        assert_ne!(with_arrow, redacted);
        sheet.undo();
        assert_eq!(sheet.crop(a), redacted);
        sheet.undo();
        assert_eq!(sheet.crop(a), before);
        sheet.redo();
        sheet.redo();
        let smaller = Area::between((16, 12), (34, 30));
        assert_eq!(
            sheet.crop(smaller),
            image::imageops::crop_imm(&with_arrow, 9, 8, 18, 18).to_image()
        );
        sheet.undo();
        sheet.apply(a, mark(Tool::Rect, vec![(28, 28), (40, 37)]))?;
        assert!(sheet.redo.is_empty());
        assert_eq!(sheet.crop(a)[(1, 4)], redacted[(1, 4)]);
        Ok(())
    }
    #[test]
    fn flatten_never_drops_existing_mosaic() -> Result<()> {
        let mut s = Sheet::new(image());
        let a = s.base.area;
        s.apply(a, mark(Tool::Block, vec![(0, 0), (12, 12)]))?;
        let protected = s.crop(a)[(0, 0)];
        for _ in 0..65 {
            s.apply(a, mark(Tool::Pen, vec![(22, 32), (26, 30)]))?;
        }
        assert!(s.layers.len() < 64);
        assert_eq!(s.crop(a)[(0, 0)], protected);
        assert!(s.apply(a, mark(Tool::Rect, vec![])).is_err());
        assert!(s.apply(a, mark(Tool::Pen, vec![(90, 75)])).is_err());
        Ok(())
    }
}
