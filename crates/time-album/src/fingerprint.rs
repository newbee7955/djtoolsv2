//! Perceptual hashing, dominant colors, sharpness/blur estimation, offline
//! scene/screenshot categorization, duplicate clustering, and thumbnail generation.
use anyhow::Result;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{imageops::FilterType, DynamicImage, GenericImageView};
use std::io::Cursor;

#[derive(Clone, Debug)]
pub struct ImageFingerprint {
    pub dhash: u64,
    pub color_sig: [f32; 12],
    pub dominant_color: String,
    pub blur_score: f32,
    pub is_screenshot: bool,
    pub smart_tags: Vec<String>,
}

pub fn make_thumbnail_jpeg(img: &DynamicImage, max_edge: u32) -> Result<Vec<u8>> {
    let (w, h) = img.dimensions();
    let scaled =
        (w.max(h) > max_edge).then(|| img.resize(max_edge, max_edge, FilterType::Triangle));
    let frame = scaled.as_ref().unwrap_or(img);
    let owned;
    let rgb = if let Some(rgb) = frame.as_rgb8() {
        rgb
    } else {
        owned = frame.to_rgb8();
        &owned
    };
    let mut out = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 82);
    encoder.encode(
        rgb.as_raw(),
        rgb.width(),
        rgb.height(),
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(out)
}

pub fn encode_b64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

pub fn compute(img: &DynamicImage, file_name: &str, has_camera_exif: bool) -> ImageFingerprint {
    let dhash = compute_dhash(img);
    let (color_sig, dominant_color, dark_ratio, warm_ratio) = compute_color_signature(img);
    let blur_score = compute_blur_score(img);
    let (w, h) = img.dimensions();
    let lower_name = file_name.to_ascii_lowercase();
    let looks_png = lower_name.ends_with(".png");
    let aspect = (w.max(h) as f32) / (w.min(h).max(1) as f32);
    let common_screen = !has_camera_exif
        && (looks_png
            || lower_name.contains("screenshot")
            || lower_name.contains("screen")
            || lower_name.contains("截图")
            || lower_name.contains("wx_camera")
            || (aspect > 1.7 && blur_score > 180.0));

    let mut smart_tags = Vec::new();
    if common_screen {
        smart_tags.push("截图/文档".into());
    }
    if dark_ratio > 0.62 {
        smart_tags.push("夜景/暗调".into());
    } else if dominant_color == "蓝" || dominant_color == "青" {
        smart_tags.push("天空/风景".into());
    } else if dominant_color == "绿" {
        smart_tags.push("自然/绿植".into());
    } else if warm_ratio > 0.55 {
        smart_tags.push("暖色/生活".into());
    }
    if blur_score < 35.0 {
        smart_tags.push("疑似模糊".into());
    }
    if smart_tags.is_empty() {
        smart_tags.push("日常瞬间".into());
    }
    ImageFingerprint {
        dhash,
        color_sig,
        dominant_color,
        blur_score,
        is_screenshot: common_screen,
        smart_tags,
    }
}

fn compute_dhash(img: &DynamicImage) -> u64 {
    let small = img.resize_exact(9, 8, FilterType::Triangle).to_luma8();
    let mut hash = 0u64;
    let mut bit = 0u32;
    for y in 0..8u32 {
        for x in 0..8u32 {
            let l = small.get_pixel(x, y)[0];
            let r = small.get_pixel(x + 1, y)[0];
            if l > r {
                hash |= 1u64 << bit;
            }
            bit += 1;
        }
    }
    hash
}

