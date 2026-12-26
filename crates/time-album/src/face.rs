//! InsightFace SCRFD (det_500m.onnx) + ArcFace (w600k_mbf.onnx) ONNX pipeline
//! sharing the single process `ort::environment::Environment` from `dj_embeddings`,
//! plus offline agglomerative face clustering.
use anyhow::{ensure, Context, Result};
use image::{imageops::FilterType, DynamicImage, GenericImageView};
use ort::{session::Session, value::Tensor};
use std::{
    path::Path,
    sync::{LazyLock, Mutex},
};

#[derive(Clone, Debug)]
pub struct DetectedFace {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub score: f32,
    pub embedding: Vec<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FaceSample {
    pub id: i64,
    pub photo_id: i64,
    pub person_id: Option<i64>,
    pub is_manual: bool,
    pub embedding: Vec<f32>,
}

struct FaceSessions {
    root: std::path::PathBuf,
    det: Session,
    rec: Session,
}

static SESSIONS: LazyLock<Mutex<Option<FaceSessions>>> = LazyLock::new(|| Mutex::new(None));

fn with_sessions<R>(root: &Path, f: impl FnOnce(&mut FaceSessions) -> Result<R>) -> Result<R> {
    ensure!(
        dj_album_models::group_ready(root, "face"),
        "请先在「设置 -> 相册本地模型」中下载或导入人脸识别模型 (det_500m / w600k_mbf)"
    );
    let mut guard = SESSIONS
        .lock()
        .map_err(|_| anyhow::anyhow!("人脸模型会话忙"))?;
    let need_reload = guard.as_ref().is_none_or(|s| s.root != root);
    if need_reload {
        let env = dj_embeddings::environment()?;
        let det_path = dj_album_models::file_path(root, "det_500m.onnx");
        let rec_path = dj_album_models::file_path(root, "w600k_mbf.onnx");
        let threads =
            std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(4));
        let det = Session::builder(env)?
            .with_intra_threads(threads)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_file(&det_path)
            .context("加载 SCRFD 人脸检测模型失败")?;
        let rec = Session::builder(env)?
            .with_intra_threads(threads)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_file(&rec_path)
            .context("加载 ArcFace 人脸特征模型失败")?;
        *guard = Some(FaceSessions {
            root: root.to_path_buf(),
            det,
            rec,
        });
    }
    f(guard.as_mut().unwrap())
}

/// Release the two ONNX sessions between scans, including cancellation paths.
pub struct ScanLease;
impl Drop for ScanLease {
    fn drop(&mut self) {
        if let Ok(mut guard) = SESSIONS.lock() {
            guard.take();
        }
    }
}
pub fn detect_faces(root: &Path, img: &DynamicImage) -> Result<Vec<DetectedFace>> {
    with_sessions(root, |sessions| run_pipeline(sessions, img))
}

