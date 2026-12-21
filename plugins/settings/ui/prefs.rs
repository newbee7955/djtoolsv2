use super::super::layout::{badge, hint};
use super::*;
use dj_studio::prefs::{self as api, Folder, Mode as ProxyMode, Op as P, Section};

pub(crate) struct Panel {
    address: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    feed: Entity<InputState>,
    pending_update: Option<String>,
    media_url: Entity<InputState>,
    media_hash: Entity<InputState>,
    douyin_cookie: Entity<InputState>,
    pub(crate) active_album_model: Option<String>,
}

impl Panel {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let mut entry = |label: &'static str, masked| {
            cx.new(|cx| InputState::new(w, cx).placeholder(label).masked(masked))
        };
        Self {
            address: entry(
                "例如 http://127.0.0.1:7890 或 socks5://127.0.0.1:1080",
                false,
            ),
            user: entry("代理账号（可选）", true),
            password: entry("代理密码（可选）", true),
            feed: entry("豆角 2.x 专用清单 HTTPS 地址（.json）", false),
            pending_update: None,
            media_url: entry("Windows x64 独立版 HTTPS 直链（.exe）", false),
            media_hash: entry("从可信来源取得的 64 位 SHA-256", false),
            douyin_cookie: entry("粘贴抖音网页 Cookie（仅保存在本地加密配置中）", true),
            active_album_model: None,
        }
    }
}

fn heading(name: impl Into<SharedString>) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_size(kit::font(2.))
        .child(name.into())
}

fn block(name: &'static str, info: &'static str) -> Div {
    card()
        .flex_none()
        .gap_3()
        .child(heading(name))
        .child(label(info))
}

fn result(report: &api::Report) -> Div {
    col()
        .flex_none()
        .gap_1()
        .p_3()
        .rounded(kit::radius())
        .bg(rgb(if report.ok {
            kit::tokens().selected
        } else {
            kit::warning_bg()
        }))
        .child(label(report.message.clone()).text_color(if report.ok {
            gpui::rgb(kit::tokens().accent)
        } else {
            rgb(kit::tokens().danger)
        }))
        .child(hint(format!("检查时间  {}", date(report.checked_at))))
}

fn path(text: &str) -> Div {
    label(text.to_owned())
        .text_color(rgb(kit::tokens().text))
        .px_3()
        .py_2()
        .rounded(kit::radius())
        .bg(rgb(kit::tokens().selected))
}

fn submit(s: &mut Desktop, op: P, cx: &mut Ctx) {
    s.request(Op::Prefs(Box::new(op)), None, cx);
}

impl Desktop {
    pub(crate) fn received_prefs(&mut self, w: &mut Window, cx: &mut Ctx) {
        // Replace the fields to discard any edit history containing credentials.
        let downloaded = self.desk.prefs_panel.pending_update.take();
        self.desk.prefs_panel = Panel::new(w, cx);
        let v = &self.desk.prefs;
        if downloaded.as_ref() == Some(&v.package)
            && v.online.as_ref().is_some_and(|r| r.ok)
            && v.update.as_ref().is_some_and(|r| r.ok)
        {
            let file = v.package.clone();
            self.confirm(format!("下载和摘要校验已完成。现在验证发行签名并安装到 ZIP 旁的新目录？\n\n{file}\n\n请先保存工作。确认后将请求退出所有插件并启动新版本。取消可保留文件稍后安装。"),cx,move|s,_,cx|{
                if s.desk.prefs.package==file{submit(s,P::InstallUpdate,cx)}
            });
        }
        let address = self.desk.prefs.address.clone();
        self.desk
            .prefs_panel
            .address
            .update(cx, |f, cx| f.set_value(address, w, cx));
        let feed = self.desk.prefs.feed.clone();
        self.desk
            .prefs_panel
            .feed
            .update(cx, |f, cx| f.set_value(feed, w, cx));
    }

