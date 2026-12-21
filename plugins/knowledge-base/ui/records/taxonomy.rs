use super::*;
use dj_studio::records::Field as TypeField;

fn fields(text: &str) -> Result<Vec<TypeField>, String> {
    let mut used = HashSet::new();
    text.lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .enumerate()
        .map(|(index, line)| {
            let mut split = line.split_whitespace();
            let key = split.next().unwrap_or_default();
            let last = split.next_back().unwrap_or_default();
            let label = split.collect::<Vec<_>>().join(" ");
            let kind = match last {
                "text" | "文本" => "text",
                "list" | "列表" => "list",
                _ => return Err("小节末尾请填写 text（文本）或 list（列表）".into()),
            };
            let (key, label) = if label.is_empty() {
                let mut generated = key
                    .chars()
                    .filter(|c| c.is_ascii_alphanumeric() || *c == '_')
                    .take(32)
                    .collect::<String>();
                let mut n = index + 1;
                while !generated.starts_with(|c: char| c.is_ascii_alphabetic())
                    || used.contains(&generated)
                {
                    generated = format!("field_{n}");
                    n += 1;
                }
                (generated, key.to_owned())
            } else {
                (key.to_owned(), label)
            };
            if !used.insert(key.clone()) {
                return Err("字段标识重复".into());
            }
            Ok(TypeField {
                key,
                label,
                kind: kind.into(),
            })
        })
        .collect()
}

