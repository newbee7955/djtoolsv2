use super::{layout::*, *};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::samba::{
    self as api, ConnStatus, Event as SmbEvent, Op as SmbOp, SambaEntry, SambaProfileView, SortBy,
    TransferStatus, ViewMode,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(super) mod browser;
pub(super) mod modals;
pub(super) mod preview;
mod seek;
pub(super) mod sidebar;
#[path = "../../../runtime/ui/src/standby.rs"]
mod standby;
pub(super) mod sync;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ModalKind {
    None,
    Profile,
    Mkdir,
    Rename,
    SyncRule,
    SyncDryRun,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SyncViewMode {
    Browse,
    Sync,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SyncDetailTab {
    Overview,
    Conflicts,
    Runs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum IgnoreFilter {
    All,
    Local,
    Remote,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LogItemFilter {
    All,
    Upload,
    Download,
    Ignored,
    Conflict,
    Skipped,
}

pub(crate) struct Panel {
    pub(super) search_input: Entity<InputState>,
    pub(super) path_input: Entity<InputState>,
    pub(super) editing_path: bool,
    pub(super) sort_by: SortBy,
    pub(super) sort_asc: bool,
    pub(super) view_mode: ViewMode,
    pub(super) show_transfers: bool,

    // Profile / Mkdir / Rename modal state
    pub(super) modal: ModalKind,
    pub(super) editing_profile_id: Option<String>,
    pub(super) profile_fields: HashMap<&'static str, Entity<InputState>>,
    pub(super) rename_target_path: String,
    pub(super) modal_name_input: Entity<InputState>,

    // Preview state
    text_area: Option<Entity<TextareaState>>,
    text: Option<api::TextPreview>,
    picture: Option<SambaEntry>,
    picture_seq: u64,
    reading: Option<u64>,
    picture_percent: Option<u8>,
    picture_error: Option<String>,
    entries: Vec<SambaEntry>,
    order: std::cell::RefCell<browser::Order>,
    scroll: UniformListScrollHandle,
    grid_columns: usize,
    hidden: bool,
    loading_entries: bool,
    pub(super) preview_image: Option<Arc<Image>>,
    pub(super) video_frame: Option<Arc<Image>>,
    pub(super) video_playing: bool,
    pub(super) video_pos: f64,
    pub(super) video_dur: f64,
    video_session: Option<u64>,
    scrub: Option<f64>,
    seek_rect: std::rc::Rc<std::cell::Cell<(f32, f32)>>,
    expanded: bool,
    video_error: Option<String>,
    pub(super) seek_input: Entity<InputState>,

    // Thumbnail cache scoped by (profile_id, path) and generation tracking
    visible_ids: Vec<usize>,
    thumbs: kit::ImageLru<String>,
    standby: standby::Standby<String>,
    pub(super) requested_gen: u64,
    pending: HashSet<String>,
    missing_ffmpeg: bool,
    failures: HashSet<String>,

    // Sync workspace state (default stays Browse to preserve existing startup layout)
    pub(super) view_tab: SyncViewMode,
    pub(super) selected_sync_rule: Option<String>,
    pub(super) sync_detail_tab: SyncDetailTab,
    pub(super) ignore_filter: IgnoreFilter,
    pub(super) log_item_filter: LogItemFilter,
    pub(super) expanded_run_id: Option<i64>,
    pub(super) rules_summary_expanded: bool,
    pub(super) sync_runs_limit: usize,
    pub(super) sync_runs_loading: bool,
    pub(super) sync_runs_failed: bool,
    pub(super) dry_run_filter: LogItemFilter,

    // Sync rule modal form state
    pub(super) sync_editing_id: Option<String>,
    pub(super) sync_profile_id: String,
    pub(super) sync_direction: api::SyncDirection,
    pub(super) sync_interval_preset: u32, // 5/15/30/60 or 0 for custom
    pub(super) sync_interval_custom: u32,
    pub(super) sync_ignore_expanded: bool,
    pub(super) sync_dry_from_form: bool,
    pub(super) sync_name_input: Entity<InputState>,
    pub(super) sync_remote_input: Entity<InputState>,
    pub(super) sync_local_input: Entity<InputState>,
    pub(super) sync_ignore_input: Entity<TextareaState>,
}

impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let search_input = cx.new(|cx| InputState::new(w, cx).placeholder("搜索当前目录..."));
        cx.subscribe(&search_input, |_, _, _: &InputEvent, cx| cx.notify())
            .detach();

        let path_input =
            cx.new(|cx| InputState::new(w, cx).placeholder("输入目录相对路径，如 docs/2026"));
        cx.subscribe_in(&path_input, w, |s, _, e: &InputEvent, _, cx| {
            if !s.busy && matches!(e, InputEvent::PressEnter { .. }) {
                let target = s.desk.smb_panel.path_input.read(cx).value().to_string();
                s.desk.smb_panel.editing_path = false;
                if let Some(pid) = s.desk.smb.active_profile_id.clone() {
                    let clean = target.trim().trim_matches(['/', '\\']).to_string();
                    let next_gen = s.desk.smb.dir_gen + 1;
                    s.smb_dispatch(
                        SmbOp::ListDir {
                            profile_id: pid,
                            path: clean,
                            dir_gen: next_gen,
                        },
                        cx,
                    );
                }
            }
        })
        .detach();

        let mut profile_fields = HashMap::new();
        for (id, ph) in [
            ("name", "例如 家庭 NAS"),
            ("host", "192.168.1.100 或 nas.local"),
            ("port", "445"),
            ("share", "例如 media 或 public"),
            ("base_path", "可选，连接后自动进入的子目录"),
            ("username", "用户名（匿名留空）"),
            ("password", "密码（编辑不改终点时留空保留原密码）"),
            ("domain", "域 / 工作组（NAS 本地账号请留空）"),
        ] {
            profile_fields.insert(
                id,
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(ph)
                        .masked(id == "password")
                }),
            );
        }

        let modal_name_input = cx.new(|cx| InputState::new(w, cx).placeholder("输入名称"));
        cx.subscribe_in(&modal_name_input, w, |s, _, e: &InputEvent, _, cx| {
            if !s.busy && matches!(e, InputEvent::PressEnter { .. }) {
                s.smb_submit_name_modal(cx);
            }
        })
        .detach();

        let seek_input = cx.new(|cx| InputState::new(w, cx).placeholder("MM:SS 或秒数"));
        cx.subscribe_in(&seek_input, w, |s, _, e: &InputEvent, _, cx| {
            if !s.busy && matches!(e, InputEvent::PressEnter { .. }) {
                s.smb_seek_from_input(cx);
            }
        })
        .detach();

        let sync_name_input = cx.new(|cx| InputState::new(w, cx).placeholder("例如 工作文档"));
        let sync_remote_input =
            cx.new(|cx| InputState::new(w, cx).placeholder("例如 /work/docs（根目录填 /）"));
        let sync_local_input =
            cx.new(|cx| InputState::new(w, cx).placeholder("选择本机同步目录，如 D:\\Work\\Docs"));
        let sync_ignore_input =
            cx.new(|cx| TextareaState::new(w, cx).placeholder("每行一条，例如：\n*.bak\nbuild/"));

        Self {
            search_input,
            path_input,
            editing_path: false,
            sort_by: SortBy::Name,
            sort_asc: true,
            view_mode: ViewMode::Grid,
            show_transfers: false,
            modal: ModalKind::None,
            editing_profile_id: None,
            profile_fields,
            rename_target_path: String::new(),
            modal_name_input,
            text_area: None,
            text: None,
            picture: None,
            picture_seq: 0,
            reading: None,
            picture_percent: None,
            picture_error: None,
            entries: Vec::new(),
            order: Default::default(),
            scroll: Default::default(),
            grid_columns: 5,
            hidden: false,
            loading_entries: false,
            preview_image: None,
            video_frame: None,
            video_playing: false,
            video_pos: 0.0,
            video_dur: 0.0,
            video_session: None,
            scrub: None,
            seek_rect: Default::default(),
            expanded: false,
            video_error: None,
            seek_input,
            standby: standby::Standby::new(),
            visible_ids: Vec::new(),
            thumbs: kit::ImageLru::new(8 << 20),
            requested_gen: 0,
            pending: HashSet::new(),
            missing_ffmpeg: false,
            failures: HashSet::new(),
            view_tab: SyncViewMode::Browse,
            selected_sync_rule: None,
            sync_detail_tab: SyncDetailTab::Overview,
            ignore_filter: IgnoreFilter::All,
            log_item_filter: LogItemFilter::All,
            expanded_run_id: None,
            rules_summary_expanded: false,
            sync_runs_limit: 20,
            sync_runs_loading: false,
            sync_runs_failed: false,
            dry_run_filter: LogItemFilter::All,
            sync_editing_id: None,
            sync_profile_id: String::new(),
            sync_direction: api::SyncDirection::Bidirectional,
            sync_interval_preset: 15,
            sync_interval_custom: 15,
            sync_ignore_expanded: false,
            sync_dry_from_form: false,
            sync_name_input,
            sync_remote_input,
            sync_local_input,
            sync_ignore_input,
        }
    }

    pub(super) fn clear_password_field(&mut self, w: &mut Window, cx: &mut Ctx) {
        self.profile_fields.insert(
            "password",
            cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder("密码（编辑不改终点时留空保留原密码）")
                    .masked(true)
            }),
        );
    }
}

