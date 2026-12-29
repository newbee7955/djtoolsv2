mod native_thumb;
pub mod player;
mod preview;
#[cfg(test)]
#[path = "../ui/seek.rs"]
mod seek_tests;
pub mod store;
pub mod stream;
pub mod sync;
#[cfg(test)]
mod tests;
pub mod thumb;
pub mod transfer;

pub(crate) use sync::{has_background_sync, start_scheduler, stop_scheduler};

use self::{
    player::VideoPlayer, store::ProfileRecord, stream::StreamServer, thumb::ThumbPool,
    transfer::TransferManager,
};
use anyhow::{ensure, Context, Result};
use dj_smb2::{
    guard::{join_display_path, samba_relative_path, to_display_path},
    SmbClient, SmbConfig, SmbEntry,
};
use dj_studio::samba::{ConnStatus, Op, SambaEntry, SambaProfileDraft, VideoInfo, View};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::Arc,
};

fn media_id(path: &str, ext: &str, size: u64, modified: i64) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::new()
        .chain_update(path.as_bytes())
        .chain_update([0])
        .chain_update(ext.as_bytes())
        .chain_update(size.to_le_bytes())
        .chain_update(modified.to_le_bytes())
        .finalize()
        .into()
}

struct ActiveConn {
    client: SmbClient,
    cfg: SmbConfig,
}

fn connection_error(error: &dj_smb2::SmbError, cfg: &SmbConfig, from_store: bool) -> String {
    if !matches!(error, dj_smb2::SmbError::AuthFailed(_)) {
        return error.user_message();
    }
    let credential = match (cfg.username.is_empty(), cfg.password.is_empty(), from_store) {
        (true, _, _) => "匿名登录",
        (_, true, _) => "未填写密码，请编辑连接并重新输入",
        (_, _, true) => "已使用保存的密码",
        _ => "已使用本次输入的密码",
    };
    let domain = if cfg.domain.trim().is_empty() && !cfg.username.contains('\\') {
        "空域"
    } else {
        "已指定域"
    };
    format!(
        "{}:{} · {domain} · {credential}\n{}",
        cfg.host,
        cfg.port,
        error.user_message()
    )
}

pub struct Service {
    root: PathBuf,
    profiles: Vec<ProfileRecord>,
    active_profile_id: Option<String>,
    conn_status: ConnStatus,
    current_path: String,
    dir_gen: u64,
    entries: VecDeque<SambaEntry>,
    media: HashSet<[u8; 32]>,
    clients: HashMap<String, ActiveConn>,
    stream: Arc<StreamServer>,
    thumbs: Option<ThumbPool>,
    pipe: Option<crate::progress::Pipe>,
    transfers: TransferManager,
    player: VideoPlayer,
    test_report: Option<(bool, String)>,
    text_preview: Option<dj_studio::samba::TextPreview>,
    previews: Option<preview::Previews>,
    video_info: Option<VideoInfo>,
    notice: String,
    selected_sync_rule_id: Option<String>,
    sync_runs_limit: usize,
    pending_dry_run: Option<dj_studio::samba::SyncDryRunResult>,
}

impl Service {
    pub fn new(root: &Path) -> Self {
        let profiles = store::load_profiles(root).unwrap_or_default();
        let stream = Arc::new(StreamServer::new());
        Self {
            root: root.to_path_buf(),
            profiles,
            active_profile_id: None,
            conn_status: ConnStatus::Disconnected,
            current_path: String::new(),
            dir_gen: 0,
            entries: VecDeque::new(),
            media: HashSet::new(),
            clients: HashMap::new(),
            stream,
            thumbs: None,
            pipe: None,
            transfers: TransferManager::new(),
            player: VideoPlayer::new(),
            test_report: None,
            text_preview: None,
            previews: None,
            video_info: None,
            notice: String::new(),
            selected_sync_rule_id: None,
            sync_runs_limit: 20,
            pending_dry_run: None,
        }
    }

