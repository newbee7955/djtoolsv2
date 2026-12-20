//! Capture preview, import queue, native integration and per-profile preferences.
use super::*;
use dj_studio::capture::{Op as Action, Prefs};
use std::collections::{HashSet, VecDeque};
mod clipboard;
mod floating;

pub(crate) struct Panel {
    cards: VecDeque<Action>,
    floating: bool,
    incoming_files: bool,
    category: Entity<InputState>,
    private: bool,
    batch: (String, bool),
    classify: Option<String>,
    clip: Entity<InputState>,
    shot_key: Entity<InputState>,
    limit: Entity<InputState>,
    selected: HashSet<usize>,
    pub(crate) pending: VecDeque<usize>,
    token: u64,
    archive: Option<bool>,
    shot: Option<u32>,
    history_filter: usize,
    history: continuation::Batch,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            cards: Default::default(),
            floating: false,
            incoming_files: false,
            category: cx.new(|cx| InputState::new(w, cx).placeholder("空间/分类（可选）")),
            private: false,
            batch: Default::default(),
            classify: None,
            clip: cx.new(|cx| InputState::new(w, cx).placeholder("例如 Ctrl+Shift+K")),
            shot_key: cx.new(|cx| InputState::new(w, cx).placeholder("例如 Ctrl+Shift+X")),
            limit: cx.new(|cx| InputState::new(w, cx).placeholder("MiB")),
            selected: HashSet::new(),
            pending: VecDeque::new(),
            token: 0,
            archive: None,
            shot: None,
            history_filter: 0,
            history: Default::default(),
        }
    }
}
impl Desktop {
    pub(crate) fn start_scan(&mut self, paths: Vec<String>, cx: &mut Ctx) {
        self.capture_request(Action::Scan(paths), cx)
    }
    fn capture_request(&mut self, action: Action, cx: &mut Ctx) {
        self.request(Op::Capture(Box::new(action)), Some(Page::Capture), cx)
    }
    pub(crate) fn incoming_capture(&mut self, kind: u8, _: &mut Window, cx: &mut Ctx) {
        // Snapshot the clipboard at hotkey time. A busy controller must not
        // cause a later clipboard change to replace a queued decision.
        match kind {
            1 => {
                self.pull_clip(false, cx);
            }
            2 => self.snip(cx),
            _ => self.queue_received_files(Action::Queue, cx),
        }
    }
    fn queue_received_files(&mut self, action: Action, cx: &mut Ctx) {
        let mut action = Some(action);
        cx.spawn(async move |view, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(180))
                .await;
            if view
                .update(cx, |s, cx| {
                    let p = &mut s.desk.capture_panel;
                    if s.busy
                        || s.desk.next.is_some()
                        || !p.pending.is_empty()
                        || matches!(&action, Some(Action::Scan(_)))
                            && p.cards.iter().any(|c| matches!(c, Action::Process { .. }))
                    {
                        return false;
                    }
                    p.incoming_files = true;
                    if let Some(op) = action.take() {
                        s.request(Op::Capture(Box::new(op)), None, cx);
                    }
                    true
                })
                .unwrap_or(true)
            {
                break;
            }
        })
        .detach()
    }
    pub(crate) fn received_capture(&mut self, w: &mut Window, cx: &mut Ctx) {
        let d = &mut self.desk;
        if d.capture.switched {
            d.lib = Default::default();
            d.chat_id = None;
            d.editing = None;
            d.query.clear();
            d.records = Default::default();
            d.records_panel = super::records::Panel::new(w, cx);
            d.sources = Default::default();
            d.sources_panel = super::sources::Panel::new(w, cx);
            d.agents = Default::default();
            d.agents_panel = super::agents::Panel::new(w, cx);
            d.capture_panel = Panel::new(w, cx);
            d.filters_panel = super::filters::Panel::new(w, cx);
            for id in ["chat-name", "ask", "query", "title", "category", "tags"] {
                if let Some(f) = d.fields.get(id) {
                    f.update(cx, |f, cx| f.set_value(String::new(), w, cx));
                }
            }
            d.body.update(cx, |v, cx| v.set_value(String::new(), w, cx));
        }
        let v = &d.capture;
        let p = &mut d.capture_panel;
        if !v.prefs.ai {
            d.options.model_first = false;
            d.options.semantic = false;
            d.external = false;
        }
        d.count = v.vectors;
        self.notice = v.notice.clone();
        for (entry, value) in [
            (&p.clip, v.prefs.clipboard.clone()),
            (&p.shot_key, v.prefs.screenshot.clone()),
            (&p.limit, v.prefs.limit_mb.to_string()),
        ] {
            entry.update(cx, |f, cx| f.set_value(value, w, cx));
        }
        if p.token != v.token {
            p.cards.retain(|a| !matches!(a, Action::Process { .. }));
            p.token = v.token;
            p.private = false;
            p.category
                .update(cx, |f, cx| f.set_value(String::new(), w, cx));
            p.archive = None;
            p.pending.clear();
            p.history.reset();
            p.selected = v
                .files
                .iter()
                .enumerate()
                .filter(|(_, f)| !f.blocked && !f.duplicate)
                .map(|(i, _)| i)
                .collect();
        }
        p.selected
            .retain(|i| v.files.get(*i).is_some_and(|f| !f.blocked));
        if std::mem::take(&mut p.incoming_files) {
            let token = p.token;
            let files: Vec<_> = v
                .files
                .iter()
                .enumerate()
                .filter_map(|(index, f)| {
                    (!f.blocked && !f.duplicate).then_some(Action::Process {
                        token,
                        index,
                        archive: None,
                        vision: None,
                    })
                })
                .collect();
            p.cards.extend(files);
            self.show_cards(cx);
            return;
        }
        if !p.pending.is_empty() {
            let token = p.token;
            cx.spawn(async move |view, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(125))
                    .await;
                let _ = view.update(cx, |s, cx| {
                    if s.desk.capture.token != token {
                        return;
                    }
                    if s.busy || s.desk.page != Page::Capture {
                        s.desk.capture_panel.pending.clear();
                        return;
                    }
                    s.next_capture(cx)
                });
            })
            .detach()
        }
    }
    fn next_capture(&mut self, cx: &mut Ctx) {
        if let Some(index) = self.desk.capture_panel.pending.pop_front() {
            let action = Action::ProcessTo {
                token: self.desk.capture.token,
                index,
                archive: self.desk.capture_panel.archive,
                category: self.desk.capture_panel.batch.0.clone(),
                private: self.desk.capture_panel.batch.1,
            };
            let meta = dj_studio::capture::Metadata {
                classify: self.desk.capture_panel.classify.clone(),
                ..Default::default()
            };
            self.capture_request(Action::Confirm(Box::new(action), meta), cx)
        }
    }
    fn scan_card(&self, cx: &mut Ctx) -> Div {
        let v = &self.desk.capture;
        let p = &self.desk.capture_panel;
        let mut head = row()
            .flex_wrap()
            .child(title("核对文件"))
            .child(hint(format!(
                "已选 {} / {}   ·   跳过 {} 项",
                p.selected.len(),
                v.files.len(),
                v.skipped
            )))
            .child(div().flex_1());
        for (i, text) in ["只选新增", "全选", "全不选"].into_iter().enumerate() {
            head = head.child(small(cx, format!("cs{i}"), text, false, move |s, _, cx| {
                s.desk.capture_panel.selected = s
                    .desk
                    .capture
                    .files
                    .iter()
                    .enumerate()
                    .filter(|(_, f)| {
                        !f.blocked
                            && match i {
                                0 => !f.duplicate,
                                1 => true,
                                _ => false,
                            }
                    })
                    .map(|(j, _)| j)
                    .collect();
                cx.notify()
            }));
        }
        head = head.child(small(cx, "drop-scan", "清空", false, |s, _, cx| {
            s.capture_request(Action::DropScan, cx)
        }));
        if p.pending.is_empty() {
            head = head.child(btn(
                cx,
                "process",
                format!("收录所选  {}", p.selected.len()),
                true,
                |s, _, cx| {
                    let p = &mut s.desk.capture_panel;
                    let mut order: Vec<_> = p.selected.iter().copied().collect();
                    order.sort_unstable();
                    p.classify = None;
                    p.batch = (p.category.read(cx).value().to_string(), p.private);
                    p.pending = order.into();
                    s.next_capture(cx)
                },
            ));
            if v.prefs.ai
                && !p.private
                && !self.desk.options.private_first
                && !p.selected.is_empty()
            {
                head=head.child(small(cx,"classify-batch","收录并 AI 归类",false,|s,_,cx|{
                    let Some(m)=s.desk.ai.chat("classify") else{return s.alert("请先在应用设置中配置归类模型",cx)};
                    let key=dj_studio::selection(m);
                    let p=&s.desk.capture_panel;
                    let mut order:Vec<_>=p.selected.iter().copied().collect();
                    order.sort_unstable();
                    let token=p.token;
                    let prompt=format!("允许向 {} 的 {} 发送本批 {} 个文件中的普通新增或更新资料（标题、正文最多 8000 字、普通空间、分类、模板和标签）？自动采纳归类和摘要，失败保留原文待审。",m.base_url,m.model,order.len());
                    s.confirm(prompt,cx,move|s,_,cx|{
                        let p=&mut s.desk.capture_panel;
                        if p.token!=token {return s.alert("请重新确认预览",cx)}
                        p.batch=(String::new(),false);
                        p.classify=Some(key);
                        p.pending=order.into();
                        s.next_capture(cx)
                    });
                }));
            }
        } else {
            head = head.child(
                kit::control(
                    "cancel-scan",
                    format!("停止后续  {}", p.pending.len()),
                    kit::Kind::Button,
                )
                .on_click(cx.listener(|s, _, _, cx| {
                    s.desk.capture_panel.pending.clear();
                    cx.notify()
                })),
            );
        }
        let copying = p.archive.unwrap_or(v.prefs.archive);
        let mut ui = card().flex_none().child(head).child(
            row()
                .flex_wrap()
                .child(hint("本次收录"))
                .child(small(
                    cx,
                    "batch-reference",
                    "引用原文件",
                    !copying,
                    |s, _, cx| {
                        s.desk.capture_panel.archive = Some(false);
                        cx.notify()
                    },
                ))
                .child(small(
                    cx,
                    "batch-copy",
                    "归档副本",
                    copying,
                    |s, _, cx| {
                        s.desk.capture_panel.archive = Some(true);
                        cx.notify()
                    },
                ))
                .child(hint(format!(
                    "超过 {} MiB 的文件只保留引用",
                    v.prefs.limit_mb
                ))),
        );

        if p.pending.is_empty() {
            ui = ui.child(
                row()
                    .child(div().flex_1().child(kit::input(&p.category)))
                    .child(small(
                        cx,
                        "batch-private",
                        if self.desk.options.private_first {
                            "默认私密"
                        } else if p.private {
                            "本批私密"
                        } else {
                            "本批普通"
                        },
                        p.private || self.desk.options.private_first,
                        |s, _, cx| {
                            if !s.desk.options.private_first {
                                s.desk.capture_panel.private = !s.desk.capture_panel.private;
                                cx.notify()
                            }
                        },
                    )),
            );
        }
        for (i, f) in v.files.iter().enumerate() {
            let mut r = row().flex_none();
            if !f.blocked {
                let on = p.selected.contains(&i);
                r = r.child(small(
                    cx,
                    format!("scan{i}"),
                    if on { "已选" } else { "选择" },
                    on,
                    move |s, _, cx| {
                        let select = &mut s.desk.capture_panel.selected;
                        if !select.remove(&i) {
                            select.insert(i);
                        }
                        cx.notify()
                    },
                ))
            }
            if f.image
                && !f.blocked
                && v.prefs.ai
                && !self.desk.options.private_first
                && !p.private
                && p.category.read(cx).value().trim().is_empty()
            {
                r=r.child(small(cx,format!("vision-file-{i}"),"视觉模型收录",false,move|s,_,cx|{
                    let Some(model)=s.desk.ai.chat("vision-ingest")else{return s.alert("请先在应用设置中分配图片收录模型",cx)};
                    let msg=format!("将向 {} 的 {} 发送这一张图片的缩略图，并收录识别结果。请确认画面中没有密钥、隐私或受限内容。",model.base_url,model.model);
                    let op=Action::Process{token:s.desk.capture.token,index:i,archive:s.desk.capture_panel.archive,vision:Some(dj_studio::selection(model))};
                    s.confirm(msg,cx,move|s,_,cx|s.capture_request(op,cx));
                }))
            }
            ui = ui.child(
                r.child(div().flex_1().min_w_0().child(label(f.name.clone())))
                    .child(hint(format!(
                        "{} KiB   ·   {}",
                        f.size.div_ceil(1024),
                        f.status
                    ))),
            )
        }
        ui
    }

    pub(crate) fn capture_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.capture;
        let p = &self.desk.capture_panel;
        let mut root=stack().id(format!("capture-view-{}",p.history.epoch)).overflow_y_scrollbar().p_5().gap_3()
        .child(row().flex_wrap().flex_none().child(title("收录中心")).child(div().flex_1())
            .child(btn(cx,"review-list",format!("待审核  {}",v.reviews),false,|s,w,cx|{s.set("query","",w,cx);s.list_notes(Filter::Review,0,cx)}))
            .child(btn(cx,"capture-settings","收录设置",false,|s,w,cx|s.navigate(Page::KnowledgeSettings,w,cx))))
        .child(card().flex_none()
            .child(row().flex_wrap()
                .child(btn(cx,"import-file","选择文件",true,|s,_,cx|s.pick(Pick::Open,cx,|s,path,_,cx|s.start_scan(vec![path],cx))))
                .child(btn(cx,"import-dir","选择目录",false,|s,_,cx|s.pick(Pick::Directory,cx,|s,path,_,cx|s.start_scan(vec![path],cx))))
                .child(btn(cx,"paste-kb","剪贴板",false,|s,_,cx|{s.pull_clip(false,cx);}))
                .child(btn(cx,"shot-kb",if p.shot.is_some(){"取消截图"}else{"截图识别"},false,|s,_,cx|{
                    if s.desk.capture_panel.shot.take().is_some(){s.notice.clear();cx.notify()}else{s.snip(cx)}
                }))
                .child(btn(cx,"manual-kb","手动录入",false,|s,w,cx|s.compose(false,w,cx)))
                .child(btn(cx,"queued-files","检查右键队列",false,|s,_,cx|s.capture_request(Action::Queue,cx))))
            .child(hint("可收录文本、Office 文档、PDF 或图片。文件会先预览，剪贴板和右键收录会弹出确认卡，保存后进入待审核。")));
        if !v.files.is_empty() {
            root = root.child(self.scan_card(cx))
        }
        let mut history = card().flex_none().child(
            row().flex_wrap()
                .child(title("最近收录"))
                .child(hint("24 小时内可撤销未改动的待审资料 · 会话与连接器仅显示可用发布版"))
                .child(div().flex_1())
                .child(small(
                    cx,
                    "clear-history",
                    "清空历史",
                    false,
                    |s, _, cx| {
                        s.confirm(
                            "只清空文件、剪贴板和截图记录，保留资料以及会话与连接器中的发布版。清空后无法从此处撤销，继续？",
                            cx,
                            |s, _, cx| s.capture_request(Action::ClearHistory, cx),
                        )
                    },
                )),
        );
        let mut filters = row().flex_wrap();
        for (i, name) in [
            "全部",
            "文件",
            "剪贴板",
            "重复",
            "失败",
            "截图",
            "AI 会话",
            "连接器",
        ]
        .into_iter()
        .enumerate()
        {
            filters = filters.child(small(
                cx,
                format!("history-filter-{i}"),
                name,
                p.history_filter == i,
                move |s, _, cx| {
                    s.desk.capture_panel.history_filter = i;
                    s.desk.capture_panel.history.reset();
                    cx.notify()
                },
            ));
        }
        history = history.child(filters);
        let jobs: Vec<_> = v
            .jobs
            .iter()
            .filter(|j| match p.history_filter {
                1 => j.path,
                2 => j.source == "剪贴板",
                5 => j.source == "截图",
                6 => j.source == "AI 会话",
                7 => j.source == "连接器",
                3 => j.state.contains("重复"),
                4 => j.state.starts_with("失败"),
                _ => true,
            })
            .collect();
        if jobs.is_empty() && !v.jobs.is_empty() {
            history = history.child(hint("没有符合条件的记录"))
        }
        let loaded = p.history.loaded(15, jobs.len());
        for job in jobs.iter().take(loaded) {
            let key = job.id;
            let mut line = row()
                .flex_wrap()
                .flex_none()
                .child(hint(date(job.time)))
                .child(badge(job.source.clone()))
                .child(div().flex_1().min_w_0().child(label(job.title.clone())))
                .child(hint(job.state.clone()));
            if let Some(id) = job.entry {
                line = line
                    .child(small(
                        cx,
                        format!("doc{}-{key}", job.source),
                        "查看",
                        false,
                        move |s, _, cx| {
                            s.desk.return_to = Page::Capture;
                            s.request(Op::Knowledge(K::Open { id }), Some(Page::Article), cx)
                        },
                    ))
                    .child(small(
                        cx,
                        format!("near{}-{key}", job.source),
                        "比对与合并",
                        false,
                        move |s, _, cx| {
                            use dj_studio::records::{Mode, Op as R, Query};
                            s.request(
                                Op::Records(Box::new(R::Browse(Query {
                                    mode: Mode::Similar(id),
                                    ..Default::default()
                                }))),
                                Some(Page::Records),
                                cx,
                            )
                        },
                    ))
            }
            if job.path {
                line = line.child(small(
                    cx,
                    format!("retry{key}"),
                    "重试",
                    false,
                    move |s, _, cx| s.capture_request(Action::Retry(key), cx),
                ))
            }
            if job.undo {
                line = line.child(small(
                    cx,
                    format!("undo{key}"),
                    "撤销",
                    false,
                    move |s, _, cx| {
                        s.confirm(
                            "将新增资料移到回收站，已有资料撤销本次更新。确认撤销？",
                            cx,
                            move |s, _, cx| s.capture_request(Action::Undo(key), cx),
                        )
                    },
                ))
            }
            history = history.child(line)
        }
        if v.jobs.is_empty() {
            history = history.child(hint(
                "还没有收录记录。可从上方选择文件，或在知识库设置中开启资源管理器右键菜单。",
            ))
        }
        if !jobs.is_empty() {
            let total = jobs.len();
            let epoch = p.history.epoch;
            history = history.child(kit::more(
                cx,
                "capture-history",
                loaded,
                Some(total),
                self.busy,
                false,
                move |s, _, cx| {
                    if s.desk.page == Page::Capture
                        && s.desk
                            .capture_panel
                            .history
                            .advance(epoch, loaded, 15, total)
                    {
                        cx.notify()
                    }
                },
            ))
        }
        root.child(history)
    }
    fn update_capture_prefs(&mut self, change: impl FnOnce(&mut Prefs), cx: &mut Ctx) {
        let mut settings = self.desk.capture.prefs.clone();
        change(&mut settings);
        self.request(Op::Capture(Box::new(Action::Save(settings))), None, cx)
    }
    fn select_home(&mut self, mode: usize, cx: &mut Ctx) {
        if mode == 3 {
            self.confirm(
                "回到此配置的默认库？当前库仍会保留在原位置。",
                cx,
                |s, _, cx| {
                    s.request(
                        Op::Capture(Box::new(Action::Switch {
                            directory: None,
                            existing: false,
                            migrate: false,
                        })),
                        None,
                        cx,
                    )
                },
            );
            return;
        }
        self.pick(Pick::Directory, cx, move |s, path, _, cx| {
            let op = match mode {
                4 => Action::Snapshot(path.clone()),
                _ => Action::Switch {
                    directory: Some(path.clone()),
                    existing: mode == 2,
                    migrate: mode == 1,
                },
            };
            let title = [
                "在空目录中创建并切换到新库",
                "复制当前库到空目录并切换",
                "切换到已有的豆角 2.0 库",
                "",
                "将已发布的非私密资料导出为明文 Markdown",
            ][mode];
            let warning = if mode != 4
                && path.split(['/', '\\']).any(|part| {
                    [
                        "onedrive",
                        "icloud",
                        "dropbox",
                        "google drive",
                        "百度网盘",
                        "baidunetdisk",
                        "坚果云",
                        "我的坚果云",
                        "nutstore",
                        "syncthing",
                        "owncloud",
                        "nextcloud",
                        "mega",
                        "box sync",
                    ]
                    .iter()
                    .any(|s| part.to_lowercase().starts_with(s))
                }) {
                "\n检测到云同步目录。并发写入可能损坏数据库或泄露私密资料，建议改用本地目录。"
            } else {
                ""
            };
            s.confirm(
                format!("{title}？\n\n{path}\n原库会保留。{warning}"),
                cx,
                move |s, _, cx| s.request(Op::Capture(Box::new(op)), None, cx),
            )
        })
    }

    pub(super) fn capture_settings(&self, cx: &mut Ctx) -> impl IntoElement {
        let v = &self.desk.capture;
        let p = &self.desk.capture_panel;
        let active = v.installed;
        let mut controls = row().flex_wrap();
        for (i, t) in [
            "新建空库",
            "复制并切换",
            "打开已有库",
            "回到默认库",
            "导出 Markdown",
        ]
        .into_iter()
        .enumerate()
        {
            if i == 3 && !v.custom {
                continue;
            }
            controls = controls.child(small(
                cx,
                format!("kb-switch{i}"),
                t,
                false,
                move |s, _, cx| s.select_home(i, cx),
            ))
        }
        col().flex_none().gap_3().child(card().flex_none()
            .child(row().flex_wrap().child(title("收录与快捷键")).child(div().flex_1()).child(btn(cx,"kb-shell",if active{"关闭右键收录"}else{"开启右键收录"},!active,move|s,_,cx|{
                s.update_capture_prefs(|p|p.enabled = !active,cx)
            })))
            .child(hint(if active{"已为当前用户启用文件和目录菜单「收录到豆角知识库（2.0）」。移动程序前请先关闭。"}else{"只更改当前用户的豆角 2.0 菜单。开启后在资源管理器右键文件或目录，可在「显示更多选项」中找到。"}))
            .child(row().flex_wrap()
                .child(label("剪贴板")).child(div().flex_1().child(kit::input(&p.clip)))
                .child(label("截图")).child(div().flex_1().child(kit::input(&p.shot_key))))
            .child(row().flex_wrap()
                .child(small(cx,"kb-archive",if v.prefs.archive{"归档副本"}else{"保留原路径"},v.prefs.archive,|s,_,cx|s.update_capture_prefs(|p|p.archive = !p.archive,cx)))
                .child(label("副本上限 MiB")).child(div().w(px(92.)).child(kit::input(&p.limit)))
                .child(hint([("剪贴板",&v.prefs.clipboard),("截图",&v.prefs.screenshot)].iter().enumerate().map(|(i,(label,k))|format!("{label} · {}",if k.trim().is_empty(){"未设置"}else if v.registered[i]{"已注册"}else{"未注册，请更改并保存"})).collect::<Vec<_>>().join("    ")))
                .child(div().flex_1())
                .child(btn(cx,"kb-hotkeys","保存收录设置",true,|s,_,cx|{
                    let p=&s.desk.capture_panel;
                    let Ok(limit)=p.limit.read(cx).value().trim().parse::<u32>()else{return s.alert("请输入 1 到 1024 的整数",cx)};
                    let clip=p.clip.read(cx).value().trim().to_string();
                    let shot=p.shot_key.read(cx).value().trim().to_string();
                    s.update_capture_prefs(|p|{p.limit_mb=limit;p.clipboard=clip;p.screenshot=shot},cx)
                }))))
        .child(card().flex_none()
            .child(row().flex_wrap().child(title("当前知识库")).child(div().flex_1())
                .child(btn(cx,"kb-taxonomy","分类与模板",false,|s,w,cx|s.open_taxonomy(w,cx)))
                .child(btn(cx,"kb-open","打开目录",false,|s,_,cx|s.request(Op::Capture(Box::new(Action::OpenHome)),None,cx))))
            .child(label(v.home.clone())).child(controls)
            .child(hint(format!("共 {} 篇   ·   已发布 {}   ·   待审核 {}   ·   全文索引 {} 篇 · {} 块   ·   向量内存估算 {:.1} MiB",v.total,v.published,v.reviews,v.indexed,v.chunks,v.vector_bytes as f64/1048576.0)))
            .when(v.index_warning(),|r|r.child(label("接近 5 万块或 200 MiB 向量规模，搜索可能变慢。建议分库。")))
            .child(row().flex_wrap()
                .child(small(cx,"kb-ai",if v.prefs.ai{"知识库 AI 已启用"}else{"知识库 AI 已停用"},v.prefs.ai,|s,_,cx|s.update_capture_prefs(|p|p.ai = !p.ai,cx)))
                .child(small(cx,"kb-index",if v.prefs.paused{"仅恢复全文"}else{"暂停全文索引"},false,|s,_,cx|s.update_capture_prefs(|p|p.paused = !p.paused,cx)))
                .child(small(cx,"kb-reindex","仅重建全文",false,|s,_,cx|s.request(Op::Capture(Box::new(Action::Reindex)),None,cx)))))
    }
}

use gpui::component::scroll::ScrollableElement as _;
