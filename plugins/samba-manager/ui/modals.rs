use super::*;
use dj_studio::samba::SambaProfileDraft;
use gpui::component::scroll::ScrollableElement as _;

impl Desktop {
    pub(super) fn smb_open_new_profile(&mut self, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        p.editing_profile_id = None;
        p.clear_password_field(w, cx);
        for (k, val) in [
            ("name", "家庭 NAS"),
            ("host", ""),
            ("port", "445"),
            ("share", ""),
            ("base_path", ""),
            ("username", ""),
            ("domain", ""),
        ] {
            p.profile_fields[k].update(cx, |f, cx| f.set_value(val.to_string(), w, cx));
        }
        self.desk.smb.test_report = None;
        p.modal = ModalKind::Profile;
        cx.notify();
    }

    pub(super) fn smb_open_edit_profile(
        &mut self,
        prof: SambaProfileView,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        let p = &mut self.desk.smb_panel;
        p.editing_profile_id = Some(prof.id);
        p.clear_password_field(w, cx);
        let port_str = prof.config.port.to_string();
        for (k, val) in [
            ("name", prof.name.as_str()),
            ("host", prof.config.host.as_str()),
            ("port", port_str.as_str()),
            ("share", prof.config.share.as_str()),
            ("base_path", prof.config.base_path.as_str()),
            ("username", prof.config.username.as_str()),
            ("domain", prof.config.domain.as_str()),
        ] {
            p.profile_fields[k].update(cx, |f, cx| f.set_value(val.to_string(), w, cx));
        }
        self.desk.smb.test_report = None;
        p.modal = ModalKind::Profile;
        cx.notify();
    }

    pub(super) fn smb_open_mkdir(&mut self, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        p.modal = ModalKind::Mkdir;
        p.modal_name_input.update(cx, |f, cx| {
            f.set_placeholder("输入新文件夹名称", w, cx);
            f.set_value(String::new(), w, cx);
            f.focus(w, cx);
        });
        cx.notify();
    }

    pub(super) fn smb_open_rename(&mut self, ent: SambaEntry, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.smb_panel;
        p.rename_target_path = ent.path;
        p.modal = ModalKind::Rename;
        p.modal_name_input.update(cx, |f, cx| {
            f.set_placeholder("输入新名称", w, cx);
            f.set_value(ent.name, w, cx);
            f.focus(w, cx);
        });
        cx.notify();
    }

    pub(super) fn smb_submit_name_modal(&mut self, cx: &mut Ctx) {
        let Some(pid) = self.desk.smb.active_profile_id.clone() else {
            return;
        };
        let value = self
            .desk
            .smb_panel
            .modal_name_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if value.is_empty() {
            self.alert("名称不能为空", cx);
            return;
        }
        let kind = self.desk.smb_panel.modal;
        self.desk.smb_panel.modal = ModalKind::None;
        match kind {
            ModalKind::Mkdir => {
                let parent = self.desk.smb.current_path.clone();
                self.smb_dispatch(
                    SmbOp::CreateDir {
                        profile_id: pid,
                        parent_path: parent,
                        name: value,
                    },
                    cx,
                );
            }
            ModalKind::Rename => {
                let old_path = self.desk.smb_panel.rename_target_path.clone();
                self.smb_dispatch(
                    SmbOp::RenameItem {
                        profile_id: pid,
                        old_path,
                        new_name: value,
                    },
                    cx,
                );
            }
            _ => {}
        }
    }

    fn read_profile_draft(&self, cx: &App) -> Result<(String, SambaProfileDraft), String> {
        let f = &self.desk.smb_panel.profile_fields;
        let get = |k: &str| f[k].read(cx).value().to_string();
        let host = get("host").trim().to_string();
        let share = get("share").trim().to_string();
        if host.is_empty() {
            return Err("请输入主机地址".into());
        }
        if share.is_empty() {
            return Err("请输入共享文件夹名称".into());
        }
        let port_raw = get("port").trim().to_string();
        let port: u16 = if port_raw.is_empty() {
            445
        } else {
            port_raw
                .parse::<u16>()
                .ok()
                .filter(|p| *p > 0)
                .ok_or_else(|| "端口号须为 1 – 65535 的整数".to_string())?
        };
        let pw = get("password");
        Ok((
            get("name"),
            SambaProfileDraft {
                host,
                port,
                share,
                base_path: get("base_path"),
                username: get("username"),
                password: (!pw.is_empty()).then_some(pw),
                domain: get("domain"),
            },
        ))
    }

