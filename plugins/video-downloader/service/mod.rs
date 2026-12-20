pub mod http;
pub mod queue;
#[cfg(test)]
mod tests;

use self::{
    http::{request_bytes, request_json},
    queue::{JobSource, JobSpec, Queue},
};
use anyhow::{bail, ensure, Context, Result};
use dj_studio::downloader::{AuthState, AuthStatus, FfmpegStatus, Op, Platform, View};
use dj_video_downloader::{
    bilibili::{self, BiliId, DEFAULT_UA as BILI_UA, REFERER as BILI_REFERER},
    douyin::{
        self, DouyinApiError, DouyinInput, DouyinParseResult, DouyinResultKind, DouyinUserItem,
        DouyinVideoItem, DESKTOP_UA, MOBILE_UA,
    },
    policy::validate_cookie_header,
    sanitize::sanitize_filename,
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

const AUTH_FILE: &str = dj_profile::AUTH;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DouyinAuthRecord {
    cookie: String,
    updated_at: i64,
}

/// The existing creator-search probe can establish endpoint access only.
/// A local record or an empty/ambiguous response cannot prove a login.
fn checked_auth(json: Option<&serde_json::Value>) -> AuthStatus {
    let (state, hint) = match json {
        Some(v) if v["status_code"].as_i64() == Some(2483) => {
            (AuthState::Expired, "平台要求重新登录，请重新授权")
        }
        Some(v)
            if v["status_code"].as_i64() == Some(0)
                && douyin::parse_user_search_json(v).is_ok_and(|users| !users.is_empty()) =>
        {
            (AuthState::Authorized, "在线检查通过，当前可访问创作者搜索")
        }
        Some(_) => (
            AuthState::Unknown,
            "平台返回结果无法确认授权，请稍后重新检查",
        ),
        None => (
            AuthState::Unknown,
            "网络检查失败，请检查网络和代理设置后重试",
        ),
    };
    AuthStatus {
        state,
        hint: hint.into(),
        checked_at: dj_catalog::now() as i64,
        detail: String::new(),
    }
}

pub struct Service {
    auth_key: Option<[u8; 32]>,
    root: PathBuf,
    queue: Queue,
    auth: AuthStatus,
    douyin_result: Option<DouyinParseResult>,
    douyin_users: Vec<DouyinUserItem>,
    selected_user: Option<DouyinUserItem>,
    // Return only the latest batch. Avoid retaining a second copy of every stream URL.
    user_ids: std::collections::HashSet<String>,
    user_videos: Vec<DouyinVideoItem>,
    user_has_more: bool,
    user_cursor: i64,
    bili_info: Option<bilibili::BiliVideoInfo>,
    notice: String,
}

impl Service {
    #[cfg(feature = "analyzer")]
    pub(crate) fn analyzer_tasks(&self) -> Vec<dj_studio::downloader::DownloadTask> {
        self.queue.list()
    }

    pub fn new(root: &Path) -> Self {
        let mut s = Self {
            root: root.to_path_buf(),
            auth_key: None,
            queue: Queue::new(),
            auth: AuthStatus::default(),
            douyin_result: None,
            douyin_users: Vec::new(),
            selected_user: None,
            user_ids: Default::default(),
            user_videos: Vec::new(),
            user_has_more: false,
            user_cursor: 0,
            bili_info: None,
            notice: String::new(),
        };
        s.reload_local_auth();
        s
    }

    pub fn attach_pipe(&self, pipe: crate::progress::Pipe) {
        self.queue.attach_pipe(pipe);
    }

    pub fn shutdown(&self) {
        self.queue.shutdown();
    }

    fn auth_path(&self) -> PathBuf {
        self.root.join(AUTH_FILE)
    }

    fn reload_local_auth(&mut self) -> Option<String> {
        use sha2::{Digest, Sha256};
        let path = self.auth_path();
        let record = crate::vault::load::<DouyinAuthRecord>(&path);
        let Ok(rec) = record else {
            self.auth_key = None;
            self.queue.forget_authorization();
            self.auth = if path.exists() {
                AuthStatus {
                    state: AuthState::Expired,
                    hint: "本地授权文件不可读，请清除或重新授权".into(),
                    ..Default::default()
                }
            } else {
                AuthStatus {
                    state: AuthState::Unauthorized,
                    hint: "未配置授权，部分内容可能受限".into(),
                    ..Default::default()
                }
            };
            return None;
        };
        if rec.cookie.is_empty() {
            self.queue.forget_authorization();
            self.auth_key = None;
            self.auth = AuthStatus {
                state: AuthState::Unauthorized,
                hint: "未配置授权，部分内容可能受限".into(),
                ..Default::default()
            };
            return None;
        }
        let Ok((value, true)) = validate_cookie_header(&rec.cookie) else {
            self.auth_key = None;
            self.queue.forget_authorization();
            self.auth = AuthStatus {
                state: AuthState::Expired,
                hint: "本地授权格式异常，请重新保存".into(),
                ..Default::default()
            };
            return None;
        };
        let key = Sha256::new()
            .chain_update(rec.updated_at.to_le_bytes())
            .chain_update(&value)
            .finalize()
            .into();
        if self.auth_key != Some(key) {
            self.queue.forget_authorization();
            self.auth_key = Some(key);
            self.auth = AuthStatus {
                state: AuthState::Unknown,
                hint: "授权已在当前配置中加密保存，尚未在线检查".into(),
                ..Default::default()
            };
        }
        Some(value)
    }

    fn ffmpeg_status(&self, prefs: &crate::prefs::Service) -> FfmpegStatus {
        match prefs.verified_ffmpeg() {
            Some((path, summary)) => FfmpegStatus {
                available: true,
                detail: format!("{} · {}", path.display(), summary),
            },
            None => FfmpegStatus {
                available: false,
                detail: "未检测到已校验的 FFmpeg，B 站将自动降级为免混流单流模式（480P/720P）"
                    .into(),
            },
        }
    }

    pub fn view(&self, prefs: &crate::prefs::Service) -> View {
        View {
            auth: self.auth.clone(),
            ffmpeg: self.ffmpeg_status(prefs),
            download_dir: prefs.downloads_dir().display().to_string(),
            douyin_result: self.douyin_result.clone(),
            douyin_users: self.douyin_users.clone(),
            selected_user: self.selected_user.clone(),
            user_videos: self.user_videos.clone(),
            user_has_more: self.user_has_more,
            user_cursor: self.user_cursor,
            bili_info: self.bili_info.clone(),
            tasks: self.queue.list(),
            notice: self.notice.clone(),
        }
    }

    pub fn handle(&mut self, op: Op, prefs: &crate::prefs::Service) -> Result<View> {
        self.notice.clear();
        let proxy = prefs.proxy()?;
        let cookie = self.reload_local_auth();
        match op {
            Op::Refresh | Op::CheckFfmpeg => {
                if matches!(op, Op::CheckFfmpeg) {
                    let ff = self.ffmpeg_status(prefs);
                    self.notice = if ff.available {
                        "已检测到可用的 FFmpeg，支持 B 站 1080P+/4K 音视频混流".into()
                    } else {
                        "未检测到可用 FFmpeg，当前为单流降级模式".into()
                    };
                }
            }
            Op::OpenDownloadDir => {
                prefs.open_downloads_dir()?;
                self.notice = "已打开下载目录".into();
            }
            Op::OpenDouyinLoginPage => {
                crate::prefs::platform::open_validated_url("https://www.douyin.com/")?;
                self.notice = "已在系统浏览器打开抖音网页版，登录后请复制 Cookie 并保存授权".into();
            }
            Op::SaveDouyinAuth { cookie: raw } => {
                let (normalized, has_session) = validate_cookie_header(&raw)?;
                ensure!(
                    has_session,
                    "未检测到 sessionid / passport_csrf_token / LOGIN_STATUS，请确认已在浏览器完成登录再复制完整 Cookie"
                );
                let rec = DouyinAuthRecord {
                    cookie: normalized,
                    updated_at: dj_catalog::now() as i64,
                };
                crate::vault::save(&self.auth_path(), &rec)?;
                self.auth_key = None;
                self.reload_local_auth();
                self.notice = "授权已保存。可点击在线检查确认平台访问状态。".into();
            }
            Op::CheckDouyinAuth => {
                if let Some(c) = cookie.as_deref() {
                    let url = "https://www.douyin.com/aweme/v1/web/discover/search/?keyword=douyin&search_channel=aweme_user_web&device_platform=webapp&aid=6383&channel=channel_pc_web";
                    let result = request_json(
                        url,
                        &[
                            ("User-Agent", DESKTOP_UA),
                            ("Referer", "https://www.douyin.com/"),
                        ],
                        proxy.as_deref(),
                        Some(c),
                        15,
                    );
                    self.auth = checked_auth(result.as_ref().ok());
                    self.notice = self.auth.hint.clone();
                } else {
                    self.notice = self.auth.hint.clone();
                }
            }
            Op::ClearDouyinAuth => {
                if let Err(e) = fs::remove_file(self.auth_path()) {
                    if e.kind() != std::io::ErrorKind::NotFound {
                        bail!("无法删除本地授权，请检查权限后重试")
                    }
                }
                self.queue.forget_authorization();
                self.auth_key = None;
                self.auth = AuthStatus {
                    state: AuthState::Unauthorized,
                    hint: "已清除当前配置的抖音授权".into(),
                    ..Default::default()
                };
                self.notice = self.auth.hint.clone();
            }
            Op::ParseDouyin { input } => {
                let parsed =
                    self.parse_douyin_input(&input, proxy.as_deref(), cookie.as_deref())?;
                self.notice = format!("解析成功：共 {} 项", parsed.items.len());
                self.douyin_result = Some(parsed);
            }
            Op::SearchDouyinUsers { keyword } => {
                let kw = keyword.trim();
                ensure!(!kw.is_empty(), "请输入创作者昵称或抖音号");
                self.selected_user = None;
                self.user_ids.clear();
                self.user_videos.clear();
                self.user_has_more = false;
                self.user_cursor = 0;
                let encoded = douyin::encode_query_component(kw);
                let url = format!(
                    "https://www.douyin.com/aweme/v1/web/discover/search/?keyword={encoded}&search_channel=aweme_user_web&device_platform=webapp&aid=6383&channel=channel_pc_web"
                );
                let json = request_json(
                    &url,
                    &[
                        ("User-Agent", DESKTOP_UA),
                        ("Referer", "https://www.douyin.com/"),
                    ],
                    proxy.as_deref(),
                    cookie.as_deref(),
                    20,
                )?;
                match douyin::parse_user_search_json(&json) {
                    Ok(users) => {
                        ensure!(!users.is_empty(), "未找到匹配的抖音创作者");
                        self.notice = format!("找到 {} 位创作者", users.len());
                        self.douyin_users = users;
                    }
                    Err(DouyinApiError::AuthRequired(msg)) => {
                        self.auth.state = if cookie.is_some() {
                            AuthState::Expired
                        } else {
                            AuthState::Unauthorized
                        };
                        self.auth.checked_at = dj_catalog::now() as i64;
                        self.auth.hint = msg.clone();
                        self.notice = msg;
                        return Ok(self.view(prefs));
                    }
                    Err(DouyinApiError::Message(msg)) => bail!("{msg}"),
                }
            }
            Op::LoadDouyinUserPosts {
                sec_uid,
                cursor,
                append,
            } => {
                ensure!(!sec_uid.trim().is_empty(), "创作者标识无效");
                if append {
                    ensure!(
                        self.user_has_more
                            && self.user_cursor == cursor
                            && self
                                .selected_user
                                .as_ref()
                                .is_some_and(|user| user.sec_uid == sec_uid),
                        "作品列表已切换，请重新选择创作者"
                    );
                } else {
                    if let Some(u) = self.douyin_users.iter().find(|u| u.sec_uid == sec_uid) {
                        self.selected_user = Some(u.clone());
                    }
                    self.user_ids.clear();
                    self.user_videos.clear();
                    self.user_has_more = false;
                    self.user_cursor = 0;
                }
                let url = format!(
                    "https://www.douyin.com/aweme/v1/web/aweme/post/?device_platform=webapp&aid=6383&channel=channel_pc_web&sec_user_id={}&count=18&max_cursor={cursor}",
                    sec_uid.trim()
                );
                let json = request_json(
                    &url,
                    &[
                        ("User-Agent", DESKTOP_UA),
                        ("Referer", "https://www.douyin.com/"),
                    ],
                    proxy.as_deref(),
                    cookie.as_deref(),
                    20,
                )?;
                match douyin::parse_user_posts_json(&json, &sec_uid) {
                    Ok(page) => {
                        if let Some(u) = page.user {
                            if self.selected_user.is_none() {
                                self.selected_user = Some(u);
                            }
                        }
                        let (mut batch, has_more, next) = douyin::merge_paginated_videos(
                            &[],
                            page.videos,
                            if append { cursor } else { -1 },
                            page.max_cursor,
                            page.has_more,
                        );
                        batch.retain(|it| self.user_ids.insert(it.aweme_id.clone()));
                        self.user_has_more = has_more && !batch.is_empty();
                        self.user_cursor = next;
                        self.user_videos = batch;
                        self.notice = format!("已加载 {} 条作者作品", self.user_ids.len());
                    }
                    Err(DouyinApiError::AuthRequired(msg)) => {
                        self.auth.state = if cookie.is_some() {
                            AuthState::Expired
                        } else {
                            AuthState::Unauthorized
                        };
                        self.auth.checked_at = dj_catalog::now() as i64;
                        self.auth.hint = msg.clone();
                        self.notice = msg;
                        return Ok(self.view(prefs));
                    }
                    Err(DouyinApiError::Message(msg)) => bail!("{msg}"),
                }
            }
            Op::ClearDouyinUserSelection => {
                self.selected_user = None;
                self.user_ids.clear();
                self.user_videos.clear();
                self.user_has_more = false;
                self.user_cursor = 0;
            }
            Op::ParseBili { input } => {
                let info = self.parse_bili_input(&input, proxy.as_deref())?;
                self.notice = format!("解析成功：{}（共 {} 集）", info.title, info.pages.len());
                self.bili_info = Some(info);
            }
            Op::ClearBili => {
                self.bili_info = None;
            }
            Op::EnqueueDouyin { items } => {
                ensure!(!items.is_empty(), "请至少勾选一个要下载的抖音作品");
                let dir = prefs.downloads_dir();
                let mut count = 0usize;
                for item in items {
                    let qtag = if item.quality_label.is_empty() {
                        String::new()
                    } else {
                        let head = item.quality_label.split(' ').next().unwrap_or("");
                        if head.is_empty() {
                            String::new()
                        } else {
                            format!(" [{head}]")
                        }
                    };
                    let base = if item.title.trim().is_empty() {
                        format!("douyin_{}", item.aweme_id)
                    } else {
                        item.title.clone()
                    };
                    let filename = format!("{}.mp4", sanitize_filename(&format!("{base}{qtag}")));
                    let task_id = format!(
                        "dl_dy_{}_{:06x}",
                        dj_catalog::now(),
                        rand::random::<u32>() & 0xff_ffff
                    );
                    self.queue.enqueue(JobSpec {
                        task_id,
                        platform: Platform::Douyin,
                        title: item.title,
                        author: item.author_name,
                        quality: item.quality_label,
                        filename,
                        download_dir: dir.clone(),
                        proxy: proxy.clone(),
                        douyin_cookie: cookie.clone(),
                        ffmpeg: None,
                        allow_loopback_http: false,
                        source: JobSource::Douyin {
                            aweme_id: item.aweme_id,
                            url: item.url,
                        },
                    })?;
                    count += 1;
                }
                self.notice = format!("已提交 {count} 个抖音下载任务");
            }
            Op::EnqueueBili {
                bvid,
                title,
                author,
                quality,
                pages,
            } => {
                ensure!(!pages.is_empty(), "请至少选择一个 B 站分集");
                let dir = prefs.downloads_dir();
                let ffmpeg = prefs.verified_ffmpeg().map(|(p, _)| p);
                let multi = pages.len() > 1;
                let qlabel = bilibili::quality_label(quality);
                let mut count = 0usize;
                for page in pages {
                    let b_page = bilibili::BiliPage {
                        cid: page.cid,
                        page: page.page,
                        part: page.part,
                        duration: 0,
                    };
                    let filename = bilibili::format_bili_filename(&title, &b_page, multi, &qlabel);
                    let task_id = format!(
                        "dl_bili_{}_{:06x}",
                        dj_catalog::now(),
                        rand::random::<u32>() & 0xff_ffff
                    );
                    self.queue.enqueue(JobSpec {
                        task_id,
                        platform: Platform::Bilibili,
                        title: if multi {
                            format!("{title} - P{} {}", b_page.page, b_page.part)
                        } else {
                            title.clone()
                        },
                        author: author.clone(),
                        quality: qlabel.clone(),
                        filename,
                        download_dir: dir.clone(),
                        proxy: proxy.clone(),
                        douyin_cookie: None,
                        ffmpeg: ffmpeg.clone(),
                        allow_loopback_http: false,
                        source: JobSource::Bilibili {
                            bvid: bvid.clone(),
                            cid: b_page.cid,
                            qn: quality,
                            direct_urls: Vec::new(),
                            audio_urls: Vec::new(),
                        },
                    })?;
                    count += 1;
                }
                self.notice = format!("已提交 {count} 个 B 站下载任务");
            }
            Op::CancelTask { task_id } => {
                self.queue.cancel(&task_id)?;
                self.notice = "已请求取消下载任务".into();
            }
            Op::RetryTask { task_id } => {
                let ff = prefs.verified_ffmpeg().map(|(p, _)| p);
                self.queue
                    .retry(&task_id, prefs.downloads_dir(), proxy, ff, cookie)?;
                self.notice = "已重新加入下载队列".into();
            }
            Op::ClearTasks { only_finished } => {
                self.queue.clear(only_finished);
                self.notice = if only_finished {
                    "已清理已完成任务".into()
                } else {
                    "已清空下载监控列表".into()
                };
            }
        }
        Ok(self.view(prefs))
    }

    fn parse_douyin_input(
        &self,
        raw_input: &str,
        proxy: Option<&str>,
        cookie: Option<&str>,
    ) -> Result<DouyinParseResult> {
        let extracted = douyin::extract_url_from_text(raw_input);
        let mut resolved = extracted.clone();
        if douyin::needs_redirect_resolution(&extracted) {
            if let Ok(resp) = request_bytes(
                &extracted,
                &[("User-Agent", MOBILE_UA)],
                proxy,
                None,
                20,
                false,
            ) {
                let html = String::from_utf8_lossy(&resp.body);
                if let Some(target) =
                    douyin::extract_redirect_target(resp.location.as_deref(), &html)
                {
                    resolved = target;
                } else if !resp.final_url.is_empty() {
                    resolved = resp.final_url;
                }
            }
        }

        match douyin::classify_input(raw_input, &resolved)? {
            DouyinInput::Zhuanti { id, .. } => {
                let url = format!("https://m.douyin.com/zhuanti/{id}");
                let resp =
                    request_bytes(&url, &[("User-Agent", MOBILE_UA)], proxy, None, 20, false)?;
                let html = String::from_utf8_lossy(&resp.body);
                douyin::parse_zhuanti_html(&html, &id)
            }
            DouyinInput::Mix { id, .. } => self.fetch_douyin_collection(&id, proxy, cookie),
            DouyinInput::Video {
                aweme_id, mix_id, ..
            } => {
                if let Some(mid) = mix_id.filter(|_| raw_input.contains("合集")) {
                    if let Ok(res) = self.fetch_douyin_collection(&mid, proxy, cookie) {
                        return Ok(res);
                    }
                }
                let item = self.fetch_douyin_video(&aweme_id, proxy, cookie)?;
                Ok(DouyinParseResult {
                    kind: DouyinResultKind::Video,
                    title: item.title.clone(),
                    items: vec![item],
                })
            }
            DouyinInput::User { sec_uid, .. } => {
                let url = format!(
                    "https://www.douyin.com/aweme/v1/web/aweme/post/?device_platform=webapp&aid=6383&channel=channel_pc_web&sec_user_id={sec_uid}&count=18&max_cursor=0"
                );
                let json = request_json(
                    &url,
                    &[
                        ("User-Agent", DESKTOP_UA),
                        ("Referer", "https://www.douyin.com/"),
                    ],
                    proxy,
                    cookie,
                    20,
                )?;
                let page = douyin::parse_user_posts_json(&json, &sec_uid)
                    .map_err(|e| anyhow::anyhow!("{e}"))?;
                ensure!(
                    !page.videos.is_empty(),
                    "该作者主页暂无可解析作品，可能需要授权"
                );
                Ok(DouyinParseResult {
                    kind: DouyinResultKind::User,
                    title: page
                        .user
                        .map(|u| format!("{} 的作品", u.nickname))
                        .unwrap_or_else(|| "作者主页".into()),
                    items: page.videos,
                })
            }
        }
    }

    fn fetch_douyin_video(
        &self,
        aweme_id: &str,
        proxy: Option<&str>,
        cookie: Option<&str>,
    ) -> Result<DouyinVideoItem> {
        let api_url = format!(
            "https://www.douyin.com/aweme/v1/web/aweme/detail/?aweme_id={aweme_id}&device_platform=webapp&aid=6383&channel=channel_pc_web"
        );
        if let Ok(json) = request_json(
            &api_url,
            &[
                ("User-Agent", DESKTOP_UA),
                ("Referer", "https://www.douyin.com/"),
            ],
            proxy,
            cookie,
            20,
        ) {
            if let Ok(item) = douyin::parse_video_detail_json(&json) {
                return Ok(item);
            }
        }
        let share_url = format!("https://m.douyin.com/share/video/{aweme_id}");
        if let Ok(resp) = request_bytes(
            &share_url,
            &[("User-Agent", MOBILE_UA)],
            proxy,
            None,
            20,
            false,
        ) {
            let html = String::from_utf8_lossy(&resp.body);
            if let Ok(item) = douyin::parse_mobile_share_html(&html, aweme_id) {
                return Ok(item);
            }
        }
        bail!("未能解析抖音视频 ({aweme_id})，可能已被作者删除或需要登录授权")
    }

    fn fetch_douyin_collection(
        &self,
        mix_id: &str,
        proxy: Option<&str>,
        cookie: Option<&str>,
    ) -> Result<DouyinParseResult> {
        let api_url = format!(
            "https://www.douyin.com/aweme/v1/web/mix/aweme/?mix_id={mix_id}&cursor=0&count=30&device_platform=webapp&aid=6383"
        );
        if let Ok(json) = request_json(
            &api_url,
            &[
                ("User-Agent", DESKTOP_UA),
                ("Referer", "https://www.douyin.com/"),
            ],
            proxy,
            cookie,
            20,
        ) {
            if let Ok(res) = douyin::parse_collection_json(&json, mix_id) {
                return Ok(res);
            }
        }
        let page_url = format!("https://www.douyin.com/collection/{mix_id}");
        let resp = request_bytes(
            &page_url,
            &[
                ("User-Agent", DESKTOP_UA),
                ("Referer", "https://www.douyin.com/"),
            ],
            proxy,
            cookie,
            20,
            false,
        )?;
        let html = String::from_utf8_lossy(&resp.body);
        douyin::parse_collection_html(&html, mix_id)
    }

    fn parse_bili_input(
        &self,
        input: &str,
        proxy: Option<&str>,
    ) -> Result<bilibili::BiliVideoInfo> {
        let id = bilibili::extract_bili_id(input).context("未能识别 B 站链接、BV 号或 AV 号")?;
        let query = match id {
            BiliId::Bvid(bv) => format!("bvid={bv}"),
            BiliId::Aid(av) => format!("aid={av}"),
            BiliId::ShortUrl(short) => {
                let resp = request_bytes(
                    &short,
                    &[("User-Agent", BILI_UA), ("Referer", BILI_REFERER)],
                    proxy,
                    None,
                    20,
                    false,
                )?;
                let html = String::from_utf8_lossy(&resp.body);
                let bv = bilibili::extract_bvid_from_redirect(
                    resp.location.as_deref().or(Some(resp.final_url.as_str())),
                    &html,
                )
                .context("短链未解析出有效的 BV 号")?;
                format!("bvid={bv}")
            }
        };
        let api_url = format!("https://api.bilibili.com/x/web-interface/view?{query}");
        let json = request_json(
            &api_url,
            &[("User-Agent", BILI_UA), ("Referer", BILI_REFERER)],
            proxy,
            None,
            20,
        )?;
        bilibili::parse_view_json(&json)
    }
}