pub(super) fn is_text_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "txt"
            | "md"
            | "json"
            | "js"
            | "ts"
            | "tsx"
            | "jsx"
            | "html"
            | "css"
            | "log"
            | "csv"
            | "yml"
            | "yaml"
            | "xml"
            | "py"
            | "sh"
            | "ini"
            | "conf"
            | "toml"
            | "rs"
            | "sql"
    )
}

pub(super) fn is_image_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "jpg" | "jpeg" | "png" | "webp" | "bmp" | "gif"
    )
}

pub(super) fn is_video_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4"
            | "mkv"
            | "mov"
            | "avi"
            | "webm"
            | "flv"
            | "wmv"
            | "m4v"
            | "3gp"
            | "ts"
            | "m2ts"
            | "mpg"
            | "mpeg"
    )
}

pub(super) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{:.2} GB", bytes as f64 / (1024.0 * 1024.0 * 1024.0))
    }
}

pub(super) fn format_time_secs(secs: f64) -> String {
    let total = secs.max(0.0).round() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

impl Desktop {
    pub(crate) fn smb_idle(&mut self, hidden: bool, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        p.hidden = hidden;
        if hidden {
            p.standby.park(
                &mut p.thumbs,
                p.visible_ids
                    .iter()
                    .filter_map(|&i| p.entries.get(i).map(|e| e.path.clone())),
                240 * 180 * 4,
                3 << 20,
                cx,
            );
            // Keep the encoded preview and playback position for restoration.
            for image in [&p.preview_image, &p.video_frame].into_iter().flatten() {
                image.clone().remove_asset(cx);
            }
            p.failures.clear();
            p.order.take();
            if !self.busy && !p.pending.is_empty() {
                p.pending.clear();
                self.smb_dispatch(
                    SmbOp::CancelThumbnails {
                        dir_gen: self.desk.smb.dir_gen,
                    },
                    cx,
                );
            }
        } else {
            p.standby.resume(&mut p.thumbs, 240 * 180 * 4, cx);
            cx.notify();
        }
        self.smb_update_picture(cx);
    }

    fn smb_open_picture(&mut self, entry: SambaEntry, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        p.picture = Some(entry);
        p.picture_percent = None;
        p.picture_error = None;
        kit::release_image(&mut p.preview_image, cx);
        self.smb_update_picture(cx);
        cx.notify();
    }

    // The modal is local state. Only the request waits for any preceding
    // thumbnail acknowledgement, and closing it invalidates late replies.
    fn smb_update_picture(&mut self, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let p = &mut self.desk.smb_panel;
        if p.hidden || p.picture.is_none() {
            if let Some(id) = p.reading.take() {
                p.picture_percent = None;
                self.smb_dispatch(SmbOp::CancelImage { id }, cx);
            }
            return;
        }
        if p.reading.is_some() || p.preview_image.is_some() || p.picture_error.is_some() {
            return;
        }
        let Some(profile_id) = self.desk.smb.active_profile_id.clone() else {
            return;
        };
        let ent = p.picture.as_ref().unwrap();
        let item = api::ThumbRequestItem {
            path: ent.path.clone(),
            ext: ent.ext.clone(),
            size: ent.size,
            mtime_ms: ent.mtime_ms,
        };
        p.picture_seq = p.picture_seq.wrapping_add(1).max(1);
        let id = p.picture_seq;
        p.reading = Some(id);
        self.smb_dispatch(
            SmbOp::PreviewImage {
                profile_id,
                id,
                dir_gen: self.desk.smb.dir_gen,
                item,
            },
            cx,
        );
    }

    fn smb_close_preview(&mut self, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        p.text_area = None;
        p.text = None;
        p.picture = None;
        p.picture_error = None;
        kit::release_image(&mut p.preview_image, cx);
        self.smb_update_picture(cx);
        cx.notify();
    }

    pub(crate) fn smb_has_active_transfers(&self) -> bool {
        self.desk
            .smb
            .transfers
            .iter()
            .any(|t| t.status == TransferStatus::Transferring)
    }

    pub(crate) fn samba_failed(&mut self) {
        let p = &mut self.desk.smb_panel;
        p.sync_runs_loading = false;
        p.sync_runs_failed = true;
        if p.picture.is_some() && p.preview_image.is_none() && p.reading.is_some() {
            p.reading = None;
            p.picture_error = Some("图片请求失败，请重试或刷新目录".into());
        }
        if matches!(self.desk.smb.conn_status, ConnStatus::Connecting) {
            self.desk.smb.conn_status = ConnStatus::Error("连接失败".into());
        }
    }

    pub(super) fn smb_dispatch(&mut self, op: SmbOp, cx: &mut Ctx) {
        if let SmbOp::Connect { id } = &op {
            self.desk.smb.active_profile_id = Some(id.clone());
            self.desk.smb.conn_status = ConnStatus::Connecting;
            cx.notify();
        }
        self.request(Op::Samba(Box::new(op)), Some(Page::Samba), cx);
    }

    pub(crate) fn smb_navigate_up(&mut self, cx: &mut Ctx) {
        if self.busy || self.desk.smb.current_path.is_empty() {
            return;
        }
        let Some(pid) = self.desk.smb.active_profile_id.clone() else {
            return;
        };
        let parent = self
            .desk
            .smb
            .current_path
            .rsplit_once('/')
            .map(|(p, _)| p.to_string())
            .unwrap_or_default();
        let next_gen = self.desk.smb.dir_gen + 1;
        self.smb_dispatch(
            SmbOp::ListDir {
                profile_id: pid,
                path: parent,
                dir_gen: next_gen,
            },
            cx,
        );
    }

    pub(crate) fn smb_handle_escape(&mut self, cx: &mut Ctx) -> bool {
        let p = &mut self.desk.smb_panel;
        if p.editing_path {
            p.editing_path = false;
            cx.notify();
            return true;
        }
        if p.modal != ModalKind::None {
            if p.modal == ModalKind::Profile {
                p.profile_fields.remove("password");
            } else if p.modal == ModalKind::SyncDryRun {
                self.desk.smb.sync.dry_run = None;
            }
            p.modal = ModalKind::None;
            cx.notify();
            return true;
        }
        if self.desk.smb.video_info.is_some() {
            let sid = self
                .desk
                .smb
                .video_info
                .as_ref()
                .map(|v| v.session_id)
                .unwrap_or(0);
            self.desk.smb_panel.video_playing = false;
            kit::release_image(&mut self.desk.smb_panel.video_frame, cx);
            self.desk.smb.video_info = None;
            self.smb_dispatch(SmbOp::VideoStop { session_id: sid }, cx);
            return true;
        }
        if self.desk.smb_panel.picture.is_some() || self.desk.smb_panel.text.is_some() {
            self.smb_close_preview(cx);
            return true;
        }
        false
    }

    pub(crate) fn received_samba(&mut self, w: &mut Window, cx: &mut Ctx) {
        let smb = &mut self.desk.smb;
        let p = &mut self.desk.smb_panel;
        if smb.profile_saved && p.modal == ModalKind::Profile {
            p.clear_password_field(w, cx);
            p.modal = ModalKind::None;
        }
        if smb.sync_rule_saved && p.modal == ModalKind::SyncRule {
            p.modal = ModalKind::None;
        }
        p.sync_runs_loading = false;
        p.sync_runs_failed = false;
        if smb.sync.dry_run.is_some() {
            p.dry_run_filter = LogItemFilter::All;
            p.modal = ModalKind::SyncDryRun;
        }
        if let Some(ref sel) = p.selected_sync_rule {
            if !smb.sync.rules.iter().any(|r| &r.id == sel) {
                p.selected_sync_rule = smb.sync.rules.first().map(|r| r.id.clone());
            }
        } else {
            p.selected_sync_rule = smb.sync.rules.first().map(|r| r.id.clone());
        }
        if p.expanded_run_id.is_none() {
            p.expanded_run_id = smb
                .sync
                .detail
                .as_ref()
                .and_then(|d| d.runs.first().map(|r| r.id));
        }

        if p.requested_gen != smb.dir_gen {
            p.requested_gen = smb.dir_gen;
            p.visible_ids.clear();
            p.standby.clear();
            p.thumbs.clear(cx);
            p.pending.clear();
            p.failures.clear();
            p.missing_ffmpeg = false;
            p.entries = Vec::new();
            p.order.take();
            p.scroll = Default::default();
            p.picture = None;
            p.reading = None;
            p.picture_error = None;
            p.text = None;
            p.text_area = None;
            kit::release_image(&mut p.preview_image, cx);
        }
        p.loading_entries = false;
        if p.entries.is_empty() {
            p.entries = std::mem::take(&mut smb.entries);
        } else {
            p.entries.append(&mut smb.entries);
            smb.entries = Vec::new();
        }

        if let Some(mut tp) = smb.text_preview.take() {
            let content = std::mem::take(&mut tp.content);
            let area = cx.new(|cx| TextareaState::new(w, cx).placeholder("文件内容"));
            area.update(cx, |ta, cx| ta.set_value(content, w, cx));
            p.text_area = Some(area);
            p.text = Some(tp);
        }

        let mut autoplay = false;
        if let Some(vi) = &smb.video_info {
            if p.video_session != Some(vi.session_id) {
                p.video_session = Some(vi.session_id);
                p.video_error = None;
                p.video_pos = 0.;
                kit::release_image(&mut p.video_frame, cx);
                p.expanded = false;
                p.scrub = None;
                autoplay = vi.can_play;
            }
            p.video_dur = vi.duration_secs;
        } else {
            p.video_playing = false;
            kit::release_image(&mut p.video_frame, cx);
            p.video_pos = 0.0;
            p.video_dur = 0.0;
            p.video_session = None;
            p.scrub = None;
        }

        if !smb.notice.is_empty() {
            self.notice = smb.notice.clone();
        }
        if autoplay {
            self.smb_seek_to(0., cx);
        } else if p.hidden && !p.pending.is_empty() {
            p.pending.clear();
            self.smb_dispatch(
                SmbOp::CancelThumbnails {
                    dir_gen: self.desk.smb.dir_gen,
                },
                cx,
            );
        }
        self.smb_update_picture(cx);
        cx.notify();
    }

    pub(crate) fn samba_event(&mut self, ev: SmbEvent, cx: &mut Ctx) {
        match ev {
            SmbEvent::Transfer(task) => {
                if let Some(existing) = self.desk.smb.transfers.iter_mut().find(|t| t.id == task.id)
                {
                    *existing = task;
                } else {
                    self.desk.smb.transfers.insert(0, task);
                }
                if let Some(active) = self.desk.smb.active_profile_id.clone() {
                    let last = self.desk.smb.transfers.first();
                    if last.is_some_and(|t| {
                        t.status == TransferStatus::Completed && t.kind == api::TransferKind::Upload
                    }) && !self.busy
                    {
                        let cur = self.desk.smb.current_path.clone();
                        let next_gen = self.desk.smb.dir_gen + 1;
                        self.smb_dispatch(
                            SmbOp::ListDir {
                                profile_id: active,
                                path: cur,
                                dir_gen: next_gen,
                            },
                            cx,
                        );
                    }
                }
            }
            SmbEvent::ImageProgress {
                id,
                dir_gen,
                percent,
            } => {
                let p = &mut self.desk.smb_panel;
                if dir_gen != self.desk.smb.dir_gen
                    || p.reading != Some(id)
                    || p.picture.is_none()
                    || p.hidden
                {
                    return;
                }
                p.picture_percent = Some(percent.min(100));
            }
            SmbEvent::ImageReady {
                id,
                dir_gen,
                result,
            } => {
                let p = &mut self.desk.smb_panel;
                if dir_gen != self.desk.smb.dir_gen
                    || p.reading != Some(id)
                    || p.picture.is_none()
                    || p.hidden
                {
                    return;
                }
                p.reading = None;
                p.picture_percent = None;
                match result.and_then(|ip| {
                    let fmt = if ip.is_png {
                        ImageFormat::Png
                    } else {
                        ImageFormat::Jpeg
                    };
                    STANDARD
                        .decode(ip.data_b64)
                        .map(|bytes| Arc::new(Image::from_bytes(fmt, bytes)))
                        .map_err(|_| "预览图片数据不完整，请重试".to_owned())
                }) {
                    Ok(image) => p.preview_image = Some(image),
                    Err(message) => p.picture_error = Some(message),
                }
            }
            SmbEvent::Thumbnail {
                dir_gen,
                profile_id,
                path,
                missing_ffmpeg,
                jpeg_b64,
            } => {
                if dir_gen == self.desk.smb.dir_gen
                    && self.desk.smb.active_profile_id.as_deref() == Some(profile_id.as_str())
                {
                    let p = &mut self.desk.smb_panel;
                    if !p.pending.remove(&path) {
                        return;
                    }
                    if p.hidden {
                        return;
                    }
                    p.missing_ffmpeg |= missing_ffmpeg;
                    if let Ok(bytes) = STANDARD.decode(&jpeg_b64) {
                        if bytes.is_empty() {
                            p.failures.insert(path);
                            cx.notify();
                            return;
                        }
                        p.thumbs.insert(
                            path,
                            Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)),
                            240 * 180 * 4,
                            cx,
                        );
                    }
                }
            }
            SmbEvent::VideoFrame {
                session_id,
                position_secs,
                duration_secs,
                jpeg_b64,
            } => {
                if self
                    .desk
                    .smb
                    .video_info
                    .as_ref()
                    .is_some_and(|v| v.session_id == session_id)
                {
                    if let Ok(bytes) = STANDARD.decode(&jpeg_b64) {
                        let p = &mut self.desk.smb_panel;
                        kit::release_image(&mut p.video_frame, cx);
                        p.video_frame = Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, bytes)));
                        p.video_pos = position_secs;
                        if duration_secs > 0.0 {
                            p.video_dur = duration_secs;
                        }
                    }
                }
            }
            SmbEvent::VideoEnded { session_id, error } => {
                if self
                    .desk
                    .smb
                    .video_info
                    .as_ref()
                    .is_some_and(|v| v.session_id == session_id)
                {
                    let p = &mut self.desk.smb_panel;
                    p.video_playing = false;
                    p.video_error = error;
                    if p.video_error.is_none() {
                        p.video_pos = p.video_dur;
                    }
                }
            }
            SmbEvent::SyncProgress(progress) => {
                self.desk.smb.sync.active_progress = Some(progress);
            }
            SmbEvent::SyncUpdated(mut overview) => {
                overview.dry_run = self.desk.smb.sync.dry_run.take();
                let selected = self.desk.smb_panel.selected_sync_rule.as_deref();
                let incoming_matches =
                    overview.detail.as_ref().map(|d| d.rule_id.as_str()) == selected;
                if !incoming_matches {
                    if let Some(prev_detail) = self.desk.smb.sync.detail.take() {
                        if Some(prev_detail.rule_id.as_str()) == selected {
                            overview.detail = Some(prev_detail);
                        }
                    }
                }
                self.desk.smb.sync = overview;
                let p = &mut self.desk.smb_panel;
                if let Some(ref sel) = p.selected_sync_rule {
                    if !self.desk.smb.sync.rules.iter().any(|r| &r.id == sel) {
                        p.selected_sync_rule =
                            self.desk.smb.sync.rules.first().map(|r| r.id.clone());
                    }
                } else {
                    p.selected_sync_rule = self.desk.smb.sync.rules.first().map(|r| r.id.clone());
                }
            }
        }
        cx.notify();
    }

    pub(super) fn samba_view(&self, cx: &mut Ctx) -> impl IntoElement {
        if self.desk.smb_panel.hidden {
            return div().flex_1();
        }
        let main_area = match self.desk.smb_panel.view_tab {
            SyncViewMode::Browse => col()
                .flex_1()
                .min_h_0()
                .child(self.smb_browser(cx))
                .when(self.desk.smb_panel.show_transfers, |d| {
                    d.child(self.smb_transfer_drawer(cx))
                }),
            SyncViewMode::Sync => self.smb_sync_workspace(cx),
        };
        let base = row()
            .items_stretch()
            .flex_1()
            .min_h_0()
            .gap_0()
            .child(self.smb_sidebar(cx))
            .child(main_area);

        let mut overlay_host = div()
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(base);
        if self.desk.smb_panel.modal != ModalKind::None {
            overlay_host = overlay_host.child(self.smb_modal_overlay(cx));
        } else if self.desk.smb.video_info.is_some() {
            overlay_host = overlay_host.child(self.smb_video_modal(cx));
        } else if self.desk.smb_panel.picture.is_some() {
            overlay_host = overlay_host.child(self.smb_image_modal(cx));
        } else if self.desk.smb_panel.text.is_some() {
            overlay_host = overlay_host.child(self.smb_text_modal(cx));
        }
        overlay_host
    }
}