    pub fn attach_pipe(&mut self, pipe: crate::progress::Pipe) {
        self.pipe = Some(pipe.clone());
        if let Some(pool) = &self.thumbs {
            pool.attach_pipe(pipe.clone());
        }
        sync::attach_pipe(&self.root, pipe.clone());
        self.transfers.attach_pipe(pipe.clone());
        self.player.attach_pipe(pipe);
    }

    pub fn shutdown(&mut self) {
        self.previews = None;
        self.player.stop();
        // Studio also calls stop() on the initial Start request. Keep the
        // attached window pipe, but never reuse a stopped queue or listener.
        if let Some(pool) = self.thumbs.take() {
            pool.shutdown();
        }
        self.transfers.shutdown();
        self.stream.shutdown();
        self.stream = Arc::new(StreamServer::new());
        self.clients.clear();
        // Never detach the sync pipe here because Op::Start calls shutdown() after attach_pipe().
        // Pipe detachment happens only when Service is dropped (window closed).
    }

    fn update_media_generation(&self) {
        if let Some(p) = &self.previews {
            p.cancel(None);
        }
        if let Some(pool) = &self.thumbs {
            pool.cancel_below(self.dir_gen);
        }
    }

    fn reload_profiles(&mut self) -> Result<()> {
        self.profiles = store::load_profiles(&self.root)?;
        Ok(())
    }

    fn profile_cfg(&self, id: &str) -> Result<SmbConfig> {
        let rec = self
            .profiles
            .iter()
            .find(|p| p.id == id)
            .context("未找到指定 Samba 连接档案")?;
        Ok(rec.to_smb_config())
    }