    pub(super) fn prefs_view(&self, section: Section, cx: &mut Ctx) -> impl IntoElement {
        let view = &self.desk.prefs;
        let page = col().flex_none().w_full().gap_4();
        match section {
            Section::Network => self.network_prefs(page, cx),
            Section::Directories => self.directory_prefs(page, cx),
            Section::Media => {
                let selected = !view.media_path.is_empty();
                page.child(block("FFmpeg 多媒体组件", "检查 Windows x64 程序头和 FFmpeg 标识，并记录文件摘要。可以引用现有文件，或将独立版复制到当前配置。")
                    .child(path(if selected { &view.media_path } else { "尚未选择 FFmpeg" }))
                    .when_some(view.media.as_ref(), |d, r| d.child(result(r)))
                    .child(row().flex_wrap()
                        .child(btn(cx, "ff-select", "选择本地文件", true, |s, _, cx| {
                            s.pick(Pick::Open, cx, |s, p, _, cx| submit(s, P::Media(Some(p)), cx))
                        }))
                        .child(btn(cx, "ff-import", "导入副本", false, |s, _, cx| {
                            s.pick(Pick::Open,cx,|s,p,_,cx| {
                                s.confirm(format!("把以下 ffmpeg.exe 复制到本配置的组件目录？\n\n{p}\n\n仅复制主程序，请选择无需其他 DLL 的独立版。不会执行该程序。"),cx,
                                    move |s,_,cx| submit(s,P::ImportMedia(p),cx))
                            })
                        }))
                        .child(btn(cx, "ff-find", "检测 PATH", false, |s, _, cx| {
                            submit(s, P::DetectMedia, cx)
                        }))
                        .when(selected, |d| d.child(btn(cx, "ff-verify", "重新校验", false, |s, _, cx| {
                            submit(s, P::CheckMedia, cx)
                        }))))
                    .when(selected, |d| d.child(row().flex_wrap()
                        .child(btn(cx,"ff-probe","运行版本检测",false,|s,_,cx|{
                            let path=s.desk.prefs.media_path.clone();
                            let sha256=s.desk.prefs.media_hash.clone();
                            s.confirm(format!("允许以当前用户权限执行以下程序的 -version 命令？仅对信任的本机组件使用。程序可访问本机文件，静态检查无法证明来源安全。\n\n{path}\nSHA-256  {sha256}"),cx,
                                move|s,_,cx|submit(s,P::ProbeMedia{path,sha256},cx))
                        }))
                        .child(btn(cx, "ff-folder", "打开目录", false, |s, _, cx| submit(s, P::Open(Folder::Media), cx)))
                        .child(btn(cx, "ff-forget", "清除设置", false, |s, _, cx| submit(s, P::Media(None), cx)))))
                    .child(hint("检测 PATH 会保存首个匹配项。清除设置会保留导入的文件。静态检查无法确认来源或可运行性。")))
                    .child(self.media_source(cx))
            }
            Section::AlbumModels => self.album_models_prefs(page, cx),
            Section::Updates => self.update_prefs(page, cx),
            Section::Security => page
                .child(block("安全诊断", "检查当前配置、Windows 加密存储及随应用发布的离线插件。检查在本机完成。")
                    .child(row().child(btn(cx, "prefs-check", "运行诊断", true, |s, _, cx| submit(s, P::Diagnose, cx))))
                    .children(view.diagnostics.iter().map(result)))
                .child(block("数据保护范围", "代理凭据和已保存的 AI 密钥由 Windows 当前用户保护。导出的配置备份使用独立密码。")
                    .child(label("知识库正文、会话、工作区文档与草稿保存在本地，未单独加密。"))
                    .child(label("插件安装时校验开发签名，在独立进程中运行。离线包诊断不验证主程序的发布者身份。"))),
        }
    }

