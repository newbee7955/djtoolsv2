use super::*;

const PRESETS: [(&str, &str, &str, &str, bool); 4] = [
    (
        "DeepSeek",
        "DeepSeek-V4.1-Flash",
        "https://api.deepseek.com/v1",
        "deepseek-flash",
        true,
    ),
    (
        "OpenCode Go",
        "OpenCode Go",
        "https://opencode.ai/inference/go/openai/v1",
        "",
        true,
    ),
    (
        "OpenAI",
        "OpenAI GPT-4o mini",
        "https://api.openai.com/v1",
        "gpt-4o-mini",
        true,
    ),
    (
        "Ollama",
        "Ollama 本地模型",
        "http://127.0.0.1:11434/v1",
        "qwen2.5:7b",
        false,
    ),
];

fn initial_profile() -> Profile {
    let (_, _, base, model, vision) = PRESETS[0];
    Profile {
        base_url: base.into(),
        model: model.into(),
        vision,
        ..Profile::default()
    }
}

impl Desktop {
    fn edit_profile(&mut self, p: Profile, w: &mut Window, cx: &mut Ctx) {
        let panel = &mut self.desk.ai_panel;
        panel.forget_key(w, cx);
        for (id, value) in [
            ("name", p.name.clone()),
            ("base", p.base_url.clone()),
            ("model", p.model.clone()),
            ("timeout", p.timeout_secs.to_string()),
            (
                "temp",
                p.temperature.map(|x| x.to_string()).unwrap_or_default(),
            ),
            (
                "tokens",
                p.max_tokens.map(|x| x.to_string()).unwrap_or_default(),
            ),
            ("top", p.top_p.map(|x| x.to_string()).unwrap_or_default()),
        ] {
            panel.set(id, &value, w, cx)
        }
        panel.editing = Some(p);
        self.desk.ai.models.clear();
        self.desk.ai.notice.clear();
        cx.notify();
    }
    fn submit_profile(&mut self, discover: bool, cx: &mut Ctx) {
        match self.desk.ai_panel.as_draft(cx) {
            Err(msg) => self.alert(msg, cx),
            Ok(draft) => {
                if discover {
                    self.desk.ai.models.clear();
                    self.send_ai(Action::Discover(draft), cx)
                } else if self.desk.ai_panel.remove_key {
                    self.confirm(
                        "确定清除已保存的密钥？远程配置将同时停用。",
                        cx,
                        move |s, _, cx| s.send_ai(Action::Save(draft), cx),
                    )
                } else {
                    self.send_ai(Action::Save(draft), cx)
                }
            }
        }
    }
    pub(super) fn ai_providers(&self, cx: &mut Ctx) -> Div {
        let ai = &self.desk.ai;
        let mut presets = row().flex_wrap().child(hint("从预设新建"));
        for (i, (label, name, url, model, vision)) in PRESETS.into_iter().enumerate() {
            presets = presets.child(small(
                cx,
                format!("preset-ai-{i}"),
                label,
                false,
                move |s, w, cx| {
                    s.edit_profile(
                        Profile {
                            name: name.into(),
                            base_url: url.into(),
                            model: model.into(),
                            vision,
                            ..Profile::default()
                        },
                        w,
                        cx,
                    )
                },
            ));
        }
        let count = ai.providers.iter().filter(|p| p.enabled).count();
        let mut page = col().gap_3().child(
            card()
                .flex_none()
                .gap_3()
                .child(
                    row()
                        .child(heading("模型配置"))
                        .child(badge(format!("{count} 已启用")))
                        .child(div().flex_1())
                        .child(btn(
                            cx,
                            "custom-ai",
                            "＋ 添加模型",
                            true,
                            |s, w, cx| s.edit_profile(initial_profile(), w, cx),
                        )),
                )
                .child(presets)
                .child(hint(
                    "支持 OpenAI 兼容接口。测试会向所选服务发送固定文字或测试色块，可能产生费用。",
                )),
        );
        if ai.providers.is_empty() {
            return page.child(card().flex_none()
                .child(heading("还没有模型配置"))
                .child(label("选择预设或添加自定义服务。首个启用的配置将用于默认对话，可在「角色与场景」更改。")));
        }
        for (i, p) in ai.providers.iter().enumerate() {
            let mut status =
                row()
                    .flex_wrap()
                    .child(heading(short(&p.name, 26)))
                    .child(if p.enabled {
                        badge(if p.local { "本机" } else { "远程" })
                    } else {
                        hint("已停用")
                    });
            for (show, tag) in [
                (p.vision, "支持图片"),
                (p.id == ai.roles.chat, "默认对话"),
                (p.id == ai.roles.vision, "默认视觉"),
                (
                    p.id == ai.roles.remote && ai.roles.mode == ModeAI::Remote,
                    "向量",
                ),
            ] {
                if show {
                    status = status.child(badge(tag))
                }
            }
            let edit = p.clone();
            let toggle = p.id.clone();
            let on = p.enabled;
            let mut actions = row()
                .flex_wrap()
                .gap_1()
                .child(small(
                    cx,
                    format!("ai-edit-{i}"),
                    "编辑",
                    true,
                    move |s, w, cx| s.edit_profile(edit.clone(), w, cx),
                ))
                .child(small(
                    cx,
                    format!("ai-toggle-{i}"),
                    if on { "停用" } else { "启用" },
                    false,
                    move |s, _, cx| s.send_ai(Action::Enable(toggle.clone(), !on), cx),
                ));
            if on {
                let chat = p.id.clone();
                let vision = p.id.clone();
                actions = actions
                    .child(small(
                        cx,
                        format!("ai-test-chat-{i}"),
                        "测试对话",
                        false,
                        move |s, _, cx| s.send_ai(Action::TestChat(chat.clone()), cx),
                    ))
                    .child(small(
                        cx,
                        format!("ai-test-img-{i}"),
                        "测试图片",
                        false,
                        move |s, _, cx| s.send_ai(Action::TestVision(vision.clone()), cx),
                    ));
            }
            let remove = p.id.clone();
            let msg = format!(
                "确认删除「{}」及密钥？此模型的场景将恢复默认，远程向量如已选用该模型将切回本机。",
                p.name
            );
            actions = actions.child(div().flex_1()).child(small(
                cx,
                format!("ai-delete-{i}"),
                "删除",
                false,
                move |s, _, cx| {
                    let id = remove.clone();
                    s.confirm(msg.clone(), cx, move |s, _, cx| {
                        s.send_ai(Action::Delete(id), cx)
                    })
                },
            ));
            page = page.child(
                card()
                    .flex_none()
                    .gap_2()
                    .child(status)
                    .child(label(format!(
                        "{}   ·   {} 秒   ·   {}",
                        short(&p.model, 52),
                        p.timeout_secs,
                        if p.has_key {
                            "密钥已保存"
                        } else {
                            "无密钥"
                        }
                    )))
                    .child(hint(short(&p.base_url, 90)))
                    .child(actions),
            );
        }
        page
    }

