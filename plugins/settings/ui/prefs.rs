use super::super::layout::{
    badge, badge_tone, banner, card_divider, hint, page_container, section_title, setting_row,
    status_row, BadgeTone,
};
use super::*;
use dj_studio::prefs::{
    self as api, Folder, HostEdition, HostInstallKind, Mode as ProxyMode, Op as P, Section,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HostUpdateAction {
    Checking,
    Downloading,
    Applying,
}

pub(crate) struct Panel {
    address: Entity<InputState>,
    user: Entity<InputState>,
    password: Entity<InputState>,
    show_checksum: bool,
    offline_expanded: bool,
    pub(crate) active_host_op: Option<HostUpdateAction>,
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
            show_checksum: false,
            offline_expanded: false,
            active_host_op: None,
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
    let tone = if report.ok {
        BadgeTone::Success
    } else {
        BadgeTone::Danger
    };
    banner(
        tone,
        format!("{} · 检查时间 {}", report.message, date(report.checked_at)),
    )
}

fn format_mib(bytes: u64) -> String {
    format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
}

fn edition_label(edition: HostEdition, kind: HostInstallKind) -> &'static str {
    match (edition, kind) {
        (HostEdition::Online, HostInstallKind::Setup) => "在线安装版",
        (HostEdition::Online, HostInstallKind::Portable) => "在线便携版",
        (HostEdition::Offline, HostInstallKind::Setup) => "离线安装版",
        (HostEdition::Offline, HostInstallKind::Portable) => "离线便携版",
        (HostEdition::Standalone, _) => "开发态",
    }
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
        let show_checksum = self.desk.prefs_panel.show_checksum;
        let offline_expanded = self.desk.prefs_panel.offline_expanded;
        self.desk.prefs_panel = Panel::new(w, cx);
        self.desk.prefs_panel.show_checksum = show_checksum;
        self.desk.prefs_panel.offline_expanded = offline_expanded;
        let address = self.desk.prefs.address.clone();
        self.desk
            .prefs_panel
            .address
            .update(cx, |f, cx| f.set_value(address, w, cx));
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
        let t = kit::tokens();
        let active_op = self
            .busy
            .then_some(self.desk.prefs_panel.active_host_op)
            .flatten();
        let is_checking = active_op == Some(HostUpdateAction::Checking);
        let is_downloading = active_op == Some(HostUpdateAction::Downloading);
        let is_applying = active_op == Some(HostUpdateAction::Applying);
        let is_standalone = v.edition == HostEdition::Standalone;
        let is_setup = v.install_kind == HostInstallKind::Setup;
        let has_cache = v
            .host_update
            .as_ref()
            .is_some_and(|u| u.ready || u.partial_bytes > 0 || !u.cached_path.is_empty());
        let report_failed = v.host_update_report.as_ref().is_some_and(|r| !r.ok);

        let (status_text, status_tone) = if is_checking {
            ("检查中…", BadgeTone::Neutral)
        } else if is_downloading {
            ("下载中…", BadgeTone::Accent)
        } else if is_applying {
            ("准备升级…", BadgeTone::Accent)
        } else if is_standalone {
            ("独立运行", BadgeTone::Neutral)
        } else if v.host_update.as_ref().is_some_and(|u| u.ready) {
            ("已就绪", BadgeTone::Success)
        } else if v.host_update.is_some() {
            ("有新版本", BadgeTone::Accent)
        } else if report_failed {
            ("检查失败", BadgeTone::Danger)
        } else if v.host_update_report.as_ref().is_some_and(|r| r.ok) {
            ("已是最新", BadgeTone::Success)
        } else {
            ("未检查", BadgeTone::Neutral)
        };

        let primary_action: AnyElement = if is_downloading {
            kit::control("host-cancel", "取消下载", kit::Kind::Button)
                .on_click(cx.listener(|s, _, _, cx| {
                    let _ = s.tx.send(Client::Cancel);
                    s.notice = "正在取消下载…".into();
                    cx.notify();
                }))
                .into_any_element()
        } else if is_applying {
            kit::control("host-applying", "正在切换…", kit::Kind::Disabled).into_any_element()
        } else if is_checking {
            kit::control("host-checking", "检查中…", kit::Kind::Disabled).into_any_element()
        } else if is_standalone {
            kit::control("host-check-disabled", "检查更新", kit::Kind::Disabled).into_any_element()
        } else if let Some(u) = &v.host_update {
            if u.ready {
                let target_ver = u.version.clone();
                let abi_note = if v.edition == HostEdition::Online && u.runtime_abi_changed {
                    "\n\n注意：此版本包含共享运行时更新。重启后请保持联网，应用设置将自动更新，其余插件需在插件中心同步更新。"
                } else {
                    ""
                };
                btn(cx, "host-apply", "立即升级并重启", true, move |s, _, cx| {
                    let msg = format!(
                        "确认立即升级至豆角 v{target_ver} 并重启？\n\n请先保存正在编辑的内容。升级期间将安全退出所有插件，完成后自动启动新版本。{abi_note}"
                    );
                    s.confirm(msg, cx, |s, _, cx| submit(s, P::ApplyHostUpdate, cx));
                })
                .into_any_element()
            } else if u.partial_bytes > 0 && u.partial_bytes < u.size {
                btn(cx, "host-resume", "继续下载", true, |s, _, cx| {
                    submit(s, P::DownloadHostUpdate, cx)
                })
                .into_any_element()
            } else {
                let caption = if u.size > 0 {
                    format!("下载更新（{}）", format_mib(u.size))
                } else {
                    "下载更新".to_owned()
                };
                btn(cx, "host-download", caption, true, |s, _, cx| {
                    submit(s, P::DownloadHostUpdate, cx)
                })
                .into_any_element()
            }
        } else {
            btn(cx, "host-check", "检查更新", true, |s, _, cx| {
                submit(s, P::CheckHostUpdate, cx)
            })
            .into_any_element()
        };

        let header_row = row()
            .id("host-update-header")
            .flex_wrap()
            .w_full()
            .gap(kit::space(1.5))
            .child(
                row()
                    .flex_none()
                    .justify_center()
                    .size(px(40.))
                    .rounded(kit::radius())
                    .bg(rgb(t.surface_subtle()))
                    .border_1()
                    .border_color(rgb(t.border_subtle()))
                    .child(kit::glyph("center", t.text, 22.)),
            )
            .child(
                col()
                    .flex_1()
                    .min_w(px(160.))
                    .gap(px(4.))
                    .child(heading(format!("豆角 v{}", api::host_version())))
                    .child(
                        row()
                            .flex_wrap()
                            .gap(kit::space(0.75))
                            .child(badge_tone(
                                edition_label(v.edition, v.install_kind),
                                BadgeTone::Neutral,
                            ))
                            .child(badge_tone(status_text, status_tone)),
                    ),
            )
            .child(primary_action);

        let hero_header: AnyElement = if is_standalone {
            header_row.into_any_element()
        } else {
            let owner = cx.weak_entity();
            kit::row_actions(
                header_row,
                "host-more",
                "更多更新操作",
                move |mut menu, _, _| {
                    let recheck = owner.clone();
                    let open_cache = owner.clone();
                    menu = menu
                        .item(kit::menu_item("重新检查", move |_, _, cx| {
                            let _ = recheck.update(cx, |s, cx| {
                                if !s.busy {
                                    submit(s, P::CheckHostUpdate, cx);
                                }
                            });
                        }))
                        .item(kit::menu_item("打开缓存目录", move |_, _, cx| {
                            let _ = open_cache.update(cx, |s, cx| {
                                if !s.busy {
                                    submit(s, P::Open(Folder::HostUpdates), cx);
                                }
                            });
                        }));
                    if has_cache {
                        let discard = owner.clone();
                        menu = menu.item(kit::menu_item("丢弃缓存", move |_, _, cx| {
                            let _ = discard.update(cx, |s, cx| {
                                if !s.busy {
                                    s.confirm(
                                        "丢弃已下载的更新缓存？之后可随时重新下载。",
                                        cx,
                                        |s, _, cx| submit(s, P::DiscardHostUpdate, cx),
                                    );
                                }
                            });
                        }));
                    }
                    menu
                },
            )
            .into_any_element()
        };

        let mut hero = card().flex_none().gap(kit::space(1.5)).child(hero_header);

        if is_downloading || is_applying {
            let stage_msg = if !self.notice.is_empty() {
                self.notice.clone()
            } else if is_downloading {
                "正在下载官方更新包…".to_owned()
            } else {
                "正在校验并准备切换新版本…".to_owned()
            };
            hero = hero.child(
                col()
                    .flex_none()
                    .w_full()
                    .gap(kit::space(1.))
                    .p(kit::space(1.5))
                    .rounded(kit::radius())
                    .bg(rgb(t.surface_subtle()))
                    .border_1()
                    .border_color(rgb(t.border_subtle()))
                    .child(
                        row()
                            .w_full()
                            .gap(kit::space(1.))
                            .child(kit::glyph("loader", t.muted, 16.))
                            .child(
                                label(stage_msg)
                                    .flex_1()
                                    .text_color(rgb(t.text))
                                    .line_clamp(2),
                            )
                            .when_some(self.desk.busy_percent, |d, pct| {
                                d.child(badge_tone(format!("{pct}%"), BadgeTone::Accent))
                            }),
                    )
                    .child(kit::progress_bar(self.desk.busy_percent)),
            );
        } else if is_checking {
            hero = hero.child(banner(
                BadgeTone::Accent,
                "正在连接官方更新源并校验签名清单…",
            ));
        } else {
            if let Some(u) = &v.host_update {
                let show_sha = self.desk.prefs_panel.show_checksum;
                let mut summary = col()
                    .flex_none()
                    .w_full()
                    .gap(kit::space(1.))
                    .p(kit::space(1.5))
                    .rounded(kit::radius())
                    .bg(rgb(t.surface_subtle()))
                    .border_1()
                    .border_color(rgb(t.border_subtle()))
                    .child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .gap(kit::space(1.))
                            .child(
                                div()
                                    .text_size(kit::font(1.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(t.text))
                                    .child(format!("v{} → v{}", api::host_version(), u.version)),
                            )
                            .when(!u.tag.is_empty(), |d| {
                                d.child(badge_tone(u.tag.clone(), BadgeTone::Neutral))
                            })
                            .child(div().flex_1())
                            .child(hint(if u.size > 0 {
                                format!("{} · {}", u.file, format_mib(u.size))
                            } else {
                                u.file.clone()
                            })),
                    );
                if u.partial_bytes > 0 && !u.ready && u.size > 0 {
                    summary = summary.child(hint(format!(
                        "已缓存 {} / {}，点击「继续下载」可断点续传",
                        format_mib(u.partial_bytes),
                        format_mib(u.size)
                    )));
                }
                if !u.notes.trim().is_empty() {
                    summary = summary.child(
                        div()
                            .min_w_0()
                            .text_size(kit::font(-1.))
                            .text_color(rgb(t.text))
                            .child(u.notes.trim().to_owned()),
                    );
                }
                if u.runtime_abi_changed {
                    summary = summary.child(banner(
                        BadgeTone::Warning,
                        "此版本变更了插件运行时接口（runtimeAbi）。重启后，在线版用户需在插件中心同步更新受影响的插件。",
                    ));
                }
                if !u.sha256.is_empty() {
                    summary = summary.child(
                        row().child(
                            kit::control(
                                "host-toggle-sha",
                                if show_sha {
                                    "收起校验摘要"
                                } else {
                                    "查看 SHA-256 校验值"
                                },
                                kit::Kind::Ghost,
                            )
                            .h(kit::height(-13))
                            .text_size(kit::font(-2.))
                            .on_click(cx.listener(|s, _, _, cx| {
                                s.desk.prefs_panel.show_checksum =
                                    !s.desk.prefs_panel.show_checksum;
                                cx.notify();
                            })),
                        ),
                    );
                    if show_sha {
                        summary = summary.child(
                            col()
                                .flex_none()
                                .w_full()
                                .gap(px(4.))
                                .p(kit::space(1.))
                                .rounded(kit::radius())
                                .bg(rgb(t.panel))
                                .border_1()
                                .border_color(rgb(t.border_subtle()))
                                .child(hint(format!("SHA-256  {}", u.sha256)))
                                .when(!u.cached_path.is_empty(), |d| {
                                    d.child(hint(format!("缓存文件  {}", u.cached_path)))
                                }),
                        );
                    }
                }
                hero = hero.child(summary);
            }
            if let Some(r) = &v.host_update_report {
                if !r.ok {
                    hero = hero.child(result(r));
                    if !is_standalone {
                        hero = hero.child(
                            row()
                                .flex_wrap()
                                .child(btn(cx, "host-retry", "重试", false, |s, _, cx| {
                                    submit(s, P::CheckHostUpdate, cx)
                                }))
                                .child(btn(
                                    cx,
                                    "host-goto-network",
                                    "前往网络与代理",
                                    false,
                                    |s, w, cx| {
                                        s.setting_section(
                                            super::Section::Other(Section::Network),
                                            w,
                                            cx,
                                        )
                                    },
                                )),
                        );
                    }
                } else if v.host_update.is_none() {
                    hero = hero.child(result(r));
                }
            } else if is_standalone && v.host_update.is_none() {
                hero = hero.child(banner(
                    BadgeTone::Neutral,
                    "当前为开发态独立运行模式，不检查或下载官方在线更新。",
                ));
            }
        }

        hero = hero.child(card_divider()).child(setting_row(
            "启动时自动检查更新",
            "后台读取官方签名清单并提醒新版本，不会自动下载或安装。",
            kit::switch(
                cx,
                "host-auto-update",
                v.auto_host_update,
                is_standalone,
                |s, on, _, cx| submit(s, P::AutoHostUpdate(on), cx),
            ),
        ));

        let startup_card = card()
            .flex_none()
            .gap(kit::space(1.))
            .child(section_title("启动与系统"))
            .child(match v.auto_start {
                Some(on) => col()
                    .flex_none()
                    .child(setting_row(
                        "开机静默启动",
                        "登录 Windows 时在后台启动当前配置并常驻系统托盘。",
                        kit::switch(cx, "prefs-startup", on, false, move |s, next, _, cx| {
                            let question = if next {
                                "为当前 Windows 用户添加豆角 2.0 启动项？\n便携包移动后需要重新设置。"
                            } else {
                                "移除当前用户的豆角 2.0 启动项？"
                            };
                            s.confirm(question, cx, move |s, _, cx| {
                                submit(s, P::AutoStart(next), cx)
                            });
                        }),
                    )),
                None => col()
                    .flex_none()
                    .gap(kit::space(1.))
                    .child(setting_row(
                        "开机静默启动",
                        "登录 Windows 时在后台启动当前配置并常驻系统托盘。",
                        kit::switch(cx, "prefs-startup-disabled", false, true, |_, _, _, _| {}),
                    ))
                    .child(banner(
                        BadgeTone::Warning,
                        "此配置暂时无法管理启动项。请检查系统策略、隔离测试配置或其他安装位置的同名启动项。",
                    )),
            });

        let chosen = !v.package.is_empty();
        let expanded = self.desk.prefs_panel.offline_expanded;
        let mut offline_card = card().flex_none().gap(kit::space(1.)).child(
            kit::interactive(
                row()
                    .id("offline-update-toggle")
                    .w_full()
                    .justify_between()
                    .rounded(kit::radius())
                    .py(px(2.))
                    .gap(kit::space(1.))
                    .child(
                        row()
                            .flex_1()
                            .gap(kit::space(1.))
                            .child(section_title("离线便携包更新"))
                            .child(badge_tone(
                                if chosen { "已选择" } else { "备用" },
                                BadgeTone::Neutral,
                            )),
                    )
                    .child(kit::glyph(
                        if expanded {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        t.muted,
                        16.,
                    )),
            )
            .on_click(cx.listener(|s, _, _, cx| {
                s.desk.prefs_panel.offline_expanded = !s.desk.prefs_panel.offline_expanded;
                cx.notify();
            })),
        );

        if expanded {
            offline_card = offline_card.child(card_divider());
            if is_setup {
                offline_card = offline_card.child(banner(
                    BadgeTone::Warning,
                    "当前为安装版（Setup），已禁用离线便携包 ZIP 直接覆盖安装。请使用上方官方在线更新，或运行新版 Setup.exe 原位升级。",
                ));
            }
            let (pkg_tone, pkg_status) = match v.update.as_ref() {
                Some(r) if r.ok => (BadgeTone::Success, "校验通过"),
                Some(_) => (BadgeTone::Danger, "校验未通过"),
                None if chosen => (BadgeTone::Accent, "待检查"),
                None => (BadgeTone::Neutral, "未选择"),
            };
            let pkg_detail = if chosen {
                v.package.as_str()
            } else {
                "选择本地豆角 2.x 便携包 ZIP，比较版本号并校验包内签名清单。"
            };
            let pkg_action: AnyElement = if chosen && is_setup {
                kit::control(
                    "package-install-disabled",
                    "安装并切换",
                    kit::Kind::Disabled,
                )
                .into_any_element()
            } else if chosen {
                btn(cx, "package-install", "安装并切换", true, |s, _, cx| {
                    let file = &s.desk.prefs.package;
                    s.confirm(
                        format!(
                            "校验发行签名并原位更新当前程序目录？\n\n{file}\n\n请先保存工作。验证通过后将请求退出所有插件，仅替换受管文件并保留现有路径、快捷方式、配置与数据；若切换失败将自动回滚。"
                        ),
                        cx,
                        |s, _, cx| submit(s, P::InstallUpdate, cx),
                    );
                })
                .into_any_element()
            } else {
                btn(cx, "package-pick", "选择便携包", true, |s, _, cx| {
                    s.pick(Pick::Open, cx, |s, p, _, cx| {
                        submit(s, P::Package(Some(p)), cx)
                    })
                })
                .into_any_element()
            };
            let pkg_row = status_row(
                "offline-pkg-row",
                if chosen {
                    "已选便携包"
                } else {
                    "离线便携包 ZIP"
                },
                pkg_detail,
                pkg_tone,
                pkg_status,
                Some(pkg_action),
            );
            let owner = cx.weak_entity();
            offline_card = offline_card.child(kit::row_actions(
                pkg_row,
                "offline-pkg-actions",
                "离线包操作",
                move |mut menu, _, _| {
                    let pick_owner = owner.clone();
                    menu = menu.item(kit::menu_item(
                        if chosen {
                            "重新选择便携包"
                        } else {
                            "选择便携包"
                        },
                        move |_, _, cx| {
                            let _ = pick_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.pick(Pick::Open, cx, |s, p, _, cx| {
                                        submit(s, P::Package(Some(p)), cx)
                                    });
                                }
                            });
                        },
                    ));
                    if chosen {
                        let recheck = owner.clone();
                        let open_dir = owner.clone();
                        let clear = owner.clone();
                        menu = menu
                            .item(kit::menu_item("重新检查", move |_, _, cx| {
                                let _ = recheck.update(cx, |s, cx| {
                                    if !s.busy {
                                        submit(s, P::CheckUpdate, cx);
                                    }
                                });
                            }))
                            .item(kit::menu_item("打开所在目录", move |_, _, cx| {
                                let _ = open_dir.update(cx, |s, cx| {
                                    if !s.busy {
                                        submit(s, P::Open(Folder::Updates), cx);
                                    }
                                });
                            }))
                            .item(kit::menu_item("清除选择", move |_, _, cx| {
                                let _ = clear.update(cx, |s, cx| {
                                    if !s.busy {
                                        submit(s, P::Package(None), cx);
                                    }
                                });
                            }));
                    }
                    menu
                },
            ));
            if let Some(r) = &v.update {
                offline_card = offline_card.child(result(r));
            }
            if chosen {
                offline_card = offline_card.child(setting_row(
                    "打开窗口时检查此便携包",
                    "仅在本地比较版本号与清单，不会联网。",
                    kit::switch(
                        cx,
                        "package-auto",
                        v.auto_check,
                        false,
                        move |s, next, _, cx| submit(s, P::AutoCheck(next), cx),
                    ),
                ));
            }
            offline_card = offline_card.child(hint(
                "旧包仅可检查。安装要求同一发布密钥签名、完整文件清单和更高的 2.x 版本。",
            ));
        }

        page.child(
            page_container(780.)
                .child(hero)
                .child(startup_card)
                .child(offline_card),
        )
    }

    fn media_source(&self, cx: &mut Ctx) -> Div {
        let panel = &self.desk.prefs_panel;
        block("从可信来源下载", "提供独立版 ffmpeg.exe 的 HTTPS 直链和 SHA-256。校验成功后保存在当前配置，程序不会自动运行。")
            .child(row().child(btn(cx,"ff-official","从 ffmpeg-static 安装",true,|s,_,cx|{
                s.confirm("从 GitHub 的 eugeneware/ffmpeg-static 项目下载 Windows x64 组件？优先使用最新正式版，发布接口不可用时使用预先核验的 b6.1.1。将访问 api.github.com、github.com 和 release-assets.githubusercontent.com。核对发布摘要及程序格式后设为当前组件，不会自动执行。",cx,|s,_,cx|submit(s,P::OfficialMedia,cx))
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
}
