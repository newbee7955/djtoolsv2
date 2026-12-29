use super::{layout::*, *};
use dj_studio::prefs::Section as Part;
pub(super) mod ai;
pub(super) mod ai_tools;
pub(super) mod prefs;
pub(super) mod theme;
use gpui::component::scroll::ScrollableElement as _;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Section {
    General,
    Theme,
    Keys,
    Ai,
    Tools,
    Other(Part),
    Backup,
}
use Section::{Ai, Backup, General, Keys, Other, Theme, Tools};
// Group membership is shared by the tree, deep links and the page breadcrumb.
const GROUPS: [(&str, &str, &[Section]); 4] = [
    ("使用偏好", "settings", &[General, Theme, Keys]),
    ("模型与工具", "grid", &[Ai, Tools]),
    (
        "资源与组件",
        "folder",
        &[
            Other(Part::Network),
            Other(Part::Directories),
            Other(Part::Media),
            Other(Part::AlbumModels),
        ],
    ),
    (
        "系统与数据",
        "server",
        &[Other(Part::Updates), Backup, Other(Part::Security)],
    ),
];
impl Section {
    fn group(self) -> usize {
        GROUPS
            .iter()
            .position(|(_, _, items)| items.contains(&self))
            .expect("setting page missing from navigation")
    }
    fn name(self) -> &'static str {
        match self {
            General => "通用设置",
            Theme => "外观与主题",
            Keys => "快捷键",
            Ai => "AI 服务",
            Tools => "AI 工具与本地 MCP",
            Other(Part::Network) => "网络与代理",
            Other(Part::Directories) => "文件与工作目录",
            Other(Part::Media) => "FFmpeg 组件",
            Other(Part::AlbumModels) => "相册本地模型",
            Other(Part::Updates) => "版本与更新",
            Other(Part::Security) => "运行与安全",
            Backup => "数据与备份",
        }
    }
}

