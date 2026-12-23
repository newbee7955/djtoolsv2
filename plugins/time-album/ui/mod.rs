use super::{layout::*, *};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::album::{
    Event as AlbumEvent, GridDensity, Op as AlbumOp, PhotoFilter, S3Provider, Tab as AlbumTab,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

mod discover;
mod map;
mod memories;
mod organize;
mod people;
mod source_modal;
#[path = "../../../runtime/ui/src/standby.rs"]
mod standby;
mod timeline;
mod video_search;
mod viewer;

pub(crate) struct Panel {
    pub(super) tab: AlbumTab,
    pub(super) scroll_epoch: u64,
    pub(super) density: GridDensity,
    pub(super) show_source_modal: bool,

    // Search & filter inputs
    pub(super) search_input: Entity<InputState>,
    pub(super) date_from_input: Entity<InputState>,
    pub(super) date_to_input: Entity<InputState>,
    pub(super) visual_query_input: Entity<InputState>,
    pub(super) visual_year_input: Entity<InputState>,
    pub(super) ocr_query_input: Entity<InputState>,
    pub(super) video_query_input: Entity<InputState>,

    // S3 profile editor fields
    pub(super) s3_editing_id: Option<String>,
    pub(super) s3_provider: S3Provider,
    pub(super) s3_path_style: bool,
    pub(super) s3_fields: HashMap<&'static str, Entity<InputState>>,

    // Viewer & batch selection
    pub(super) selected_ids: HashSet<i64>,
    pub(super) zoom_pct: u32,
    pub(super) slideshow: bool,
    atlas: map::Atlas,
    rail_year: Option<String>,
    rail_scroll: ScrollHandle,
    photo_scroll: ScrollHandle,
    pub(super) viewport: (f32, f32),
    playlist: Vec<i64>,
    interval: u32,
    elapsed: u32,
    paused: bool,
    turns: u8,
    pan: (f32, f32),
    dragging: Option<Point<Pixels>>,
    pending_refresh: bool,
    pending_video: Option<AlbumOp>,
    pending_repair: bool,
    scene_queue: Vec<i64>,
    scene_model: String,
    scene_current: Option<i64>,
    awaiting_image: Option<i64>,
    pub(super) original_failed: bool,
    visible_ids: Vec<i64>,
    parked_preview: Option<(i64, Arc<Image>)>,
    viewer_focus: FocusHandle,
    focus_on_open: bool,
    idle_attempted: bool,
    pub(super) original_img: Option<Arc<Image>>,
    pub(super) new_tag_input: Entity<InputState>,
    pub(super) rename_input: Entity<InputState>,
    pub(super) ai_question_input: Entity<InputState>,

    // People & Organize inputs
    pub(super) person_name_input: Entity<InputState>,
    pub(super) birthday_input: Entity<InputState>,
    pub(super) person_is_family: bool,
    pub(super) rename_person_input: Entity<InputState>,
    pub(super) merge_target_id: Option<i64>,
    pub(super) split_name_input: Entity<InputState>,
    pub(super) cluster_threshold: f32,
    pub(super) show_singles: bool,
    pub(super) show_review: bool,
    pub(super) search_people: bool,
    pub(super) broad_results: bool,
    pub(super) discover_people: HashSet<i64>,
    pub(super) person_filter: Entity<InputState>,
    pub(super) merge_filter: Entity<InputState>,
    pub(super) group_pick_ids: HashSet<i64>,

    // Caches
    pub(super) thumbs: kit::ImageLru<(String, i64)>,
    standby: standby::Standby<(String, i64)>,
    observed: std::cell::RefCell<std::rc::Rc<std::cell::RefCell<Vec<i64>>>>,
    missing: HashSet<i64>,
    append: Option<(u64, usize)>,
    failed_at: Option<usize>,
    reflow: std::cell::Cell<(usize, usize, usize, usize)>,
    pub(super) requested_gen: u64,
    pub(super) requested_ids: HashSet<i64>,
    pub(super) map_tiles: kit::ImageLru<(u32, u32, u32)>,

    // Video player state
    pub(super) video_frame: Option<Arc<Image>>,
    pub(super) active_video_id: Option<i64>,
    pub(super) video_playing: bool,
    pub(super) video_pos: f64,
    pub(super) video_dur: f64,
    pub(super) video_seek_input: Entity<InputState>,
}

impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        cx.spawn_in(w, async move |this, cx| {
            let mut ticks = 0u32;
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_secs(1))
                    .await;
                ticks = ticks.wrapping_add(1);
                if this
                    .update_in(cx, |s, _, cx| {
                        if s.busy {
                            return;
                        }
                        let a = &s.desk.album;
                        let p = &mut s.desk.album_panel;
                        if let Some(op) = p.pending_video.take() {
                            s.album_dispatch(op, cx);
                            return;
                        }
                        if p.pending_refresh {
                            p.pending_refresh = false;
                            s.album_dispatch(AlbumOp::Refresh, cx);
                            return;
                        }
                        if p.pending_repair
                            && a.needs_repair
                            && a.active_source_id.is_some()
                            && !a.job.as_ref().is_some_and(|j| j.running)
                        {
                            p.pending_repair = false;
                            s.album_dispatch(AlbumOp::RepairFaces(a.source_gen), cx);
                            return;
                        }
                        if p.slideshow && !p.paused {
                            p.elapsed += 1;
                            if p.elapsed >= p.interval {
                                p.elapsed = 0;
                                if let Some(id) = a.selected_photo.as_ref().map(|d| d.card.id) {
                                    if let Some(i) = p.playlist.iter().position(|v| *v == id) {
                                        let next = p.playlist[(i + 1) % p.playlist.len()];
                                        if next != id {
                                            s.album_dispatch(AlbumOp::OpenPhoto(next), cx);
                                        }
                                    }
                                }
                            }
                        } else if ticks % 30 == 0
                            && a.idle_face_scan
                            && a.ai_enabled
                            && a.face_model_ready
                            && a.unscanned_faces > 0
                            && !a.job.as_ref().is_some_and(|j| j.running)
                            && a.selected_photo.is_none()
                        {
                            use windows_sys::Win32::{
                                System::SystemInformation::GetTickCount,
                                UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
                            };
                            let mut info = LASTINPUTINFO {
                                cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
                                dwTime: 0,
                            };
                            // Windows writes synchronously into this stack buffer.
                            let idle = unsafe {
                                GetLastInputInfo(&mut info) != 0
                                    && GetTickCount().wrapping_sub(info.dwTime) >= 60_000
                            };
                            if !idle {
                                p.idle_attempted = false;
                            }
                            if idle && !p.idle_attempted {
                                p.idle_attempted = true;
                                s.album_dispatch(AlbumOp::IdleScan(a.source_gen), cx);
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut s3_fields = HashMap::new();
        for (k, ph) in [
            ("name", "例如 腾讯云家庭相册"),
            ("endpoint", "https://cos.ap-shanghai.myqcloud.com"),
            ("region", "ap-shanghai 或 us-east-1"),
            ("bucket", "存储桶名称"),
            ("prefix", "可选目录前缀，如 photos/"),
            ("ak", "AccessKeyId"),
            ("sk", "SecretAccessKey（留空保留原密钥）"),
        ] {
            s3_fields.insert(
                k,
                cx.new(|cx| InputState::new(w, cx).placeholder(ph).masked(k == "sk")),
            );
        }

        let visual_query_input = cx
            .new(|cx| InputState::new(w, cx).placeholder("描述画面、地点或人物，例如 海边的小狗"));
        let visual_year_input = cx.new(|cx| InputState::new(w, cx).placeholder("年份"));
        for field in [&visual_query_input, &visual_year_input] {
            cx.subscribe_in(field, w, |s, _, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::PressEnter { .. })
                    && s.desk.album_panel.tab == AlbumTab::Discover
                {
                    s.search_album_text(cx);
                }
            })
            .detach();
        }
        let video_query_input =
            cx.new(|cx| InputState::new(w, cx).placeholder("输入颜色、场景、画面文字或视频名"));
        cx.subscribe_in(&video_query_input, w, |s, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::PressEnter { .. })
                && s.desk.album_panel.tab == AlbumTab::VideoSearch
            {
                s.search_album_video(cx);
            }
        })
        .detach();
        let person_filter = cx.new(|cx| InputState::new(w, cx).placeholder("筛选人物名称或编号"));
        let merge_filter = cx.new(|cx| InputState::new(w, cx).placeholder("查找要合并到的人物"));
        for field in [&person_filter, &merge_filter] {
            cx.subscribe_in(field, w, |_, _, _: &InputEvent, _, cx| cx.notify())
                .detach();
        }
        Self {
            tab: AlbumTab::Timeline,
            scroll_epoch: 0,
            rail_year: None,
            rail_scroll: ScrollHandle::default(),
            photo_scroll: ScrollHandle::default(),
            viewport: (0., 0.),
            density: GridDensity::Standard,
            show_source_modal: false,
            search_input: cx
                .new(|cx| InputState::new(w, cx).placeholder("搜索文件名、地点、标签或文字...")),
            date_from_input: cx.new(|cx| InputState::new(w, cx).placeholder("起始 YYYY-MM-DD")),
            date_to_input: cx.new(|cx| InputState::new(w, cx).placeholder("结束 YYYY-MM-DD")),
            visual_query_input,
            visual_year_input,
            person_filter,
            merge_filter,
            ocr_query_input: cx
                .new(|cx| InputState::new(w, cx).placeholder("检索票据/截图里的中英文文字...")),
            video_query_input,
            s3_editing_id: None,
            s3_provider: S3Provider::AwsS3,
            s3_path_style: false,
            s3_fields,
            selected_ids: HashSet::new(),
            zoom_pct: 100,
            slideshow: false,
            atlas: Default::default(),
            playlist: vec![],
            interval: 5,
            elapsed: 0,
            paused: false,
            turns: 0,
            pan: (0., 0.),
            dragging: None,
            pending_refresh: false,
            pending_video: None,
            pending_repair: false,
            scene_queue: vec![],
            scene_model: String::new(),
            scene_current: None,
            awaiting_image: None,
            parked_preview: None,
            viewer_focus: cx.focus_handle(),
            focus_on_open: false,
            idle_attempted: false,
            original_img: None,
            new_tag_input: cx.new(|cx| InputState::new(w, cx).placeholder("添加自定义标签...")),
            rename_input: cx.new(|cx| InputState::new(w, cx).placeholder("输入新文件名...")),
            ai_question_input: cx
                .new(|cx| InputState::new(w, cx).placeholder("向视觉模型提问此照片内容...")),
            person_name_input: cx.new(|cx| InputState::new(w, cx).placeholder("人物姓名...")),
            birthday_input: cx
                .new(|cx| InputState::new(w, cx).placeholder("生日 YYYY-MM-DD（可选）")),
            person_is_family: false,
            rename_person_input: cx.new(|cx| InputState::new(w, cx).placeholder("新人物姓名")),
            merge_target_id: None,
            split_name_input: cx.new(|cx| InputState::new(w, cx).placeholder("拆出后的新人物姓名")),
            cluster_threshold: 0.38,
            show_singles: false,
            show_review: false,
            search_people: false,
            broad_results: false,
            discover_people: Default::default(),
            group_pick_ids: HashSet::new(),
            standby: standby::Standby::new(),
            visible_ids: Vec::new(),
            original_failed: false,
            thumbs: kit::ImageLru::new(16 * 1024 * 1024),
            observed: Default::default(),
            missing: Default::default(),
            append: None,
            failed_at: None,
            reflow: Default::default(),
            requested_gen: 0,
            requested_ids: HashSet::new(),
            map_tiles: kit::ImageLru::new(14 * 1024 * 1024),
            video_frame: None,
            active_video_id: None,
            video_playing: false,
            video_pos: 0.0,
            video_dur: 0.0,
            video_seek_input: cx.new(|cx| InputState::new(w, cx).placeholder("秒数如 12.5")),
        }
    }

    pub(super) fn clear_s3_secrets(&mut self, w: &mut Window, cx: &mut Ctx) {
        self.s3_fields.insert(
            "sk",
            cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("SecretAccessKey（留空保留原密钥）")
                    .masked(true)
            }),
        );
    }
}

