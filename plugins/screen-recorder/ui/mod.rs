use super::{layout::*, *};
use dj_studio::recorder::{Op as R, Settings, Stage};
use gpui::component::scroll::ScrollableElement as _;
use kit::{tool, toolbar, ActionStyle as Style};

pub(crate) struct Panel {
    pub(super) dirty: bool,
    polling: bool,
    details: bool,
    checked: bool,
    options: Settings,
    limit: Entity<InputState>,
}
impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        Self {
            dirty: false,
            polling: false,
            details: false,
            checked: false,
            options: Settings {
                fps: 30,
                pointer: true,
                ..Default::default()
            },
            limit: cx.new(|cx| InputState::new(w, cx).placeholder("不限")),
        }
    }
}
fn choice(
    cx: &Ctx,
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    active: bool,
    set: impl Fn(&mut Settings) + 'static,
) -> impl IntoElement {
    small(cx, id, text, active, move |s, _, cx| {
        if !s.desk.recorder.stage.busy() {
            set(&mut s.desk.recorder_panel.options);
            cx.notify()
        }
    })
}

fn section(icon: &'static str, caption: &'static str) -> Div {
    let t = kit::tokens();
    row()
        .flex_none()
        .child(kit::glyph(icon, kit::readable(t.accent), 20.))
        .child(
            div()
                .text_size(kit::font(3.))
                .font_weight(FontWeight::SEMIBOLD)
                .child(caption),
        )
}
fn group(caption: &'static str) -> Div {
    col()
        .flex_none()
        .gap(kit::space(0.85))
        .child(label(caption))
}
fn divider() -> Div {
    div().flex_none().h(px(1.)).bg(rgb(kit::tokens().border))
}
fn path_text(path: &str) -> Div {
    // Break at folder boundaries without changing the path passed to the controller.
    div()
        .min_w_0()
        .text_size(kit::font(-1.))
        .child(path.replace('\\', "\\\u{200b}"))
}