impl Desktop {
    pub(super) fn open_ai(&mut self, tab: usize, w: &mut Window, cx: &mut Ctx) {
        if self.desk.section == Theme {
            self.desk.theme_editor.reset(w, cx);
        }
        self.desk.collapsed[Ai.group()] = false;
        self.desk.section = Ai;
        self.ai_tab(tab, cx);
        self.go(Page::Settings, w, cx)
    }
    pub(super) fn setting_section(&mut self, section: Section, w: &mut Window, cx: &mut Ctx) {
        if section != Ai {
            self.clear_ai_secrets(w, cx);
        }
        if self.desk.section == Backup && section != Backup {
            self.forget_passwords(w, cx);
        }
        if section != self.desk.section && (section == Theme || self.desk.section == Theme) {
            self.desk.theme_editor.reset(w, cx);
        }
        self.desk.collapsed[section.group()] = false;
        self.desk.section = section;
        self.notice.clear();
        self.warning = false;
        if section == Ai {
            self.request(Op::Ai(Box::new(dj_studio::ai::Op::Refresh)), None, cx)
        }
        if section == Tools {
            self.request(Op::Tools(Box::new(dj_studio::tools::Op::Refresh)), None, cx)
        }
        cx.notify()
    }
    pub(super) fn set_options(&mut self, opts: Options, cx: &mut Ctx) {
        self.request(Op::Configure(opts), None, cx);
    }
    fn general_settings(&self, cx: &mut Ctx) -> Div {
        let options = self.desk.options;
        let colors = self.quick_themes(cx);
        let mut homes = row().flex_wrap();
        for (i, (home, t)) in [
            (Home::Files, "文件工作区"),
            (Home::Library, "知识库"),
            (Home::Ask, "知识库 · AI 问答"),
            (Home::Plugins, "插件中心"),
        ]
        .into_iter()
        .enumerate()
        {
            homes = homes.child(btn(
                cx,
                format!("home-{i}"),
                t,
                home == options.home,
                move |s, _, cx| s.set_options(Options { home, ..options }, cx),
            ))
        }
        col()
            .gap_4()
            .flex_none()
            .child(
                card()
                    .flex_none()
                    .child(
                        row()
                            .flex_wrap()
                            .child(title("外观"))
                            .child(div().flex_1())
                            .child(btn(
                                cx,
                                "customize-theme",
                                "外观与主题",
                                false,
                                |s, w, cx| s.setting_section(Theme, w, cx),
                            )),
                    )
                    .child(colors),
            )
            .child(
                card()
                    .flex_none()
                    .child(title("打开窗口时"))
                    .child(homes)
                    .child(hint("关闭窗口会保留托盘服务，右键托盘图标可完全退出。")),
            )
            .child(
                card().flex_none().child(title("Markdown 默认视图")).child(
                    row()
                        .child(btn(
                            cx,
                            "default-split",
                            "双栏预览",
                            !options.source_only,
                            move |s, _, cx| {
                                s.set_options(
                                    Options {
                                        source_only: false,
                                        ..options
                                    },
                                    cx,
                                )
                            },
                        ))
                        .child(btn(
                            cx,
                            "default-source",
                            "源码",
                            options.source_only,
                            move |s, _, cx| {
                                s.set_options(
                                    Options {
                                        source_only: true,
                                        ..options
                                    },
                                    cx,
                                )
                            },
                        )),
                ),
            )
            .child(hint(format!(
                r"数据目录  %LOCALAPPDATA%\Doujiao2\profiles\{}",
                self.desk.shelf.profile
            )))
            .when(self.desk.shelf.profile == "default", |page| {
                page.child(hint("以前使用 stable9？请退出并备份原配置，再运行 dj-core.exe --profile stable9。原插件可能随包升级，两套资料不会合并。"))
            })
    }
    fn shortcuts(&self, cx: &mut Ctx) -> Div {
        let options = self.desk.options;
        let mut hot = row().flex_wrap();
        for (i, key) in [
            Shortcut::Off,
            Shortcut::CtrlAltD,
            Shortcut::CtrlShiftSpace,
            Shortcut::AltSpace,
        ]
        .into_iter()
        .enumerate()
        {
            hot = hot.child(btn(
                cx,
                format!("wake{i}"),
                key.label(),
                key == options.shortcut,
                move |s, _, cx| {
                    s.set_options(
                        Options {
                            shortcut: key,
                            ..options
                        },
                        cx,
                    )
                },
            ))
        }
        let mut keys = card().flex_none().child(title("窗口内快捷键"));
        for (name, key) in [
            ("应用设置", "Ctrl + ,"),
            ("快捷启动", "Ctrl + K"),
            ("折叠或展开侧栏", "Ctrl + Shift + L"),
            ("文件工作区 · 新建文档", "Ctrl + N"),
            ("编辑器 · 保存", "Ctrl + S"),
            ("编辑器 · 查找", "Ctrl + F"),
            ("加粗 / 斜体", "Ctrl + B / Ctrl + I"),
            ("知识库 · 提问或检索", "Enter"),
            ("开发者工具 · 运行", "Ctrl + Enter"),
        ] {
            keys = keys.child(
                row()
                    .child(label(name))
                    .child(div().flex_1())
                    .child(badge(key)),
            )
        }
        col()
            .flex_none()
            .gap_4()
            .child(
                card()
                    .flex_none()
                    .child(title("全局唤起豆角"))
                    .child(hot)
                    .child(label(
                    "仅在当前配置的托盘服务运行期间生效。若按键已被其他程序占用，会保留原组合。",
                )),
            )
            .child(keys)
    }
    pub(super) fn forget_passwords(&mut self, w: &mut Window, cx: &mut Ctx) {
        for (id, prompt) in [
            ("backup-pass", "至少 8 个字符的备份密码"),
            ("backup-confirm", "再次输入密码（导出时使用）"),
        ] {
            self.desk.fields.insert(
                id,
                cx.new(|cx| InputState::new(w, cx).placeholder(prompt).masked(true)),
            );
        }
    }
    fn backup(&mut self, export: bool, w: &mut Window, cx: &mut Ctx) {
        let parts = self.desk.parts;
        let mode = self.desk.restore_mode;
        if !(parts.general
            || parts.ai
            || parts.preference_groups().contains(&true)
            || parts.samba
            || parts.object_storage
            || parts.lan)
        {
            self.alert("请先选择要处理的设置", cx);
            return;
        }
        let password = self.val("backup-pass", cx);
        if password.trim().chars().count() < 8 {
            self.alert("密码至少 8 个字符", cx);
            return;
        }
        if export && password != self.val("backup-confirm", cx) {
            self.alert("两次输入的密码不一致", cx);
            return;
        }
        self.forget_passwords(w, cx);
        self.pick(
            if export {
                Pick::Save("dj2backup".into())
            } else {
                Pick::Open
            },
            cx,
            move |s, path, _, cx| {
                let op = if export {
                    Op::ExportConfig {
                        path,
                        password,
                        parts,
                    }
                } else {
                    Op::PreviewConfig {
                        path,
                        password,
                        parts,
                        mode,
                    }
                };
                s.request(op, None, cx)
            },
        )
    }
    fn backup_page(&self, cx: &mut Ctx) -> Div {
        let parts = self.desk.parts;
        let mode = self.desk.restore_mode;
        let mut select = card().flex_none().child(title("选择配置范围"));
        for (i, (name, enabled)) in [
            ("通用、快捷键和知识库偏好", parts.general),
            ("AI 模型、密钥和用途分配", parts.ai),
            ("代理地址、模式和凭据", parts.preference_groups()[0]),
            ("Samba 文件服务器连接配置", parts.samba),
            ("时光相册对象存储连接配置", parts.object_storage),
            ("局域网传输接收目录和二维码偏好", parts.lan),
            (
                "工作目录、下载目录和 FFmpeg 组件",
                parts.preference_groups()[1],
            ),
            ("离线更新包和检查偏好", parts.preference_groups()[2]),
        ]
        .into_iter()
        .enumerate()
        {
            select = select.child(row().child(label(name)).child(div().flex_1()).child(btn(
                cx,
                format!("backup{i}"),
                if enabled { "已选" } else { "选择" },
                enabled,
                move |s, _, cx| {
                    let parts = &mut s.desk.parts;
                    match i {
                        0 => parts.general = !enabled,
                        1 => parts.ai = !enabled,
                        2 => parts.proxy = Some(!enabled),
                        3 => parts.samba = !enabled,
                        4 => parts.object_storage = !enabled,
                        5 => parts.lan = !enabled,
                        6 => parts.directories = Some(!enabled),
                        _ => parts.updates = Some(!enabled),
                    }
                    cx.notify()
                },
            )))
        }
        let restore_modes = row()
            .flex_wrap()
            .child(label("导入恢复模式").flex_1())
            .child(btn(
                cx,
                "restore-mode-overwrite",
                "覆盖模式（替换选中模块）",
                mode == dj_studio::RestoreMode::Overwrite,
                |s, _, cx| {
                    s.desk.restore_mode = dj_studio::RestoreMode::Overwrite;
                    cx.notify()
                },
            ))
            .child(btn(
                cx,
                "restore-mode-merge",
                "合并模式（保留既有条目）",
                mode == dj_studio::RestoreMode::Merge,
                |s, _, cx| {
                    s.desk.restore_mode = dj_studio::RestoreMode::Merge;
                    cx.notify()
                },
            ));
        col().flex_none().gap_4().child(select).child(
            card().flex_none().child(title("加密备份与恢复"))
                .child(label("仅处理豆角 2.0 的 .dj2backup。文件包含所选凭据，请另行保存密码。恢复时只需输入一次密码，检查预览并确认后才会执行。"))
                .child(restore_modes)
                .child(self.field("backup-pass"))
                .child(self.field("backup-confirm"))
                .child(row().child(btn(cx,"export-config","导出加密备份",true,|s,w,cx|s.backup(true,w,cx)))
                    .child(btn(cx,"import-config","选择文件并预览",false,|s,w,cx|s.backup(false,w,cx))))
                .child(hint("不包含文档、知识库原文、会话、已下载模型、使用日志、插件包、MCP 令牌和开机启动授权。")))
    }
    fn settings_navigation(&self, cx: &mut Ctx) -> impl IntoElement {
        let section = self.desk.section;
        let has_update = self.desk.prefs.host_update.is_some();
        let t = kit::tokens();
        let width = px((214. + (t.font_size - 14) as f32 * 9.).clamp(196., 266.));
        let inset = kit::space(1.);
        let mut tree = col()
            .id("setting-nav")
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .gap(kit::space(1.))
            .p(inset);
        for (group, &(name, icon, items)) in GROUPS.iter().enumerate() {
            let closed = self.desk.collapsed[group];
            let current = items.contains(&section);
            let hidden_current = current && closed;
            let group_has_update = closed && has_update && items.contains(&Other(Part::Updates));
            let ink = if hidden_current {
                t.on_selected
            } else if current {
                kit::readable(t.accent)
            } else {
                t.muted
            };
            let header = kit::interactive(
                row()
                    .id(format!("setting-group-{group}"))
                    .w_full()
                    .flex_none()
                    .rounded(kit::radius())
                    .px(inset)
                    .gap(kit::space(0.85))
                    .h(kit::height(if hidden_current { 14 } else { -4 }))
                    .when(hidden_current, |v| {
                        v.bg(rgb(t.selected)).text_color(rgb(t.on_selected))
                    })
                    .child(kit::glyph(icon, ink, 18.))
                    .when(group_has_update, |d| {
                        d.child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(
                            if hidden_current {
                                t.on_selected
                            } else {
                                t.accent
                            },
                        )))
                    })
                    .child(
                        col()
                            .flex_1()
                            .child(
                                div()
                                    .text_size(kit::font(0.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .truncate()
                                    .child(name),
                            )
                            .when(hidden_current, |c| {
                                c.child(
                                    div()
                                        .text_size(kit::font(-2.))
                                        .truncate()
                                        .child(section.name()),
                                )
                            }),
                    )
                    .child(kit::glyph(
                        if closed {
                            "arrow-right"
                        } else {
                            "chevron-down"
                        },
                        ink,
                        16.,
                    )),
            )
            .on_click(cx.listener(move |s, _, _, cx| {
                s.desk.collapsed[group] = !s.desk.collapsed[group];
                cx.notify()
            }))
            .on_key_down(cx.listener(move |s, e: &KeyDownEvent, w, cx| {
                let collapse = match e.keystroke.key.as_str() {
                    "left" => true,
                    "right" => false,
                    _ => return,
                };
                s.desk.collapsed[group] = collapse;
                w.prevent_default();
                cx.stop_propagation();
                cx.notify()
            }));
            let mut group_node = col().flex_none().gap(kit::space(0.25)).child(header);
            if !closed {
                let mut leaves = col()
                    .flex_none()
                    .ml(px(9.) + inset)
                    .pl(kit::space(1.15))
                    .gap(kit::space(0.25))
                    .border_l_1()
                    .border_color(rgb(t.border));
                for (index, &item) in items.iter().enumerate() {
                    let active = item == section;
                    let show_dot = has_update && item == Other(Part::Updates);
                    leaves = leaves.child(
                        kit::control(
                            format!("settings-{group}-{index}"),
                            item.name(),
                            kit::Kind::Navigation(active),
                        )
                        .h(kit::height(-8))
                        .px(kit::space(1.25))
                        .text_size(kit::font(-1.))
                        .when(active, |d| d.border_l_2().border_color(rgb(t.accent)))
                        .when(show_dot, |d| {
                            d.justify_between().child(
                                div()
                                    .size(px(7.))
                                    .flex_none()
                                    .rounded_full()
                                    .bg(rgb(if active { t.on_selected } else { t.accent })),
                            )
                        })
                        .on_click(cx.listener(move |s, _, w, cx| {
                            if !s.busy {
                                s.setting_section(item, w, cx)
                            }
                        })),
                    );
                }
                group_node = group_node.child(leaves);
            }
            tree = tree.child(group_node);
        }
        rail()
            .w(width)
            .min_w(width)
            .p_0()
            .gap_0()
            .child(
                row()
                    .flex_none()
                    .p(kit::space(1.25))
                    .gap(kit::space(0.75))
                    .border_b_1()
                    .border_color(rgb(t.border))
                    .children([false, true].map(|collapse| {
                        let (id, text) = if collapse {
                            ("settings-collapse", "全部收起")
                        } else {
                            ("settings-expand", "全部展开")
                        };
                        kit::control(id, text, kit::Kind::Tab(false))
                            .flex_1()
                            .on_click(cx.listener(move |s, _, _, cx| {
                                s.desk.collapsed.fill(collapse);
                                cx.notify()
                            }))
                    })),
            )
            .child(tree)
    }
    pub(super) fn settings_view(&self, cx: &mut Ctx) -> impl IntoElement {
        let section = self.desk.section;
        let nav = self.settings_navigation(cx);
        let body = if section == Ai {
            self.ai_view(cx).into_any_element()
        } else {
            let page = match section {
                General => self.general_settings(cx).into_any_element(),
                Theme => self.theme_page(cx).into_any_element(),
                Keys => self.shortcuts(cx).into_any_element(),
                Backup => self.backup_page(cx).into_any_element(),
                Other(part) => self.prefs_view(part, cx).into_any_element(),
                Tools => self.tools_view(cx).into_any_element(),
                Ai => unreachable!(),
            };
            col()
                .flex_1()
                .overflow_y_scrollbar()
                .id(format!("settings-body-{section:?}"))
                .child(page)
                .into_any_element()
        };
        div().flex().flex_1().min_h_0().child(nav).child(
            stack()
                .p_5()
                .child(
                    row()
                        .flex_none()
                        .child(label(GROUPS[section.group()].0))
                        .child(kit::glyph("arrow-right", kit::tokens().muted, 15.))
                        .child(title(section.name())),
                )
                .when(section == Theme, |d| d.child(self.theme_bar(cx)))
                .child(body),
        )
    }
}
