use super::*;
use image::Pixel;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke};
use Tool::*;

pub(super) fn apply(img: &mut RgbaImage, m: &Mark, n: u32) -> Result<()> {
    let (w, h) = img.dimensions();
    ensure!(
        (1..=32768).contains(&m.points.len())
            && (1..=256).contains(&m.size)
            && m.points
                .iter()
                .all(|&(x, y)| x >= 0 && y >= 0 && x <= w as i32 && y <= h as i32)
            && m.text.len() <= 4096,
        "标注参数无效"
    );
    let (x, y) = m.points[0];
    let (u, v) = *m.points.last().unwrap();
    let color = [(m.rgb >> 16) as u8, (m.rgb >> 8) as u8, m.rgb as u8];
    if m.tool == Text {
        return text(img, (x, y), &m.text, m.size, color, false);
    }
    let mut layer = Pixmap::new(w, h).context("图层太大")?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(
        color[0],
        color[1],
        color[2],
        if m.tool == Marker { 92 } else { 255 },
    );
    let size = m.size as f32;
    let mut b = PathBuilder::new();
    let mut fill = m.fill;
    let (a, c) = (x as f32, y as f32);
    match m.tool {
        Rect | Oval | Block => {
            let rect = tiny_skia::Rect::from_ltrb(
                x.min(u) as _,
                y.min(v) as _,
                x.max(u) as _,
                y.max(v) as _,
            )
            .context("请拖动选区")?;
            if m.tool == Oval {
                b.push_oval(rect)
            } else {
                b.push_rect(rect)
            }
            if m.tool == Block {
                fill = true
            }
        }
        Number => {
            b.push_circle(a, c, size);
            fill = true
        }
        Line | Arrow | Marker | Pen | Blur => {
            b.move_to(a, c);
            if matches!(m.tool, Line | Arrow) {
                b.line_to(u as _, v as _);
                if m.tool == Arrow {
                    let angle = ((v - y) as f32).atan2((u - x) as f32);
                    for theta in [angle - 0.48, angle + 0.48] {
                        b.move_to(u as _, v as _);
                        let len = (size * 4.).max(12.);
                        b.line_to(u as f32 - len * theta.cos(), v as f32 - len * theta.sin())
                    }
                }
            } else {
                for &(p, q) in &m.points[1..] {
                    b.line_to(p as _, q as _)
                }
                if m.points.len() == 1 {
                    b.line_to(a + 0.05, c)
                }
            }
            fill = false
        }
        _ => bail!("请选择标注工具"),
    }
    let path = b.finish().context("无效路径")?;
    if fill {
        layer.fill_path(&path, &paint, Default::default(), Default::default(), None)
    } else {
        let stroke = Stroke {
            width: if m.tool == Blur { size * 3. } else { size },
            line_cap: LineCap::Round,
            line_join: LineJoin::Round,
            ..Default::default()
        };
        layer.stroke_path(&path, &paint, &stroke, Default::default(), None)
    }
    if matches!(m.tool, Blur | Block) {
        let step = m.size.max(2);
        for top in (0..h).step_by(step as usize) {
            for left in (0..w).step_by(step as usize) {
                let right = w.min(left + step);
                let bottom = h.min(top + step);
                let mut acc = [0u32; 4];
                let mut count = 0;
                let selected = |p, q| layer.pixels()[(q * w + p) as usize].alpha() > 0;
                for q in top..bottom {
                    for p in left..right {
                        if selected(p, q) {
                            for (s, t) in acc.iter_mut().zip(img.get_pixel(p, q).0) {
                                *s += t as u32
                            }
                            count += 1;
                        }
                    }
                }
                if count > 0 {
                    let value = Rgba(acc.map(|v| (v / count) as u8));
                    for q in top..bottom {
                        for p in left..right {
                            if selected(p, q) {
                                img.put_pixel(p, q, value)
                            }
                        }
                    }
                }
            }
        }
    } else {
        for (pixel, src) in img.pixels_mut().zip(layer.pixels()) {
            if src.alpha() != 0 {
                pixel.blend(&Rgba([color[0], color[1], color[2], src.alpha()]))
            }
        }
    }
    if m.tool == Number {
        text(
            img,
            (x, y),
            &n.to_string(),
            (m.size * 2 / (n.ilog10() + 2)).max(9),
            [255; 3],
            true,
        )?
    }
    Ok(())
}

// Render a grayscale coverage mask with Windows font fallback. GDI does not
// write alpha, so only the coverage is blended into the original RGBA pixels.
fn text(
    img: &mut RgbaImage,
    (x, y): XY,
    s: &str,
    size: u32,
    color: [u8; 3],
    center: bool,
) -> Result<()> {
    use std::ptr::null_mut;
    use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*};
    ensure!(!s.trim().is_empty(), "请输入文字");
    let face: Vec<_> = "Microsoft YaHei UI\0".encode_utf16().collect();
    let chars: Vec<_> = s.encode_utf16().collect();
    let (w, h) = img.dimensions();
    unsafe {
        let dc = CreateCompatibleDC(null_mut());
        ensure!(!dc.is_null(), "创建文字画布失败");
        let mut info = BITMAPINFO::default();
        info.bmiHeader = BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as _,
            biWidth: w as _,
            biHeight: -(h as i32),
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        };
        let mut data = null_mut();
        let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
        let font = CreateFontW(
            -(size as i32),
            0,
            0,
            0,
            FW_NORMAL as _,
            0,
            0,
            0,
            DEFAULT_CHARSET as _,
            0,
            0,
            ANTIALIASED_QUALITY as _,
            0,
            face.as_ptr(),
        );
        if bitmap.is_null() || font.is_null() || data.is_null() {
            DeleteObject(bitmap);
            DeleteObject(font);
            DeleteDC(dc);
            bail!("创建字体失败")
        }
        std::ptr::write_bytes(data.cast::<u8>(), 0, img.len());
        let old = SelectObject(dc, bitmap);
        let prior = SelectObject(dc, font);
        SetTextColor(dc, 0xffffff);
        SetBkMode(dc, TRANSPARENT as i32);
        let d = size as i32;
        let (mut bounds, flags) = if center {
            (
                RECT {
                    left: x - d,
                    right: x + d,
                    top: y - d,
                    bottom: y + d,
                },
                DT_SINGLELINE | DT_CENTER | DT_VCENTER | DT_NOCLIP,
            )
        } else {
            (
                RECT {
                    left: x,
                    right: w as _,
                    top: y,
                    bottom: h as _,
                },
                DT_LEFT,
            )
        };
        let ok = DrawTextW(
            dc,
            chars.as_ptr(),
            chars.len() as _,
            &mut bounds,
            flags | DT_NOPREFIX,
        );
        GdiFlush();
        for (p, mask) in img.pixels_mut().zip(
            std::slice::from_raw_parts(data.cast::<u8>(), (w * h * 4) as usize).chunks_exact(4),
        ) {
            if mask[0] != 0 {
                p.blend(&Rgba([color[0], color[1], color[2], mask[0]]))
            }
        }
        SelectObject(dc, prior);
        SelectObject(dc, old);
        DeleteObject(font);
        DeleteObject(bitmap);
        DeleteDC(dc);
        ensure!(ok != 0, "文字绘制失败")
    }
    Ok(())
}