fn run_pipeline(sessions: &mut FaceSessions, img: &DynamicImage) -> Result<Vec<DetectedFace>> {
    const DET_SIZE: u32 = 640;
    let (orig_w, orig_h) = img.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return Ok(Vec::new());
    }
    let scale = (DET_SIZE as f32 / orig_w as f32).min(DET_SIZE as f32 / orig_h as f32);
    let new_w = ((orig_w as f32 * scale).round() as u32).clamp(1, DET_SIZE);
    let new_h = ((orig_h as f32 * scale).round() as u32).clamp(1, DET_SIZE);
    let resized = img
        .resize_exact(new_w, new_h, FilterType::Triangle)
        .to_rgb8();

    let mut det_input = vec![0.0f32; (3 * DET_SIZE * DET_SIZE) as usize];
    let plane = (DET_SIZE * DET_SIZE) as usize;
    for y in 0..new_h as usize {
        for x in 0..new_w as usize {
            let p = resized.get_pixel(x as u32, y as u32);
            let idx = y * (DET_SIZE as usize) + x;
            det_input[idx] = (p[0] as f32 - 127.5) / 128.0;
            det_input[plane + idx] = (p[1] as f32 - 127.5) / 128.0;
            det_input[2 * plane + idx] = (p[2] as f32 - 127.5) / 128.0;
        }
    }

    let det_in_name = sessions
        .det
        .inputs()
        .first()
        .map(|i| i.name().to_owned())
        .context("SCRFD 缺少输入张量")?;
    let det_tensor =
        Tensor::from_array(([1, 3, DET_SIZE as usize, DET_SIZE as usize], det_input))?.into_dyn();
    let outputs = sessions.det.run(vec![(det_in_name, det_tensor)])?;

    let mut tensors: Vec<(Vec<i64>, Vec<f32>)> = Vec::new();
    for (_, val) in outputs.iter() {
        if let Ok((shape, slice)) = val.try_extract_tensor::<f32>() {
            tensors.push((shape.iter().copied().collect(), slice.to_vec()));
        }
    }
    let boxes = decode_scrfd(&tensors, DET_SIZE, new_w as f32, new_h as f32);
    let mut results = Vec::new();
    for (b, points) in boxes.into_iter().take(12) {
        let fx1 = ((b[0] / new_w as f32) * orig_w as f32).clamp(0.0, orig_w as f32 - 1.0);
        let fy1 = ((b[1] / new_h as f32) * orig_h as f32).clamp(0.0, orig_h as f32 - 1.0);
        let fx2 = ((b[2] / new_w as f32) * orig_w as f32).clamp(fx1, orig_w as f32);
        let fy2 = ((b[3] / new_h as f32) * orig_h as f32).clamp(fy1, orig_h as f32);

        let cw = (fx2 - fx1) as u32;
        let ch = (fy2 - fy1) as u32;
        // Judge sizes on a common 1600 px working scale. A distant crowd
        // in a 48 MP photograph must not become dozens of unreliable IDs.
        let scale = (1600.0 / orig_w.max(orig_h) as f32).min(1.);
        let side = cw.min(ch) as f32 * scale;
        if side < 28. || (side < 48. && b[4] < 0.67) {
            continue;
        }
        let Some(landmarks) = points else { continue };
        let eye = ((landmarks[2] - landmarks[0]) * orig_w as f32 / new_w as f32)
            .hypot((landmarks[3] - landmarks[1]) * orig_h as f32 / new_h as f32)
            * scale;
        if !eye.is_finite() || eye < 12. || !(0.15..0.85).contains(&(eye / side)) {
            continue;
        }

        let Some(crop) = align(
            img,
            landmarks,
            orig_w as f32 / new_w as f32,
            orig_h as f32 / new_h as f32,
        ) else {
            continue;
        };
        if b[4] < 0.70 && !has_detail(&crop) {
            continue;
        }
        let mut rec_input = vec![0.0f32; 3 * 112 * 112];
        let rplane = 112 * 112;
        for y in 0..112usize {
            for x in 0..112usize {
                let p = crop.get_pixel(x as u32, y as u32);
                let idx = y * 112 + x;
                rec_input[idx] = (p[0] as f32 - 127.5) / 127.5;
                rec_input[rplane + idx] = (p[1] as f32 - 127.5) / 127.5;
                rec_input[2 * rplane + idx] = (p[2] as f32 - 127.5) / 127.5;
            }
        }
        let rec_in_name = sessions
            .rec
            .inputs()
            .first()
            .map(|i| i.name().to_owned())
            .context("ArcFace 缺少输入张量")?;
        let rec_tensor = Tensor::from_array(([1, 3, 112usize, 112usize], rec_input))?.into_dyn();
        let rec_out = sessions.rec.run(vec![(rec_in_name, rec_tensor)])?;
        let first_out = rec_out.iter().next().context("ArcFace 无输出")?;
        let (_, feat_slice) = first_out.1.try_extract_tensor::<f32>()?;
        let mut emb = feat_slice.to_vec();
        let norm = emb.iter().map(|v| v * v).sum::<f32>().sqrt();
        if !norm.is_finite() || norm <= 1e-6 {
            continue;
        }
        for v in &mut emb {
            *v /= norm;
        }
        results.push(DetectedFace {
            x: fx1 / orig_w as f32,
            y: fy1 / orig_h as f32,
            w: (fx2 - fx1) / orig_w as f32,
            h: (fy2 - fy1) / orig_h as f32,
            score: b[4],
            embedding: emb,
        });
    }
    Ok(results)
}

fn has_detail(crop: &image::RgbImage) -> bool {
    // Ignore padded edges. A low score plus a featureless crop is unreliable.
    let mut contrast = 0u32;
    for y in (20..96).step_by(2) {
        for x in (20..96).step_by(2) {
            let c = crop.get_pixel(x, y)[1];
            contrast += c.abs_diff(crop.get_pixel(x + 2, y)[1]) as u32
                + c.abs_diff(crop.get_pixel(x, y + 2)[1]) as u32;
        }
    }
    contrast > 38 * 38 * 6
}