    fn network_prefs(&self, page: Div, cx: &mut Ctx) -> Div {
        let v = &self.desk.prefs;
        let panel = &self.desk.prefs_panel;
        let mut options = row().flex_wrap();
        for (mode, name) in [
            (ProxyMode::System, "跟随系统"),
            (ProxyMode::Direct, "直接连接"),
            (ProxyMode::Manual, "使用已存代理"),
        ] {
            if mode == ProxyMode::Manual && v.address.is_empty() {
                continue;
            }
            options = options.child(btn(
                cx,
                format!("proxy-{mode:?}"),
                name,
                v.mode == mode,
                move |s, _, cx| submit(s, P::Switch(mode), cx),
            ));
        }
        let route = match v.mode {
            ProxyMode::System => "跟随环境变量与 Windows 代理设置".to_owned(),
            ProxyMode::Direct => "直接连接，不使用代理".to_owned(),
            ProxyMode::Manual => format!("手动代理 · {}", v.address),
        };
        page.child(block("网络连接", "网络设置适用于 AI 服务和远程资料来源。保存后对新请求生效。")
            .child(options)
            .child(path(&route))
            .child(row().child(btn(cx, "proxy-test", "测试 GitHub 连接", false, |s, _, cx| {
                s.confirm("通过当前已保存的连接方式向 github.com 发起一次 HTTPS 测试？\n不会发送文档、问题或 AI 密钥。", cx,
                    |s, _, cx| submit(s, P::TestNetwork, cx))
            })))
            .when_some(v.network.as_ref(), |d, r| d.child(result(r))))
            .child(block("手动代理", "支持 HTTP、HTTPS、SOCKS5。地址中请勿填写账号、密码或查询参数。")
                .child(kit::input(&panel.address))
                .child(row()
                    .child(div().flex_1().min_w_0().child(kit::input(&panel.user)))
                    .child(div().flex_1().min_w_0().child(kit::input(&panel.password))))
                .when(v.authenticated, |d| d.child(hint("已保存认证信息。地址不变且两项留空时保留原凭据，修改地址会清除原凭据。")))
                .child(row().flex_wrap()
                    .child(btn(cx, "proxy-save", "保存并使用", true, |s, w, cx| {
                        let fields = &s.desk.prefs_panel;
                        let op = P::Manual {
                            address: fields.address.read(cx).value().to_string(),
                            user: fields.user.read(cx).value().to_string(),
                            password: fields.password.read(cx).value().to_string(),
                        };
                        s.desk.prefs_panel.user = cx.new(|cx| InputState::new(w, cx).placeholder("代理账号（可选）").masked(true));
                        s.desk.prefs_panel.password = cx.new(|cx| InputState::new(w, cx).placeholder("代理密码（可选）").masked(true));
                        submit(s, op, cx)
                    }))
                    .when(!v.address.is_empty(), |d| d.child(btn(cx, "proxy-clear", "清除代理及凭据", false, |s, _, cx| {
                        s.confirm("清除已保存的代理地址和凭据？正在使用手动代理时将恢复跟随系统。", cx, |s, _, cx| submit(s, P::ClearProxy, cx))
                    })))))
    }