fn refresh(cx: &Ctx) -> impl IntoElement {
    tool(
        cx,
        "rec-check",
        "refresh",
        "重新检测",
        "重新检查 FFmpeg、显示器和麦克风",
        Style::Normal,
        |s, _, cx| s.recorder_dispatch(R::Refresh, cx),
    )
}
impl Desktop {
    pub(crate) fn received_recorder(&mut self, w: &mut Window, cx: &mut Ctx) {
        let v = &self.desk.recorder;
        let p = &mut self.desk.recorder_panel;
        p.checked = true;
        p.dirty = v.stage.busy();
        if p.dirty && !p.polling {
            p.polling = true;
            cx.spawn_in(w, async move |this, cx| loop {
                cx.background_executor()
                    .timer(Duration::from_millis(420))
                    .await;
                if !this
                    .update_in(cx, |s, _, cx| {
                        if !s.desk.recorder.stage.busy() {
                            s.desk.recorder_panel.polling = false;
                            return false;
                        }
                        if !s.busy {
                            s.recorder_dispatch(R::Poll, cx)
                        }
                        true
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            })
            .detach();
        }
        cx.notify();
    }

    fn begin_recording(&mut self, cx: &mut Ctx) {
        let p = &self.desk.recorder_panel;
        let mut opts = p.options.clone();
        let limit = if opts.gif { 60 } else { 3600 };
        let raw = p.limit.read(cx).value().to_string();
        if !raw.trim().is_empty() {
            let Some(n) = raw
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|v| (1..=limit).contains(v))
            else {
                return self.alert(format!("请输入 1 到 {limit} 秒，或留空不限时"), cx);
            };
            opts.seconds = Some(n);
        }
        if opts.gif {
            opts.mic = false;
            opts.system = false
        }
        if !opts.mic {
            opts.device = None
        }
        self.recorder_dispatch(R::Start(opts), cx);
    }

    pub(crate) fn recorder_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.recorder_panel;
        let o = &p.options;
        let v = &self.desk.recorder;
        let busy = v.stage.busy();
        let rec = v.stage == Stage::Recording;
        let phase = match v.stage {
            Stage::Idle if !p.checked && self.busy => "正在检测设备",
            Stage::Idle => "待录制",
            Stage::Preparing => "正在准备",
            Stage::Selecting => "框选区域",
            Stage::Recording => "录制中",
            Stage::Saving => "正在保存",
            Stage::Done => "已保存",
            Stage::Cancelled => "已取消",
            Stage::Failed if v.monitors.is_empty() => "显示器不可用",
            Stage::Failed if v.engine.is_empty() => "待配置 FFmpeg",
            Stage::Failed => "录制失败",
        };

        let available = !v.engine.is_empty() && !v.monitors.is_empty();
        let source = o
            .monitor
            .and_then(|i| v.monitors.get(i))
            .map(String::as_str)
            .unwrap_or("框选区域");
        let mode = if o.gif { "GIF" } else { "MP4" };
        let audio = if o.gif {
            "无声"
        } else {
            match (o.system, o.mic) {
                (true, true) => "系统声音 + 麦克风",
                (true, false) => "系统声音",
                (false, true) => "麦克风",
                (false, false) => "无声",
            }
        };
        let mut actions = kit::group().gap(kit::space(1.));
        if busy {
            if rec {
                actions = actions.child(
                    tool(
                        cx,
                        "rec-stop",
                        "stop",
                        "停止并保存",
                        "结束录制并处理文件",
                        Style::Primary,
                        |s, _, cx| s.recorder_dispatch(R::Stop, cx),
                    )
                    .h(kit::height(4))
                    .px(kit::space(2.))
                    .text_size(kit::font(1.)),
                )
            }
            actions = actions.child(tool(
                cx,
                "rec-cancel",
                "close",
                "取消",
                "放弃本次录制",
                Style::Danger,
                |s, _, cx| {
                    s.confirm(
                        "放弃本次录制并清理临时文件？",
                        cx,
                        |s, _, cx| s.recorder_dispatch(R::Cancel, cx),
                    )
                },
            ));
        } else {
            actions = actions.child(
                tool(
                    cx,
                    "rec-start",
                    "screen-recorder",
                    if o.monitor.is_none() {
                        "框选后录制"
                    } else {
                        "开始录制"
                    },
                    if !available {
                        "请先检查录制组件和显示器"
                    } else if o.monitor.is_none() {
                        "拖动选择录制范围，松开即开始"
                    } else {
                        "录制所选显示器的全部内容"
                    },
                    if available {
                        Style::Primary
                    } else {
                        Style::Disabled
                    },
                    |s, _, cx| s.begin_recording(cx),
                )
                .h(kit::height(6))
                .px(kit::space(2.5))
                .text_size(kit::font(2.))
                .font_weight(FontWeight::SEMIBOLD),
            );
        }
        let mut summary = toolbar().gap(kit::space(1.)).child(badge(phase));
        if busy || v.stage == Stage::Done {
            summary = summary.child(title(format!(
                "{:02}:{:02}:{:02}",
                v.elapsed / 3600,
                v.elapsed / 60 % 60,
                v.elapsed % 60
            )));
        }
        let header = toolbar().gap(kit::space(2.)).child(actions).child(
            col()
                .min_w_0()
                .gap(kit::space(0.5))
                .child(
                    summary.child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(format!("{mode}   ·   {} FPS", o.fps)),
                    ),
                )
                .child(label(format!("{source}   ·   {audio}"))),
        );
        let mut body = col()
            .w_full()
            .max_w(px(1152.))
            .flex_none()
            .gap(kit::space(2.));
        if !v.message.is_empty() {
            body = body.child(kit::status(
                v.message.clone(),
                busy && !rec,
                v.stage == Stage::Failed,
            ));
        }
        if !p.checked && self.busy {
            body = body.child(kit::status(
                "正在检测显示器、音频设备和录制组件…".to_string(),
                true,
                false,
            ));
        } else if !busy && !available {
            let mut help = toolbar();
            if v.engine.is_empty() {
                help = help
                    .child(tool(
                        cx,
                        "rec-settings",
                        "settings",
                        "打开应用设置",
                        "管理 FFmpeg 组件",
                        Style::Primary,
                        |s, w, cx| s.go(Page::Settings, w, cx),
                    ))
                    .child(label("在「FFmpeg 组件」中安装或核验程序，然后重新检测。"));
            }
            body = body.child(help.child(refresh(cx)));
        }
        if !v.output.is_empty() {
            body = body.child(
                card()
                    .flex_none()
                    .child(
                        toolbar()
                            .child(label(format!(
                                "本次成品 · {:.2} MiB",
                                v.bytes as f64 / 1048576.
                            )))
                            .child(tool(
                                cx,
                                "rec-open",
                                "play",
                                "打开成品",
                                "用系统默认应用打开",
                                Style::Primary,
                                |s, _, cx| s.recorder_dispatch(R::Open, cx),
                            ))
                            .child(tool(
                                cx,
                                "rec-locate",
                                "folder",
                                "所在目录",
                                "在资源管理器中定位成品",
                                Style::Normal,
                                |s, _, cx| s.recorder_dispatch(R::Locate, cx),
                            )),
                    )
                    .child(path_text(&v.output)),
            );
        }