fn decode_scrfd(
    tensors: &[(Vec<i64>, Vec<f32>)],
    det_size: u32,
    max_x: f32,
    max_y: f32,
) -> Vec<([f32; 5], Option<[f32; 10]>)> {
    let mut candidates: Vec<([f32; 5], Option<[f32; 10]>)> = Vec::new();
    for stride in [8u32, 16, 32] {
        let cells = ((det_size / stride) * (det_size / stride) * 2) as i64;
        let score_t = tensors
            .iter()
            .find(|(s, _)| s.contains(&cells) && *s.last().unwrap_or(&0) == 1);
        let box_t = tensors
            .iter()
            .find(|(s, _)| s.contains(&cells) && *s.last().unwrap_or(&0) == 4);
        let (Some((_, scores)), Some((_, boxes))) = (score_t, box_t) else {
            continue;
        };
        let landmarks = tensors
            .iter()
            .find(|(s, _)| s.contains(&cells) && s.last() == Some(&10));
        let grid_w = det_size / stride;
        for idx in 0..(cells as usize) {
            let score = *scores.get(idx).unwrap_or(&0.0);
            if !score.is_finite() || score < 0.55 {
                continue;
            }
            let anchor_idx = idx / 2;
            let gy = (anchor_idx as u32) / grid_w;
            let gx = (anchor_idx as u32) % grid_w;
            let cx = (gx as f32) * (stride as f32);
            let cy = (gy as f32) * (stride as f32);
            let base = idx * 4;
            if base + 3 >= boxes.len() {
                break;
            }
            let x1 = (cx - boxes[base] * stride as f32).clamp(0.0, max_x);
            let y1 = (cy - boxes[base + 1] * stride as f32).clamp(0.0, max_y);
            let x2 = (cx + boxes[base + 2] * stride as f32).clamp(0.0, max_x);
            let y2 = (cy + boxes[base + 3] * stride as f32).clamp(0.0, max_y);
            if x2 > x1 + 4.0 && y2 > y1 + 4.0 {
                let points = landmarks
                    .and_then(|(_, k)| k.get(idx * 10..idx * 10 + 10))
                    .map(|k| {
                        std::array::from_fn(|i| {
                            if i % 2 == 0 {
                                cx + k[i] * stride as f32
                            } else {
                                cy + k[i] * stride as f32
                            }
                        })
                    });
                candidates.push(([x1, y1, x2, y2, score], points));
            }
        }
    }
    candidates.sort_by(|a, b| b.0[4].total_cmp(&a.0[4]));
    let mut kept = Vec::new();
    for box_a in candidates {
        let overlap = kept
            .iter()
            .any(|box_b: &([f32; 5], Option<[f32; 10]>)| iou(&box_a.0, &box_b.0) > 0.40);
        if !overlap {
            kept.push(box_a);
        }
    }
    kept
}

fn iou(a: &[f32; 5], b: &[f32; 5]) -> f32 {
    let xx1 = a[0].max(b[0]);
    let yy1 = a[1].max(b[1]);
    let xx2 = a[2].min(b[2]);
    let yy2 = a[3].min(b[3]);
    let inter = (xx2 - xx1).max(0.0) * (yy2 - yy1).max(0.0);
    let area_a = (a[2] - a[0]).max(0.0) * (a[3] - a[1]).max(0.0);
    let area_b = (b[2] - b[0]).max(0.0) * (b[3] - b[1]).max(0.0);
    let union = area_a + area_b - inter;
    if union > 1e-6 {
        inter / union
    } else {
        0.0
    }
}

