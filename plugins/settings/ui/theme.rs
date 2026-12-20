//! Settings owns the draft and preview handle. Re-rendering the page never
//! replaces an input entity, moves focus or reconstructs the editor.
use super::*;
use crate::kit;
use dj_visual::{Base, Color, Colors, Density, Library, Preview, Theme as Spec, Tokens};
use std::path::Path;

const BASES: [(Base, &str); 4] = [
    (Base::Light, "浅色"),
    (Base::Dark, "黑色"),
    (Base::Blue, "深蓝"),
    (Base::System, "跟随 Windows"),
];

struct FieldRole {
    name: &'static str,
    get: fn(&mut Colors) -> &mut Option<Color>,
    resolved: fn(Tokens) -> u32,
}
macro_rules! role {
    ($name:literal, $field:ident) => {
        FieldRole {
            name: $name,
            get: |c| &mut c.$field,
            resolved: |t| t.$field,
        }
    };
}
const ROLES: &[FieldRole] = &[
    role!("强调色", accent),
    role!("主背景", background),
    role!("侧栏", sidebar),
    role!("面板", panel),
    role!("主文字", text),
    role!("次文字", muted),
    role!("边框", border),
    role!("主按钮", button),
    role!("选中", selected),
    role!("悬停", hover),
];

pub(crate) struct Editor {
    library: Library,
    draft: Spec,
    preview: Option<Preview>,
    fields: Vec<Entity<InputState>>,
    name: Entity<InputState>,
    advanced: bool,
    status: Result<String, String>,
}

fn root() -> Result<std::path::PathBuf, String> {
    dj_plugin_service::profile_root().map_err(|e| e.to_string())
}
fn load_library() -> (Library, Result<String, String>) {
    match root().and_then(|root| Library::read(&root)) {
        Ok(library) => (library, Ok("已应用".into())),
        Err(e) => (
            Library::default(),
            Err(format!("{e}。已回退到浅色，保存时将备份原主题库。")),
        ),
    }
}
impl Editor {
    pub(crate) fn new(w: &mut Window, cx: &mut Ctx) -> Self {
        let (library, status) = load_library();
        let fields = ROLES
            .iter()
            .map(|_| {
                let field = cx.new(|cx| InputState::new(w, cx).placeholder("自动"));
                cx.subscribe(&field, |s, _, event: &InputEvent, cx| {
                    if s.desk.section != Section::Theme || !matches!(event, InputEvent::Change) {
                        return;
                    }
                    let editor = &mut s.desk.theme_editor;
                    match editor.parse(cx) {
                        Ok(spec) if spec == editor.draft && editor.status.is_ok() => return,
                        Ok(spec) => editor.preview(spec),
                        Err(e) => editor.status = Err(e),
                    }
                    cx.notify();
                })
                .detach();
                field
            })
            .collect();
        Self {
            draft: library.active,
            library,
            preview: None,
            status,
            fields,
            name: cx.new(|cx| InputState::new(w, cx).placeholder("主题名称")),
            advanced: false,
        }
    }
    pub(super) fn reset(&mut self, w: &mut Window, cx: &mut Ctx) {
        self.preview = None;
        (self.library, self.status) = load_library();
        self.draft = self.library.active;
        self.sync(w, cx);
    }
    fn sync(&self, w: &mut Window, cx: &mut Ctx) {
        let mut colors = self.draft.colors;
        for (field, role) in self.fields.iter().zip(ROLES) {
            let value = (role.get)(&mut colors)
                .map(String::from)
                .unwrap_or_default();
            if field.read(cx).value().as_ref() != value.as_str() {
                field.update(cx, |f, cx| f.set_value(value, w, cx));
            }
        }
    }
    fn parse(&self, cx: &App) -> Result<Spec, String> {
        let mut spec = self.draft;
        for (field, role) in self.fields.iter().zip(ROLES) {
            let value = field.read(cx).value();
            let value = value.trim();
            *(role.get)(&mut spec.colors) = if value.is_empty() {
                None
            } else {
                let hex = value.strip_prefix('#').unwrap_or(value);
                Some(
                    Color::try_from(format!("#{hex}"))
                        .map_err(|e| format!("{} · {e}", role.name))?,
                )
            };
        }
        spec.validate()?;
        Ok(spec)
    }
    fn preview(&mut self, spec: Spec) {
        self.status = (|| {
            spec.validate()?;
            if spec == self.library.active {
                self.preview = None;
            } else if let Some(guard) = &mut self.preview {
                guard.update(&spec)?;
            } else {
                self.preview = Some(Preview::begin(&root()?, &spec)?);
            }
            self.draft = spec;
            Ok(if self.preview.is_some() {
                "正在预览"
            } else {
                "已应用"
            }
            .into())
        })();
    }
    fn save(&mut self, spec: Spec, name: Option<String>) -> Result<(), String> {
        let mut library = self.library.clone();
        library.active = spec;
        if let Some(name) = name {
            library.saved.push((name, spec));
        }
        dj_visual::save(&root()?, &library)?;
        self.library = library;
        self.draft = spec;
        self.preview = None;
        Ok(())
    }
}