    fn directory_prefs(&self, mut page: Div, cx: &mut Ctx) -> Div {
        let v = &self.desk.prefs;
        for (folder, title, info, current, custom) in [
            (
                Folder::Workspace,
                "文件工作区与 Markdown",
                "下次打开窗口时作为默认读写目录。更改或重置不会移动原有文档。",
                v.workspace.as_str(),
                v.custom_workspace,
            ),
            (
                Folder::Downloads,
                "下载与导出",
                "保存视频、Samba 传输或导出文件时优先使用此目录。",
                v.downloads.as_str(),
                !v.downloads.is_empty(),
            ),
        ] {
            let workspace = folder == Folder::Workspace;
            let display = if current.is_empty()
                && folder == Folder::Downloads
                && !v.default_downloads.is_empty()
            {
                format!("默认下载目录 · {}", v.default_downloads)
            } else if current.is_empty() {
                "使用 Windows 保存对话框默认位置".to_owned()
            } else {
                current.to_owned()
            };
            let can_open = !current.is_empty()
                || (folder == Folder::Downloads && !v.default_downloads.is_empty());
            page = page.child(block(title, info)
                .child(path(&display))
                .child(row().flex_wrap()
                    .child(btn(cx, format!("dir-set-{folder:?}"), "选择目录", true, move |s, _, cx| {
                        s.pick(Pick::Directory, cx, move |s, path, _, cx| {
                            if workspace {
                                s.confirm(format!("将以下目录设为默认读写工作区？\n\n{path}\n\n此授权在下次打开窗口时继续生效。后续编辑、移动或删除会影响该目录的文件。"), cx,
                                    move |s, _, cx| submit(s, P::Workspace(Some(path)), cx))
                            } else {
                                submit(s, P::Downloads(Some(path)), cx)
                            }
                        })
                    }))
                    .when(can_open, |d| d.child(btn(cx, format!("dir-open-{folder:?}"), "打开目录", false, move |s, _, cx| submit(s, P::Open(folder), cx))))
                    .when(custom, |d| d.child(btn(cx, format!("dir-reset-{folder:?}"), "恢复默认", false, move |s, _, cx| {
                        submit(s, if workspace { P::Workspace(None) } else { P::Downloads(None) }, cx)
                    })))));
        }
        let pin = v.lan.auto_pin_in_qr;
        page = page.child(
            block(
                "局域网传输",
                "接收目录和二维码偏好可单独备份。二维码包含 PIN 时，请只向受信任的接收方展示。",
            )
            .child(path(
                v.lan
                    .save_directory
                    .as_deref()
                    .unwrap_or("使用默认接收目录"),
            ))
            .child(
                row()
                    .flex_wrap()
                    .child(btn(
                        cx,
                        "lan-dir",
                        "选择接收目录",
                        true,
                        |s, _, cx| {
                            s.pick(Pick::Directory, cx, |s, p, _, cx| {
                                submit(s, P::LanDirectory(Some(p)), cx)
                            })
                        },
                    ))
                    .when(v.lan.save_directory.is_some(), |d| {
                        d.child(btn(cx, "lan-reset", "恢复默认", false, |s, _, cx| {
                            submit(s, P::LanDirectory(None), cx)
                        }))
                    })
                    .child(btn(
                        cx,
                        "lan-pin",
                        if pin {
                            "从二维码隐藏 PIN"
                        } else {
                            "在二维码附带 PIN"
                        },
                        false,
                        move |s, _, cx| submit(s, P::LanPin(!pin), cx),
                    )),
            ),
        );
        page = page.child(
            block("抖音登录授权（视频下载器）", "系统浏览器登录后可手动配置本人抖音 Cookie。由 Windows 加密保存在当前配置。保存后请在视频下载器中在线检查，凭据不会回传界面。")
                .child(
                    row()
                        .flex_wrap()
                        .child(badge(if v.douyin_auth_ok { "已配置 Cookie" } else { "未登录" }))
                        .when(!v.douyin_auth_hint.is_empty(), |d| d.child(hint(v.douyin_auth_hint.clone()))),
                )
                .child(kit::input(&self.desk.prefs_panel.douyin_cookie))
                .child(
                    row()
                        .flex_wrap()
                        .child(btn(cx, "dy-login", "打开抖音网页登录", false, |s, _, cx| {
                            submit(s, P::DouyinOpenLogin, cx)
                        }))
                        .child(btn(cx, "dy-save", "保存 Cookie", true, |s, w, cx| {
                            let cookie = s.desk.prefs_panel.douyin_cookie.read(cx).value().trim().to_owned();
                            if cookie.is_empty() {
                                return s.alert("请先粘贴抖音 Cookie", cx);
                            }
                            s.desk.prefs_panel.douyin_cookie=cx.new(|cx|InputState::new(w,cx).placeholder("粘贴本人的抖音网页 Cookie").masked(true));
                            submit(s, P::DouyinSaveCookie(cookie), cx)
                        }))
                        .when(v.douyin_auth_ok, |d| {
                            d.child(btn(cx, "dy-clear", "清除授权", false, |s, _, cx| {
                                s.confirm("清除已保存的抖音 Cookie？", cx, |s, w, cx| {
                                    s.desk.prefs_panel.douyin_cookie=cx.new(|cx|InputState::new(w,cx).placeholder("粘贴本人的抖音网页 Cookie").masked(true));
                                    submit(s, P::DouyinClearAuth, cx)
                                })
                            }))
                        }),
                ),
        );
        page.child(hint(
            "仅支持本地独立文件夹。系统目录、豆角配置、网络路径和目录链接不可用。",
        ))
    }

