use super::{layout::*, *};
use dj_studio::storage::{Credentials, Item, Op as O, Profile, View as StorageView};
use gpui::component::scroll::ScrollableElement as _;
use kit::{tool, toolbar, ActionStyle as Style};
use std::collections::HashSet;
mod browser;

const PRESETS: [(&str, &str, &str, bool, bool); 6] = [
    ("AWS S3", "s3.amazonaws.com", "us-east-1", false, true),
    ("MinIO", "localhost:9000", "us-east-1", true, false),
    (
        "阿里云 OSS",
        "oss-cn-hangzhou.aliyuncs.com",
        "cn-hangzhou",
        false,
        true,
    ),
    (
        "腾讯云 COS",
        "cos.ap-guangzhou.myqcloud.com",
        "ap-guangzhou",
        false,
        true,
    ),
    (
        "Cloudflare R2",
        "<ACCOUNT_ID>.r2.cloudflarestorage.com",
        "auto",
        false,
        true,
    ),
    ("自定义", "", "us-east-1", true, true),
];
const FIELDS: [(&str, &str); 10] = [
    ("连接名称", "例如 团队素材"),
    ("服务端点", "域名或内网地址与端口，不含桶名"),
    ("区域", "us-east-1"),
    ("限定桶", "可选 · 无列桶权限时请填写"),
    ("CDN", "可选 · 例如 https://cdn.example.com"),
    ("Access Key", "输入访问密钥 ID"),
    ("Secret Key", "输入访问密钥（隐藏显示）"),
    ("名称", "新文件夹或重命名后的名称"),
    ("有效秒数", "默认 3600，最多 604800"),
    ("筛选桶", "输入存储桶名称"),
];
pub(crate) struct Panel {
    fields: Vec<Entity<InputState>>,
    editing: Option<Profile>,
    revision: u64,
    selected: HashSet<String>,
    details: Option<String>,
    location: (u64, String, String),
    uploads: Vec<String>,
    compact: bool,
    narrow: bool,
    show_tree: bool,
    collapsed: bool,
    list_min: f32,
    naming: Option<String>, // Empty key creates a directory.
    grid: bool,
    sort: u8,
    desc: bool,
    epoch: u64,
    directory_generation: u64,
    bucket_limit: usize,
    order: Vec<usize>,
    columns: usize,
    scroll: UniformListScrollHandle,
    next: Option<usize>,
    auto_thumbs: bool,
    fetching: Vec<String>,
    skipped: HashSet<String>,
    show_jobs: bool,
    polling: bool,
    zoom: u32,
    images: kit::ImageLru<String>,
    image: Option<Arc<Image>>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let fields: Vec<_> = FIELDS
            .iter()
            .enumerate()
            .map(|(idx, (_, hint))| {
                cx.new(|cx| {
                    InputState::new(w, cx)
                        .placeholder(*hint)
                        .masked(matches!(idx, 5 | 6))
                })
            })
            .collect();
        cx.subscribe(&fields[7], |s, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                s.submit_storage_name(cx);
            }
        })
        .detach();
        cx.subscribe_in(&fields[9], w, |s, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                s.desk.storage_panel.bucket_limit = 24;
                cx.notify()
            }
        })
        .detach();
        Self {
            fields,
            editing: None,
            revision: 0,
            selected: HashSet::new(),
            details: None,
            location: Default::default(),
            uploads: vec![],
            compact: false,
            narrow: false,
            collapsed: false,
            show_tree: false,
            list_min: 180.,
            naming: None,
            grid: false,
            sort: 0,
            desc: false,
            epoch: 0,
            directory_generation: 0,
            bucket_limit: 24,
            order: vec![],
            columns: 1,
            scroll: Default::default(),
            next: None,
            auto_thumbs: false,
            fetching: vec![],
            skipped: Default::default(),
            show_jobs: false,
            polling: false,
            zoom: 100,
            images: kit::ImageLru::new(8 << 20),
            image: None,
        }
    }
    fn clear_credentials(&mut self, w: &mut Window, cx: &mut Ctx) {
        for idx in [5, 6] {
            self.fields[idx] = cx.new(|cx| {
                InputState::new(w, cx)
                    .placeholder(FIELDS[idx].1)
                    .masked(true)
            });
        }
    }
    fn edit(&mut self, p: Profile, w: &mut Window, cx: &mut Ctx) {
        self.clear_credentials(w, cx);
        for (field, val) in
            self.fields
                .iter()
                .zip([&p.name, &p.endpoint, &p.region, &p.bucket, &p.cdn])
        {
            field.update(cx, |i, cx| i.set_value(val.clone(), w, cx));
        }
        self.editing = Some(p);
        cx.notify()
    }
    fn preset(&mut self, idx: usize, w: &mut Window, cx: &mut Ctx) {
        let (provider, endpoint, region, path_style, tls) = PRESETS[idx];
        let (id, name) = if let Some(p) = &self.editing {
            (p.id, self.value(0, cx))
        } else {
            (0, String::new())
        };
        self.edit(
            Profile {
                id,
                name,
                provider: provider.into(),
                endpoint: endpoint.into(),
                region: region.into(),
                path_style,
                tls,
                ..Default::default()
            },
            w,
            cx,
        )
    }
    fn value(&self, i: usize, cx: &Ctx) -> String {
        self.fields[i].read(cx).value().to_string()
    }
    fn draft(&self, cx: &Ctx) -> (Profile, Credentials) {
        let mut p = self.editing.clone().unwrap_or_default();
        p.name = self.value(0, cx);
        p.endpoint = self.value(1, cx);
        p.region = self.value(2, cx);
        p.bucket = self.value(3, cx);
        p.cdn = self.value(4, cx);
        (
            p,
            Credentials {
                access: self.value(5, cx),
                secret: self.value(6, cx),
            },
        )
    }
    fn stage(&mut self, path: String) {
        if self.uploads.len() < 200 && !self.uploads.contains(&path) {
            self.uploads.push(path);
        }
    }
}
fn action(
    cx: &Ctx,
    id: impl Into<SharedString>,
    icon: &'static str,
    text: impl Into<SharedString>,
    style: Style,
    op: O,
) -> impl IntoElement {
    tool(cx, id, icon, text, "", style, move |s, _, cx| {
        s.storage_dispatch(op.clone(), cx)
    })
}
fn image_data(s: &str) -> Option<Arc<Image>> {
    if s.is_empty() {
        return None;
    }
    STANDARD
        .decode(s)
        .ok()
        .map(|data| Arc::new(Image::from_bytes(ImageFormat::Jpeg, data)))
}
impl Desktop {
    pub(crate) fn storage_idle(&mut self, hidden: bool, cx: &mut Ctx) {
        if hidden || !self.desk.storage_panel.grid {
            self.desk.storage_panel.images.clear(cx);
        }
    }
    pub(crate) fn received_storage(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &mut self.desk.storage;
        let p = &mut self.desk.storage_panel;
        if v.revision != p.revision {
            p.revision = v.revision;
            p.collapsed = false;
            p.bucket_limit = 24;
            p.fields[9].update(cx, |i, cx| i.set_value(String::new(), w, cx));
            p.editing = None;
            p.clear_credentials(w, cx);
            if v.profiles.is_empty() {
                p.preset(0, w, cx);
            }
        }
        let location = (v.active, v.bucket.clone(), v.prefix.clone());
        let reset = p.location != location || p.directory_generation != v.directory_generation;
        if reset {
            if p.location != location {
                p.uploads.clear();
                p.auto_thumbs = false;
            }
            p.location = location;
            p.naming = None;
            p.details = None;
            if !v.bucket.is_empty() {
                p.show_tree = false;
            }
            p.directory_generation = v.directory_generation;
            p.epoch += 1;
            p.scroll = Default::default();
            p.selected.clear();
            p.images.clear(cx);
            p.skipped.clear();
            p.fetching.clear();
            p.next = None;
            p.order.clear();
        }
        if !v.busy {
            if p.next
                .is_some_and(|offset| v.items.len() > offset || !v.more)
            {
                p.next = None;
            }
            if p.order.len() != v.items.len() {
                p.order = browser::ordered(p, v);
            }
            for (key, data) in std::mem::take(&mut v.thumbnails).into_iter().chain(
                v.items
                    .iter_mut()
                    .filter(|i| !i.thumbnail.is_empty())
                    .map(|i| (i.key.clone(), std::mem::take(&mut i.thumbnail))),
            ) {
                if !self.resting && p.auto_thumbs && p.images.get(&key).is_none() {
                    if let Some(image) = image_data(&data) {
                        p.images.insert(key, image, 112 * 112 * 4, cx);
                    }
                }
            }
            for key in std::mem::take(&mut p.fetching) {
                if !self.resting && p.images.get(&key).is_none() {
                    p.skipped.insert(key);
                }
            }
            kit::release_image(&mut p.image, cx);
            p.image = v
                .preview
                .as_mut()
                .and_then(|pv| image_data(&std::mem::take(&mut pv.image)));
            if p.image.is_none() {
                p.zoom = 100;
            }
        }
        if (v.busy || v.preview.as_ref().is_some_and(|pv| pv.playing)) && !p.polling {
            p.polling = true;
            cx.spawn_in(w, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
                let active = this.update_in(cx, |s, _, cx| {
                    let v = &s.desk.storage;
                    if !v.busy && !v.preview.as_ref().is_some_and(|pv| pv.playing) {
                        s.desk.storage_panel.polling = false;
                        return false;
                    }
                    if !s.busy {
                        s.storage_dispatch(O::Poll, cx)
                    }
                    true
                });
                if !matches!(active, Ok(true)) {
                    break;
                }
            })
            .detach()
        }
        cx.notify()
    }
    fn storage_form(&self, cx: &Ctx, edit: &Profile) -> Div {
        let p = &self.desk.storage_panel;
        let options = setting_row(
            "服务类型",
            "切换模板会重置端点和凭据",
            select(
                cx,
                "provider",
                edit.provider.clone(),
                PRESETS.iter().map(|v| v.0),
                PRESETS.iter().position(|v| v.0 == edit.provider),
                |s, i, w, cx| {
                    if !s.desk.storage.busy
                        && s.desk
                            .storage_panel
                            .editing
                            .as_ref()
                            .is_some_and(|p| p.provider != PRESETS[i].0)
                    {
                        s.desk.storage_panel.preset(i, w, cx)
                    }
                },
            ),
        );
        let mut form = card()
            .flex_none()
            .gap_2()
            .child(title(if edit.id == 0 {
                "新建连接"
            } else {
                "编辑连接"
            }))
            .child(options);
        for (idx, (name, _)) in FIELDS.iter().take(7).enumerate() {
            form = form.child(
                row()
                    .gap_2()
                    .child(label(*name).w(px(106.)).flex_none())
                    .child(div().flex_1().min_w_0().child(kit::input(&p.fields[idx]))),
            );
        }
        if edit.id != 0 {
            form = form.child(hint("不会显示已保存的凭据。保留原凭据时，两项密钥均留空。"));
        }
        form.child(card_divider())
            .child(setting_row(
                "使用 HTTPS",
                if edit.tls {
                    "公网连接需要 HTTPS"
                } else {
                    "明文 HTTP 仅限本机或内网"
                },
                switch(
                    cx,
                    "storage-tls",
                    edit.tls,
                    self.desk.storage.busy,
                    |s, on, _, cx| {
                        if let Some(e) = &mut s.desk.storage_panel.editing {
                            e.tls = on;
                        }
                        cx.notify()
                    },
                ),
            ))
            .child(setting_row(
                "路径样式",
                "关闭时使用虚拟主机样式，IP 地址自动使用路径样式",
                switch(
                    cx,
                    "storage-path",
                    edit.path_style,
                    self.desk.storage.busy,
                    |s, on, _, cx| {
                        if let Some(e) = &mut s.desk.storage_panel.editing {
                            e.path_style = on;
                        }
                        cx.notify()
                    },
                ),
            ))
            .child(hint(
                "仅连接可信的 S3 兼容端点。更改端点或 HTTPS 选项后需重新输入凭据。",
            ))
    }
    fn storage_form_actions(&self, cx: &Ctx, id: u64) -> Div {
        let busy = self.desk.storage.busy;
        toolbar()
            .flex_none()
            .pt_2()
            .border_t_1()
            .border_color(rgb(kit::tokens().border))
            .child(tool(
                cx,
                "test",
                "wifi",
                "测试连接",
                "不会保存草稿",
                Style::enabled(!busy),
                |s, _, cx| {
                    let (p, c) = s.desk.storage_panel.draft(cx);
                    s.storage_dispatch(O::Test(p, c), cx)
                },
            ))
            .child(tool(
                cx,
                "save",
                "check",
                "加密保存",
                "仅当前 Windows 用户可解密",
                if busy {
                    Style::Disabled
                } else {
                    Style::Primary
                },
                |s, _, cx| {
                    let (p, c) = s.desk.storage_panel.draft(cx);
                    s.storage_dispatch(O::Save(p, c), cx)
                },
            ))
            .when(!self.desk.storage.profiles.is_empty(), |d| {
                d.child(tool(
                    cx,
                    "cancel-edit",
                    "close",
                    "取消",
                    "放弃草稿",
                    Style::enabled(!busy),
                    |s, w, cx| {
                        let p = &mut s.desk.storage_panel;
                        p.editing = None;
                        p.clear_credentials(w, cx);
                        cx.notify()
                    },
                ))
            })
            .when(id != 0, |d| {
                d.child(tool(
                    cx,
                    "remove",
                    "trash",
                    "移除连接",
                    "只删除本机配置",
                    if busy { Style::Disabled } else { Style::Danger },
                    move |s, _, cx| {
                        s.confirm_danger(
                            "移除连接",
                            "移除此连接和本机保存的凭据？云端对象不受影响。",
                            "移除",
                            cx,
                            move |s, _, cx| s.storage_dispatch(O::Remove(id), cx),
                        )
                    },
                ))
            })
    }
    pub(crate) fn storage_layout(&mut self, viewport: Size<Pixels>) {
        let p = &mut self.desk.storage_panel;
        let width = f32::from(viewport.width);
        p.compact = width < 810.;
        let workspace = width - if p.compact { 0. } else { 226. };
        p.narrow = workspace < 610.;
        p.columns = ((workspace - 48.) / 244.).floor().max(1.) as usize;
        p.list_min = (f32::from(viewport.height) * 0.37).clamp(148., 360.);
    }

    fn storage_tree(&self, cx: &Ctx) -> Div {
        let (v, p) = (&self.desk.storage, &self.desk.storage_panel);
        let t = kit::tokens();
        let mut tree = col()
            .gap_1()
            .flex_1()
            .id("storage-tree")
            .overflow_y_scrollbar();
        for a in &v.profiles {
            let active = v.active == a.id;
            let id = a.id;
            let target = a.clone();
            let profile = kit::control(
                format!("storage-profile-{id}"),
                a.name.clone(),
                kit::Kind::Navigation(active),
            )
            .flex_row_reverse()
            .px_1()
            .child(kit::glyph(
                if active && !p.collapsed {
                    "chevron-down"
                } else {
                    "chevron-right"
                },
                if active { t.on_selected } else { t.muted },
                14.,
            ))
            .child(div().flex_1())
            .flex_1()
            .min_w_0()
            .on_click(cx.listener(move |s, _, _, cx| {
                if s.busy || s.desk.storage.busy {
                    return;
                }
                if s.desk.storage.active != id {
                    s.desk.storage_panel.collapsed = false;
                    s.storage_dispatch(O::Select(id), cx);
                } else {
                    let p = &mut s.desk.storage_panel;
                    p.collapsed = !p.collapsed;
                    cx.notify()
                }
            }));
            let mut item = row().flex_none().gap_1().child(profile);
            item = item.child(tool(
                cx,
                format!("edit-profile-{id}"),
                "edit",
                "",
                "编辑连接与凭据",
                if v.busy {
                    Style::Disabled
                } else {
                    Style::Ghost
                },
                move |s, w, cx| s.desk.storage_panel.edit(target.clone(), w, cx),
            ));
            tree = tree.child(item);
            if !active || p.collapsed {
                continue;
            }
            let mut group = col().pl_4().gap_1().flex_none().child(tool(
                cx,
                "storage-connect",
                "wifi",
                if v.buckets.is_empty() {
                    "连接"
                } else {
                    "重新连接"
                },
                "",
                if v.busy {
                    Style::Disabled
                } else {
                    Style::Ghost
                },
                |s, _, cx| s.storage_dispatch(O::Connect, cx),
            ));
            let query = if v.buckets.len() > 24 {
                group = group.child(kit::search(&p.fields[9]));
                p.value(9, cx).to_ascii_lowercase()
            } else {
                String::new()
            };
            let mut total = 0;
            for (idx, b) in v
                .buckets
                .iter()
                .enumerate()
                .filter(|(_, b)| b.to_ascii_lowercase().contains(&query))
            {
                total += 1;
                if total > p.bucket_limit {
                    continue;
                }
                let bucket = b.clone();
                group = group.child(
                    kit::control(
                        format!("bucket-{idx}"),
                        b.clone(),
                        kit::Kind::Navigation(v.bucket == *b),
                    )
                    .w_full()
                    .on_click(cx.listener(move |s, _, _, cx| {
                        if s.busy || s.desk.storage.busy {
                            return;
                        }
                        s.desk.storage_panel.show_tree = false;
                        s.storage_dispatch(O::Browse(bucket.clone(), String::new()), cx)
                    })),
                );
            }
            if !query.is_empty() && total == 0 {
                group = group.child(hint("没有匹配的桶"));
            }
            if total > p.bucket_limit {
                let loaded = p.bucket_limit;
                let epoch = p.epoch;
                group = group.child(kit::more(
                    cx,
                    "bucket-end",
                    loaded,
                    Some(total),
                    v.busy || self.busy,
                    false,
                    move |s, _, cx| {
                        let p = &mut s.desk.storage_panel;
                        if p.epoch == epoch
                            && p.value(9, cx).to_ascii_lowercase() == query
                            && p.bucket_limit == loaded
                        {
                            p.bucket_limit += 24;
                            cx.notify()
                        }
                    },
                ));
            }
            tree = tree.child(group);
        }
        col()
            .flex_none()
            .when(!p.compact, |d| d.w(px(226.)).border_r_1())
            .when(p.compact, |d| d.w_full().flex_1())
            .bg(rgb(t.sidebar))
            .border_color(rgb(t.border))
            .gap_2()
            .p_3()
            .child(
                row()
                    .flex_none()
                    .child(section_title("对象存储"))
                    .child(div().flex_1())
                    .child(tool(
                        cx,
                        "new-profile",
                        "add",
                        "",
                        "新建连接",
                        if v.busy {
                            Style::Disabled
                        } else {
                            Style::Ghost
                        },
                        |s, w, cx| s.desk.storage_panel.preset(0, w, cx),
                    ))
                    .when(p.compact, |r| {
                        r.child(ghost_btn(cx, "hide-storage-tree", "返回", |s, _, cx| {
                            s.desk.storage_panel.show_tree = false;
                            cx.notify()
                        }))
                    }),
            )
            .child(tree)
    }

    pub(crate) fn storage_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let (v, p) = (&self.desk.storage, &self.desk.storage_panel);
        let t = kit::tokens();
        if let Some(e) = &p.editing {
            return col()
                .flex_1()
                .p_3()
                .child(
                    col()
                        .flex_1()
                        .id("storage-settings")
                        .overflow_y_scrollbar()
                        .child(
                            page_container(760.)
                                .flex_none()
                                .when(!v.message.is_empty(), |d| {
                                    d.child(kit::status(v.message.clone(), v.busy, v.error))
                                })
                                .child(self.storage_form(cx, e)),
                        ),
                )
                .child(
                    page_container(760.)
                        .flex_none()
                        .child(self.storage_form_actions(cx, e.id)),
                );
        }
        if p.compact && p.show_tree {
            return self.storage_tree(cx);
        }
        let mut head = toolbar()
            .gap_1()
            .when(p.compact, |r| {
                r.child(ghost_btn(
                    cx,
                    "tree-open",
                    "连接与存储桶",
                    |s, _, cx| {
                        s.desk.storage_panel.show_tree = true;
                        cx.notify()
                    },
                ))
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(rgb(t.muted))
                    .text_size(kit::font(-1.))
                    .child(
                        v.profiles
                            .iter()
                            .find(|a| a.id == v.active)
                            .map(|a| {
                                if v.bucket.is_empty()
                                    || v.busy
                                    || v.error
                                    || p.show_jobs
                                    || v.message.is_empty()
                                {
                                    format!("{}  ·  {}", a.name, a.provider)
                                } else {
                                    format!("{}  ·  {}    /    {}", a.name, a.provider, v.message)
                                }
                            })
                            .unwrap_or_else(|| "对象存储".into()),
                    ),
            )
            .child(tool(
                cx,
                "tasks",
                "tray",
                format!("任务 {}", v.jobs.len()),
                "当前连接的最近 200 项",
                if p.show_jobs {
                    Style::Selected
                } else {
                    Style::Ghost
                },
                |s, _, cx| {
                    s.desk.storage_panel.show_jobs = !s.desk.storage_panel.show_jobs;
                    cx.notify()
                },
            ));
        if v.busy {
            head = head.child(action(
                cx,
                "cancel",
                "stop",
                "取消任务",
                Style::Danger,
                O::Cancel,
            ));
        }
        let mut body = col()
            .gap_2()
            .flex_grow(1.)
            .flex_shrink_0()
            .min_h(px(p.list_min));
        if !v.message.is_empty() && (v.error || v.busy || v.bucket.is_empty() || p.show_jobs) {
            body = body.child(kit::status(v.message.clone(), v.busy, v.error));
        }
        if p.show_jobs || v.error || v.busy {
            if !v.jobs.is_empty() {
                let mut records = col()
                    .gap_1()
                    .id("storage-jobs")
                    .max_h(px(180.))
                    .overflow_y_scrollbar();
                for (index, job) in v.jobs.iter().rev().enumerate() {
                    records = records.child(
                        kit::table_row(SharedString::from(format!("job-{index}")), false)
                            .child(
                                label(format!("{} · {}", job.action, job.key))
                                    .truncate()
                                    .flex_1(),
                            )
                            .child(hint(format!(
                                "{} / {}  {}",
                                browser::size(job.done),
                                browser::size(job.total),
                                job.state
                            ))),
                    );
                }
                body = body.child(
                    card()
                        .flex_none()
                        .child(toolbar().child(label("任务记录")).child(action(
                            cx,
                            "clear",
                            "trash",
                            "清空记录",
                            Style::enabled(!v.busy),
                            O::Clear,
                        )))
                        .child(records),
                );
            }
        }
        if v.bucket.is_empty() {
            let connected = !v.buckets.is_empty();
            body = body.child(
                col()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_3()
                    .child(kit::glyph(
                        if connected { "folder" } else { "server" },
                        t.muted,
                        34.,
                    ))
                    .child(section_title(if connected {
                        "选择存储桶"
                    } else {
                        "连接对象存储"
                    }))
                    .child(hint(if connected {
                        "选择一个存储桶，浏览目录和对象"
                    } else {
                        "连接后可浏览存储桶，或在连接设置中指定限定桶"
                    }))
                    .when(!connected, |d| {
                        d.child(action(
                            cx,
                            "empty-connect",
                            "wifi",
                            "连接",
                            if v.busy || v.active == 0 {
                                Style::Disabled
                            } else {
                                Style::Primary
                            },
                            O::Connect,
                        ))
                    })
                    .when(connected && p.compact, |d| {
                        d.child(btn(
                            cx,
                            "choose-bucket",
                            "选择存储桶",
                            true,
                            |s, _, cx| {
                                s.desk.storage_panel.show_tree = true;
                                cx.notify()
                            },
                        ))
                    }),
            );
        } else {
            body = body.child(self.storage_browser(cx));
        }
        let workspace = col().flex_1().min_w_0().gap_2().p_3().child(head).child(
            col()
                .flex_1()
                .min_h_0()
                .on_drop(cx.listener(|s, paths: &ExternalPaths, _, cx| {
                    if s.desk.storage.bucket.is_empty()
                        || s.desk.storage_panel.editing.is_some()
                        || s.desk.storage.busy
                    {
                        s.alert("请先进入目标目录，等待当前任务完成", cx);
                        return;
                    }
                    if paths.paths().len() + s.desk.storage_panel.uploads.len() > 200 {
                        s.alert("每批最多添加 200 个文件，请分批拖入", cx);
                        return;
                    }
                    for file in paths.paths() {
                        s.desk.storage_panel.stage(file.display().to_string());
                    }
                    cx.notify()
                }))
                .id("storage-scroll")
                .overflow_y_scrollbar()
                .child(body),
        );
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .when(!p.compact, |r| r.child(self.storage_tree(cx)))
            .child(workspace)
    }
}
