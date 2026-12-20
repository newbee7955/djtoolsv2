//! Keep user queries independent from background index construction. One
//! in-flight search, one replaceable request and one shared inference process.
use super::{thumb, vectors::Engine, Service};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use dj_studio::album::{Event, PhotoCard, SourceKind};
use dj_time_album::{exif, fingerprint, s3::S3EndpointConfig, semantic::Query, AlbumDb};
use std::{
    path::{Path, PathBuf},
    sync::{atomic::Ordering, Arc, Mutex},
};

pub(super) enum Input {
    Text(String, Vec<i64>, String),
    File(PathBuf, Vec<i64>, String),
    Photo(i64),
}
#[derive(Default)]
pub(super) struct State {
    pub cards: Vec<PhotoCard>,
    pub note: String,
    pub busy: bool,
    active: Option<Arc<Query>>,
    revision: u64,
    revision_count: usize,
    mode: String,
}

pub(super) fn jpeg(
    root: &Path,
    db: &AlbumDb,
    s3: Option<&S3EndpointConfig>,
    proxy: Option<&str>,
    id: i64,
) -> Result<Vec<u8>> {
    let bytes = STANDARD.decode(thumb::ensure_thumb(root, db, s3, proxy, id)?)?;
    ensure!(
        !bytes.is_empty() && bytes.len() < 2 * 1024 * 1024,
        "缩略图异常"
    );
    Ok(bytes)
}
impl Service {
    pub(super) fn clear_search(&mut self) {
        self.pending_visual = false;
        self.searches.cancel();
        let mut s = self.results.lock().unwrap();
        *s = State {
            revision: s.revision.wrapping_add(1),
            ..Default::default()
        };
    }
    pub(super) fn search(
        &mut self,
        db: &AlbumDb,
        prefs: &crate::prefs::Service,
        input: Input,
    ) -> Result<()> {
        let sid = self.active_source_id.clone().context("请先选择相册来源")?;
        let mut q = Query::default();
        let mut allow = db.get_bool("ai_consent_enabled", false);
        let mut use_model = dj_album_models::group_ready(&self.root, "vision");
        if let Input::Text(text, people, year) = &input {
            q.text = text.clone();
            q.people = people.clone();
            q.year = year.clone();
            db.parse_query(&sid, &mut q)?;
            ensure!(
                !q.text.is_empty() || !q.people.is_empty() || !q.year.is_empty(),
                "请填写关键词、年份或选择人物"
            );
            if q.text.is_empty() {
                allow = false;
                use_model = false;
            }
        }
        if let Input::File(_, people, year) = &input {
            q.people = people.clone();
            q.year = year.clone();
            db.parse_query(&sid, &mut q)?;
        }
        let s3 = self.active_s3_for_source(db, &sid);
        let proxy = prefs.proxy()?;
        let gen = self.source_gen.load(Ordering::Acquire);
        let generation = self.source_gen.clone();
        let (total, done) = db.vector_counts(&sid)?;
        let semantic = allow && use_model;
        let local = db
            .list_sources()?
            .iter()
            .any(|s| s.id == sid && s.kind == SourceKind::Local);
        self.clear_search();
        if semantic && done < total && local {
            if self.job_handle.as_ref().is_some_and(|h| !h.is_finished()) {
                // A foreground search must not interrupt manual work or the
                // one-time migration. The completion refresh drains this flag.
                self.pending_visual = !self
                    .job_progress
                    .lock()
                    .unwrap()
                    .as_ref()
                    .is_some_and(|j| j.kind == "visual" && j.running);
            } else {
                self.spawn_job(super::jobs::JobKind::VisualIndex, gen, sid.clone(), prefs)?;
            }
        }
        let results = self.results.clone();
        let serial = {
            let mut state = results.lock().unwrap();
            state.busy = true;
            state.note = "正在本机检索…".into();
            state.revision
        };
        let root = self.root.clone();
        let engine = self.engine.clone();
        let pipe = self.pipe.clone();
        self.searches.submit(move |lane, id| {
            let stop =
                || generation.load(Ordering::Acquire) != gen || lane.load(Ordering::Acquire) != id;
            let task = (|| -> Result<_> {
                let db = AlbumDb::open(&root)?;
                let mut picture = None;
                let mut stamp = None;
                let text = matches!(input, Input::Text(..));
                match input {
                    Input::Text(..) => {}
                    Input::File(path, ..) => {
                        use std::io::Read;
                        let mut raw = Vec::new();
                        std::fs::File::open(&path)?
                            .take((32 << 20) + 1)
                            .read_to_end(&mut raw)?;
                        ensure!(raw.len() <= 32 << 20, "参考图片过大");
                        let orient =
                            exif::extract_from_bytes(&raw, &path.to_string_lossy()).orientation;
                        let img = exif::apply_orientation(thumb::decode(&raw)?, orient);
                        let jpg = fingerprint::make_thumbnail_jpeg(&img, 360)?;
                        let fp = fingerprint::compute(&img, "", false);
                        q.example = Some((fp.dhash, fp.color_sig.to_vec()));
                        picture = Some(jpg);
                    }
                    Input::Photo(pid) => {
                        stamp = Some(db.visual_stamp(&sid, pid)?);
                        q.omit = Some(pid);
                        if semantic {
                            q.vector = db.vector_for(&sid, pid)?;
                        }
                        q.example = db.image_style(&sid, pid)?;
                        if q.vector.is_none() && (semantic || q.example.is_none()) {
                            let bytes = jpeg(&root, &db, s3.as_ref(), proxy.as_deref(), pid)?;
                            // Very early caches contain JPEGs without fingerprints.
                            if q.example.is_none() {
                                let fp = fingerprint::compute(&thumb::decode(&bytes)?, "", false);
                                q.example = Some((fp.dhash, fp.color_sig.to_vec()));
                            }
                            picture = Some(bytes);
                        }
                        ensure!(
                            q.vector.is_some() || q.example.is_some(),
                            "暂无此照片的视觉信息，请续建索引"
                        );
                    }
                }
                ensure!(!stop(), "检索已取消");
                let mut mode = if text && q.text.is_empty() {
                    "人物与年份筛选".to_string()
                } else if semantic {
                    "本地语义检索".into()
                } else {
                    format!(
                        "{} · {}",
                        if text {
                            "关键词检索"
                        } else {
                            "色彩与结构匹配"
                        },
                        if allow {
                            "请安装智能搜图模型"
                        } else {
                            "开启智能分析可按画面内容搜索"
                        }
                    )
                };
                if semantic && q.vector.is_none() {
                    match engine.run(
                        &root,
                        !text,
                        picture.unwrap_or_else(|| q.text.as_bytes().to_vec()),
                    ) {
                        Ok(v) => {
                            ensure!(!stop(), "检索已取消");
                            if let Some(st) = stamp {
                                db.save_vector(&sid, &st, &v)?;
                            }
                            q.vector = Some(v);
                        }
                        Err(e) => {
                            mode = format!(
                                "{} · {}",
                                e,
                                if text {
                                    "仅关键词"
                                } else {
                                    "仅色彩与结构"
                                }
                            )
                        }
                    }
                }
                let cards = db.ranked(&sid, &q, stop)?;
                let counts = db.vector_counts(&sid)?;
                Ok((cards, mode, counts))
            })();
            let mut state = results.lock().unwrap();
            if stop() || state.revision != serial {
                return;
            }
            state.busy = false;
            match task {
                Ok((cards, mode, counts)) => {
                    state.mode = mode;
                    state.active = Some(Arc::new(q));
                    state.set(cards, counts);
                }
                Err(err) => state.note = format!("检索失败，修正后请重试 · {err}"),
            }
            drop(state);
            Service::emit(&pipe, Event::SearchReady(gen));
        });
        Ok(())
    }
}
impl State {
    fn set(&mut self, cards: Vec<PhotoCard>, (total, ready): (usize, usize)) {
        self.revision_count = ready;
        let suffix = if self.active.as_ref().is_some_and(|q| q.vector.is_some()) && ready < total {
            format!(" · 语义索引 {ready}/{total}，可续建，未收录的照片仅匹配已有信息")
        } else {
            String::new()
        };
        self.note = format!(
            "{} · {}{suffix}",
            self.mode,
            if cards.is_empty() {
                "暂无匹配，试试放宽条件".into()
            } else {
                format!("已排序 {} 个候选", cards.len())
            }
        );
        self.cards = cards;
    }
}
pub(super) fn refresh(
    results: &Mutex<State>,
    db: &AlbumDb,
    sid: &str,
    stop: impl Fn() -> bool,
) -> Result<bool> {
    let (serial, q, prev) = {
        let state = results.lock().unwrap();
        let Some(query) = state.active.as_ref().filter(|q| q.vector.is_some()) else {
            return Ok(false);
        };
        (state.revision, query.clone(), state.revision_count)
    };
    let counts = db.vector_counts(sid)?;
    if prev == counts.1 {
        return Ok(false);
    }
    let cards = db.ranked(sid, &q, &stop)?;
    let mut state = results.lock().unwrap();
    if serial != state.revision || stop() {
        return Ok(false);
    }
    state.set(cards, counts);
    Ok(true)
}
