mod actions;
mod jobs;
mod search;
#[cfg(test)]
mod tests;
mod thumb;
pub(crate) mod vectors;
mod video_player;
mod video_search;

use anyhow::{ensure, Result};
use dj_studio::{
    album::{
        Event, JobProgress, Op, PhotoCard, PhotoFilter, S3ProfileDraft, S3ProfilePublic,
        S3Provider, SourceKind, View,
    },
    Server,
};
use dj_time_album::{s3::S3EndpointConfig, AlbumDb};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex,
    },
    thread::JoinHandle,
};

const S3_PROFILES_FILE: &str = "album-s3-profiles.dat";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct S3ProfileRecord {
    pub id: String,
    pub name: String,
    pub provider: S3Provider,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    pub access_key: String,
    pub secret_key: String,
    pub path_style: bool,
    pub created_at: i64,
}

impl S3ProfileRecord {
    pub fn to_public(&self) -> S3ProfilePublic {
        S3ProfilePublic {
            id: self.id.clone(),
            name: self.name.clone(),
            provider: self.provider,
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            prefix: self.prefix.clone(),
            has_credentials: !self.access_key.is_empty() && !self.secret_key.is_empty(),
            path_style: self.path_style,
            created_at: self.created_at,
        }
    }

    pub fn to_s3_config(&self) -> S3EndpointConfig {
        S3EndpointConfig {
            provider: self.provider,
            endpoint: self.endpoint.clone(),
            region: self.region.clone(),
            bucket: self.bucket.clone(),
            prefix: self.prefix.clone(),
            access_key: self.access_key.clone(),
            secret_key: self.secret_key.clone(),
            path_style: self.path_style,
        }
    }

    pub fn from_draft(draft: &S3ProfileDraft, existing: Option<&Self>) -> Result<Self> {
        let name = draft.name.trim().to_string();
        ensure!(!name.is_empty(), "请填写存储来源名称");
        let _ = dj_time_album::s3::validate_endpoint(&draft.endpoint)?;
        let ak = match draft.access_key.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => v.to_string(),
            Some(_) => String::new(),
            None => existing.map(|e| e.access_key.clone()).unwrap_or_default(),
        };
        let sk = match draft.secret_key.as_deref().map(str::trim) {
            Some(v) if !v.is_empty() => v.to_string(),
            Some(_) => String::new(),
            None => existing.map(|e| e.secret_key.clone()).unwrap_or_default(),
        };
        ensure!(
            !ak.is_empty() && !sk.is_empty(),
            "请填写 Access Key 和 Secret Key"
        );
        Ok(Self {
            id: existing
                .map(|e| e.id.clone())
                .unwrap_or_else(|| format!("s3-{:x}", rand::random::<u64>())),
            name,
            provider: draft.provider,
            endpoint: draft.endpoint.trim().trim_end_matches('/').to_string(),
            region: if draft.region.trim().is_empty() {
                "us-east-1".into()
            } else {
                draft.region.trim().to_string()
            },
            bucket: draft.bucket.trim().to_string(),
            prefix: draft.prefix.trim().trim_start_matches('/').to_string(),
            access_key: ak,
            secret_key: sk,
            path_style: draft.path_style,
            created_at: existing.map(|e| e.created_at).unwrap_or_else(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs() as i64
            }),
        })
    }
}

pub struct Service {
    pub(crate) root: PathBuf,
    pub(crate) source_gen: Arc<AtomicU64>,
    pub(crate) active_source_id: Option<String>,
    // A local path is provisional until its worker validates it and publishes the source.
    pending_local: Option<String>,
    pub(crate) s3_profiles: Vec<S3ProfileRecord>,
    pub(crate) s3_buckets: Vec<String>,
    pub(crate) s3_test_report: Option<(bool, String)>,
    pub(crate) tile_serial: Arc<AtomicU64>,
    thumbs: thumb::Lane,
    previews: thumb::Lane,
    tiles: thumb::Lane,
    pub(crate) timeline_start: usize,
    pub(crate) filter: PhotoFilter,
    pub(crate) selected_photo_id: Option<i64>,
    pub(crate) active_person_id: Option<i64>,
    searches: thumb::Lane,
    pending_visual: bool,
    results: Arc<Mutex<search::State>>,
    engine: vectors::Engine,
    pub(crate) group_photos: Vec<PhotoCard>,
    pub(crate) ocr_hits: Vec<PhotoCard>,
    pub(crate) ai_answer: String,
    video_search: video_search::Search,
    media_badge: std::cell::Cell<Option<(std::time::Instant, bool)>>,
    pub(crate) pipe: Arc<Mutex<Option<crate::progress::Pipe>>>,
    pub(crate) source_offline: Arc<Mutex<std::collections::HashMap<String, bool>>>,
    pub(crate) probing_sources: Arc<AtomicBool>,
    pub(crate) last_probe: Mutex<Option<std::time::Instant>>,
    pub(crate) active_job_id: Arc<AtomicU64>,
    pub(crate) job_cancel: Arc<AtomicBool>,
    pub(crate) job_pause: Arc<AtomicBool>,
    pub(crate) job_progress: Arc<Mutex<Option<JobProgress>>>,
    pub(crate) job_handle: Option<JoinHandle<()>>,
    pub(crate) player: video_player::Player,
    pub(crate) notice: String,
}