impl Desktop {
    pub(super) fn go_album_tab(&mut self, tab: AlbumTab, w: &mut Window, cx: &mut Ctx) {
        self.desk.album_panel.tab = tab;
        self.desk.album_panel.pending_repair |=
            tab == AlbumTab::People && self.desk.album.needs_repair;
        if tab == AlbumTab::People
            && self.desk.album.needs_repair
            && self.desk.album.active_source_id.is_some()
            && !self.busy
            && !self.album_has_active_job()
        {
            self.desk.album_panel.pending_repair = false;
            self.album_dispatch(AlbumOp::RepairFaces(self.desk.album.source_gen), cx);
        }
        if tab == AlbumTab::Timeline && self.desk.album.active_source_id.is_some() {
            self.reset_timeline(w, cx);
        }
        self.atlas_sync();
        cx.notify();
    }
    fn next_scene(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.album_panel;
        if let Some(id) = p.scene_queue.pop() {
            p.scene_current = Some(id);
            let selection = Some(p.scene_model.clone());
            self.album_dispatch(
                AlbumOp::AnalyzePhotoWithAi {
                    photo_id: id,
                    selection,
                    question: None,
                },
                cx,
            );
        }
    }
    pub(crate) fn album_dispatch(&mut self, op: AlbumOp, cx: &mut Ctx) {
        let p = &mut self.desk.album_panel;
        if self.busy {
            // A search result can already be clickable while its refresh is in flight.
            // Keep the last intent and dispatch only after the response for this source.
            if matches!(
                op,
                AlbumOp::SearchVideos(_)
                    | AlbumOp::CancelVideoSearch
                    | AlbumOp::VideoOpen { .. }
                    | AlbumOp::VideoStop
            ) {
                p.pending_video = Some(op);
            }
            return;
        }
        if let AlbumOp::VideoOpen {
            video_id,
            seek_secs,
        } = &op
        {
            let Some(video) = self.desk.album.videos.iter().find(|v| v.id == *video_id) else {
                return;
            };
            kit::release_image(&mut p.video_frame, cx);
            p.active_video_id = Some(*video_id);
            p.video_playing = false;
            p.video_pos = *seek_secs;
            p.video_dur = video.duration_secs;
        }
        if matches!(
            op,
            AlbumOp::VisualSearchText { .. }
                | AlbumOp::VisualSearchImage { .. }
                | AlbumOp::FindSimilarToPhoto(_)
                | AlbumOp::ClearSearch
        ) {
            p.broad_results = false;
        }
        if matches!(op, AlbumOp::OpenPhoto(_) | AlbumOp::ClosePhoto) {
            p.awaiting_image = if let AlbumOp::OpenPhoto(id) = &op {
                Some(*id)
            } else {
                None
            };
            p.parked_preview = None;
            p.original_failed = false;
            p.focus_on_open = p.awaiting_image.is_some();
            kit::release_image(&mut p.original_img, cx);
            p.pan = (0., 0.);
            p.dragging = None;
            p.turns = 0;
            p.zoom_pct = 100;
            p.elapsed = 0;
        }
        if matches!(
            op,
            AlbumOp::SetFilter(_) | AlbumOp::TimelinePage(_) | AlbumOp::SelectSource(_)
        ) {
            p.rail_year = None;
            p.scroll_epoch = p.scroll_epoch.wrapping_add(1);
            p.failed_at = None;
            p.requested_ids.clear();
            p.missing.clear();
            let _ = self.tx.send(Client::Studio(Box::new(Op::Album(Box::new(
                AlbumOp::CancelPreview,
            )))));
            p.photo_scroll = ScrollHandle::default();
            p.rail_scroll = ScrollHandle::default();
        }
        if matches!(op, AlbumOp::SetFilter(_)) {
            p.selected_ids.clear();
        }
        if matches!(op, AlbumOp::ClosePhoto) {
            p.slideshow = false;
        }
        self.request(Op::Album(Box::new(op)), None, cx);
    }