    fn album_models_prefs(&self, mut page: Div, cx: &mut Ctx) -> Div {
        let v = &self.desk.prefs;
        page = page.child(
            block("相册离线 AI 模型仓", "管理时光相册与图像工具所需的本地模型文件（支持断点续传、SHA-256 校验与离线 ZIP / 目录导入）。模型存放在当前配置私有目录。")
                .child(
                    row()
                        .flex_wrap()
                        .child(badge(if v.windows_ocr_ready {
                            "系统 Windows OCR 可用"
                        } else {
                            "未检测到 Windows OCR 语言包"
                        }))
                        .child(div().flex_1())
                        .child(btn(cx, "album-models-open", "打开模型目录", false, |s, _, cx| {
                            submit(s, P::Open(Folder::AlbumModels), cx)
                        })),
                ),
        );
        for (i, m) in v.album_models.iter().enumerate() {
            let id = m.id.clone();
            let id_dl = id.clone();
            let id_verify = id.clone();
            let id_rm = id.clone();
            let name = m.name.clone();
            let mb = m.total_bytes as f64 / (1024.0 * 1024.0);
            let done_mb = m.downloaded_bytes as f64 / (1024.0 * 1024.0);
            let is_active = self.busy
                && self.desk.prefs_panel.active_album_model.as_deref() == Some(m.id.as_str());
            let active_pct = self.desk.busy_percent;
            let status_text = if is_active {
                match active_pct {
                    Some(pct) => format!("进行中 {pct}%"),
                    None => "进行中…".to_owned(),
                }
            } else if m.ready {
                "已就绪".to_owned()
            } else if m.partial {
                format!("部分完成 ({done_mb:.1} / {mb:.1} MiB)")
            } else {
                format!("未下载 ({mb:.1} MiB)")
            };
            let mut card_box = card()
                .flex_none()
                .gap_2()
                .child(
                    row()
                        .flex_wrap()
                        .child(heading(name))
                        .child(badge(status_text))
                        .child(div().flex_1())
                        .child(hint(format!("ID: {}", m.id))),
                )
                .child(label(m.description.clone()));
            if is_active {
                card_box = card_box.child(
                    col()
                        .flex_none()
                        .gap_1()
                        .p_2()
                        .rounded(kit::radius())
                        .bg(rgb(kit::tokens().selected))
                        .child(
                            row()
                                .gap_2()
                                .child(label(self.notice.clone()).flex_1().line_clamp(2))
                                .child(
                                    kit::control(
                                        format!("am-cancel-{i}"),
                                        "停止",
                                        kit::Kind::Button,
                                    )
                                    .on_click(cx.listener(|s, _, _, cx| {
                                        let _ = s.tx.send(Client::Cancel);
                                        s.notice = "正在取消…".into();
                                        cx.notify();
                                    })),
                                ),
                        )
                        .child(kit::progress_bar(active_pct)),
                );
            }
            if !m.error.is_empty() {
                card_box = card_box.child(hint(format!("状态提示：{}", m.error)));
            }
            card_box = card_box.child(
                row()
                    .flex_wrap()
                    .when(!m.ready, |r| {
                        r.child(btn(
                            cx,
                            format!("am-dl-{i}"),
                            if m.partial {
                                "断点续传"
                            } else {
                                "在线下载"
                            },
                            true,
                            move |s, _, cx| {
                                let id = id_dl.clone();
                                s.confirm(
                                    format!("开始下载并校验相册模型（{id} · 约 {mb:.1} MiB）？"),
                                    cx,
                                    move |s, _, cx| submit(s, P::AlbumModelDownload(id), cx),
                                )
                            },
                        ))
                    })
                    .child(btn(
                        cx,
                        format!("am-zip-{i}"),
                        "导入 ZIP",
                        false,
                        |s, _, cx| {
                            s.pick(Pick::Open, cx, |s, path, _, cx| {
                                submit(s, P::AlbumModelImportZip(path), cx)
                            })
                        },
                    ))
                    .child(btn(
                        cx,
                        format!("am-dir-{i}"),
                        "导入目录",
                        false,
                        |s, _, cx| {
                            s.pick(Pick::Directory, cx, |s, path, _, cx| {
                                submit(s, P::AlbumModelImportDir(path), cx)
                            })
                        },
                    ))
                    .when(m.ready || m.partial, |r| {
                        r.child(btn(
                            cx,
                            format!("am-verify-{i}"),
                            "校验完整性",
                            false,
                            move |s, _, cx| submit(s, P::AlbumModelVerify(id_verify.clone()), cx),
                        ))
                        .child(btn(
                            cx,
                            format!("am-rm-{i}"),
                            "删除模型",
                            false,
                            move |s, _, cx| {
                                let id = id_rm.clone();
                                s.confirm(
                                    format!("删除已下载的模型文件（{id}）？可随时重新下载或导入。"),
                                    cx,
                                    move |s, _, cx| submit(s, P::AlbumModelRemove(id), cx),
                                )
                            },
                        ))
                    }),
            );
            page = page.child(card_box);
        }
        page
    }