    pub(super) fn smb_modal_overlay(&self, cx: &mut Ctx) -> Div {
        let p = &self.desk.smb_panel;
        let body = match p.modal {
            ModalKind::None => return div(),
            ModalKind::SyncRule => self.smb_sync_rule_modal(cx),
            ModalKind::SyncDryRun => self.smb_sync_dry_run_modal(cx),
            ModalKind::Profile => {
                let f = &p.profile_fields;
                let report = self.desk.smb.test_report.clone();
                let retained = self.desk.smb.profiles.iter().any(|profile| {
                    Some(&profile.id) == p.editing_profile_id.as_ref()
                        && profile.config.has_password
                });
                card()
                    .w(px(560.))
                    .max_w_full()
                    .gap_3()
                    .child(title(if p.editing_profile_id.is_some() {
                        "编辑 Samba 连接"
                    } else {
                        "新增 Samba 连接"
                    }))
                    .child(
                        col()
                            .gap_1()
                            .child(hint("连接显示名称"))
                            .child(kit::input(&f["name"])),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(hint("主机 IP / 域名 *"))
                                    .child(kit::input(&f["host"])),
                            )
                            .child(
                                col()
                                    .w(px(110.))
                                    .gap_1()
                                    .child(hint("端口 (默认 445)"))
                                    .child(kit::input(&f["port"])),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(hint("共享名 (Share) *"))
                                    .child(kit::input(&f["share"])),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(hint("起始子路径 (可选)"))
                                    .child(kit::input(&f["base_path"])),
                            ),
                    )
                    .child(
                        row()
                            .gap_2()
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(hint("用户名 (匿名留空)"))
                                    .child(kit::input(&f["username"])),
                            )
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(hint(if retained {
                                        "密码（已保存）"
                                    } else {
                                        "密码（未保存）"
                                    }))
                                    .child(kit::input(&f["password"])),
                            ),
                    )
                    .child(
                        col()
                            .gap_1()
                            .child(hint(
                                "本地账号的域留空。域账号可填 域\\用户名，或在此单独填写域。",
                            ))
                            .child(kit::input(&f["domain"])),
                    )
                    .when(retained, |d| {
                        d.child(hint(
                            "原连接密码留空保留。更改主机、端口、共享名、用户名或域后请重新输入。",
                        ))
                    })
                    .when_some(report, |d, (ok, msg)| {
                        d.child(
                            div()
                                .p_3()
                                .rounded(kit::radius())
                                .bg(gpui::rgb(if ok {
                                    kit::tokens().selected
                                } else {
                                    kit::warning_bg()
                                }))
                                .text_size(kit::font(-1.))
                                .text_color(gpui::rgb(if ok {
                                    kit::tokens().accent
                                } else {
                                    kit::tokens().danger
                                }))
                                .child(msg),
                        )
                    })
                    .child(
                        row()
                            .gap_2()
                            .child(btn(cx, "smb-m-test", "测试连接", false, |s, _, cx| match s
                                .read_profile_draft(cx)
                            {
                                Ok((_, config)) => {
                                    let id = s.desk.smb_panel.editing_profile_id.clone();
                                    s.smb_dispatch(SmbOp::TestConnection { id, config }, cx);
                                }
                                Err(msg) => s.alert(msg, cx),
                            }))
                            .child(div().flex_1())
                            .child(btn(cx, "smb-m-cancel", "取消", false, |s, w, cx| {
                                s.desk.smb_panel.clear_password_field(w, cx);
                                s.desk.smb_panel.modal = ModalKind::None;
                                cx.notify();
                            }))
                            .child(btn(cx, "smb-m-save", "保存配置", true, |s, _, cx| match s
                                .read_profile_draft(cx)
                            {
                                Ok((name, config)) => {
                                    let id = s.desk.smb_panel.editing_profile_id.clone();
                                    s.smb_dispatch(SmbOp::SaveProfile { id, name, config }, cx);
                                }
                                Err(msg) => s.alert(msg, cx),
                            })),
                    )
            }
            ModalKind::Mkdir | ModalKind::Rename => {
                let heading_text = if p.modal == ModalKind::Mkdir {
                    "新建远端文件夹"
                } else {
                    "重命名条目"
                };
                card()
                    .w(px(420.))
                    .gap_3()
                    .child(title(heading_text))
                    .child(kit::input(&p.modal_name_input))
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .child(btn(cx, "smb-n-cancel", "取消", false, |s, _, cx| {
                                s.desk.smb_panel.modal = ModalKind::None;
                                cx.notify();
                            }))
                            .child(btn(cx, "smb-n-ok", "确定", true, |s, _, cx| {
                                s.smb_submit_name_modal(cx);
                            })),
                    )
            }
        };

        div()
            .absolute()
            .inset_0()
            .bg(kit::scrim())
            .flex()
            .items_center()
            .justify_center()
            .p_6()
            .child(
                col()
                    .id("smb-modal-scroll")
                    .max_h_full()
                    .min_h_0()
                    .max_w_full()
                    .overflow_y_scrollbar()
                    .child(body.flex_none()),
            )
    }
}