    pub(super) fn ai_editor(&self, cx: &mut Ctx) -> Div {
        let panel = &self.desk.ai_panel;
        let Some(p) = panel.editing.as_ref() else {
            return col();
        };
        let existing = !p.id.is_empty();
        let header = row()
            .child(heading(if existing {
                "编辑模型"
            } else {
                "添加模型"
            }))
            .child(div().flex_1())
            .child(btn(cx, "ai-cancel", "取消", false, |s, w, cx| {
                let panel = &mut s.desk.ai_panel;
                panel.forget_key(w, cx);
                panel.editing = None;
                s.desk.ai.notice.clear();
                s.desk.ai.models.clear();
                cx.notify()
            }))
            .child(btn(cx, "ai-save", "保存配置", true, |s, _, cx| {
                s.submit_profile(false, cx)
            }));
        let mut key = row().child(panel.line(
            "key",
            if p.has_key {
                "API Key · 已保存，输入新值可更换"
            } else {
                "API Key · 仅本机服务可留空"
            },
        ));
        if p.has_key {
            key = key.child(small(
                cx,
                "ai-remove-key",
                if panel.remove_key {
                    "将清除密钥 · 撤销"
                } else {
                    "清除密钥"
                },
                panel.remove_key,
                |s, _, cx| {
                    let panel = &mut s.desk.ai_panel;
                    panel.remove_key = !panel.remove_key;
                    cx.notify()
                },
            ));
        }
        let mut form = card()
            .gap_3()
            .flex_none()
            .child(header)
            .child(
                row()
                    .child(panel.line("name", "配置名称"))
                    .child(small(
                        cx,
                        "ai-vision",
                        if p.vision {
                            "图片支持 · 开"
                        } else {
                            "图片支持 · 关"
                        },
                        p.vision,
                        |s, _, cx| {
                            if let Some(p) = s.desk.ai_panel.editing.as_mut() {
                                p.vision = !p.vision
                            }
                            cx.notify()
                        },
                    ))
                    .child(small(
                        cx,
                        "ai-enabled",
                        if p.enabled { "已启用" } else { "已停用" },
                        p.enabled,
                        |s, _, cx| {
                            if let Some(p) = s.desk.ai_panel.editing.as_mut() {
                                p.enabled = !p.enabled
                            }
                            cx.notify()
                        },
                    )),
            )
            .child(row().child(panel.line(
                "base",
                "服务地址 · 填写基础路径，例如 https://api.openai.com/v1",
            )))
            .child(key)
            .child(hint(
                "密钥由当前 Windows 用户加密保存。更改地址后需重新填写或清除密钥。",
            ))
            .child(row().child(panel.line("model", "模型 ID")).child(btn(
                cx,
                "ai-discover",
                "获取模型列表",
                false,
                |s, _, cx| s.submit_profile(true, cx),
            )))
            .child(
                row()
                    .child(panel.line("timeout", "超时（秒）"))
                    .child(panel.line("temp", "温度"))
                    .child(panel.line("top", "Top P"))
                    .child(panel.line("tokens", "最大输出 Token")),
            )
            .child(hint("温度、Top P 和最大输出留空时使用服务默认值。"));
        if !self.desk.ai.models.is_empty() {
            let found = self
                .desk
                .ai
                .models
                .iter()
                .filter(|m| m.id.to_lowercase().contains(&panel.filter))
                .collect::<Vec<_>>();
            let bar = row()
                .flex_wrap()
                .child(div().flex_1().child(kit::search(&panel.fields["filter"])))
                .child(small(cx, "ai-filter", "筛选", true, |s, _, cx| {
                    let p = &mut s.desk.ai_panel;
                    p.filter = p.text("filter", cx).trim().to_lowercase();
                    p.model_limit = 12;
                    p.generation += 1;
                    cx.notify()
                }))
                .child(hint(format!("{} 个", found.len())));
            let total = found.len();
            let loaded = panel.model_limit.min(total);
            let generation = panel.generation;
            form = form.child(bar);
            for (i, model) in found.into_iter().take(loaded).enumerate() {
                let id = model.id.clone();
                let vision = model.vision;
                let label = format!(
                    "{}  {}  {}",
                    short(&id, 52),
                    if vision { "图片" } else { "" },
                    model.detail
                );
                form = form.child(row().child(small(
                    cx,
                    format!("ai-found-{i}"),
                    label,
                    false,
                    move |s, w, cx| {
                        let p = &mut s.desk.ai_panel;
                        p.set("model", &id, w, cx);
                        if let Some(item) = p.editing.as_mut() {
                            item.vision = vision
                        }
                        s.desk.ai.models.clear();
                        s.desk.ai.notice.clear();
                        cx.notify();
                    },
                )));
            }
            form = form.child(kit::more(
                cx,
                "model-end",
                loaded,
                Some(total),
                self.busy,
                false,
                move |s, _, cx| {
                    let p = &mut s.desk.ai_panel;
                    if p.tab == 0
                        && p.editing.is_some()
                        && p.generation == generation
                        && p.model_limit == loaded
                    {
                        p.model_limit += 12;
                        cx.notify()
                    }
                },
            ));
        }
        form
    }
}
