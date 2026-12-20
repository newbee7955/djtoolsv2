use super::*;

#[derive(Clone, Copy)]
enum ProfileAction {
    Connect,
    Disconnect,
    Edit,
    Remove,
}

impl Desktop {
    fn smb_run_profile_action(
        &mut self,
        id: &str,
        action: ProfileAction,
        w: &mut Window,
        cx: &mut Ctx,
    ) {
        if self.busy || self.desk.smb.conn_status == ConnStatus::Connecting {
            return;
        }
        let Some(prof) = self.desk.smb.profiles.iter().find(|p| p.id == id).cloned() else {
            return;
        };
        match action {
            ProfileAction::Connect => self.smb_connect_if_idle(id, cx),
            ProfileAction::Disconnect => {
                if self.smb_connected(id) {
                    self.smb_dispatch(SmbOp::Disconnect { id: id.into() }, cx)
                }
            }
            ProfileAction::Edit => self.smb_open_edit_profile(prof, w, cx),
            ProfileAction::Remove => {
                let target = prof.id;
                let message = format!(
                    "删除连接「{}」？将断开该连接并撤销串流授权。共享中的文件会保留。",
                    prof.name
                );
                self.confirm(message, cx, move |s, _, cx| {
                    s.smb_dispatch(SmbOp::DeleteProfile { id: target.clone() }, cx)
                });
            }
        }
    }

    fn smb_connected(&self, id: &str) -> bool {
        let smb = &self.desk.smb;
        smb.active_profile_id.as_deref() == Some(id) && smb.conn_status == ConnStatus::Connected
    }

    fn smb_connect_if_idle(&mut self, id: &str, cx: &mut Ctx) {
        if !self.busy
            && !self.smb_connected(id)
            && self.desk.smb.conn_status != ConnStatus::Connecting
        {
            self.smb_dispatch(SmbOp::Connect { id: id.into() }, cx);
        }
    }

    pub(super) fn smb_sidebar(&self, cx: &mut Ctx) -> Div {
        let smb = &self.desk.smb;
        let p = &self.desk.smb_panel;
        let active_id = smb.active_profile_id.as_deref();

        let mut list = col()
            .id("smb-profile-list")
            .flex_1()
            .overflow_y_scrollbar()
            .gap_2();
        let t = kit::tokens();
        if smb.profiles.is_empty() {
            list = list.child(hint("还没有连接，点击上方「新增」添加共享。").p_2());
        }
        for prof in &smb.profiles {
            let id = prof.id.clone();
            let active = active_id == Some(id.as_str());
            let connected = active && smb.conn_status == ConnStatus::Connected;
            let pending = smb.conn_status == ConnStatus::Connecting;
            let (color, status) = match (&smb.conn_status, active) {
                (ConnStatus::Connected, true) => (t.success, "已连接"),
                (ConnStatus::Connecting, true) => (t.warning, "正在连接"),
                (ConnStatus::Error(_), true) => (t.danger, "连接失败，点击重试"),
                _ => (t.muted, "点击连接"),
            };
            let addr = format!(
                "{}:{}/{}",
                prof.config.host, prof.config.port, prof.config.share
            );
            let tip = format!("{} · {}\n{addr}", prof.name, status);
            let target = id.clone();
            let main = row()
                .id(SharedString::from(format!("smb-profile-{id}")))
                .flex_1()
                .min_w_0()
                .gap_2()
                .py_1()
                .when(!connected && !pending, |d| {
                    d.cursor_pointer()
                        .tab_index(0)
                        .focus_visible(|d| {
                            d.border_2().border_color(gpui::rgb(kit::tokens().focus))
                        })
                        .on_click(cx.listener(move |s, _, _, cx| {
                            s.smb_connect_if_idle(&target, cx);
                        }))
                })
                .child(
                    div()
                        .flex_none()
                        .size(px(8.))
                        .rounded_full()
                        .bg(gpui::rgb(color)),
                )
                .child(
                    col()
                        .flex_1()
                        .gap_1()
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(prof.name.clone()),
                        )
                        .child(hint(addr).truncate()),
                );
            let card = row()
                .id(SharedString::from(format!("smb-card-{id}")))
                .w_full()
                .flex_none()
                .gap_1()
                .pl_3()
                .pr_1()
                .py_2()
                .rounded(kit::radius())
                .border_1()
                .border_color(gpui::rgb(if active { t.accent } else { t.border }))
                .bg(gpui::rgb(if active { t.selected } else { t.panel }))
                .hover(|d| d.border_color(gpui::rgb(t.accent)))
                .child(main);
            let owner = cx.weak_entity();
            list = list.child(kit::row_actions(
                card,
                SharedString::from(format!("smb-more-{id}")),
                format!("管理连接 · {tip}"),
                move |menu, _, cx| {
                    let Some(view) = owner.upgrade() else {
                        return menu;
                    };
                    let s = view.read(cx);
                    let busy = s.busy || s.desk.smb.conn_status == ConnStatus::Connecting;
                    let item = |label: &'static str, action: ProfileAction| {
                        let owner = owner.clone();
                        let id = id.clone();
                        kit::menu_item(label, move |_, w, cx| {
                            let _ = owner
                                .update(cx, |s, cx| s.smb_run_profile_action(&id, action, w, cx));
                        })
                        .disabled(busy)
                    };
                    menu.item(if s.smb_connected(&id) {
                        item("断开连接", ProfileAction::Disconnect)
                    } else {
                        item("连接", ProfileAction::Connect)
                    })
                    .item(item("编辑配置", ProfileAction::Edit))
                    .separator()
                    .item(item("删除配置…", ProfileAction::Remove))
                },
            ));
        }

        let active_transfers = smb
            .transfers
            .iter()
            .filter(|t| t.status == TransferStatus::Transferring)
            .count();

        col()
            .w(px(248.))
            .h_full()
            .flex_none()
            .bg(gpui::rgb(kit::tokens().sidebar))
            .border_r_1()
            .border_color(gpui::rgb(kit::tokens().border))
            .p_3()
            .gap_3()
            .child(
                row()
                    .justify_between()
                    .child(div().font_weight(FontWeight::BOLD).child("Samba 连接"))
                    .child(btn(cx, "smb-add-prof", "+ 新增", true, |s, w, cx| {
                        s.smb_open_new_profile(w, cx);
                    })),
            )
            .child(list)
            .child(
                col()
                    .pt_2()
                    .border_t_1()
                    .border_color(gpui::rgb(kit::tokens().border))
                    .gap_2()
                    .child(btn(
                        cx,
                        "smb-toggle-transfers",
                        if p.show_transfers {
                            format!("收起传输队列 ({})", smb.transfers.len())
                        } else if active_transfers > 0 {
                            format!("传输队列（{} 进行中）", active_transfers)
                        } else {
                            format!("传输队列 ({})", smb.transfers.len())
                        },
                        active_transfers > 0,
                        |s, _, cx| {
                            s.desk.smb_panel.show_transfers = !s.desk.smb_panel.show_transfers;
                            cx.notify();
                        },
                    ))
                    .child(btn(
                        cx,
                        "smb-open-dl-dir",
                        "打开下载目录",
                        false,
                        |s, _, cx| {
                            s.smb_dispatch(SmbOp::OpenDownloadDir, cx);
                        },
                    )),
            )
    }
}

use gpui::component::scroll::ScrollableElement as _;