impl Service {
    pub fn new(root: &Path) -> Self {
        let s3_profiles: Vec<S3ProfileRecord> =
            crate::vault::load(&root.join(S3_PROFILES_FILE)).unwrap_or_default();
        let db = AlbumDb::open(root).ok();
        let active = db
            .as_ref()
            .and_then(|d| d.get_str("active_source_id"))
            .filter(|id| {
                db.as_ref()
                    .and_then(|d| d.list_sources().ok())
                    .is_some_and(|list| list.iter().any(|s| &s.id == id))
            })
            .or_else(|| {
                db.as_ref()
                    .and_then(|d| d.list_sources().ok())
                    .and_then(|mut l| (!l.is_empty()).then(|| l.remove(0).id))
            });
        Self {
            root: root.to_path_buf(),
            source_gen: Arc::new(AtomicU64::new(1)),
            active_source_id: active,
            pending_local: None,
            s3_profiles,
            s3_buckets: Vec::new(),
            s3_test_report: None,
            tile_serial: Arc::new(AtomicU64::new(0)),
            previews: Default::default(),
            thumbs: Default::default(),
            tiles: Default::default(),
            timeline_start: 0,
            filter: PhotoFilter::default(),
            selected_photo_id: None,
            active_person_id: None,
            searches: Default::default(),
            pending_visual: false,
            results: Default::default(),
            engine: Default::default(),
            group_photos: Vec::new(),
            ocr_hits: Vec::new(),
            ai_answer: String::new(),
            video_search: Default::default(),
            media_badge: Default::default(),
            pipe: Arc::new(Mutex::new(None)),
            source_offline: Default::default(),
            probing_sources: Arc::new(AtomicBool::new(false)),
            last_probe: Mutex::new(None),
            active_job_id: Arc::new(AtomicU64::new(0)),
            job_cancel: Arc::new(AtomicBool::new(false)),
            job_pause: Arc::new(AtomicBool::new(false)),
            job_progress: Arc::new(Mutex::new(None)),
            job_handle: None,
            player: video_player::Player::new(),
            notice: String::new(),
        }
    }

    // A search progress event refreshes the entire view. Only cache the badge,
    // never the executable path. Playback and extraction always reverify it.
    fn media_ready(&self, prefs: &crate::prefs::Service) -> bool {
        if let Some((at, ready)) = self.media_badge.get() {
            if at.elapsed() < std::time::Duration::from_secs(15) {
                return ready;
            }
        }
        self.video_ffmpeg(prefs).is_some()
    }

    fn video_ffmpeg(&self, prefs: &crate::prefs::Service) -> Option<PathBuf> {
        let path = prefs.verified_ffmpeg().map(|(path, _)| path);
        self.media_badge
            .set(Some((std::time::Instant::now(), path.is_some())));
        path
    }

