//! Local/S3 thumbnail cache & async streamer (`ThumbReady`, `OriginalReady`),
//! applying EXIF orientation so rotated phone photos display upright.
use super::Service;
use anyhow::{ensure, Context, Result};
use dj_studio::album::{Event, SourceKind};
use dj_time_album::{
    exif,
    fingerprint::{self, encode_b64},
    s3::{self, S3EndpointConfig},
    AlbumDb,
};
use image::ImageReader;
use std::{
    io::Cursor,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread,
};

type Job = Box<dyn FnOnce(Arc<AtomicU64>, u64) + Send>;
#[derive(Default)]
struct Work {
    active: bool,
    pending: Option<(u64, Job)>,
}
/// One active decode per lane. A newer viewport supersedes all queued work,
/// including when an S3 request is still waiting for the socket timeout.
#[derive(Default)]
pub(super) struct Lane {
    generation: Arc<AtomicU64>,
    work: Arc<Mutex<Work>>,
}
impl Lane {
    pub(super) fn cancel(&self) {
        let mut state = self.work.lock().unwrap_or_else(|e| e.into_inner());
        self.generation.fetch_add(1, Ordering::AcqRel);
        state.pending = None;
    }
    pub(super) fn submit(&self, job: impl FnOnce(Arc<AtomicU64>, u64) + Send + 'static) {
        let mut state = self.work.lock().unwrap_or_else(|e| e.into_inner());
        let n = self
            .generation
            .fetch_add(1, Ordering::AcqRel)
            .wrapping_add(1);
        state.pending = Some((n, Box::new(job)));
        if state.active {
            return;
        }
        state.active = true;
        drop(state);
        let work = self.work.clone();
        let generation = self.generation.clone();
        thread::spawn(move || loop {
            let mut state = work.lock().unwrap_or_else(|e| e.into_inner());
            let Some((n, run)) = state.pending.take() else {
                state.active = false;
                return;
            };
            drop(state);
            if generation.load(Ordering::Acquire) == n {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run(generation.clone(), n)
                }));
            }
        });
    }
}
pub(super) fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(32768);
    limits.max_image_height = Some(32768);
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}

const MAX_DECODE_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) fn load_photo_bytes(
    db: &AlbumDb,
    s3_cfg: Option<&S3EndpointConfig>,
    proxy: Option<&str>,
    source_id: &str,
    rel_key: &str,
) -> Result<(Vec<u8>, bool)> {
    let srcs = db.list_sources()?;
    let src = srcs
        .into_iter()
        .find(|s| s.id == source_id)
        .context("找不到照片所属来源")?;
    match src.kind {
        SourceKind::Local => {
            let full = Path::new(&src.location).join(rel_key);
            let meta = std::fs::metadata(&full).context("本地原文件不可用，当前处于缓存浏览")?;
            ensure!(
                meta.len() <= MAX_DECODE_BYTES,
                "原图大于 32 MiB，跳过在线缩放"
            );
            Ok((std::fs::read(full)?, true))
        }
        SourceKind::S3 => {
            let cfg = s3_cfg.context("找不到对应的对象存储配置")?;
            let data = s3::get_object(cfg, proxy, rel_key, MAX_DECODE_BYTES as usize)?;
            Ok((data, false))
        }
    }
}

pub(crate) fn ensure_thumb(
    root: &Path,
    db: &AlbumDb,
    s3_cfg: Option<&S3EndpointConfig>,
    proxy: Option<&str>,
    photo_id: i64,
) -> Result<String> {
    let Some((source_id, rel_key, existing_rel)) = db.photo_thumb_rel(photo_id)? else {
        anyhow::bail!("照片不存在");
    };
    let thumb_dir = root.join("time-album").join("thumbs");
    std::fs::create_dir_all(&thumb_dir)?;
    if !existing_rel.is_empty() {
        let p = root.join("time-album").join(&existing_rel);
        // A failed write or a truncated cache entry is recoverable from
        // the source. Never feed an incomplete JPEG into the model worker.
        if let Ok(file) = std::fs::File::open(p) {
            use std::io::Read;
            let mut bytes = Vec::new();
            if file.take(2 << 20).read_to_end(&mut bytes).is_ok()
                && bytes.starts_with(&[0xff, 0xd8])
                && bytes.ends_with(&[0xff, 0xd9])
            {
                return Ok(encode_b64(&bytes));
            }
        }
    }

    if exif::is_video_ext(&rel_key) {
        anyhow::bail!("视频项目不生成静态照片缩略图");
    }

    let stamp = db.thumbnail_stamp(&source_id, photo_id)?;
    let (bytes, _) = load_photo_bytes(db, s3_cfg, proxy, &source_id, &rel_key)?;
    let ex = exif::extract_from_bytes(&bytes, &rel_key);
    let dyn_img = decode(&bytes)?;
    drop(bytes);
    let oriented = exif::apply_orientation(dyn_img, ex.orientation);
    let fp = fingerprint::compute(
        &oriented,
        &rel_key,
        !ex.make.is_empty() || !ex.model.is_empty(),
    );
    let jpeg = fingerprint::make_thumbnail_jpeg(&oriented, 360)?;

    let rel_thumb = format!("thumbs/{photo_id}.jpg");
    db.save_if_current(&source_id, &stamp, || {
        std::fs::write(root.join("time-album").join(&rel_thumb), &jpeg)?;
        db.set_photo_thumb_and_fp(photo_id, &rel_thumb, Some(&fp))
    })?;
    Ok(encode_b64(&jpeg))
}