    fn with_client<T>(
        &mut self,
        profile_id: &str,
        mut f: impl FnMut(&mut SmbClient) -> std::result::Result<T, dj_smb2::SmbError>,
    ) -> Result<T> {
        let cfg = self.profile_cfg(profile_id)?;
        if !self.clients.contains_key(profile_id) {
            let client = SmbClient::connect(&cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
            self.clients.insert(
                profile_id.to_string(),
                ActiveConn {
                    client,
                    cfg: cfg.clone(),
                },
            );
        }
        let first = {
            let conn = self.clients.get_mut(profile_id).unwrap();
            f(&mut conn.client)
        };
        match first {
            Ok(v) => Ok(v),
            Err(dj_smb2::SmbError::Network(_)) => {
                // Reconnect once if idle socket dropped.
                self.clients.remove(profile_id);
                let mut client = SmbClient::connect(&cfg).map_err(|e| anyhow::anyhow!("{e}"))?;
                let res = f(&mut client).map_err(|e| anyhow::anyhow!("{e}"))?;
                self.clients
                    .insert(profile_id.to_string(), ActiveConn { client, cfg });
                Ok(res)
            }
            Err(e) => Err(anyhow::anyhow!("{e}")),
        }
    }

    fn replace_entries(&mut self, list: Vec<SmbEntry>) {
        self.media = HashSet::new();
        self.entries = list
            .into_iter()
            .map(|e| SambaEntry {
                name: e.name,
                path: e.path,
                is_dir: e.is_dir,
                size: e.size,
                mtime_ms: e.mtime_ms,
                ext: e.extension,
            })
            .collect();
    }

    // A long directory can exceed the trusted IPC frame limit. Move strings
    // into each reply once; only compact media identities stay in the service.
    fn next_entries(&mut self) -> Vec<SambaEntry> {
        let mut batch = Vec::new();
        let mut remaining = 4usize << 20;
        while let Some(e) = self.entries.front() {
            let cost = 192 + 6 * (e.name.len() + e.path.len() + e.ext.len());
            if !batch.is_empty() && (cost > remaining || batch.len() >= 4096) {
                break;
            }
            remaining = remaining.saturating_sub(cost);
            let e = self.entries.pop_front().unwrap();
            if !e.is_dir && (thumb::video(&e.ext) || thumb::image_ext(&e.ext)) {
                self.media
                    .insert(media_id(&e.path, &e.ext, e.size, e.mtime_ms));
            }
            batch.push(e);
        }
        if self.entries.is_empty() {
            self.entries = VecDeque::new();
        }
        batch
    }

    fn view(&mut self, prefs: &crate::prefs::Service, send_entries: bool) -> View {
        let mut sync_ov = sync::overview(
            &self.root,
            self.selected_sync_rule_id.as_deref(),
            self.sync_runs_limit,
        )
        .unwrap_or_default();
        sync_ov.dry_run = self.pending_dry_run.take();
        View {
            profiles: self.profiles.iter().map(ProfileRecord::to_public).collect(),
            active_profile_id: self.active_profile_id.clone(),
            conn_status: self.conn_status.clone(),
            current_path: self.current_path.clone(),
            dir_gen: self.dir_gen,
            entries: if send_entries {
                self.next_entries()
            } else {
                Vec::new()
            },
            more_entries: !self.entries.is_empty(),
            transfers: self.transfers.list(),
            profile_saved: false,
            test_report: self.test_report.clone(),
            text_preview: self.text_preview.take(),
            video_info: self.video_info.clone(),
            download_dir: prefs.downloads_dir().display().to_string(),
            notice: self.notice.clone(),
            sync: sync_ov,
            sync_rule_saved: false,
        }
    }

    fn disconnect_profile(&mut self, id: &str) {
        self.clients.remove(id);
        self.stream.revoke_profile(id);
        if self.active_profile_id.as_deref() == Some(id) {
            self.player.stop();
            self.active_profile_id = None;
            self.conn_status = ConnStatus::Disconnected;
            self.current_path.clear();
            self.entries = VecDeque::new();
            self.media = HashSet::new();
            self.dir_gen += 1;
            self.update_media_generation();
            self.text_preview = None;
            self.video_info = None;
        }
    }

    pub fn handle(&mut self, op: Op, prefs: &crate::prefs::Service) -> Result<View> {
        let before = self.dir_gen;
        let next_batch = matches!(op, Op::NextEntries { .. });
        self.notice.clear();
        match op {
            Op::NextEntries { dir_gen } => {
                ensure!(self.dir_gen == dir_gen, "目录已切换");
            }
            Op::Refresh => {
                self.reload_profiles()?;
            }
            Op::SaveProfile { id, name, config } => {
                let prev_ident = id.as_deref().and_then(|eid| {
                    self.profiles
                        .iter()
                        .find(|p| p.id == eid)
                        .map(|p| (p.identity(), p.base_path.clone()))
                });
                let (list, saved) = match store::upsert_profile(&self.root, id, name, config) {
                    Ok(saved) => saved,
                    Err(e) => {
                        self.notice = format!("未保存连接档案：{e}");
                        self.test_report = Some((false, self.notice.clone()));
                        return Ok(self.view(prefs, false));
                    }
                };
                self.disconnect_profile(&saved.id);
                let mut paused = 0usize;
                if let Some((old_id, old_base)) = prev_ident {
                    if old_id != saved.identity() || old_base != saved.base_path {
                        paused = sync::pause_rules_for_profile(
                            &self.root,
                            &saved.id,
                            "关联连接的目标地址、起始路径或账号已变更，同步任务已自动暂停，请核对后重新启用",
                        );
                    }
                }
                self.profiles = list;
                self.test_report = None;
                self.notice = if paused > 0 {
                    format!(
                        "已保存连接档案「{}」，并自动暂停 {paused} 条关联同步任务",
                        saved.name
                    )
                } else {
                    format!("已保存连接档案「{}」", saved.name)
                };
                let mut reply = self.view(prefs, false);
                reply.profile_saved = true;
                return Ok(reply);
            }
            Op::DeleteProfile { id } => {
                self.profiles = store::delete_profile(&self.root, &id)?;
                self.disconnect_profile(&id);
                let paused = sync::pause_rules_for_profile(
                    &self.root,
                    &id,
                    "关联的 Samba 连接已删除，同步任务已自动暂停",
                );
                self.notice = if paused > 0 {
                    format!("已删除连接档案，并自动暂停 {paused} 条关联同步任务")
                } else {
                    "已删除连接档案".into()
                };
            }
            Op::TestConnection { id, config } => {
                self.reload_profiles()?;
                let report = self.test_connection_impl(id.as_deref(), &config);
                self.notice = report.1.clone();
                self.test_report = Some(report);
            }
            Op::Connect { id } => {
                self.reload_profiles()?;
                let cfg = self.profile_cfg(&id)?;
                let base_rel = samba_relative_path(&cfg.base_path)?;
                let base_display = to_display_path(&base_rel);

                self.clients.remove(&id);
                self.player.stop();
                self.text_preview = None;
                self.video_info = None;

                let mut client = match SmbClient::connect(&cfg) {
                    Ok(c) => c,
                    Err(e) => {
                        let msg = connection_error(&e, &cfg, true);
                        self.conn_status = ConnStatus::Error(msg.clone());
                        anyhow::bail!("{msg}");
                    }
                };
                let listed = match client.list_directory(&base_rel) {
                    Ok(items) => items,
                    Err(e) => {
                        let msg = e.user_message();
                        self.conn_status = ConnStatus::Error(msg.clone());
                        anyhow::bail!("{msg}");
                    }
                };
                self.clients.insert(id.clone(), ActiveConn { client, cfg });
                self.profiles = store::mark_connected(&self.root, &id)?;
                self.active_profile_id = Some(id);
                self.conn_status = ConnStatus::Connected;
                self.current_path = base_display;
                self.dir_gen += 1;
                self.update_media_generation();
                self.replace_entries(listed);
                self.notice = if self.current_path.is_empty() {
                    format!("已连接，根目录共 {} 项", self.entries.len())
                } else {
                    format!(
                        "已连接至 /{}（共 {} 项）",
                        self.current_path,
                        self.entries.len()
                    )
                };
            }
            Op::Disconnect { id } => {
                self.disconnect_profile(&id);
                self.notice = "已断开连接并撤销当前会话的串流授权".into();
            }
            Op::ListDir {
                profile_id,
                path,
                dir_gen,
            } => {
                let norm = samba_relative_path(&path)?;
                let display = to_display_path(&norm);
                let list = self.with_client(&profile_id, |c| c.list_directory(&norm))?;
                self.dir_gen = dir_gen.max(self.dir_gen + 1);
                self.update_media_generation();
                self.current_path = display;
                self.replace_entries(list);
            }
            Op::CreateDir {
                profile_id,
                parent_path,
                name,
            } => {
                let target_display = join_display_path(&parent_path, &name)?;
                let target_smb = samba_relative_path(&target_display)?;
                self.with_client(&profile_id, |c| c.create_directory(&target_smb))?;
                let cur = samba_relative_path(&self.current_path)?;
                let list = self.with_client(&profile_id, |c| c.list_directory(&cur))?;
                self.dir_gen += 1;
                self.update_media_generation();
                self.replace_entries(list);
                self.notice = format!("已创建文件夹「{}」", name.trim());
            }
            Op::RenameItem {
                profile_id,
                old_path,
                new_name,
            } => {
                let old_smb = samba_relative_path(&old_path)?;
                let parent = old_path.rsplit_once('/').map(|(p, _)| p).unwrap_or("");
                let new_display = join_display_path(parent, &new_name)?;
                let new_smb = samba_relative_path(&new_display)?;
                self.with_client(&profile_id, |c| c.rename(&old_smb, &new_smb))?;
                let cur = samba_relative_path(&self.current_path)?;
                let list = self.with_client(&profile_id, |c| c.list_directory(&cur))?;
                self.dir_gen += 1;
                self.update_media_generation();
                self.replace_entries(list);
                self.notice = format!("已重命名为「{}」", new_name.trim());
            }
            Op::DeleteItem {
                profile_id,
                path,
                is_dir,
            } => {
                let norm = samba_relative_path(&path)?;
                self.with_client(&profile_id, |c| c.delete_item(&norm, is_dir))?;
                let cur = samba_relative_path(&self.current_path)?;
                let list = self.with_client(&profile_id, |c| c.list_directory(&cur))?;
                self.dir_gen += 1;
                self.update_media_generation();
                self.replace_entries(list);
                self.notice = "删除成功".into();
            }
            Op::RequestThumbnails {
                profile_id,
                dir_gen,
                items,
            } => {
                if self.active_profile_id.as_deref() == Some(&profile_id) && dir_gen == self.dir_gen
                {
                    let cfg = self.profile_cfg(&profile_id)?;
                    let items: Vec<_> = items
                        .into_iter()
                        .take(12)
                        .filter(|item| {
                            self.media.contains(&media_id(
                                &item.path,
                                &item.ext,
                                item.size,
                                item.mtime_ms,
                            ))
                        })
                        .collect();
                    let ff = if items.iter().any(|item| thumb::video(&item.ext)) {
                        prefs.verified_ffmpeg().map(|(p, _)| p)
                    } else {
                        None
                    };
                    if !items.is_empty() {
                        let pool = self.thumbs.get_or_insert_with(|| {
                            let pool = ThumbPool::new(&self.root, self.stream.clone());
                            if let Some(pipe) = &self.pipe {
                                pool.attach_pipe(pipe.clone());
                            }
                            pool.cancel_below(dir_gen);
                            pool
                        });
                        pool.enqueue(profile_id, cfg, dir_gen, items, ff);
                    }
                }
            }
            Op::CancelThumbnails { dir_gen } => {
                if dir_gen == self.dir_gen {
                    if let Some(pool) = &mut self.thumbs {
                        pool.cancel_viewport();
                    }
                }
            }
            Op::PreviewText { profile_id, path } => {
                let norm = samba_relative_path(&path)?;
                let preview = self.with_client(&profile_id, |c| {
                    player::preview_text(c, &norm)
                        .map_err(|e| dj_smb2::SmbError::Network(e.to_string()))
                })?;
                self.text_preview = Some(preview);
            }
            Op::PreviewImage {
                profile_id,
                dir_gen,
                id,
                item,
            } => {
                ensure!(
                    dir_gen == self.dir_gen
                        && self.active_profile_id.as_ref() == Some(&profile_id)
                        && thumb::image_ext(&item.ext)
                        && self.media.contains(&media_id(
                            &item.path,
                            &item.ext,
                            item.size,
                            item.mtime_ms
                        )),
                    "图片已变更，请刷新目录"
                );
                let cfg = self.profile_cfg(&profile_id)?;
                let path = samba_relative_path(&item.path)?;
                let pipe = self.pipe.clone().context("图片预览通道未连接")?;
                if self.previews.is_none() {
                    self.previews = Some(preview::Previews::new()?);
                }
                self.previews
                    .as_ref()
                    .unwrap()
                    .start(pipe, cfg, path, dir_gen, id)?;
                self.text_preview = None;
            }
            Op::CancelImage { id } => {
                if let Some(p) = &self.previews {
                    p.cancel(Some(id));
                }
            }
            Op::OpenVideo { profile_id, path } => {
                let cfg = self.profile_cfg(&profile_id)?;
                let norm = samba_relative_path(&path)?;
                ensure!(!norm.is_empty(), "视频路径无效");
                let stream_url = self.stream.issue_url(&profile_id, &path, cfg)?;
                let ff = prefs.verified_ffmpeg().map(|(p, _)| p);
                let (duration_secs, width, height) = if let Some(ref ffp) = ff {
                    player::probe_video_stream(ffp, &stream_url)
                } else {
                    (0.0, 0, 0)
                };
                let session_id = self.player.next_session_id();
                let name = Path::new(&path)
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&path)
                    .to_string();
                let can_play = ff.is_some();
                let note = if can_play {
                    "已通过本机 HTTP Range 串流服务端就绪，支持进度跳转播放".into()
                } else {
                    "未检测到 FFmpeg，窗口内解码播放不可用；可复制串流地址到 PotPlayer / VLC 播放或直接下载".into()
                };
                self.video_info = Some(VideoInfo {
                    session_id,
                    profile_id,
                    name,
                    path,
                    stream_url,
                    duration_secs,
                    width,
                    height,
                    ffmpeg_available: can_play,
                    can_play,
                    note,
                });
            }
            Op::VideoPlay {
                profile_id,
                path,
                position_secs,
                session_id,
            } => {
                let current = self.video_info.as_ref().context("请先打开视频")?;
                ensure!(
                    current.session_id == session_id
                        && current.path == path
                        && current.profile_id == profile_id,
                    "视频已切换，请重试"
                );
                ensure!(
                    position_secs.is_finite() && position_secs >= 0.,
                    "跳转位置无效"
                );
                let cfg = self.profile_cfg(&profile_id)?;
                let url = self.stream.issue_url(&profile_id, &path, cfg)?;
                let ff = prefs.verified_ffmpeg().map(|(p, _)| p);
                let dur = self
                    .video_info
                    .as_ref()
                    .map(|v| v.duration_secs)
                    .unwrap_or(0.0);
                self.player
                    .play(ff.as_deref(), &url, position_secs, dur, session_id)?;
                if let Some(info) = self.video_info.as_mut() {
                    info.stream_url = url;
                    info.session_id = session_id;
                }
            }
            Op::VideoPause { session_id } | Op::VideoStop { session_id } => {
                ensure!(
                    self.video_info
                        .as_ref()
                        .is_some_and(|v| v.session_id == session_id),
                    "视频已切换"
                );
                self.player.stop();
                if matches!(op, Op::VideoStop { .. }) {
                    self.video_info = None;
                }
            }
            Op::RevokeStreams { profile_id } => {
                self.player.stop();
                self.stream.revoke_profile(&profile_id);
                self.video_info = None;
                self.notice = "已撤销当前连接的全部串流授权，旧串流链接已失效".into();
            }
            Op::OpenExternalStream { url } => {
                crate::prefs::platform::open_validated_url(&url)?;
                self.notice = "已调用系统默认播放器打开串流地址".into();
            }
            Op::StartDownload {
                profile_id,
                remote_path,
                save_path,
            } => {
                let cfg = self.profile_cfg(&profile_id)?;
                self.transfers.start_download(
                    profile_id,
                    cfg,
                    remote_path,
                    save_path,
                    prefs.downloads_dir(),
                )?;
                self.notice = "已加入流式下载队列".into();
            }
            Op::StartUpload {
                profile_id,
                local_path,
                remote_dir,
                overwrite,
            } => {
                let cfg = self.profile_cfg(&profile_id)?;
                self.transfers
                    .start_upload(profile_id, cfg, local_path, remote_dir, overwrite)?;
                self.notice = "已加入流式上传队列".into();
            }
            Op::CancelTransfer { task_id } => {
                self.transfers.cancel(&task_id)?;
                self.notice = "已取消传输任务".into();
            }
            Op::ClearFinishedTransfers => {
                self.transfers.clear_finished();
                self.notice = "已清理已完成传输记录".into();
            }
            Op::OpenDownloadDir => {
                prefs.open_downloads_dir()?;
                self.notice = "已打开下载目录".into();
            }
            Op::SyncRefresh {
                selected_rule_id,
                runs_limit,
            } => {
                if selected_rule_id.is_some() {
                    self.selected_sync_rule_id = selected_rule_id;
                }
                if runs_limit > 0 {
                    self.sync_runs_limit = runs_limit.clamp(10, 100);
                }
            }
            Op::SyncSaveRule(draft) => {
                let enabled = draft.enabled;
                let id = sync::save_rule(&self.root, draft)?;
                self.selected_sync_rule_id = Some(id);
                self.sync_runs_limit = 20;
                self.notice = if enabled {
                    "已保存同步任务，后台定时同步已就绪".into()
                } else {
                    "已保存同步任务（当前为暂停状态）".into()
                };
                let mut reply = self.view(prefs, false);
                reply.sync_rule_saved = true;
                return Ok(reply);
            }
            Op::SyncDeleteRule { rule_id } => {
                sync::delete_rule(&self.root, &rule_id)?;
                if self.selected_sync_rule_id.as_deref() == Some(rule_id.as_str()) {
                    self.selected_sync_rule_id = None;
                }
                self.notice = "已删除同步任务（本机和共享中的文件均保留）".into();
            }
            Op::SyncToggleRule { rule_id, enabled } => {
                sync::toggle_rule(&self.root, &rule_id, enabled)?;
                self.selected_sync_rule_id = Some(rule_id);
                self.notice = if enabled {
                    "已启用同步任务，关闭标签后仍将在后台按计划执行".into()
                } else if sync::has_background_sync(&self.root) {
                    "已暂停该同步任务".into()
                } else {
                    "已暂停任务；当前无启用任务，关闭标签后将自动退出后台控制器".into()
                };
            }
            Op::SyncRunNow { rule_id } => {
                sync::trigger_now(&self.root, &rule_id)?;
                self.selected_sync_rule_id = Some(rule_id);
                self.notice = "已加入同步队列，正在执行…".into();
            }
            Op::SyncCancel { rule_id } => {
                sync::cancel_rule(&self.root, &rule_id);
                self.notice = "正在停止当前同步任务并清理临时文件…".into();
            }
            Op::SyncDryRun { draft } => {
                let result = sync::dry_run(&self.root, draft)?;
                self.pending_dry_run = Some(result);
                self.notice = "试跑预览已完成（未修改任何文件）".into();
            }
            Op::SyncRecoverIgnored { rule_id, rel_path } => {
                let msg = sync::recover_ignored(&self.root, &rule_id, &rel_path)?;
                self.selected_sync_rule_id = Some(rule_id);
                self.notice = msg;
            }
            Op::SyncClearIgnored { rule_id, rel_path } => {
                sync::clear_ignored(&self.root, &rule_id, &rel_path)?;
                self.selected_sync_rule_id = Some(rule_id);
                self.notice = "已清除该条忽略记录，下次同步将重新按快照评估".into();
            }
            Op::SyncResolveConflict {
                rule_id,
                conflict_id,
                resolution,
            } => {
                let msg = sync::resolve_conflict(&self.root, &rule_id, conflict_id, resolution)?;
                self.selected_sync_rule_id = Some(rule_id);
                self.notice = msg;
            }
            Op::SyncOpenLocalDir { rule_id } => {
                let dir = sync::rule_local_dir(&self.root, &rule_id)?;
                crate::prefs::platform::show(&dir)?;
                self.notice = "已打开本机同步目录".into();
            }
            Op::SyncLoadMoreRuns { rule_id, limit } => {
                self.selected_sync_rule_id = Some(rule_id);
                self.sync_runs_limit = limit.clamp(10, 100);
            }
        }
        Ok(self.view(prefs, next_batch || before != self.dir_gen))
    }

