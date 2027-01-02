use super::*;
pub(super) fn stack() -> Div {
    col().flex_1().gap(kit::space(1.5))
}
pub(super) fn hint(t: impl Into<SharedString>) -> Div {
    label(t).text_size(kit::font(-2.))
}
pub(super) use kit::{
    badge, badge_tone, banner, card_divider, page_container, section_title, setting_row,
    status_row, BadgeTone,
};
pub(super) fn segmented(
    cx: &Ctx,
    id: impl Into<SharedString>,
    items: impl IntoIterator<Item = impl Into<SharedString>>,
    active: usize,
    on_change: impl Fn(&mut Desktop, usize, &mut Window, &mut Ctx) + 'static,
) -> Div {
    kit::segmented(cx, id, items, active, on_change)
}
pub(super) fn switch(
    cx: &Ctx,
    id: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut Desktop, bool, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    kit::switch(cx, id, checked, disabled, on_toggle)
}
pub(super) fn checkbox(
    cx: &Ctx,
    id: impl Into<SharedString>,
    caption: impl Into<SharedString>,
    checked: bool,
    disabled: bool,
    on_toggle: impl Fn(&mut Desktop, bool, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    kit::checkbox(cx, id, caption, checked, disabled, on_toggle)
}
pub(super) fn select(
    cx: &Ctx,
    id: impl Into<ElementId>,
    current: impl Into<SharedString>,
    items: impl IntoIterator<Item = impl Into<SharedString>>,
    active: Option<usize>,
    on_select: impl Fn(&mut Desktop, usize, &mut Window, &mut Ctx) + 'static,
) -> impl IntoElement {
    kit::select(cx, id, current, items, active, on_select)
}
pub(super) fn stepper(
    cx: &Ctx,
    id: impl Into<SharedString>,
    value: impl Into<SharedString>,
    can_dec: bool,
    can_inc: bool,
    on_step: impl Fn(&mut Desktop, i32, &mut Window, &mut Ctx) + 'static,
) -> Div {
    kit::stepper(cx, id, value, can_dec, can_inc, on_step)
}
pub(super) fn ghost_tool(
    cx: &Ctx,
    id: impl Into<SharedString>,
    icon: &'static str,
    caption: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    action: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> Stateful<Div> {
    kit::tool(cx, id, icon, caption, hint, kit::ActionStyle::Ghost, action)
}
pub(super) fn small(
    cx: &Ctx,
    id: impl Into<SharedString>,
    t: impl Into<SharedString>,
    active: bool,
    f: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> impl IntoElement {
    kit::control(id, t, kit::Kind::Tab(active)).on_click(cx.listener(move |s, _, w, cx| {
        if !s.busy_ui() {
            f(s, w, cx)
        }
    }))
}
pub(super) fn rail() -> Div {
    col()
        .w(px(192.))
        .min_w(px(192.))
        .flex_none()
        .p_4()
        .gap_2()
        .bg(rgb(kit::tokens().sidebar))
        .border_r_1()
        .border_color(rgb(kit::tokens().border))
}
pub(super) fn side(
    cx: &Ctx,
    id: impl Into<SharedString>,
    t: impl Into<SharedString>,
    active: bool,
    f: impl Fn(&mut Desktop, &mut Window, &mut Ctx) + 'static,
) -> impl IntoElement {
    kit::control(id, t, kit::Kind::Navigation(active)).on_click(cx.listener(move |s, _, w, cx| {
        if !s.busy_ui() {
            f(s, w, cx)
        }
    }))
}
impl Desktop {
    pub(super) fn go(&mut self, page: Page, w: &mut Window, cx: &mut Ctx) {
        if self.busy {
            return;
        }
        let dest = match page {
            Page::Plugins => Some(None),
            Page::Files if !cfg!(feature = "files") => Some(Some("file-workspace")),
            Page::Editor if !cfg!(feature = "markdown") => Some(Some("markdown-editor")),
            Page::Settings if !cfg!(feature = "settings") => Some(Some("settings")),
            Page::Legacy => Some(Some("dev-toys")),
            _ => None,
        };
        if let Some(id) = dest {
            if let Err(e) = dj_plugin_service::open(id) {
                self.alert(e.to_string(), cx)
            }
            return;
        }
        #[cfg(feature = "knowledge")]
        let dirty_compose =
            self.desk.page == Page::Compose && self.desk.filters_panel.compose_dirty;
        #[cfg(not(feature = "knowledge"))]
        let dirty_compose = false;
        if dirty_compose && page != Page::Compose {
            self.confirm(
                "离开后未提交的表单将被清空，继续？",
                cx,
                move |s, w, cx| s.navigate(page, w, cx),
            );
            return;
        }
        self.navigate(page, w, cx)
    }
    pub(super) fn navigate(&mut self, page: Page, w: &mut Window, cx: &mut Ctx) {
        match page {
            #[cfg(feature = "files")]
            Page::Files => self.browse(self.desk.files.dir.clone(), cx),
            #[cfg(feature = "markdown")]
            Page::Editor => {
                self.desk.page = Page::Editor;
                cx.notify()
            }
            #[cfg(feature = "knowledge")]
            Page::Library => {
                self.set("query", "", w, cx);
                self.list_notes(Filter::All, 0, cx)
            }
            Page::Ask => self.request(Op::Knowledge(K::Chats), Some(Page::Ask), cx),
            Page::Capture | Page::KnowledgeSettings => self.request(
                Op::Capture(Box::new(dj_studio::capture::Op::Refresh)),
                Some(page),
                cx,
            ),
            Page::Records | Page::Timeline => {
                use dj_studio::records::{Mode, Op as R, Query};
                let q = if page == Page::Timeline {
                    R::Browse(Query {
                        mode: Mode::Timeline,
                        ..Default::default()
                    })
                } else {
                    R::Refresh
                };
                self.request(Op::Records(Box::new(q)), Some(page), cx)
            }
            Page::Agents => self.request(
                Op::Agents(Box::new(dj_studio::agents::Op::Refresh)),
                Some(page),
                cx,
            ),
            Page::Connections => self.request(
                Op::Sources(Box::new(dj_studio::sources::Op::Refresh)),
                Some(page),
                cx,
            ),
            Page::Settings => self.request(Op::Settings, Some(page), cx),

            _ => {
                self.desk.page = page;
                cx.notify()
            }
        }
    }
    pub(crate) fn studio_view(&mut self, cx: &mut Ctx) -> impl IntoElement {
        let p = self.desk.page;
        let header = if crate::dock::managed() {
            div()
        } else {
            let mut header = row()
                .px_5()
                .h(px(62.))
                .border_b_1()
                .border_color(rgb(kit::tokens().border))
                .flex_none()
                .child(title("豆角"))
                .child(hint("2.0"))
                .child(div().w(px(16.)));
            for app in dj_plugin_service::apps() {
                let on = app.id == dj_plugin_service::ID;
                let id = app.id;
                header = header.child(small(cx, id.clone(), app.title, on, move |s, _, cx| {
                    if !on {
                        if let Err(e) = dj_plugin_service::open(Some(&id)) {
                            s.alert(e.to_string(), cx)
                        }
                    }
                }))
            }
            header = header.child(div().flex_1()).child(small(
                cx,
                "catalog",
                "插件中心",
                false,
                |s, w, cx| s.return_to_desk(w, cx),
            ));
            header
        };
        #[cfg(feature = "knowledge")]
        let content = self.library_view(cx).into_any_element();
        #[cfg(feature = "files")]
        let content = self.files_view(cx).into_any_element();
        #[cfg(feature = "markdown")]
        let content = self.editor_view(cx).into_any_element();
        #[cfg(feature = "settings")]
        let content = self.settings_view(cx).into_any_element();
        #[cfg(feature = "tools")]
        let content = div().into_any_element();
        #[cfg(feature = "downloader")]
        let content = self.downloader_view(cx).into_any_element();
        #[cfg(feature = "samba")]
        let content = self.samba_view(cx).into_any_element();
        #[cfg(feature = "album")]
        let content = self.album_view(cx).into_any_element();
        #[cfg(feature = "clips")]
        let content = self.clips_view(cx).into_any_element();
        #[cfg(feature = "lan")]
        let content = self.lan_view(cx).into_any_element();
        #[cfg(feature = "picture")]
        let content = self.picture_view(cx).into_any_element();
        #[cfg(feature = "stash")]
        let content = self.stash_view(cx).into_any_element();
        #[cfg(feature = "assist")]
        let content = self.assist_view(cx).into_any_element();
        #[cfg(feature = "analyzer")]
        let content = self.analyzer_view(cx).into_any_element();
        #[cfg(feature = "storage")]
        let content = self.storage_view(cx).into_any_element();
        #[cfg(feature = "recorder")]
        let content = self.recorder_view(cx).into_any_element();

        let notice = if self.notice.is_empty() {
            if p == Page::Editor && self.desk.op.is_some() {
                "Enter   确认名称      Esc   取消"
            } else if p == Page::Editor && self.desk.doc.is_none() {
                "Ctrl + N   新建      Ctrl + O   打开      Ctrl + F   搜索"
            } else if p == Page::Editor {
                "Ctrl + S   保存      Ctrl + F   查找      Ctrl + B   加粗"
            } else {
                "本地存储   ·   独立配置"
            }
            .to_owned()
        } else {
            self.notice.clone()
        };
        kit::root()
            .flex()
            .flex_col()
            .on_key_down(cx.listener(|s, e: &KeyDownEvent, w, cx| {
                if crate::dock::shortcut(w, e) {
                    w.prevent_default();
                    return;
                }
                #[cfg(feature = "samba")]
                if !s.busy {
                    if e.keystroke.modifiers.alt && e.keystroke.key == "up" {
                        s.smb_navigate_up(cx);
                        w.prevent_default();
                        return;
                    }
                    if e.keystroke.key == "escape" && s.smb_handle_escape(cx) {
                        w.prevent_default();
                        return;
                    }
                }
                #[cfg(feature = "album")]
                if !s.busy && e.keystroke.key == "escape" && s.album_handle_escape(cx) {
                    w.prevent_default();
                    return;
                }
                #[cfg(feature = "markdown")]
                if !s.busy
                    && s.desk.page == Page::Editor
                    && e.keystroke.key == "escape"
                    && s.dismiss_document_panel(w, cx)
                {
                    w.prevent_default();
                    return;
                }
                #[cfg(feature = "knowledge")]
                if !s.busy_ui() {
                    if e.keystroke.modifiers.alt && e.keystroke.key == "left" {
                        if s.kb_shortcut_back(w, cx) {
                            w.prevent_default();
                            return;
                        }
                    }
                    if e.keystroke.key == "escape" && s.kb_shortcut_escape(cx) {
                        w.prevent_default();
                        return;
                    }
                }
                if !e.keystroke.modifiers.control || s.busy_ui() {
                    return;
                }
                if e.keystroke.key == "," {
                    s.go(Page::Settings, w, cx);
                    w.prevent_default();
                    return;
                }
                #[cfg(feature = "knowledge")]
                if s.kb_shortcut_ctrl(e.keystroke.key.as_str(), w, cx) {
                    w.prevent_default();
                    return;
                }
                #[cfg(feature = "markdown")]
                if s.desk.page == Page::Editor {
                    match e.keystroke.key.as_str() {
                        "n" => s.begin_document_name(Name::New, w, cx),
                        "o" => s.open_external_document(cx),
                        "f" if s.desk.doc.is_none() || s.desk.pane == Pane::Documents => {
                            s.desk.fields["files"].update(cx, |f, cx| {
                                f.focus(w, cx);
                                f.select_all(w, cx)
                            });
                        }
                        "s" if s.desk.doc.is_some() => s.save(cx),
                        "f" => {
                            s.desk.pane = Pane::Find;
                            s.desk.fields["find"].update(cx, |f, cx| f.focus(w, cx));
                            cx.notify()
                        }
                        "b" if s.desk.doc.is_some() && s.desk.op.is_none() => {
                            s.markup(dj_markdown::Command::Bold, w, cx)
                        }
                        "i" if s.desk.doc.is_some() && s.desk.op.is_none() => {
                            s.markup(dj_markdown::Command::Italic, w, cx)
                        }
                        _ => return,
                    }
                    w.prevent_default()
                }
                #[cfg(feature = "files")]
                if s.desk.page == Page::Files && e.keystroke.key == "n" {
                    s.begin_name(Name::New, w, cx)
                }
            }))
            .child(header)
            .when(!self.error.is_empty(), |root| {
                let err_text = self.error.clone();
                let err_copy = err_text.clone();
                root.child(
                    div()
                        .flex_none()
                        .w_full()
                        .px_4()
                        .py(kit::space(0.75))
                        .bg(rgb(kit::tokens().panel))
                        .border_b_1()
                        .border_color(rgb(kit::tokens().border_subtle()))
                        .child(
                            banner(BadgeTone::Danger, err_text)
                                .child(
                                    kit::control("error-copy", "复制", kit::Kind::Tab(false))
                                        .on_click(cx.listener(move |s, _, _, cx| {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                err_copy.clone(),
                                            ));
                                            s.notice = "已复制错误信息".into();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    kit::control("error-dismiss", "关闭", kit::Kind::Tab(false))
                                        .on_click(cx.listener(|s, _, _, cx| {
                                            s.error.clear();
                                            s.warning = false;
                                            cx.notify();
                                        })),
                                ),
                        ),
                )
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(content)
                    .when(self.busy_ui() && self.desk.busy_visible, |v| {
                        v.child(kit::progress_bar(self.desk.busy_percent))
                    }),
            )
            .child(
                kit::status(notice, self.busy_ui(), self.warning)
                    .when_some(
                        self.busy_ui()
                            .then_some(self.desk.busy_percent)
                            .flatten(),
                        |v, pct| v.child(badge(format!("{pct}%"))),
                    )
                    .when(self.desk.cancellable && self.busy_ui(), |v| {
                        v.child(
                            kit::control("cancel-op", "停止", kit::Kind::Button).on_click(
                                cx.listener(|s, _, _, cx| {
                                    let _ = s.tx.send(Client::Cancel);
                                    s.notice = "正在取消…".into();
                                    cx.notify();
                                }),
                            ),
                        )
                    })
                    .when(!self.busy_ui(), |bar| {
                        bar.child(hint(format!("配置   {}", self.desk.shelf.profile)).line_clamp(1))
                    }),
            )
    }
}