pub(crate) fn spawn_thumb_batch(
    svc: &Service,
    requested_gen: u64,
    photo_ids: Vec<i64>,
    proxy: Option<String>,
) {
    if photo_ids.is_empty() {
        return;
    }
    let Some(sid) = svc.active_source_id.clone() else {
        return;
    };
    let db_open = AlbumDb::open(&svc.root);
    let s3_cfg = db_open
        .as_ref()
        .ok()
        .and_then(|d| svc.active_s3_for_source(d, &sid));
    drop(db_open);

    let root = svc.root.clone();
    let gen_ref: Arc<AtomicU64> = svc.source_gen.clone();
    let pipe = svc.pipe.clone();

    svc.thumbs.submit(move |epoch, token| {
        let db = AlbumDb::open(&root).ok();
        for photo_id in photo_ids.into_iter().take(96) {
            let valid = || {
                gen_ref.load(Ordering::Acquire) == requested_gen
                    && epoch.load(Ordering::Acquire) == token
            };
            if !valid() {
                break;
            }
            let b64 = db
                .as_ref()
                .and_then(|db| {
                    ensure_thumb(&root, db, s3_cfg.as_ref(), proxy.as_deref(), photo_id).ok()
                })
                .unwrap_or_default();
            if !valid() {
                break;
            }
            Service::emit(
                &pipe,
                Event::ThumbReady {
                    source_gen: requested_gen,
                    source_id: sid.clone(),
                    photo_id,
                    b64,
                },
            );
        }
    });
}

pub(crate) fn emit_original_async(svc: &Service, photo_id: i64, proxy: Option<String>, turns: u8) {
    let Some(sid) = svc.active_source_id.clone() else {
        return;
    };
    let gen_now = svc.source_gen.load(Ordering::Acquire);
    let gen_ref = svc.source_gen.clone();
    let root = svc.root.clone();
    let s3_cfg = AlbumDb::open(&root)
        .ok()
        .and_then(|d| svc.active_s3_for_source(&d, &sid));
    let pipe = svc.pipe.clone();

    svc.previews.submit(move |epoch, token| {
        let valid =
            || gen_ref.load(Ordering::Acquire) == gen_now && epoch.load(Ordering::Acquire) == token;
        let Ok(db) = AlbumDb::open(&root) else {
            if valid() {
                Service::emit(
                    &pipe,
                    Event::OriginalReady {
                        turns,
                        photo_id,
                        b64: String::new(),
                    },
                );
            }
            return;
        };
        let Ok(Some((src_id, rel_key, _))) = db.photo_thumb_rel(photo_id) else {
            if valid() {
                Service::emit(
                    &pipe,
                    Event::OriginalReady {
                        turns,
                        photo_id,
                        b64: String::new(),
                    },
                );
            }
            return;
        };
        let Ok((bytes, _)) =
            load_photo_bytes(&db, s3_cfg.as_ref(), proxy.as_deref(), &src_id, &rel_key)
        else {
            if valid() {
                Service::emit(
                    &pipe,
                    Event::OriginalReady {
                        turns,
                        photo_id,
                        b64: String::new(),
                    },
                );
            }
            return;
        };
        let ex = exif::extract_from_bytes(&bytes, &rel_key);
        if !valid() {
            return;
        }
        let Ok(dyn_img) = decode(&bytes) else {
            if valid() {
                Service::emit(
                    &pipe,
                    Event::OriginalReady {
                        turns,
                        photo_id,
                        b64: String::new(),
                    },
                );
            }
            return;
        };
        drop(bytes);
        if !valid() {
            return;
        }
        let oriented = exif::apply_orientation(dyn_img, ex.orientation);
        let oriented = match turns % 4 {
            1 => oriented.rotate90(),
            2 => oriented.rotate180(),
            3 => oriented.rotate270(),
            _ => oriented,
        };
        let Ok(jpeg) = fingerprint::make_thumbnail_jpeg(&oriented, 1920) else {
            if valid() {
                Service::emit(
                    &pipe,
                    Event::OriginalReady {
                        turns,
                        photo_id,
                        b64: String::new(),
                    },
                );
            }
            return;
        };
        if valid() {
            Service::emit(
                &pipe,
                Event::OriginalReady {
                    turns,
                    photo_id,
                    b64: encode_b64(&jpeg),
                },
            );
        }
    });
}

#[cfg(test)]
mod lane_tests {
    use super::*;
    #[test]
    fn a_busy_lane_retains_only_the_latest_request() {
        use std::sync::mpsc::channel;
        let lane = Lane::default();
        let (go, wait) = channel();
        let (sent, got) = channel();
        let (began, ready) = channel();
        let done = sent.clone();
        lane.submit(move |serial, n| {
            began.send(()).unwrap();
            wait.recv().unwrap();
            done.send(serial.load(Ordering::Acquire) != n).unwrap();
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(3))
            .unwrap();
        let old = sent.clone();
        lane.submit(move |_, _| old.send(false).unwrap());
        lane.submit(move |_, _| sent.send(true).unwrap());
        go.send(()).unwrap();
        for _ in 0..2 {
            assert!(got.recv_timeout(std::time::Duration::from_secs(3)).unwrap())
        }
    }
}