    pub(crate) fn album_has_active_job(&self) -> bool {
        self.desk.album.job.as_ref().is_some_and(|j| j.running)
    }

    pub(crate) fn received_album(&mut self, _w: &mut Window, cx: &mut Ctx) {
        let cur_gen = self.desk.album.source_gen;
        if self.desk.album_panel.requested_gen != cur_gen {
            let p = &mut self.desk.album_panel;
            p.idle_attempted = false;
            p.pending_repair = self.desk.album.needs_repair;
            p.cluster_threshold = self.desk.album.face_threshold.clamp(0.30, 0.80);
            p.discover_people.clear();
            p.search_people = false;
            p.show_review = false;
            p.show_singles = false;
            p.person_filter.update(cx, |i, cx| i.set_value("", _w, cx));
            p.merge_filter.update(cx, |i, cx| i.set_value("", _w, cx));
            p.scene_queue.clear();
            p.scene_current = None;
            p.atlas = Default::default();
            p.selected_ids.clear();
            p.group_pick_ids.clear();
            p.standby.clear();
            p.visible_ids.clear();
            p.parked_preview = None;
            p.thumbs.clear(cx);
            p.missing.clear();
            p.map_tiles.clear(cx);
            kit::release_image(&mut p.video_frame, cx);
            p.pending_video = None;
            p.active_video_id = None;
            p.video_playing = false;
            p.video_pos = 0.;
            p.video_dur = 0.;
            p.playlist.clear();
            p.slideshow = false;
            self.desk.album_panel.requested_gen = cur_gen;
            self.desk.album_panel.requested_ids.clear();
            kit::release_image(&mut self.desk.album_panel.original_img, cx);
        }
        self.desk
            .album_panel
            .discover_people
            .retain(|id| self.desk.album.people.iter().any(|p| p.id == *id));
        // Give Esc and the navigation keys a target even when opened from a
        // non-focusable thumbnail. Background refreshes must not steal focus
        // from an in-progress rename, tag or question.
        if let Some(detail) = &self.desk.album.selected_photo {
            let panel = &mut self.desk.album_panel;
            if panel.focus_on_open && panel.awaiting_image == Some(detail.card.id) {
                panel.viewer_focus.focus(_w, cx);
                panel.focus_on_open = false;
            }
        }
        if self.desk.album.selected_photo.is_none() {
            kit::release_image(&mut self.desk.album_panel.original_img, cx);
            self.desk.album_panel.slideshow = false;
        }
        if !self.desk.album.notice.is_empty() {
            self.notice = self.desk.album.notice.clone();
        }
        if self.desk.album.notice == "已完成 AI 视觉分析并保存至本地相册库"
            && self.desk.album_panel.scene_current.take().is_some()
        {
            self.next_scene(cx);
        }
        self.atlas_sync();
        if let Some(op) = self.desk.album_panel.pending_video.take() {
            self.album_dispatch(op, cx);
        }
        cx.notify();
    }