    fn update_prefs(&self, page: Div, cx: &mut Ctx) -> Div {
        let v = &self.desk.prefs;
        let chosen = !v.package.is_empty();
        let auto = v.auto_check;
        page.child(block("主程序版本", "选择豆角 2.x 便携包 ZIP，比较版本号并校验包内文件。")
            .child(row().child(badge(format!("当前版本  v{}", api::host_version()))))
            .when(chosen, |d| d.child(path(&v.package)))
            .when_some(v.update.as_ref(), |d, r| d.child(result(r)))
            .child(row().flex_wrap()
                .child(btn(cx, "package-pick", "选择便携包", true, |s, _, cx| {
                    s.pick(Pick::Open, cx, |s, p, _, cx| submit(s, P::Package(Some(p)), cx))
                }))
                .when(chosen, |d| d.child(btn(cx, "package-check", "重新检查", false, |s, _, cx| submit(s, P::CheckUpdate, cx)))
                    .child(btn(cx,"package-install","安装并切换",true,|s,_,cx|{
                        let file=&s.desk.prefs.package;
                        s.confirm(format!("验证发行签名并将更高版本安装到 ZIP 旁的新目录？\n\n{file}\n\n请先保存工作。验证通过后将请求退出所有插件并启动新版本。保留旧目录和原有快捷方式。"),cx,|s,_,cx|submit(s,P::InstallUpdate,cx))
                    }))
                    .child(btn(cx, "package-folder", "打开目录", false, |s, _, cx| submit(s, P::Open(Folder::Updates), cx)))
                    .child(btn(cx, "package-clear", "清除选择", false, |s, _, cx| submit(s, P::Package(None), cx)))))
            .when(chosen, |d| d.child(row()
                .child(label("打开窗口时检查这个便携包").flex_1())
                .child(btn(cx, "package-auto", if auto { "关闭自动检查" } else { "开启自动检查" }, !auto, move |s, _, cx| submit(s, P::AutoCheck(!auto), cx)))))
            .child(hint("旧包仅可检查。安装要求同一发布密钥签名、完整文件清单和更高的 2.x 版本。")))
            .child(self.online_source(cx))
            .child(block("开机启动", "登录 Windows 时静默启动当前配置，豆角会常驻系统托盘。")
                .when_some(v.auto_start, |d, on| d.child(row()
                    .child(label(if on { "当前用户已注册启动项" } else { "当前用户未注册启动项" }).flex_1())
                    .child(btn(cx, "prefs-startup", if on { "关闭开机启动" } else { "开启开机启动" }, !on, move |s, _, cx| {
                        let question = if on { "移除当前用户的豆角 2.0 启动项？" } else { "为当前 Windows 用户添加豆角 2.0 启动项？\n便携包移动后需要重新设置。" };
                        s.confirm(question, cx, move |s, _, cx| submit(s, P::AutoStart(!on), cx))
                    }))))
                .when(v.auto_start.is_none(), |d| d.child(hint("此配置暂时无法管理启动项。请检查系统策略或其他安装位置的同名启动项。"))))
    }

