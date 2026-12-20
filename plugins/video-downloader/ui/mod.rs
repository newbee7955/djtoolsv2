use super::{layout::*, *};
use dj_studio::downloader::{
    self as api, AuthState, Event as DlEvent, Op as DlOp, Platform, TaskStatus,
};
use std::collections::HashMap;

pub(super) mod bilibili;
pub(super) mod douyin;
pub(super) mod progress;

pub(crate) struct Panel {
    pub(super) platform: Platform,
    pub(super) douyin_sub: api::DouyinSubTab,
    pub(super) auth_open: bool,
    pub(super) cookie_input: Entity<InputState>,
    pub(super) douyin_input: Entity<InputState>,
    pub(super) search_input: Entity<InputState>,
    pub(super) bili_input: Entity<InputState>,
    pub(super) parse_selected: HashMap<String, bool>,
    pub(super) parse_quality: HashMap<String, String>,
    user_scroll: UniformListScrollHandle,
    parse_limit: usize,
    bili_limit: usize,
    task_limit: usize,
    videos: Vec<api::DouyinVideoItem>,
    creator: Option<String>,
    pending_cursor: Option<i64>,
    pub(super) user_selected: HashMap<String, bool>,
    pub(super) user_quality: HashMap<String, String>,
    pub(super) bili_selected: HashMap<u64, bool>,
    pub(super) bili_quality: u32,
    pub(super) last_parse_sig: String,
    pub(super) last_bili_sig: String,
}

impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        cx.observe_window_activation(w, |s, w, cx| {
            if w.is_window_active() && !s.busy && s.desk.started && s.desk.page == Page::Downloader
            {
                s.dl_dispatch(DlOp::Refresh, cx)
            }
        })
        .detach();
        let cookie_input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("粘贴从浏览器获取的抖音 Cookie（须含 sessionid 等会话字段）")
                .masked(true)
        });
        let douyin_input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("粘贴抖音分享口令或作品 / 合集 / 专题 / 主页链接，按回车解析")
        });
        let search_input =
            cx.new(|cx| InputState::new(w, cx).placeholder("输入创作者昵称或抖音号，按回车搜索"));
        let bili_input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("粘贴 B 站视频链接、b23.tv 短链、BV 号或 av 号，按回车解析")
        });

        for (field, kind) in [
            (&douyin_input, 0u8),
            (&search_input, 1u8),
            (&bili_input, 2u8),
        ] {
            cx.subscribe_in(field, w, move |s, _, e: &InputEvent, _, cx| {
                if !s.busy && matches!(e, InputEvent::PressEnter { .. }) {
                    match kind {
                        0 => s.dl_parse_douyin(cx),
                        1 => s.dl_search_users(cx),
                        _ => s.dl_parse_bili(cx),
                    }
                }
            })
            .detach();
        }

        Self {
            platform: Platform::Douyin,
            douyin_sub: api::DouyinSubTab::Parse,
            auth_open: false,
            cookie_input,
            douyin_input,
            search_input,
            bili_input,
            parse_selected: HashMap::new(),
            parse_quality: HashMap::new(),
            user_scroll: Default::default(),
            parse_limit: 18,
            bili_limit: 24,
            task_limit: 12,
            videos: vec![],
            creator: None,
            pending_cursor: None,
            user_selected: HashMap::new(),
            user_quality: HashMap::new(),
            bili_selected: HashMap::new(),
            bili_quality: 80,
            last_parse_sig: String::new(),
            last_bili_sig: String::new(),
        }
    }

    pub(super) fn clear_cookie_field(&mut self, w: &mut Window, cx: &mut Ctx) {
        self.cookie_input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("粘贴从浏览器获取的抖音 Cookie（须含 sessionid 等会话字段）")
                .masked(true)
        });
    }
}

impl Desktop {
    pub(crate) fn dl_has_active_tasks(&self) -> bool {
        self.desk.dl.tasks.iter().any(|t| {
            matches!(
                t.status,
                TaskStatus::Pending | TaskStatus::Downloading | TaskStatus::Merging
            )
        })
    }

    pub(super) fn dl_dispatch(&mut self, op: DlOp, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        if matches!(
            op,
            DlOp::LoadDouyinUserPosts { append: false, .. }
                | DlOp::SearchDouyinUsers { .. }
                | DlOp::ClearDouyinUserSelection
        ) {
            self.desk.dl_panel.creator = None;
        }
        self.request(Op::Downloader(Box::new(op)), Some(Page::Downloader), cx);
    }