// Fit a similarity transform from ArcFace's canonical five points to the
// original oriented image. Sampling the original once avoids a resized crop.
fn align(img: &DynamicImage, mut xy: [f32; 10], sx: f32, sy: f32) -> Option<image::RgbImage> {
    const TARGET: [f32; 10] = [
        38.2946, 51.6963, 73.5318, 51.5014, 56.0252, 71.7366, 41.5493, 92.3655, 70.7299, 92.2041,
    ];
    for (i, v) in xy.iter_mut().enumerate() {
        *v *= if i % 2 == 0 { sx } else { sy };
    }
    if !xy.iter().all(|v| v.is_finite()) || xy[2] <= xy[0] {
        return None;
    }
    let mean = |pts: &[f32; 10], off: usize| pts[off..].iter().step_by(2).sum::<f32>() / 5.;
    let (x0, y0, u0, v0) = (
        mean(&TARGET, 0),
        mean(&TARGET, 1),
        mean(&xy, 0),
        mean(&xy, 1),
    );
    let (mut a, mut b, mut sum) = (0., 0., 0.);
    for i in (0..10).step_by(2) {
        let (x, y, u, v) = (
            TARGET[i] - x0,
            TARGET[i + 1] - y0,
            xy[i] - u0,
            xy[i + 1] - v0,
        );
        a += x * u + y * v;
        b += x * v - y * u;
        sum += x * x + y * y;
    }
    a /= sum;
    b /= sum;
    if a.hypot(b) < 0.08 {
        return None;
    }
    let (w, h) = img.dimensions();
    Some(image::RgbImage::from_fn(112, 112, |ix, iy| {
        let (x, y) = (ix as f32 - x0, iy as f32 - y0);
        let (u, v) = (a * x - b * y + u0, b * x + a * y + v0);
        if u < 0. || v < 0. || u >= w as f32 - 1. || v >= h as f32 - 1. {
            return image::Rgb([0; 3]);
        }
        let (xx, yy) = (u as u32, v as u32);
        let pixels = [
            img.get_pixel(xx, yy),
            img.get_pixel(xx + 1, yy),
            img.get_pixel(xx, yy + 1),
            img.get_pixel(xx + 1, yy + 1),
        ];
        let (dx, dy) = (u.fract(), v.fract());
        image::Rgb(std::array::from_fn(|i| {
            let h = |n: usize| pixels[n][i] as f32 * (1. - dx) + pixels[n + 1][i] as f32 * dx;
            (h(0) * (1. - dy) + h(2) * dy).round() as u8
        }))
    }))
}