    fn stream_album(&self, op: AlbumOp) {
        let _ = self
            .tx
            .send(Client::Studio(Box::new(Op::Album(Box::new(op)))));
    }

    pub(crate) fn album_idle(&mut self, hidden: bool, cx: &mut Ctx) {
        let p = &mut self.desk.album_panel;
        if hidden {
            let source = self.desk.album.active_source_id.clone().unwrap_or_default();
            p.standby.park(
                &mut p.thumbs,
                p.awaiting_image
                    .into_iter()
                    .chain(p.visible_ids.iter().copied())
                    .map(|id| (source.clone(), id)),
                360 * 360 * 4,
                if p.awaiting_image.is_some() {
                    640 << 10
                } else {
                    0
                },
                cx,
            );
            p.requested_ids.clear();
            p.missing.clear();
            p.map_tiles.clear(cx);
            p.atlas.forget_requests();
            if !p.video_playing {
                if let Some(frame) = &p.video_frame {
                    frame.clone().remove_asset(cx)
                }
            }
            if !p.slideshow {
                p.parked_preview = p.original_img.take().and_then(|image| {
                    image.clone().remove_asset(cx);
                    let id = p.awaiting_image?;
                    (image.bytes.len() <= 2 << 20).then_some((id, image))
                });
                self.stream_album(AlbumOp::CancelPreview);
            }
        } else {
            p.standby.resume(&mut p.thumbs, 360 * 360 * 4, cx);
            if let Some((id, image)) = p.parked_preview.take() {
                if p.awaiting_image == Some(id)
                    && self
                        .desk
                        .album
                        .selected_photo
                        .as_ref()
                        .is_some_and(|photo| photo.card.id == id)
                {
                    p.original_img = Some(image);
                }
            }
            if let Some(id) = p.awaiting_image.filter(|_| p.original_img.is_none()) {
                let turns = p.turns;
                self.stream_album(AlbumOp::RestorePreview(id, turns))
            }
            self.atlas_sync();
        }
    }