    pub(crate) fn is_job_running(&self, kind: &str) -> bool {
        self.job_progress
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|j| j.running && j.kind == kind))
            .unwrap_or(false)
    }

    pub(crate) fn spawn_source_probe(&self) {
        let should_probe = {
            let mut last = self.last_probe.lock().unwrap();
            let now = std::time::Instant::now();
            if last.is_some_and(|t| now.duration_since(t) < std::time::Duration::from_secs(15)) {
                false
            } else {
                *last = Some(now);
                true
            }
        };
        if !should_probe {
            return;
        }
        if self
            .probing_sources
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let root = self.root.clone();
        let cache = self.source_offline.clone();
        let probing = self.probing_sources.clone();
        let pipe = self.pipe.clone();
        let gen_ref = self.source_gen.clone();
        std::thread::spawn(move || {
            let sources = AlbumDb::open(&root)
                .ok()
                .and_then(|d| d.list_sources().ok())
                .unwrap_or_default();
            let mut changed = false;
            for s in sources {
                if s.kind != SourceKind::Local {
                    continue;
                }
                let offline = !Path::new(&s.location).exists();
                let mut map = cache.lock().unwrap();
                if map.insert(s.id, offline).unwrap_or(false) != offline {
                    changed = true;
                }
            }
            probing.store(false, Ordering::Release);
            if changed {
                Self::emit(&pipe, Event::SearchReady(gen_ref.load(Ordering::Acquire)));
            }
        });
    }

    pub fn attach_pipe(&mut self, pipe: crate::progress::Pipe) {
        *self.pipe.lock().unwrap() = Some(pipe.clone());
        self.player.attach_pipe(pipe);
    }

    /// The stream lane emits deltas, never a full view that could reset a pending command.
    pub fn stream(&mut self, a: &Op, prefs: &crate::prefs::Service) -> bool {
        match a {
            Op::RequestThumbs {
                source_gen,
                photo_ids,
            } => {
                if *source_gen == self.source_gen.load(Ordering::Acquire) {
                    thumb::spawn_thumb_batch(
                        self,
                        *source_gen,
                        photo_ids.clone(),
                        prefs.proxy().ok().flatten(),
                    )
                }
            }
            Op::RequestMapTiles(keys) => {
                actions::request_tiles(self, keys.clone(), prefs.proxy().ok().flatten())
            }
            Op::CancelPreview => self.cancel_media(),
            Op::RestorePreview(id, turns) => {
                if self.selected_photo_id == Some(*id) {
                    thumb::emit_original_async(self, *id, prefs.proxy().ok().flatten(), *turns);
                }
            }
            _ => return false,
        }
        true
    }
    fn cancel_media(&self) {
        self.thumbs.cancel();
        self.previews.cancel();
        self.tiles.cancel();
        self.tile_serial.fetch_add(1, Ordering::AcqRel);
    }
    pub(crate) fn release_inactive(&self) {
        if !self.job_handle.as_ref().is_some_and(|j| !j.is_finished())
            && !self.results.lock().unwrap().busy
            && !self.video_search.busy()
        {
            self.engine.release();
        }
    }
    pub fn stop(&mut self) {
        self.cancel_media();
        self.clear_search();
        self.video_search.clear();
        self.cancel_job();
        self.engine.release();
        self.player.stop();
    }

    pub fn reload_profiles(&mut self) {
        if let Ok(list) =
            crate::vault::load::<Vec<S3ProfileRecord>>(&self.root.join(S3_PROFILES_FILE))
        {
            self.s3_profiles = list;
        }
    }

    pub(crate) fn save_profiles(&self) -> Result<()> {
        crate::vault::save(&self.root.join(S3_PROFILES_FILE), &self.s3_profiles)
    }

    pub(crate) fn emit(pipe: &Arc<Mutex<Option<crate::progress::Pipe>>>, event: Event) {
        if let Some(p) = pipe.lock().ok().and_then(|g| g.as_ref().cloned()) {
            let mut dst = p.lock().unwrap();
            let _ = dj_studio::write(&mut *dst, &Server::AlbumEvent(Box::new(event)));
        }
    }

    pub(crate) fn active_s3_for_source(
        &self,
        db: &AlbumDb,
        source_id: &str,
    ) -> Option<S3EndpointConfig> {
        let srcs = db.list_sources().ok()?;
        let src = srcs.into_iter().find(|s| s.id == source_id)?;
        if src.kind != SourceKind::S3 {
            return None;
        }
        let pid = src.location.strip_prefix("s3://")?;
        self.s3_profiles
            .iter()
            .find(|p| p.id == pid)
            .map(S3ProfileRecord::to_s3_config)
    }

    pub fn view(&mut self, prefs: &crate::prefs::Service) -> Result<View> {
        let db = AlbumDb::open(&self.root)?;
        actions::settle_local(self, &db)?;
        build_view(self, &db, prefs)
    }

    pub fn handle(
        &mut self,
        op: Op,
        ai: &mut crate::ai::Service,
        prefs: &crate::prefs::Service,
    ) -> Result<View> {
        self.reload_profiles();
        self.notice.clear();
        actions::dispatch(self, op, ai, prefs)
    }
}