    fn media_source(&self, cx: &mut Ctx) -> Div {
        let panel = &self.desk.prefs_panel;
        block("从可信来源下载", "提供独立版 ffmpeg.exe 的 HTTPS 直链和 SHA-256。校验成功后保存在当前配置，程序不会自动运行。")
            .child(row().child(btn(cx,"ff-official","从 ffmpeg-static 安装",true,|s,_,cx|{
                s.confirm("从 GitHub 的 eugeneware/ffmpeg-static 项目获取最新正式版，下载 Windows x64 组件？将访问 api.github.com、github.com 和 release-assets.githubusercontent.com。核对发布摘要及程序格式后设为当前组件，不会自动执行。",cx,|s,_,cx|submit(s,P::OfficialMedia,cx))
            })))
            .child(hint("也可指定独立版直链及已知摘要"))
            .child(kit::input(&panel.media_url))
            .child(kit::input(&panel.media_hash))
            .child(hint("最多 512 MiB。下载地址不会保存。组件摘要用于后续校验。"))
            .child(row().child(btn(cx,"ff-download","下载并校验",false,|s,_,cx|{
                let panel=&s.desk.prefs_panel;
                let url=panel.media_url.read(cx).value().trim().to_owned();
                let sha256=panel.media_hash.read(cx).value().trim().to_owned();
                if !url.starts_with("https://") || url.contains(['@','?','#']) || sha256.len()!=64 || !sha256.bytes().all(|b|b.is_ascii_hexdigit()) {
                    s.alert("请检查 HTTPS 直链和 64 位十六进制 SHA-256，不支持账号或查询参数",cx);
                    return;
                }
                s.confirm(format!("从以下地址下载 FFmpeg？\n\n{url}\n\n请确认已从可信来源取得 SHA-256。\n{sha256}"),cx,
                    move |s,_,cx| submit(s,P::DownloadMedia{url,sha256},cx))
            })))
    }

    fn online_source(&self, cx: &mut Ctx) -> Div {
        let view = &self.desk.prefs;
        let configured = !view.feed.is_empty();
        let auto = view.auto_feed;
        let mut card=block("在线更新", "默认仅检查本地便携包。可选填可信的 2.x 清单地址，保存不会联网。")
            .child(kit::input(&self.desk.prefs_panel.feed))
            .child(hint("清单需包含 version、url（HTTPS ZIP 直链）和 sha256 三个字符串字段。只支持 2.x，禁止重定向。"))
            .child(row().flex_wrap()
                .child(btn(cx,"feed-save","保存更新源",false,|s,_,cx|{
                    let value=s.desk.prefs_panel.feed.read(cx).value().to_string();
                    submit(s,P::Feed(value),cx)
                }))
                .when(configured, |d|d
                    .child(btn(cx,"feed-check","检查已保存的更新源",true,|s,_,cx|{
                        let link=&s.desk.prefs.feed;
                        s.confirm(format!("联网读取以下 2.x 更新清单？\n\n{link}\n\n此操作只检查版本，下载便携包需单独确认。"),cx,
                            |s,_,cx|submit(s,P::CheckFeed,cx))
                    }))
                    .child(btn(cx,"feed-auto",if auto {"关闭启动联网检查"} else {"开启启动联网检查"},false,move |s,_,cx|{
                        if auto {submit(s,P::AutoFeed(false),cx)} else {
                            let link=&s.desk.prefs.feed;
                            s.confirm(format!("允许公共服务在启动时联网检查以下更新清单？\n\n{link}\n\n下载和安装仍需单独确认。"),cx,|s,_,cx|submit(s,P::AutoFeed(true),cx))
                        }
                    }))
                    .child(btn(cx,"feed-remove","清除更新源",false,|s,_,cx|submit(s,P::Feed(String::new()),cx)))))
            .when_some(view.online.as_ref(),|d,r|d.child(result(r)));
        if let Some(candidate) = &view.available {
            let value = candidate.clone();
            card=card.child(path(&candidate.url))
                .child(hint(format!("SHA-256  {}",candidate.sha256)))
                .child(row().child(btn(cx,"feed-download","下载到新文件",true,move |s,_,cx|{
                    let message=format!("下载豆角 v{} 的便携包？\n\n{}\n\n请确认信任此来源。下载后将校验版本及 SHA-256，安装与切换还需确认。",value.version,value.url);
                    s.confirm(message,cx,|s,_,cx|{
                        s.pick(Pick::Save("zip".into()),cx,|s,p,_,cx|{s.desk.prefs_panel.pending_update=Some(p.clone());submit(s,P::Download(p),cx)})
                    })
                })));
        }
        card
    }
}