        if busy {
            let mut audio = toolbar();
            for (system, on, muted, name) in [
                (true, o.system, v.system_muted, "系统声音"),
                (false, o.mic, v.mic_muted, "麦克风"),
            ] {
                if rec && on && !o.gif {
                    audio = audio.child(tool(
                        cx,
                        format!("rec-mute-{name}"),
                        "settings",
                        format!("{name} · {}", if muted { "已静音" } else { "录入中" }),
                        "点击切换静音",
                        Style::toggle(!muted),
                        move |s, _, cx| {
                            s.recorder_dispatch(
                                R::Mute {
                                    system,
                                    muted: !muted,
                                },
                                cx,
                            )
                        },
                    ));
                }
            }

            let mut live = card()
                .flex_none()
                .child(section("screen-recorder", "录制控制"));
            if rec && !o.gif && (o.system || o.mic) {
                live = live.child(audio);
            }
            if rec {
                live=live.child(hint("拖动计时区移动悬浮栏。打开画板绘制批注，选择「指针」恢复操作。画板中按 Ctrl + Z 撤销，按 Esc 退出绘图。"));
            }
            body = body.child(
                live.child(label("保存位置"))
                    .child(path_text(o.folder.as_deref().unwrap_or(&v.folder))),
            );
        } else {
            let mut side = col()
                .flex_auto()
                .flex_basis(px(320.))
                .max_w_full()
                .gap(kit::space(2.));
            if !o.gif {
                side = side.child(self.recorder_sound(cx));
            } else {
                side = side.child(self.recorder_gif(cx));
            }
            side = side.child(self.recorder_destination(cx));
            body = body.child(
                row()
                    .items_start()
                    .flex_none()
                    .flex_wrap()
                    .gap(kit::space(2.))
                    .child(self.recorder_picture(cx))
                    .child(side),
            );
            let mut details = toolbar().child(tool(
                cx,
                "rec-details",
                "info",
                if p.details {
                    "收起检测详情"
                } else {
                    "检测详情"
                },
                "查看录制组件和设备信息",
                Style::toggle(p.details),
                |s, _, cx| {
                    let panel = &mut s.desk.recorder_panel;
                    panel.details = !panel.details;
                    cx.notify()
                },
            ));
            if available {
                details = details.child(refresh(cx));
            }
            body = body.child(details);
            if p.details {
                body = body.child(
                    col()
                        .gap(kit::space(1.))
                        .child(label(format!(
                            "显示器 {} 台   ·   麦克风 {} 个",
                            v.monitors.len(),
                            v.devices.len()
                        )))
                        .child(hint(if v.engine.is_empty() {
                            "需要支持 gdigrab 和 libx264 的 FFmpeg".to_owned()
                        } else {
                            format!("FFmpeg   ·   {}", v.engine)
                        })),
                );
            }
        }
        col()
            .flex_1()
            .min_h_0()
            .child(
                col()
                    .flex_none()
                    .items_center()
                    .bg(rgb(kit::tokens().panel))
                    .border_b_1()
                    .border_color(rgb(kit::tokens().border))
                    .p(kit::space(2.))
                    .child(header.w_full().max_w(px(1152.))),
            )
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .p(kit::space(2.))
                    .id("recorder-scroll")
                    .overflow_y_scrollbar()
                    .child(body),
            )
    }

    fn recorder_picture(&self, cx: &Ctx) -> Div {
        let p = &self.desk.recorder_panel;
        let o = &p.options;
        let v = &self.desk.recorder;
        let mut region = toolbar().child(choice(
            cx,
            "rec-area",
            "框选区域",
            o.monitor.is_none(),
            |a| a.monitor = None,
        ));
        for (index, name) in v.monitors.iter().enumerate() {
            region = region.child(choice(
                cx,
                format!("rec-screen-{index}"),
                name.clone(),
                o.monitor == Some(index),
                move |a| a.monitor = Some(index),
            ));
        }
        let mut rates = kit::group();
        for &n in o.rates() {
            rates = rates.child(choice(
                cx,
                format!("rec-fps-{n}"),
                format!("{n} FPS"),
                o.fps == n,
                move |a| a.fps = n,
            ))
        }
        let mut format = toolbar();
        for (gif, name) in [(false, "MP4 视频"), (true, "GIF 动图")] {
            format = format.child(choice(
                cx,
                format!("rec-mode-{gif}"),
                name,
                o.gif == gif,
                move |a| {
                    a.gif = gif;
                    if !a.rates().contains(&a.fps) {
                        a.fps = if gif { 15 } else { 30 }
                    }
                },
            ));
        }

        card()
            .flex_auto()
            .flex_basis(px(410.))
            .flex_grow(1.4)
            .max_w_full()
            .gap(kit::space(2.))
            .child(section("display", "画面"))
            .child(group("录制范围").child(region))
            .child(group("输出格式").child(format))
            .child(group("帧率").child(rates))
            .child(
                group("自动停止").child(
                    toolbar()
                        .child(div().w(px(96.)).child(kit::input(&p.limit)))
                        .child(hint(if o.gif {
                            "秒，范围 1–60，留空不限时"
                        } else {
                            "秒，范围 1–3600，留空不限时"
                        })),
                ),
            )
            .child(divider())
            .child(
                toolbar()
                    .gap(kit::space(3.))
                    .child(
                        group("鼠标指针").child(
                            kit::group()
                                .child(choice(cx, "rec-pointer", "显示", o.pointer, |a| {
                                    a.pointer = true
                                }))
                                .child(choice(cx, "rec-no-pointer", "隐藏", !o.pointer, |a| {
                                    a.pointer = false
                                })),
                        ),
                    )
                    .child(
                        group("悬浮栏").child(
                            kit::group()
                                .child(choice(cx, "rec-full", "完整", !o.compact, |a| {
                                    a.compact = false
                                }))
                                .child(choice(cx, "rec-compact", "精简", o.compact, |a| {
                                    a.compact = true
                                })),
                        ),
                    ),
            )
    }
    fn recorder_gif(&self, cx: &Ctx) -> Div {
        let o = &self.desk.recorder_panel.options;
        let mut widths = kit::group();
        for width in [640, 960, 1280, 1920] {
            widths = widths.child(choice(
                cx,
                format!("rec-width-{width}"),
                format!("{width} px"),
                o.width() == width,
                move |a| a.gif_width = Some(width),
            ));
        }

        card()
            .flex_none()
            .child(section("photo", "GIF 动图"))
            .child(group("最大宽度").child(widths))
            .child(hint("GIF 不含声音。缩小录制区域或降低帧率可以减小文件。"))
    }
    fn recorder_sound(&self, cx: &Ctx) -> Div {
        let o = &self.desk.recorder_panel.options;
        let v = &self.desk.recorder;
        let mut sound = card().flex_none().child(section("settings", "声音"));
        for (system, enabled, name) in [(true, o.system, "系统声音"), (false, o.mic, "麦克风")]
        {
            let mut toggle = kit::group();
            for on in [false, true] {
                toggle = toggle.child(choice(
                    cx,
                    format!("rec-audio-{system}-{on}"),
                    if on { "开" } else { "关" },
                    enabled == on,
                    move |a| if system { a.system = on } else { a.mic = on },
                ));
            }
            sound = sound.child(
                toolbar()
                    .justify_between()
                    .child(div().child(name))
                    .child(toggle),
            );
        }
        if o.mic {
            let mut devices = toolbar().child(choice(
                cx,
                "rec-default-mic",
                "默认输入",
                o.device.is_none(),
                |a| a.device = None,
            ));
            for (i, (id, name)) in v.devices.iter().cloned().enumerate() {
                devices = devices.child(choice(
                    cx,
                    format!("rec-device-{i}"),
                    name,
                    o.device.as_ref() == Some(&id),
                    move |a| a.device = Some(id.clone()),
                ));
            }
            sound = sound.child(group("输入设备").child(devices)).child(hint(
                "若无法录音，请在 Windows 隐私设置中允许桌面应用使用麦克风。",
            ));
        }
        if !v.audio_note.is_empty() {
            sound = sound.child(hint(v.audio_note.clone()))
        }

        sound
    }
    fn recorder_destination(&self, cx: &Ctx) -> Div {
        let o = &self.desk.recorder_panel.options;
        let v = &self.desk.recorder;
        card()
            .flex_none()
            .child(section("folder", "保存位置"))
            .child(path_text(o.folder.as_deref().unwrap_or(
                if v.folder.is_empty() {
                    "默认录屏目录"
                } else {
                    &v.folder
                },
            )))
            .child(
                toolbar()
                    .child(tool(
                        cx,
                        "rec-folder",
                        "folder",
                        "选择目录",
                        "保存到本地目录",
                        Style::Normal,
                        |s, _, cx| {
                            s.pick(Pick::Directory, cx, |s, path, _, cx| {
                                s.desk.recorder_panel.options.folder = Some(path);
                                cx.notify()
                            })
                        },
                    ))
                    .child(small(
                        cx,
                        "rec-reset",
                        "默认目录",
                        o.folder.is_none(),
                        |s, _, cx| {
                            s.desk.recorder_panel.options.folder = None;
                            cx.notify()
                        },
                    )),
            )
    }
}