pub(crate) fn build_view(
    svc: &Service,
    db: &AlbumDb,
    prefs: &crate::prefs::Service,
) -> Result<View> {
    let mut sources = db.list_sources()?;
    if let Ok(cache) = svc.source_offline.lock() {
        for s in &mut sources {
            if s.kind == SourceKind::Local {
                s.offline_cached = cache.get(&s.id).copied().unwrap_or(false);
            }
        }
    }
    let active = svc
        .active_source_id
        .as_ref()
        .filter(|id| sources.iter().any(|s| &s.id == *id))
        .cloned()
        .or_else(|| sources.first().map(|s| s.id.clone()));

    let mut view = View {
        source_gen: svc.source_gen.load(Ordering::Acquire),
        sources,
        active_source_id: active.clone(),
        s3_profiles: svc
            .s3_profiles
            .iter()
            .map(S3ProfileRecord::to_public)
            .collect(),
        s3_buckets: svc.s3_buckets.clone(),
        s3_test_report: svc.s3_test_report.clone(),
        filter: svc.filter.clone(),
        active_person_id: svc.active_person_id,

        group_photos: svc.group_photos.clone(),
        ocr_hits: svc.ocr_hits.clone(),
        ai_answer: svc.ai_answer.clone(),
        face_model_ready: dj_album_models::group_ready(&svc.root, "face"),
        vision_model_ready: dj_album_models::group_ready(&svc.root, "vision"),
        windows_ocr_ready: crate::ai_tools::ocr::available(),
        ai_enabled: db.get_bool("ai_consent_enabled", false),
        osm_tiles_enabled: db.get_bool("osm_tiles_enabled", false),
        idle_face_scan: db.get_bool("idle_face_scan", true),
        ffmpeg_ready: svc.media_ready(prefs),
        job: svc.job_progress.lock().ok().and_then(|g| g.clone()),
        notice: svc.notice.clone(),
        ..Default::default()
    };

    if let Some(ref sid) = active {
        let filtered = db.query_photos(sid, &svc.filter)?;
        view.total_photos = filtered.len();
        let mut filtered = filtered;
        filtered.sort_by(|a, b| b.date_day.cmp(&a.date_day));
        view.timeline_start = svc.timeline_start.min(filtered.len().saturating_sub(1));
        for (offset, c) in filtered.iter().enumerate() {
            let month = c.date_day.get(..7).unwrap_or("日期未知");
            match view.timeline_months.last_mut() {
                Some((name, _, count)) if name == month => *count += 1,
                _ => view.timeline_months.push((month.to_string(), offset, 1)),
            }
            view.timeline_ids.push(c.id);
        }
        view.sections = AlbumDb::group_timeline(
            filtered
                .into_iter()
                .skip(view.timeline_start)
                .take(60)
                .collect(),
        );
        view.on_this_day = db.on_this_day(sid)?;
        if let Some(pid) = svc.selected_photo_id {
            view.selected_photo = db.photo_detail(pid)?;
        }
        view.people = db.list_people(sid)?;
        view.face_review = db.face_review(sid)?;
        view.face_threshold = db.face_threshold(sid);
        view.needs_repair = db.needs_face_repair(sid)?;
        (view.semantic_total, view.semantic_ready) = db.vector_counts(sid)?;
        if let Ok(state) = svc.results.lock() {
            view.search_results = state.cards.clone();
            view.searching = state.busy;
            view.search_note = state.note.clone();
        }
        if let Some(pid) = svc.active_person_id {
            view.active_person_photos = db.query_photos(
                sid,
                &PhotoFilter {
                    person_ids: vec![pid],
                    ..Default::default()
                },
            )?;
        }
        view.cluster_backups = db.list_cluster_backups(sid)?;
        view.duplicates = db.find_duplicates(sid)?;
        view.scenes = db.scene_buckets(sid)?;
        let (pins, trips, missing) = db.map_and_trips(sid)?;
        view.map_pins = pins;
        view.trips = trips;
        view.missing_gps_count = missing;
        view.growth = db.growth_milestones(sid)?;
        view.videos = db.list_videos(sid)?;
        svc.video_search.apply(&mut view);
        let (unidx, unf, missf, unocr) = db.counts_summary(sid)?;
        view.unindexed_visual = unidx;
        view.unscanned_faces = unf;
        view.missing_faces_count = missf;
        view.un_ocred_count = unocr;
    }

    Ok(view)
}