impl Desktop {
    fn record_set_template(&mut self, t: Option<Template>, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.records_panel;
        p.editor = t.as_ref().map(|s| s.id.clone());
        let t = t.unwrap_or_default();
        p.set("id", &t.id, w, cx);
        p.set("name", &t.label, w, cx);
        p.set("desc", &t.description, w, cx);
        let content = t
            .fields
            .iter()
            .map(|f| format!("{} {} {}", f.key, f.label, f.kind))
            .collect::<Vec<_>>()
            .join("\n");
        p.template
            .update(cx, |field, cx| field.set_value(content, w, cx));
        cx.notify()
    }
    fn record_save_template(&mut self, cx: &mut Ctx) {
        let p = &self.desk.records_panel;
        let id = p.editor.clone().unwrap_or_else(|| p.val("id", cx));
        if p.editor.is_none()
            && self
                .desk
                .records
                .config
                .templates
                .iter()
                .any(|t| t.id == id)
        {
            return self.alert("此标识已使用。请从列表选中要修改的自定义模板。", cx);
        }
        let sections = match fields(p.template.read(cx).value().as_ref()) {
            Ok(f) => f,
            Err(msg) => return self.alert(msg, cx),
        };
        let t = Template {
            id,
            label: p.val("name", cx),
            description: p.val("desc", cx),
            fields: sections,
        };
        let message = format!(
            "保存模板「{}」及 {} 个小节？已收录正文不会改变。",
            t.label,
            t.fields.len()
        );
        self.record_confirm(vec![], Edit::SaveTemplate(t), message, cx)
    }
    fn record_blank(&mut self, t: &Template, w: &mut Window, cx: &mut Ctx) {
        self.desk.return_to = Page::Records;
        self.compose(false, w, cx);
        self.set("tags", &format!("类型:{}", t.id), w, cx);
        let cat = &self.desk.records.query.category;
        if !cat.is_empty() {
            self.set("category", cat, w, cx)
        }
        self.desk
            .body
            .update(cx, |f, cx| f.set_value(t.skeleton(), w, cx));
        cx.notify()
    }
    pub(super) fn record_config(&self, cx: &mut Ctx) -> impl IntoElement {
        let p = &self.desk.records_panel;
        let v = &self.desk.records;
        let editing = p.editor.is_some();
        let mut spaces = card()
            .gap_3()
            .flex_none()
            .w_full()
            .child(section_title("空间管理"))
            .child(hint(
                "分类路径的首段是空间名，其余各级用 / 分隔。新建或移入默认私密空间的资料将标为私密。",
            ))
            .child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(div().min_w(px(160.)).flex_1().child(p.input("space")))
                    .child(checkbox(
                        cx,
                        "r-space-private",
                        "默认私密",
                        p.private,
                        false,
                        |s, next, _, cx| {
                            s.desk.records_panel.private = next;
                            cx.notify()
                        },
                    ))
                    .child(btn(cx, "r-add-space", "添加空间", true, |s, _, cx| {
                        let name = s.desk.records_panel.val("space", cx);
                        if s.desk.records.config.spaces.contains_key(&name) {
                            return s.alert("空间已存在", cx);
                        }
                        send(
                            s,
                            R::Apply {
                                query: s.desk.records.query.clone(),
                                selected: vec![],
                                edit: Edit::Space(name, Some(s.desk.records_panel.private)),
                            },
                            cx,
                        )
                    })),
            );
        if !v.config.spaces.is_empty() {
            spaces = spaces.child(card_divider());
        }
        for (i, (name, private)) in v.config.spaces.iter().enumerate() {
            let space = name.clone();
            let remove = name.clone();
            let guard = *private;
            spaces = spaces.child(setting_row(
                space.clone(),
                if guard {
                    "新建或移入此空间的资料将默认标为私密"
                } else {
                    "新建或移入此空间的资料默认普通"
                },
                row()
                    .gap_2()
                    .child(switch(
                        cx,
                        format!("r-privacy-{i}"),
                        guard,
                        false,
                        move |s, next, _, cx| {
                            s.record_confirm(
                                vec![],
                                Edit::Space(space.clone(), Some(next)),
                                format!(
                                    "将「{space}」的默认权限改为{}？已收录资料保持原权限。",
                                    if next { "私密" } else { "普通" }
                                ),
                                cx,
                            )
                        },
                    ))
                    .child(ghost_tool(
                        cx,
                        format!("r-del-space-{i}"),
                        "trash",
                        "移除",
                        "移除此空间配置（保留既有资料）",
                        move |s, _, cx| {
                            s.record_confirm(
                                vec![],
                                Edit::Space(remove.clone(), None),
                                format!(
                                    "移除「{remove}」的空间配置？既有资料、分类及私密标记保留。"
                                ),
                                cx,
                            )
                        },
                    )),
            ));
        }
        let mut editor = card()
            .flex_none()
            .w_full()
            .gap_3()
            .child(section_title(if editing {
                "编辑自定义类型"
            } else {
                "新增自定义类型"
            }));
        let mut line = row()
            .flex_wrap()
            .w_full()
            .gap_2()
            .child(div().flex_1().min_w(px(150.)).child(p.input("name")));
        if let Some(id) = &p.editor {
            line = line.child(badge_tone(id.clone(), BadgeTone::Neutral))
        } else {
            line = line.child(div().flex_1().min_w(px(150.)).child(p.input("id")))
        }
        editor = editor
            .child(line)
            .child(p.input("desc"))
            .child(hint(
                "按顺序每行填写「标题 类型」，自动生成键名，或填「键名 标题 类型」。支持 1 至 8 行，类型填 text 或 list。",
            ))
            .child(kit::textarea(&p.template).h(px(118.)))
            .child(
                kb_btn_bar()
                    .child(btn(cx, "r-tpl-save", "保存模板", false, |s, _, cx| {
                        s.record_save_template(cx)
                    }))
                    .child(btn(
                        cx,
                        "r-tpl-clear",
                        if editing { "取消编辑" } else { "清空" },
                        false,
                        |s, w, cx| s.record_set_template(None, w, cx),
                    )),
            );
        let mut templates = card()
            .gap_3()
            .flex_none()
            .w_full()
            .child(section_title(format!(
                "条目类型与模板 · {}",
                v.config.templates.len()
            )))
            .child(hint(
                "归类时按模板提取正文，也可以直接基于模板新建资料。内置类型只读。",
            ));
        for (i, t) in v.config.templates.iter().enumerate() {
            let tpl = t.clone();
            let item_row = row()
                .id(format!("r-tpl-row-{i}"))
                .w_full()
                .flex_none()
                .items_start()
                .gap_2()
                .pt_3()
                .border_t_1()
                .border_color(rgb(kit::tokens().border_subtle()))
                .child(
                    kb_card_body()
                        .child(
                            row()
                                .flex_wrap()
                                .gap_2()
                                .child(badge_tone(t.label.clone(), BadgeTone::Accent))
                                .child(hint(t.id.clone()))
                                .when(t.builtin(), |r| {
                                    r.child(badge_tone("内置", BadgeTone::Neutral))
                                }),
                        )
                        .child(hint(t.description.clone()))
                        .child(label(
                            t.fields
                                .iter()
                                .map(|f| {
                                    format!(
                                        "{}{}",
                                        f.label,
                                        if f.kind == "list" { "（列表）" } else { "" }
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" · "),
                        )),
                )
                .child(small(
                    cx,
                    format!("r-use-tpl-{i}"),
                    "按模板新建",
                    false,
                    move |s, w, cx| s.record_blank(&tpl, w, cx),
                ));
            if !t.builtin() {
                let owner = cx.weak_entity();
                let edit = t.clone();
                let id = t.id.clone();
                let name = t.label.clone();
                templates = templates.child(kit::row_actions(
                    item_row,
                    format!("r-tpl-more-{i}"),
                    "模板操作",
                    move |menu, _, _| {
                        let edit_owner = owner.clone();
                        let edit = edit.clone();
                        let del_owner = owner.clone();
                        let id = id.clone();
                        let name = name.clone();
                        menu.item(kit::menu_item("编辑模板", move |_, w, cx| {
                            let _ = edit_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.record_set_template(Some(edit.clone()), w, cx)
                                }
                            });
                        }))
                        .item(kit::menu_item("删除模板", move |_, _, cx| {
                            let _ = del_owner.update(cx, |s, cx| {
                                if !s.busy {
                                    s.record_confirm(
                                        vec![],
                                        Edit::DeleteTemplate(id.clone()),
                                        format!("删除模板「{name}」？既有资料保留原类型标识与正文。"),
                                        cx,
                                    )
                                }
                            });
                        }))
                    },
                ));
            } else {
                templates = templates.child(item_row);
            }
        }
        col()
            .id("r-config-scroll")
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .p_5()
            .child(
                page_container(900.)
                    .child(page_header(
                        title("空间与模板"),
                        btn(
                            cx,
                            "r-back-config",
                            "返回资料管理",
                            false,
                            |s, _, cx| {
                                s.desk.records_panel.section = Section::List;
                                cx.notify()
                            },
                        ),
                    ))
                    .child(spaces)
                    .child(editor)
                    .child(templates),
            )
    }
}

use gpui::component::scroll::ScrollableElement as _;