pub(crate) fn usable(v: &[f32]) -> bool {
    let n = v.iter().map(|x| x * x).sum::<f32>();
    n.is_finite() && n > 1e-12
}
struct Group {
    sum: Vec<f32>,
    center: Vec<f32>,
    ids: Vec<i64>,
    photos: std::collections::HashSet<i64>,
    poses: Vec<Vec<f32>>,
}
impl Group {
    fn remember(&mut self, unit: &[f32]) {
        if self.poses.len() < 5 && self.poses.iter().all(|v| score(v, unit) < 0.80) {
            self.poses.push(unit.to_vec());
        }
    }
    fn similarity(&self, v: &[f32], threshold: f32) -> f32 {
        let center = score(&self.center, v);
        if center >= threshold || center < threshold - 0.065 || self.poses.len() < 2 {
            return center;
        }
        // A different pose needs stronger local evidence, and still has to
        // agree with the group centroid. Never link by a single weak edge.
        let pose = self.poses.iter().map(|p| score(p, v)).fold(-1f32, f32::max);
        if pose >= threshold + 0.095 {
            center.max((center + pose) * 0.5)
        } else {
            center
        }
    }
    fn update(&mut self, v: &[f32]) {
        for (sum, add) in self.sum.iter_mut().zip(v) {
            *sum += *add;
        }
        let norm = self.sum.iter().map(|x| x * x).sum::<f32>().sqrt();
        for (c, x) in self.center.iter_mut().zip(&self.sum) {
            *c = *x / norm;
        }
    }
}
fn score(a: &[f32], b: &[f32]) -> f32 {
    if a.len() != b.len() {
        return -1.;
    }
    let mut sum = [0f32; 8];
    for (x, y) in a.chunks_exact(8).zip(b.chunks_exact(8)) {
        for k in 0..8 {
            sum[k] += x[k] * y[k];
        }
    }
    let r = a.len() / 8 * 8;
    sum.iter().sum::<f32>() + a[r..].iter().zip(&b[r..]).map(|(x, y)| x * y).sum::<f32>()
}
pub fn cluster_auto_faces(samples: &[FaceSample], threshold: f32) -> Vec<(usize, Vec<i64>)> {
    cluster_cancellable(samples, threshold, &|| false).unwrap_or_default()
}
pub(crate) fn cluster_cancellable<'a>(
    samples: impl IntoIterator<Item = &'a FaceSample>,
    threshold: f32,
    stop: &impl Fn() -> bool,
) -> Result<Vec<(usize, Vec<i64>)>> {
    let mut auto = samples
        .into_iter()
        .filter(|s| !s.is_manual && usable(&s.embedding))
        .collect::<Vec<_>>();
    auto.sort_unstable_by_key(|s| (s.photo_id, s.id));
    let mut groups: Vec<Group> = Vec::new();
    for s in auto {
        ensure!(!stop(), "人物整理已取消");
        let norm = s.embedding.iter().map(|e| e * e).sum::<f32>().sqrt();
        let unit = s.embedding.iter().map(|v| v / norm).collect::<Vec<_>>();
        let mut best = None;
        let mut highest = threshold;
        for (i, g) in groups.iter().enumerate() {
            let sim = g.similarity(&unit, threshold);
            if sim >= highest && !g.photos.contains(&s.photo_id) {
                highest = sim;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            let g = &mut groups[i];
            g.remember(&unit);
            g.update(&unit);
            g.ids.push(s.id);
            g.photos.insert(s.photo_id);
        } else {
            groups.push(Group {
                sum: unit.clone(),
                poses: vec![unit.clone()],
                center: unit,
                ids: vec![s.id],
                photos: [s.photo_id].into_iter().collect(),
            });
        }
    }
    // Centers can converge after later photos. Reconcile only reciprocal
    // nearest neighbors, never chains or people already together in a photo.
    for _ in 0..6 {
        let mut near = vec![None; groups.len()];
        let mut best = vec![threshold; groups.len()];
        for (i, g) in groups.iter().enumerate() {
            ensure!(!stop(), "人物整理已取消");
            for (j, h) in groups.iter().enumerate().skip(i + 1) {
                if g.ids.len() == 1 && h.ids.len() == 1 {
                    continue;
                }
                let sim = g
                    .similarity(&h.center, threshold)
                    .max(h.similarity(&g.center, threshold));
                if sim < threshold || !g.photos.is_disjoint(&h.photos) {
                    continue;
                }
                if sim >= best[i] {
                    near[i] = Some(j);
                    best[i] = sim;
                }
                if sim >= best[j] {
                    near[j] = Some(i);
                    best[j] = sim;
                }
            }
        }
        let mut changed = false;
        for (i, &j) in near.iter().enumerate() {
            let Some(j) = j else { continue };
            if i >= j || near[j] != Some(i) {
                continue;
            }
            let (left, right) = groups.split_at_mut(j);
            let (g, h) = (&mut left[i], &mut right[0]);
            for pose in &h.poses {
                g.remember(pose);
            }
            g.update(&h.sum);
            g.ids.append(&mut h.ids);
            g.photos.extend(h.photos.drain());
            changed = true;
        }
        if !changed {
            break;
        }
        groups.retain(|g| !g.ids.is_empty());
    }
    Ok(groups.into_iter().map(|g| g.ids).enumerate().collect())
}

#[cfg(test)]
mod alignment_tests {
    use super::*;
    #[test]
    fn landmark_alignment_and_detector_anchor_dedup() {
        let reference = [
            38.2946, 51.6963, 73.5318, 51.5014, 56.0252, 71.7366, 41.5493, 92.3655, 70.7299,
            92.2041,
        ];
        let grid = image::RgbImage::from_fn(224, 224, |x, y| image::Rgb([x as u8, y as u8, 0]));
        let img = DynamicImage::ImageRgb8(grid);
        let target = align(&img, reference, 2., 2.).unwrap();
        assert_eq!(target.get_pixel(42, 72).0, [84, 144, 0]);
        assert!(align(&img, [0.; 10], 1., 1.).is_none());
        let mut scores = vec![0.; 32];
        scores[10] = 0.93;
        scores[11] = 0.97;
        let mut landmarks = vec![0.; 320];
        landmarks[110] = 0.25;
        let tensors = vec![
            (vec![32, 1], scores),
            (vec![32, 4], vec![1.; 128]),
            (vec![32, 10], landmarks),
        ];
        let boxes = decode_scrfd(&tensors, 32, 32., 32.);
        assert_eq!(boxes.len(), 1);
        assert_eq!(boxes[0].0[4], 0.97);
        assert_eq!(boxes[0].1.unwrap()[0], 10.);
    }
}