impl Desktop {
    pub(super) fn quick_themes(&self, cx: &mut Ctx) -> Div {
        let saved = self.desk.theme_editor.library.active;
        let mut choices = row().gap(kit::space(1.5));
        for (i, (base, label)) in BASES.into_iter().take(3).enumerate() {
            let preset = Spec {
                base,
                ..Spec::default()
            };
            let t = preset.tokens();
            let selected = saved.base == base && saved.colors == Colors::default();
            let sample = row()
                .h(px(56.))
                .rounded(kit::radius())
                .bg(gpui::rgb(t.sidebar))
                .px(kit::space(1.5))
                .child(div().size(px(12.)).rounded_full().bg(gpui::rgb(t.accent)))
                .child(div().text_color(gpui::rgb(t.text)).child("豆角"));
            choices = choices.child(col().flex_1().gap(kit::space(1.)).child(sample).child(btn(
                cx,
                format!("theme-{i}"),
                label,
                selected,
                move |s, w, cx| {
                    let editor = &mut s.desk.theme_editor;
                    let preset = Spec {
                        base,
                        colors: Colors::default(),
                        ..editor.library.active
                    };
                    if let Err(e) = editor.save(preset, None) {
                        s.alert(e, cx);
                    } else {
                        editor.sync(w, cx);
                        cx.notify();
                    }
                },
            )));
        }
        choices
    }
    fn preview_theme(&mut self, spec: Spec, w: &mut Window, cx: &mut Ctx) {
        self.desk.theme_editor.preview(spec);
        self.desk.theme_editor.sync(w, cx);
        cx.notify();
    }
    fn commit_theme(&mut self, named: bool, w: &mut Window, cx: &mut Ctx) {
        let editor = &mut self.desk.theme_editor;
        let name = named.then(|| editor.name.read(cx).value().trim().to_owned());
        editor.status = editor.parse(cx).and_then(|spec| {
            editor.save(spec, name)?;
            if named {
                editor
                    .name
                    .update(cx, |f, cx| f.set_value(String::new(), w, cx));
            }
            Ok("主题已保存".into())
        });
        cx.notify();
    }
    pub(super) fn theme_bar(&self, cx: &mut Ctx) -> Div {
        let editor = &self.desk.theme_editor;
        let status = match &editor.status {
            Ok(msg) => hint(msg.clone()),
            Err(e) => hint(e.clone()).text_color(gpui::rgb(kit::tokens().danger)),
        };
        page_container(780.)
            .flex_none()
            .gap(kit::space(1.))
            .child(
                row()
                    .flex_wrap()
                    .child(btn(
                        cx,
                        "theme-save",
                        "保存并应用",
                        true,
                        |s, w, cx| s.commit_theme(false, w, cx),
                    ))
                    .child(btn(cx, "theme-cancel", "取消", false, |s, w, cx| {
                        s.desk.theme_editor.reset(w, cx);
                        cx.notify();
                    }))
                    .child(btn(cx, "theme-reset", "恢复默认", false, |s, w, cx| {
                        s.preview_theme(Spec::default(), w, cx)
                    }))
                    .child(btn(
                        cx,
                        "theme-import",
                        "导入 JSON 预览",
                        false,
                        |s, _, cx| s.theme_file(true, cx),
                    ))
                    .child(btn(cx, "theme-export", "导出 JSON", false, |s, _, cx| {
                        s.theme_file(false, cx)
                    }))
                    .child(status),
            )
            .child(hint(
                "修改会在当前配置的所有窗口预览。离开本页或关闭设置会取消未保存的预览。",
            ))
    }
    fn theme_file(&mut self, import: bool, cx: &mut Ctx) {
        let spec = if import {
            None
        } else {
            match self.desk.theme_editor.parse(cx) {
                Ok(t) => Some(t),
                Err(e) => {
                    self.desk.theme_editor.status = Err(e);
                    cx.notify();
                    return;
                }
            }
        };
        self.pick(
            if import {
                Pick::Open
            } else {
                Pick::Save("json".into())
            },
            cx,
            move |s, path, w, cx| {
                if s.desk.section != Section::Theme {
                    return;
                }
                let editor = &mut s.desk.theme_editor;
                if let Some(spec) = spec {
                    editor.status =
                        dj_visual::export(Path::new(&path), &spec).map(|_| "已导出主题".into());
                } else {
                    match dj_visual::import(Path::new(&path)) {
                        Ok(spec) => {
                            editor.preview(spec);
                            editor.sync(w, cx);
                            if editor.status.is_ok() {
                                editor.status = Ok("已导入预览，请确认后保存".into());
                            }
                        }
                        Err(e) => editor.status = Err(format!("导入失败，当前主题不变。{e}")),
                    }
                }
                cx.notify();
            },
        );
    }
    fn color_field(&self, index: usize, t: Tokens, cx: &mut Ctx) -> Div {
        let editor = &self.desk.theme_editor;
        let role = &ROLES[index];
        let mut colors = editor.draft.colors;
        let color = (role.get)(&mut colors).map_or((role.resolved)(t), Color::rgb);
        row()
            .flex_wrap()
            .flex_none()
            .child(
                div()
                    .size(px(20.))
                    .rounded(kit::radius())
                    .border_1()
                    .border_color(gpui::rgb(kit::tokens().border))
                    .bg(gpui::rgb(color)),
            )
            .child(label(role.name).w(px(72.)))
            .child(
                div()
                    .min_w(px(126.))
                    .flex_1()
                    .child(kit::input(&editor.fields[index])),
            )
            .child(hint(format!("#{color:06X}")).w(px(90.)))
            .child(small(
                cx,
                format!("auto-{index}"),
                "自动",
                false,
                move |s, w, cx| {
                    let editor = &mut s.desk.theme_editor;
                    editor.fields[index].update(cx, |f, cx| f.set_value(String::new(), w, cx));
                    match editor.parse(cx) {
                        Ok(spec) => editor.preview(spec),
                        Err(e) => editor.status = Err(e),
                    }
                    cx.notify();
                },
            ))
    }
    pub(super) fn theme_page(&self, cx: &mut Ctx) -> Div {
        let editor = &self.desk.theme_editor;
        let draft = editor.draft;
        let t = draft.tokens();
        const SCHEMES: [(Base, &str); 4] = [
            (Base::System, "跟随系统"),
            (Base::Light, "浅色"),
            (Base::Dark, "深色"),
            (Base::Blue, "蓝夜"),
        ];
        const DENSITIES: [(Density, &str); 3] = [
            (Density::Compact, "紧凑"),
            (Density::Normal, "标准"),
            (Density::Relaxed, "宽松"),
        ];
        let bases = segmented(
            cx,
            "theme-base",
            SCHEMES.map(|i| i.1),
            SCHEMES
                .iter()
                .position(|(b, _)| *b == draft.base)
                .unwrap_or(0),
            |s, i, w, cx| {
                let old = s.desk.theme_editor.draft;
                let base = SCHEMES[i].0;
                if base != old.base {
                    s.preview_theme(
                        Spec {
                            base,
                            colors: Colors {
                                accent: old.colors.accent,
                                ..Default::default()
                            },
                            ..old
                        },
                        w,
                        cx,
                    );
                }
            },
        );
        let densities = segmented(
            cx,
            "theme-density",
            DENSITIES.map(|i| i.1),
            DENSITIES
                .iter()
                .position(|(d, _)| *d == draft.density)
                .unwrap_or(1),
            |s, i, w, cx| {
                let old = s.desk.theme_editor.draft;
                s.preview_theme(
                    Spec {
                        density: DENSITIES[i].0,
                        ..old
                    },
                    w,
                    cx,
                );
            },
        );
        let mut accents = row().flex_wrap().gap(kit::space(1.));
        for (i, (name, hex)) in [
            ("青绿", "#147855"),
            ("海蓝", "#1877A6"),
            ("琥珀", "#B45309"),
            ("绛红", "#B3392F"),
            ("靛紫", "#4F46E5"),
        ]
        .into_iter()
        .enumerate()
        {
            let Ok(color) = Color::try_from(hex.to_owned()) else {
                continue;
            };
            let checked = draft.colors.accent.map_or(t.button, Color::rgb) == color.rgb();
            accents = accents.child(
                kit::swatch(
                    format!("theme-accent-{i}"),
                    format!("{name} · {hex}"),
                    color.rgb(),
                    checked,
                )
                .on_click(cx.listener(move |s, _, w, cx| {
                    let mut next = s.desk.theme_editor.draft;
                    next.colors.accent = Some(color);
                    s.preview_theme(next, w, cx)
                })),
            );
        }
        let fonts = stepper(
            cx,
            "theme-font",
            format!("{} px", draft.font_size),
            draft.font_size > 12,
            draft.font_size < 18,
            |s, delta, w, cx| {
                let mut next = s.desk.theme_editor.draft;
                next.font_size = (next.font_size + delta).clamp(12, 18);
                s.preview_theme(next, w, cx)
            },
        );
        let radii = stepper(
            cx,
            "theme-radius",
            format!("{} px", draft.radius),
            draft.radius > 0,
            draft.radius < 16,
            |s, delta, w, cx| {
                let mut next = s.desk.theme_editor.draft;
                next.radius = (next.radius + delta * 2).clamp(0, 16);
                s.preview_theme(next, w, cx)
            },
        );
        let mut body = card()
            .flex_none()
            .gap(kit::space(0.75))
            .child(setting_row(
                "基础配色",
                "切换时保留强调色，重置高级配色",
                bases,
            ))
            .child(card_divider())
            .child(setting_row("强调色预设", "", accents))
            .child(card_divider())
            .child(setting_row("界面密度", "", densities))
            .child(card_divider())
            .child(setting_row("界面字号", "12–18 px", fonts))
            .child(card_divider())
            .child(setting_row("控件圆角", "0–16 px", radii))
            .child(card_divider())
            .child(
                kit::control(
                    "theme-advanced",
                    if editor.advanced {
                        "收起高级颜色微调"
                    } else {
                        "高级颜色微调"
                    },
                    kit::Kind::Ghost,
                )
                .w_full()
                .justify_between()
                .child(kit::glyph(
                    if editor.advanced {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    t.muted,
                    16.,
                ))
                .on_click(cx.listener(|s, _, _, cx| {
                    s.desk.theme_editor.advanced = !s.desk.theme_editor.advanced;
                    cx.notify()
                })),
            );
        if editor.advanced {
            body = body.child(hint(concat!(
                "输入 #RRGGBB 或留空自动配色。文字对比度至少为 4.5∶1，",
                "跟随系统时同时检查浅色和深色。"
            )));
            for index in 0..ROLES.len() {
                body = body.child(self.color_field(index, t, cx));
            }
        }
        let preview = card()
            .flex_none()
            .rounded(px(t.radius as f32))
            .bg(gpui::rgb(t.panel))
            .border_color(gpui::rgb(t.border))
            .child(
                row()
                    .flex_wrap()
                    .justify_between()
                    .child(
                        col()
                            .gap_1()
                            .min_w(px(158.))
                            .flex_1()
                            .child(
                                div()
                                    .text_size(px(t.font_size as f32))
                                    .text_color(gpui::rgb(t.text))
                                    .child("实时预览"),
                            )
                            .child(
                                hint(format!(
                                    "主文字 {:.2}∶1   ·   次文字 {:.2}∶1",
                                    dj_visual::contrast(t.text, t.panel),
                                    dj_visual::contrast(t.muted, t.panel)
                                ))
                                .text_color(gpui::rgb(t.muted)),
                            ),
                    )
                    .child(
                        kit::control("theme-preview-save", "应用主题", kit::Kind::Primary)
                            .text_size(px(t.font_size as f32))
                            .rounded(px(t.radius as f32))
                            .bg(gpui::rgb(t.button))
                            .text_color(gpui::rgb(t.on_button))
                            .on_click(cx.listener(|s, _, w, cx| s.commit_theme(false, w, cx))),
                    ),
            );
        let mut saved = row().flex_wrap();
        for (i, (name, theme)) in editor.library.saved.iter().enumerate() {
            let theme = *theme;
            let key = name.clone();
            saved = saved.child(
                row()
                    .flex_wrap()
                    .max_w_full()
                    .child(btn(
                        cx,
                        format!("favorite-{i}"),
                        name.clone(),
                        draft == theme,
                        move |s, w, cx| s.preview_theme(theme, w, cx),
                    ))
                    .child(small(
                        cx,
                        format!("remove-favorite-{i}"),
                        "移除",
                        false,
                        move |s, _, cx| {
                            let key = key.clone();
                            s.confirm(
                                format!("移除主题「{key}」？当前使用的配色会保留。"),
                                cx,
                                move |s, _, cx| {
                                    let editor = &mut s.desk.theme_editor;
                                    let mut library = editor.library.clone();
                                    library.saved.retain(|(name, _)| name != &key);
                                    editor.status = root()
                                        .and_then(|root| dj_visual::save(&root, &library))
                                        .map(|_| {
                                            editor.library = library;
                                            "已移除收藏".into()
                                        });
                                    cx.notify();
                                },
                            );
                        },
                    )),
            );
        }
        let library = card()
            .flex_none()
            .child(title("我的主题"))
            .when(!editor.library.saved.is_empty(), |d| d.child(saved))
            .child(
                row()
                    .flex_wrap()
                    .child(
                        div()
                            .min_w(px(150.))
                            .flex_1()
                            .child(kit::input(&editor.name)),
                    )
                    .child(btn(
                        cx,
                        "theme-new",
                        "保存为新主题",
                        false,
                        |s, w, cx| s.commit_theme(true, w, cx),
                    )),
            )
            .child(hint(
                "导出当前方案到新文件，仅包含配色和布局。主题文件最大 16 KB。",
            ));
        page_container(780.)
            .flex_none()
            .child(body)
            .child(preview)
            .child(library)
    }
}