fn compute_color_signature(img: &DynamicImage) -> ([f32; 12], String, f32, f32) {
    let small = img.resize_exact(32, 32, FilterType::Triangle).to_rgb8();
    let mut bins = [0.0f32; 12];
    // Bins: 0=red, 1=orange, 2=yellow, 3=green, 4=cyan, 5=blue, 6=purple, 7=pink, 8=white, 9=gray, 10=black, 11=saturation-energy
    let mut total = 0.0f32;
    let mut dark = 0.0f32;
    let mut warm = 0.0f32;
    for p in small.pixels() {
        let r = p[0] as f32 / 255.0;
        let g = p[1] as f32 / 255.0;
        let b = p[2] as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let delta = max - min;
        let v = max;
        let s = if max > 0.001 { delta / max } else { 0.0 };
        total += 1.0;
        if v < 0.22 {
            dark += 1.0;
        }
        if s < 0.16 {
            if v > 0.80 {
                bins[8] += 1.0;
            } else if v < 0.22 {
                bins[10] += 1.0;
            } else {
                bins[9] += 1.0;
            }
        } else {
            let mut h = if delta <= 0.0001 {
                0.0
            } else if (max - r).abs() < 0.0001 {
                60.0 * (((g - b) / delta) % 6.0)
            } else if (max - g).abs() < 0.0001 {
                60.0 * (((b - r) / delta) + 2.0)
            } else {
                60.0 * (((r - g) / delta) + 4.0)
            };
            if h < 0.0 {
                h += 360.0;
            }
            let idx = if h < 18.0 || h >= 340.0 {
                warm += 1.0;
                0
            } else if h < 42.0 {
                warm += 1.0;
                1
            } else if h < 70.0 {
                warm += 1.0;
                2
            } else if h < 160.0 {
                3
            } else if h < 195.0 {
                4
            } else if h < 255.0 {
                5
            } else if h < 305.0 {
                6
            } else {
                warm += 1.0;
                7
            };
            bins[idx] += 1.0;
            bins[11] += s;
        }
    }
    if total > 0.0 {
        for v in &mut bins {
            *v /= total;
        }
    }
    let norm = bins.iter().map(|v| v * v).sum::<f32>().sqrt();
    if norm > 0.0 {
        for v in &mut bins {
            *v /= norm;
        }
    }
    let labels = [
        "红", "橙", "黄", "绿", "青", "蓝", "紫", "粉", "白", "灰", "黑",
    ];
    // Prefer chromatic bins when reasonably represented.
    let best_chroma = (0..8)
        .max_by(|&a, &b| bins[a].total_cmp(&bins[b]))
        .unwrap_or(0);
    let dominant = if bins[best_chroma] >= 0.18 {
        labels[best_chroma]
    } else {
        let best_all = (0..11)
            .max_by(|&a, &b| bins[a].total_cmp(&bins[b]))
            .unwrap_or(9);
        labels[best_all]
    };
    (
        bins,
        dominant.to_string(),
        dark / total.max(1.0),
        warm / total.max(1.0),
    )
}

fn compute_blur_score(img: &DynamicImage) -> f32 {
    let gray = img.resize_exact(96, 96, FilterType::Triangle).to_luma8();
    let (w, h) = (gray.width() as i32, gray.height() as i32);
    let mut sum = 0.0f64;
    let mut sum_sq = 0.0f64;
    let mut count = 0.0f64;
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let c = gray.get_pixel(x as u32, y as u32)[0] as f64;
            let lap = gray.get_pixel((x - 1) as u32, y as u32)[0] as f64
                + gray.get_pixel((x + 1) as u32, y as u32)[0] as f64
                + gray.get_pixel(x as u32, (y - 1) as u32)[0] as f64
                + gray.get_pixel(x as u32, (y + 1) as u32)[0] as f64
                - 4.0 * c;
            sum += lap;
            sum_sq += lap * lap;
            count += 1.0;
        }
    }
    if count <= 1.0 {
        return 0.0;
    }
    let mean = sum / count;
    ((sum_sq / count) - mean * mean).max(0.0) as f32
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let mut dot = 0.0f32;
    let mut na = 0.0f32;
    let mut nb = 0.0f32;
    for (&x, &y) in a.iter().zip(b.iter()) {
        dot += x * y;
        na += x * x;
        nb += y * y;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom > 1e-6 {
        (dot / denom).clamp(-1.0, 1.0)
    } else {
        0.0
    }
}

pub fn decode_sig(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .collect()
}

pub fn encode_sig(sig: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sig.len() * 4);
    for &v in sig {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

pub fn signature_from_bytes(bytes: &[u8]) -> Result<Vec<f32>> {
    let img = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .decode()?;
    let (sig, _, _, _) = compute_color_signature(&img);
    Ok(sig.to_vec())
}