    fn test_connection_impl(&self, id: Option<&str>, draft: &SambaProfileDraft) -> (bool, String) {
        let cfg = match store::resolve_draft_config(&self.profiles, id, draft) {
            Ok(c) => c,
            Err(e) => return (false, e.to_string()),
        };
        let base_rel = match samba_relative_path(&cfg.base_path) {
            Ok(p) => p,
            Err(e) => return (false, e.to_string()),
        };
        match SmbClient::connect(&cfg) {
            Ok(mut client) => match client.list_directory(&base_rel) {
                Ok(items) => (
                    true,
                    format!(
                        "连接测试成功！{}:{}/{} 可访问（{}），当前目录共 {} 项。",
                        cfg.host,
                        cfg.port,
                        cfg.share,
                        client.dialect_label(),
                        items.len()
                    ),
                ),
                Err(e) => (
                    false,
                    format!("已登录共享，但无法打开起始子路径：{}", e.user_message()),
                ),
            },
            Err(e) => (
                false,
                connection_error(
                    &e,
                    &cfg,
                    draft.password.as_deref().unwrap_or_default().is_empty(),
                ),
            ),
        }
    }
}

impl Drop for Service {
    fn drop(&mut self) {
        if let Some(pipe) = &self.pipe {
            sync::detach_pipe(&self.root, pipe);
        }
    }
}
