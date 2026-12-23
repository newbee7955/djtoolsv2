//! Search the current source's extracted frames. A new query replaces pending
//! work without interrupting photo indexing or opening the original video.
use super::{thumb, Service};
use anyhow::{ensure, Context, Result};
use dj_studio::album::{Event, VideoHit, View};
use dj_time_album::AlbumDb;
use std::sync::{atomic::Ordering, Arc, Mutex};

#[derive(Default)]
struct Results {
    hits: Vec<VideoHit>,
    note: String,
    busy: bool,
}

#[derive(Default)]
pub(super) struct Search {
    lane: thumb::Lane,
    results: Arc<Mutex<Results>>,
    after_index: Option<String>,
}

impl Search {
    pub fn clear(&mut self) {
        self.lane.cancel();
        self.after_index = None;
        *self.results.lock().unwrap() = Results::default();
    }

    pub fn busy(&self) -> bool {
        self.results.lock().unwrap().busy
    }

    pub fn apply(&self, view: &mut View) {
        let state = self.results.lock().unwrap();
        view.video_hits = state.hits.clone();
        view.video_note = state.note.clone();
        view.video_searching = state.busy;
    }
}

impl Service {
    pub(super) fn resume_video_search(&mut self, db: &AlbumDb) -> Result<()> {
        if !self.is_job_running("video") {
            if let Some(query) = self.video_search.after_index.take() {
                self.search_video(db, query)?;
            }
        }
        Ok(())
    }

    pub(super) fn search_video(&mut self, db: &AlbumDb, query: String) -> Result<()> {
        let sid = self.active_source_id.clone().context("请先选择相册来源")?;
        self.video_search.clear();
        let query = query.trim().to_owned();
        ensure!(query.len() <= 2048, "搜索内容过长");
        let results = self.video_search.results.clone();
        if self.is_job_running("video") {
            self.video_search.after_index = Some(query);
            let mut state = results.lock().unwrap();
            state.busy = true;
            state.note = "正在抽取关键帧，完成后自动搜索".into();
            return Ok(());
        }
        let total = db.video_frame_count(&sid)?;
        if total == 0 {
            results.lock().unwrap().note = if db.list_videos(&sid)?.is_empty() {
                "请先添加本地视频文件".into()
            } else {
                "没有可检索的关键帧，请先点击「抽取关键帧」".into()
            };
            return Ok(());
        }
        let semantic = !query.is_empty()
            && db.get_bool("ai_consent_enabled", false)
            && dj_album_models::group_ready(&self.root, "vision");
        let root = self.root.clone();
        let generation = self.source_gen.clone();
        let gen = generation.load(Ordering::Acquire);
        let engine = self.engine.clone();
        let pipe = self.pipe.clone();
        *results.lock().unwrap() = Results {
            busy: true,
            note: "正在搜索视频关键帧…".into(),
            ..Default::default()
        };
        self.video_search.lane.submit(move |lane, id| {
            let stop =
                || lane.load(Ordering::Acquire) != id || generation.load(Ordering::Acquire) != gen;
            let publish = |hits: Option<Vec<VideoHit>>, note: String, busy: bool| {
                let mut state = results.lock().unwrap();
                if stop() {
                    return;
                }
                if let Some(hits) = hits {
                    state.hits = hits;
                }
                state.note = note;
                state.busy = busy;
                drop(state);
                Service::emit(&pipe, Event::SearchReady(gen));
            };
            let run = || -> Result<()> {
                let db = AlbumDb::open(&root)?;
                let find = |v: Option<&[f32]>| db.ranked_video_frames(&sid, &query, &root, v, stop);
                let hits = find(None)?;
                if !semantic {
                    let mode = if query.is_empty() {
                        "按时间浏览"
                    } else {
                        "关键词检索"
                    };
                    publish(
                        Some(hits),
                        format!("{mode} · 共 {total} 帧，最多显示 48 个时间点"),
                        false,
                    );
                    return Ok(());
                }
                publish(Some(hits), "已检索关键词，正在本机匹配画面…".into(), true);
                ensure!(
                    !stop() && db.get_bool("ai_consent_enabled", false),
                    "已取消智能检索"
                );
                let text = engine.run(&root, false, query.as_bytes().to_vec())?;
                let mut after = 0;
                let mut missing = 0;
                let mut done = 0usize;
                let mut report = std::time::Instant::now();
                loop {
                    ensure!(!stop(), "检索已取消");
                    let batch = db.pending_video_frames(&sid, after)?;
                    if batch.is_empty() {
                        break;
                    }
                    if after == 0 {
                        publish(
                            Some(find(Some(&text))?),
                            "正在补建本地画面索引，可随时取消".into(),
                            true,
                        );
                    }
                    for frame in batch {
                        ensure!(
                            !stop() && db.get_bool("ai_consent_enabled", false),
                            "已取消智能检索"
                        );
                        after = frame.id;
                        let Ok(jpeg) = frame.jpeg(&root) else {
                            missing += 1;
                            continue;
                        };
                        let v = engine.run(&root, true, jpeg)?;
                        ensure!(!stop(), "检索已取消");
                        if db.save_video_vector(&sid, frame.id, &v)? {
                            done += 1;
                        }
                        if done.is_power_of_two() || report.elapsed().as_secs() >= 2 {
                            // Re-rank at exponentially spaced checkpoints, not for every new frame.
                            let partial = if done.is_power_of_two() {
                                Some(find(Some(&text))?)
                            } else {
                                None
                            };
                            publish(
                                partial,
                                format!("正在补建本地画面索引 · 本次已处理 {done} 帧"),
                                true,
                            );
                            report = std::time::Instant::now();
                        }
                    }
                }
                let mut note =
                    format!("本地语义与关键词检索 · 共 {total} 帧，最多显示 48 个时间点");
                if missing > 0 {
                    note.push_str(&format!(" · {missing} 帧缺少缓存，请重新抽取"));
                }
                publish(Some(find(Some(&text))?), note, false);
                Ok(())
            };
            if let Err(e) = run() {
                publish(None, format!("检索未完成，已保留当前结果 · {e}"), false);
            }
        });
        Ok(())
    }
}