    pub(crate) fn received_downloader(&mut self, _w: &mut Window, cx: &mut Ctx) {
        let dl = &mut self.desk.dl;
        let p = &mut self.desk.dl_panel;

        if let Some(res) = &dl.douyin_result {
            let sig = format!(
                "{}:{}",
                res.title,
                res.items
                    .iter()
                    .map(|i| i.aweme_id.as_str())
                    .collect::<Vec<_>>()
                    .join(",")
            );
            if sig != p.last_parse_sig {
                p.last_parse_sig = sig;
                p.parse_limit = 18;
                p.parse_selected.clear();
                p.parse_quality.clear();
                for it in &res.items {
                    p.parse_selected.insert(it.aweme_id.clone(), true);
                    p.parse_quality
                        .insert(it.aweme_id.clone(), it.selected_quality_url.clone());
                }
            }
        } else {
            p.last_parse_sig.clear();
            p.parse_selected.clear();
            p.parse_quality.clear();
        }

        let creator = dl.selected_user.as_ref().map(|u| u.sec_uid.clone());
        if creator.is_none() || creator != p.creator {
            p.user_selected.clear();
            p.user_quality.clear();
            p.videos.clear();
            p.user_scroll = Default::default();
            p.pending_cursor = None;
            p.creator = creator;
        }
        if !dl.user_has_more
            || p.pending_cursor
                .is_some_and(|cursor| cursor != dl.user_cursor)
        {
            p.pending_cursor = None;
        }
        for it in std::mem::take(&mut dl.user_videos) {
            if !p.user_selected.contains_key(&it.aweme_id) {
                p.user_selected.insert(it.aweme_id.clone(), true);
                p.user_quality
                    .insert(it.aweme_id.clone(), it.selected_quality_url.clone());
                p.videos.push(it);
            }
        }
        if let Some(info) = &dl.bili_info {
            let sig = format!("{}:{}", info.bvid, info.pages.len());
            if sig != p.last_bili_sig {
                p.last_bili_sig = sig;
                p.bili_limit = 24;
                p.bili_selected.clear();
                for pg in &info.pages {
                    p.bili_selected.insert(pg.cid, true);
                }
            }
        } else {
            p.last_bili_sig.clear();
            p.bili_selected.clear();
        }

        p.task_limit = p.task_limit.min(dl.tasks.len().max(12));
        if !dl.notice.is_empty() {
            self.notice = dl.notice.clone();
        }
        cx.notify();
    }

    pub(crate) fn downloader_event(&mut self, ev: DlEvent, cx: &mut Ctx) {
        match ev {
            DlEvent::TaskUpdate(task) => {
                if let Some(existing) = self
                    .desk
                    .dl
                    .tasks
                    .iter_mut()
                    .find(|t| t.task_id == task.task_id)
                {
                    *existing = task;
                } else {
                    self.desk.dl.tasks.insert(0, task);
                }
            }
            DlEvent::AuthUpdated(auth) => {
                self.desk.dl.auth = auth;
            }
            DlEvent::Notice { text, warning } => {
                self.notice = text;
                self.warning = warning;
            }
        }
        cx.notify();
    }

    pub(super) fn downloader_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.dl_panel;
        let dl = &self.desk.dl;

        let header = row()
            .flex_wrap()
            .flex_none()
            .px_5()
            .py_3()
            .border_b_1()
            .border_color(gpui::rgb(kit::tokens().border))
            .bg(gpui::rgb(kit::tokens().sidebar))
            .gap_3()
            .child(
                row()
                    .child(kit::glyph("video-downloader", kit::tokens().accent, 22.))
                    .child(title("视频下载器")),
            )
            .child(small(
                cx,
                "dl-plat-douyin",
                "抖音",
                p.platform == Platform::Douyin,
                |s, _, cx| {
                    s.desk.dl_panel.platform = Platform::Douyin;
                    cx.notify();
                },
            ))
            .child(small(
                cx,
                "dl-plat-bili",
                "哔哩哔哩",
                p.platform == Platform::Bilibili,
                |s, _, cx| {
                    s.desk.dl_panel.platform = Platform::Bilibili;
                    cx.notify();
                },
            ))
            .child(div().flex_1())
            .child(kit::tool(
                cx,
                "dl-open-dir",
                "folder",
                "打开下载目录",
                dl.download_dir.clone(),
                kit::ActionStyle::Normal,
                |s, _, cx| {
                    s.dl_dispatch(DlOp::OpenDownloadDir, cx);
                },
            ));

        let body = match p.platform {
            Platform::Douyin => self.douyin_tab_view(cx).into_any_element(),
            Platform::Bilibili => self.bili_tab_view(cx).into_any_element(),
        };

        let mut root = col().flex_1().min_h_0().child(header).child(
            col()
                .id("dl-main-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scrollbar()
                .p_5()
                .gap_4()
                .child(body),
        );
        if !dl.tasks.is_empty() {
            root = root.child(self.dl_progress_panel(cx));
        }
        root
    }
}

use gpui::component::scroll::ScrollableElement as _;