    // Collect all cards in the current clip in prepaint. A pending request is
    // replaced by one complete viewport, never one new thread per thumbnail.
    fn album_probe(&self, id: i64, cx: &Ctx) -> impl IntoElement {
        let batch = self.desk.album_panel.observed.borrow().clone();
        let generation = self.desk.album.source_gen;
        let entity = cx.weak_entity();
        canvas(
            move |bounds, w, cx| {
                let mut clip = w.content_mask().bounds;
                clip.origin.y -= px(180.);
                clip.size.height += px(360.);
                if !bounds.intersects(&clip) || crate::dock::hidden() {
                    return;
                }
                let send = batch.borrow().is_empty();
                batch.borrow_mut().push(id);
                if send {
                    w.defer(cx, move |_, cx| {
                        let _ = entity.update(cx, |s, cx| {
                            let p = &mut s.desk.album_panel;
                            if s.resting
                                || s.desk.album.source_gen != generation
                                || !std::rc::Rc::ptr_eq(&batch, &*p.observed.borrow())
                            {
                                return;
                            }
                            let Some(sid) = s.desk.album.active_source_id.clone() else {
                                return;
                            };
                            let seen = batch.borrow();
                            p.visible_ids.clear();
                            p.visible_ids.extend(seen.iter().copied().take(32));
                            let budget = (seen.len() + 6).clamp(18, 112) * 530_000;
                            p.thumbs.set_budget(budget, cx);
                            let mut ids = Vec::new();
                            for &id in seen.iter() {
                                if p.thumbs.get(&(sid.clone(), id)).is_none()
                                    && !p.missing.contains(&id)
                                    && !ids.contains(&id)
                                {
                                    ids.push(id);
                                    if ids.len() == 96 {
                                        break;
                                    }
                                }
                            }
                            if ids.is_empty() || ids.iter().all(|id| p.requested_ids.contains(id)) {
                                return;
                            }
                            p.requested_ids = ids.iter().copied().collect();
                            s.stream_album(AlbumOp::RequestThumbs {
                                source_gen: generation,
                                photo_ids: ids,
                            })
                        });
                    });
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .size_full()
    }
    pub(crate) fn album_failed(&mut self) {
        let p = &mut self.desk.album_panel;
        if let Some((_, start)) = p.append.take() {
            p.failed_at = Some(start)
        }
    }
    pub(crate) fn apply_album_update(
        &mut self,
        mut v: dj_studio::album::View,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let a = &mut self.desk.album;
        let p = &mut self.desk.album_panel;
        if let Some(at) = v.append_at {
            let next = a.timeline_start + a.sections.iter().map(|g| g.photos.len()).sum::<usize>();
            if p.append.take() != Some((p.scroll_epoch, at))
                || at != next
                || v.source_gen != a.source_gen
                || v.active_source_id != a.active_source_id
            {
                return;
            }
            let batch = v
                .sections
                .iter()
                .flat_map(|g| g.photos.iter().map(|c| c.id))
                .collect::<Vec<_>>();
            if batch.is_empty()
                || a.timeline_ids.get(at..at + batch.len()) != Some(batch.as_slice())
            {
                p.failed_at = Some(at);
                return;
            }
            p.failed_at = None;
            for row in v.sections {
                if let Some(last) = a.sections.last_mut().filter(|l| l.date_day == row.date_day) {
                    last.photos.extend(row.photos);
                    last.count = last.photos.len();
                } else {
                    a.sections.push(row)
                }
            }
            return;
        }
        // Opening a large photo does not invalidate previously loaded rows.
        if v.source_gen == a.source_gen
            && v.active_source_id == a.active_source_id
            && v.filter == a.filter
            && v.timeline_start == a.timeline_start
            && v.timeline_ids == a.timeline_ids
            && a.sections.iter().map(|g| g.photos.len()).sum::<usize>() > 60
        {
            let mut previous = std::mem::take(&mut a.sections);
            for (base, fresh) in previous
                .iter_mut()
                .flat_map(|g| g.photos.iter_mut())
                .zip(v.sections.drain(..).flat_map(|g| g.photos))
            {
                *base = fresh
            }
            v.sections = previous;
        } else if v.timeline_ids != a.timeline_ids {
            p.failed_at = None;
        }
        *a = v;
        self.received_album(w, cx)
    }
    pub(crate) fn album_event(&mut self, ev: AlbumEvent, cx: &mut Ctx) {
        match ev {
            AlbumEvent::ThumbReady {
                source_gen,
                source_id,
                photo_id,
                b64,
            } => {
                let p = &mut self.desk.album_panel;
                if self.resting
                    || self.desk.album.source_gen != source_gen
                    || self.desk.album.active_source_id.as_deref() != Some(&source_id)
                    || !p.requested_ids.remove(&photo_id)
                {
                    return;
                }
                if let Some(bytes) = STANDARD.decode(&b64).ok().filter(|v| !v.is_empty()) {
                    p.thumbs.insert(
                        (source_id, photo_id),
                        Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)),
                        360 * 360 * 4,
                        cx,
                    );
                } else {
                    if p.missing.len() >= 512 {
                        p.missing.clear()
                    }
                    p.missing.insert(photo_id);
                }
            }
            AlbumEvent::OriginalReady {
                photo_id,
                b64,
                turns,
            } => {
                if self.resting || turns != self.desk.album_panel.turns {
                    return;
                }
                if self.desk.album_panel.awaiting_image == Some(photo_id) {
                    if b64.is_empty() {
                        kit::release_image(&mut self.desk.album_panel.original_img, cx);
                        self.desk.album_panel.original_failed = true;
                        cx.notify();
                    } else if let Ok(bytes) = STANDARD.decode(&b64) {
                        kit::release_image(&mut self.desk.album_panel.original_img, cx);
                        self.desk.album_panel.original_img =
                            Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)));
                        self.desk.album_panel.original_failed = false;
                    }
                }
            }
            AlbumEvent::MapTileReady { z, x, y, b64 } => {
                if self.resting || self.desk.album_panel.tab != AlbumTab::Memories {
                    return;
                }
                if b64.is_empty() {
                    self.desk.album_panel.atlas.failed((z, x, y));
                    cx.notify();
                    return;
                }
                if let Ok(bytes) = STANDARD.decode(&b64) {
                    self.desk.album_panel.map_tiles.insert(
                        (z, x, y),
                        Arc::new(Image::from_bytes(ImageFormat::Png, bytes)),
                        256 * 256 * 4,
                        cx,
                    );
                }
            }
            AlbumEvent::VideoFrameReady {
                video_id,
                timestamp_secs,
                duration_secs,
                playing,
                b64,
            } => {
                let p = &mut self.desk.album_panel;
                if p.active_video_id == Some(video_id) {
                    p.video_playing = playing;
                    p.video_pos = timestamp_secs;
                    if duration_secs > 0.0 {
                        p.video_dur = duration_secs;
                    }
                    if !self.resting && !b64.is_empty() {
                        if let Ok(bytes) = STANDARD.decode(&b64) {
                            kit::release_image(&mut p.video_frame, cx);
                            p.video_frame =
                                Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)));
                        }
                    }
                }
            }
            AlbumEvent::VideoPlaybackEnded { video_id } => {
                if self.desk.album_panel.active_video_id == Some(video_id) {
                    self.desk.album_panel.video_playing = false;
                }
            }
            AlbumEvent::SearchReady(generation) => {
                if self.desk.album.source_gen == generation {
                    self.desk.album_panel.pending_refresh = true;
                    if !self.busy {
                        self.desk.album_panel.pending_refresh = false;
                        self.album_dispatch(AlbumOp::Refresh, cx);
                    }
                }
            }
            AlbumEvent::JobUpdated(jp) => {
                if !jp.running {
                    if jp.kind == "gps" || jp.kind == "scan" {
                        self.desk.album_panel.atlas = Default::default();
                    }
                    if jp.kind == "scan" {
                        // Replaced files keep their photo IDs. Reload visible tiles after
                        // the scan without disturbing the current filter, scroll or selection.
                        let panel = &mut self.desk.album_panel;
                        panel.standby.clear();
                        panel.thumbs.clear(cx);
                        panel.missing.clear();
                        panel.requested_ids.clear();
                    }
                    self.desk.album_panel.pending_refresh = true;
                    self.notice = jp.message.clone();
                }
                self.desk.album.job = Some(jp);
            }
            AlbumEvent::StateChanged(view) => {
                self.desk.album = *view;
                if !self.desk.album.notice.is_empty() {
                    self.notice = self.desk.album.notice.clone();
                }
            }
        }
        cx.notify();
    }

    pub(super) fn reset_timeline(&mut self, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.album_panel;
        p.scroll_epoch = p.scroll_epoch.wrapping_add(1);
        for field in [&p.search_input, &p.date_from_input, &p.date_to_input] {
            field.update(cx, |i, cx| i.set_value(String::new(), w, cx));
        }
        self.apply_album_filter(PhotoFilter::default(), cx)
    }
    pub(super) fn apply_album_filter(&mut self, filter: PhotoFilter, cx: &mut Ctx) {
        self.album_dispatch(AlbumOp::SetFilter(filter), cx);
    }

    pub(crate) fn album_handle_escape(&mut self, cx: &mut Ctx) -> bool {
        if self.desk.album.selected_photo.is_some() {
            self.desk.album_panel.slideshow = false;
            self.album_dispatch(AlbumOp::ClosePhoto, cx);
            return true;
        }
        if self.desk.album_panel.show_source_modal {
            self.desk.album_panel.show_source_modal = false;
            cx.notify();
            return true;
        }
        false
    }

    pub(crate) fn album_view(&self, cx: &mut Ctx) -> impl IntoElement {
        self.desk.album_panel.observed.replace(Default::default());
        let a = &self.desk.album;
        let p = &self.desk.album_panel;
        let cur_gen = a.source_gen;

        let active_name = a
            .sources
            .iter()
            .find(|s| Some(&s.id) == a.active_source_id.as_ref())
            .map(|s| {
                if s.offline_cached {
                    format!("{}（离线缓存 · {}张）", s.name, s.photo_count)
                } else {
                    format!("{}（{}张）", s.name, s.photo_count)
                }
            })
            .unwrap_or_else(|| "尚未添加相册来源".into());

        let mut header = row()
            .flex_none()
            .flex_wrap()
            .px_4()
            .py_3()
            .border_b_1()
            .border_color(rgb(kit::tokens().border))
            .bg(rgb(kit::tokens().background))
            .gap_2()
            .child(title("时光相册"))
            .child(badge(active_name));

        for (tab, label_txt) in [
            (AlbumTab::Timeline, "时间轴"),
            (AlbumTab::People, "人物"),
            (AlbumTab::Discover, "发现与搜图"),
            (AlbumTab::Organize, "整理与 OCR"),
            (AlbumTab::Memories, "照片地图"),
            (AlbumTab::Trips, "旅行分组"),
            (AlbumTab::VideoSearch, "视频检索"),
        ] {
            let active = p.tab == tab;
            header = header.child(small(
                cx,
                format!("album-tab-{tab:?}"),
                label_txt,
                active,
                move |s, w, cx| {
                    s.go_album_tab(tab, w, cx);
                },
            ));
        }

        header = header
            .child(div().flex_1())
            .child(btn(
                cx,
                "album-sources-btn",
                "来源与云存储",
                false,
                |s, _, cx| {
                    s.desk.album_panel.show_source_modal = true;
                    cx.notify();
                },
            ))
            .when(a.active_source_id.is_some(), |r| {
                let scanning = a
                    .job
                    .as_ref()
                    .is_some_and(|j| j.running && j.kind == "scan");
                if scanning {
                    r.child(kit::control("album-rescan", "扫描中…", kit::Kind::Disabled))
                } else {
                    r.child(btn(
                        cx,
                        "album-rescan",
                        "刷新扫描",
                        true,
                        move |s, _, cx| {
                            s.album_dispatch(
                                AlbumOp::RescanActive {
                                    source_gen: cur_gen,
                                },
                                cx,
                            );
                        },
                    ))
                }
            });

        let mut root = col().flex_1().min_h_0().child(header);

        if let Some(ref jp) = a.job {
            if jp.running || !jp.message.is_empty() {
                let pct = (jp.running && jp.total > 0)
                    .then(|| ((jp.processed.saturating_mul(100)) / jp.total).min(100) as u8);
                let mut top = row()
                    .flex_wrap()
                    .gap_2()
                    .child(badge(if jp.paused {
                        "已暂停"
                    } else if jp.running {
                        "后台处理中"
                    } else {
                        "任务结果"
                    }))
                    .when_some(pct, |r, p| r.child(badge(format!("{p}%"))))
                    .child(label(jp.message.clone()).flex_1());
                if jp.running {
                    top = top
                        .child(small(
                            cx,
                            "album-job-pause",
                            if jp.paused { "继续" } else { "暂停" },
                            false,
                            |s, _, cx| s.album_dispatch(AlbumOp::PauseJob, cx),
                        ))
                        .child(small(
                            cx,
                            "album-job-cancel",
                            "中止",
                            false,
                            |s, _, cx| s.album_dispatch(AlbumOp::CancelJob, cx),
                        ));
                } else {
                    top = top.child(small(
                        cx,
                        "album-job-dismiss",
                        "关闭",
                        false,
                        |s, _, cx| {
                            s.desk.album.job = None;
                            cx.notify();
                        },
                    ));
                }
                let mut bar = col()
                    .flex_none()
                    .px_4()
                    .py_2()
                    .bg(rgb(kit::tokens().selected))
                    .gap_1()
                    .child(top);
                if jp.running {
                    bar = bar.child(kit::progress_bar(pct));
                }
                root = root.child(bar);
            }
        }

        let body = match p.tab {
            AlbumTab::Timeline => div().into_any_element(),
            AlbumTab::People => self.album_people_view(cx).into_any_element(),
            AlbumTab::Discover => self.album_discover_view(cx).into_any_element(),
            AlbumTab::Organize => self.album_organize_view(cx).into_any_element(),
            AlbumTab::Memories => self.album_memories_view(cx).into_any_element(),
            AlbumTab::Trips => self.album_trips_view(cx).into_any_element(),
            AlbumTab::VideoSearch => self.album_video_view(cx).into_any_element(),
        };

        let rail = p.tab == AlbumTab::Timeline && !a.timeline_months.is_empty();
        root = root.child(
            col()
                .flex_1()
                .relative()
                .overflow_hidden()
                .child(if p.tab == AlbumTab::Timeline {
                    self.album_timeline_view(cx).into_any_element()
                } else {
                    col()
                        .overflow_y_scrollbar()
                        .id(format!(
                            "album-body-{:?}-{}-{}",
                            p.tab, a.timeline_start, p.scroll_epoch
                        ))
                        .flex_1()
                        .min_h_0()
                        .p_4()
                        .child(body)
                        .into_any_element()
                })
                .when(rail, |d| d.child(self.timeline_rail(cx))),
        );

        let mut stack = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(root);
        if p.show_source_modal {
            stack = stack.child(self.album_source_modal(cx));
        }
        if a.selected_photo.is_some() {
            stack = stack.child(self.album_viewer_modal(cx));
        }
        stack
    }
}

use gpui::component::scroll::ScrollableElement as _;
