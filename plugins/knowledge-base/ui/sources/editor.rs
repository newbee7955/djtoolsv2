use super::*;
fn split(v: &str) -> Vec<String> {
    v.split([',', '，', '、', ';', '；', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}
fn toggle(
    cx: &Ctx,
    id: &'static str,
    text: &'static str,
    on: bool,
    flip: fn(&mut Config),
) -> impl IntoElement {
    checkbox(cx, id, text, on, false, move |s, _, _, cx| {
        if let Some(c) = &mut s.desk.sources_panel.edit {
            flip(c);
        }
        cx.notify();
    })
}
impl Desktop {
    pub(super) fn source_edit(&mut self, c: Config, w: &mut Window, cx: &mut Ctx) {
        self.desk.sources.trial = None;
        let p = &mut self.desk.sources_panel;
        p.clear_token(w, cx);
        p.choices.clear();
        p.choice_query.clear();
        p.set("choice_filter", "", w, cx);
        p.num_error.clear();
        p.scope.reset();
        p.choice_rows.reset();
        for (id, value) in [
            ("name", c.name.clone()),
            ("base", c.base.clone()),
            ("account", c.account.clone()),
            ("keys", c.keys.join(", ")),
            ("pages", c.pages.join(", ")),
            ("labels", c.labels.join(", ")),
            ("extra", c.extra.clone()),
            ("space", c.space.clone()),
            ("category", c.category.clone()),
            ("kind", c.kind.clone()),
            ("minutes", c.minutes.to_string()),
            ("limit", c.limit.to_string()),
            ("delay", c.delay.to_string()),
        ] {
            p.set(id, &value, w, cx);
        }
        p.edit_baseline = Some(c.clone());
        p.edit = Some(c);
        self.desk.sources.notice.clear();
        cx.notify()
    }
    fn submit_source(&mut self, kind: usize, cx: &mut Ctx) {
        let p = &self.desk.sources_panel;
        let Some(mut c) = p.edit.clone() else { return };
        c.name = p.val("name", cx);
        c.base = p.val("base", cx);
        c.account = p.val("account", cx);
        c.keys = split(&p.val("keys", cx));
        c.pages = split(&p.val("pages", cx));
        c.labels = split(&p.val("labels", cx));
        c.extra = p.val("extra", cx);
        c.space = p.val("space", cx);
        c.kind = p.val("kind", cx);
        c.category = p.val("category", cx);
        let minutes = match p.val("minutes", cx).parse::<u32>() {
            Ok(n) if (5..=1440).contains(&n) => n,
            _ => {
                let msg = "轮询间隔必须是 5 到 1440 之间的整数（分钟）".to_string();
                self.desk.sources_panel.num_error = msg.clone();
                self.alert(msg, cx);
                return;
            }
        };
        let limit = match p.val("limit", cx).parse::<usize>() {
            Ok(n) if (1..=50000).contains(&n) => n,
            _ => {
                let msg = "条数上限必须是 1 到 50000 之间的整数".to_string();
                self.desk.sources_panel.num_error = msg.clone();
                self.alert(msg, cx);
                return;
            }
        };
        let delay = match p.val("delay", cx).parse::<u32>() {
            Ok(n) if n <= 5000 => n,
            _ => {
                let msg = "请求间隔必须是 0 到 5000 之间的整数（毫秒）".to_string();
                self.desk.sources_panel.num_error = msg.clone();
                self.alert(msg, cx);
                return;
            }
        };
        let secret = p.val("token", cx);
        self.desk.sources_panel.num_error.clear();
        c.minutes = minutes;
        c.limit = limit;
        c.delay = delay;
        if c.base.is_empty() {
            self.alert("请先填写站点地址", cx);
            return;
        }
        let action = match kind {
            0 => "读取当前登录用户",
            1 => "读取项目或空间清单",
            _ => "保存当前配置，并启用定时同步",
        };
        let message = format!(
            "{action}？\n\n{}{}\n\n{}",
            c.base,
            http_warning(&c),
            if kind == 2 {
                format!("程序运行期间每 {} 分钟只读同步配置范围，每 24 小时核对一次。范围外的已关联资料会标记缺失并设为私密。定时任务不会调用 AI。",c.minutes)
            } else {
                "仅向此站点发送凭据，使用只读 GET 请求。".into()
            }
        );
        let confirm = kind != 2 || c.enabled;
        let draft = Draft {
            config: c,
            token: (!secret.is_empty()).then_some(secret),
        };
        let op = match kind {
            0 => S::Test(draft),
            1 => S::Discover(draft),
            _ => S::Save(draft),
        };
        if confirm {
            self.confirm(message, cx, move |s, _, cx| s.source_send(op, cx))
        } else {
            self.source_send(op, cx)
        }
    }
    pub(super) fn source_editor(&self, c: &Config, cx: &mut Ctx) -> Div {
        let p = &self.desk.sources_panel;
        let mut templates = row().flex_wrap().gap_1().child(hint("处理模板"));
        for (i, (name, recipe)) in [
            ("继承空间", None),
            ("项目资料", Some(Recipe::Project)),
            ("原方式", Some(Recipe::Legacy)),
        ]
        .into_iter()
        .enumerate()
        {
            templates = templates.child(small(
                cx,
                format!("src-recipe-{i}"),
                name,
                c.recipe == recipe,
                move |s, _, cx| {
                    s.desk.sources.trial = None;
                    if let Some(c) = s.desk.sources_panel.edit.as_mut() {
                        c.recipe = recipe;
                    }
                    cx.notify();
                },
            ));
        }
        let space = p.val("space", cx);
        let trial_id = c.id;
        let trial_space = space.clone();
        let trial_recipe = c.recipe.or_else(|| {
            self.policy_draft()
                .filter(|(name, _)| name == &space)
                .and_then(|(_, p)| p.recipe)
        });
        templates = templates.child(small(
            cx,
            "src-trial",
            "单条试跑",
            false,
            move |s, _, cx| {
                s.desk.sources.trial = None;
                if trial_id == 0 {
                    s.alert("请打开已有同步原文的来源，再用未保存的模板试跑。", cx);
                    return;
                }
                s.source_send(
                    S::Trial {
                        id: trial_id,
                        space: trial_space.clone(),
                        recipe: trial_recipe,
                    },
                    cx,
                );
            },
        ));
        let policy = p
            .policies
            .iter()
            .find(|(name, _)| *name == space)
            .map(|(_, p)| *p)
            .unwrap_or_default();
        let project = choose(policy.recipe, c.recipe, None) == Recipe::Project;
        let blocked = c.private
            || self.desk.options.private_first
            || p.spaces
                .iter()
                .any(|(name, private)| *name == space && *private);
        let rules = format!(
            "{} · {} · 定时不调用模型，入库后需审核",
            if project {
                "按来源结构分段"
            } else {
                "原方式分段"
            },
            if blocked {
                "私密资料不发送模型"
            } else if !self.desk.sources.ai_enabled {
                "知识库 AI 已关闭"
            } else if c.ai && (policy.rev == 0 || policy.ask_ai) {
                "手动同步更新项时询问 AI 摘要"
            } else {
                "AI 摘要关闭"
            }
        );
        let mut targets = row().flex_wrap().child(hint("现有空间"));
        for (i, (name, private)) in p.spaces.iter().enumerate() {
            let name = name.clone();
            let text = if *private {
                format!("{name} · 私密")
            } else {
                name.clone()
            };
            targets = targets.child(small(
                cx,
                format!("src-space-{i}"),
                text,
                p.val("space", cx) == name,
                move |s, w, cx| {
                    let p = &mut s.desk.sources_panel;
                    p.set("space", &name, w, cx);
                    if p.spaces.iter().any(|(k, flag)| k == &name && *flag) {
                        if let Some(edit) = p.edit.as_mut() {
                            edit.private = true;
                            edit.ai = false;
                        }
                    }
                    cx.notify();
                },
            ));
        }
        let mut types = row().flex_wrap().child(hint("已有类型"));
        for (i, (key, name)) in p.types.iter().enumerate() {
            let key = key.clone();
            types = types.child(small(
                cx,
                format!("src-type-{i}"),
                name.clone(),
                p.val("kind", cx) == key,
                move |s, w, cx| {
                    s.desk.sources_panel.set("kind", &key, w, cx);
                    cx.notify();
                },
            ));
        }
        let jira = c.provider == Provider::Jira;
        let running_notice = self
            .desk
            .sources
            .states
            .iter()
            .find(|s| s.running)
            .map(|s| format!("后台正在同步：{}", if s.progress.is_empty() { "进行中…" } else { &s.progress }));
        let cancel = |s: &mut Desktop, w: &mut Window, cx: &mut Ctx| {
            if s.desk.sources_panel.is_edit_dirty(cx) {
                s.confirm(
                    "当前连接器配置有未保存的改动（含新输入的凭据），确认放弃并返回？",
                    cx,
                    |s, w, cx| {
                        s.desk.sources_panel.clear_token(w, cx);
                        s.source_send(S::Refresh, cx)
                    },
                );
                return;
            }
            s.desk.sources_panel.clear_token(w, cx);
            s.source_send(S::Refresh, cx)
        };
        let mut scope = card()
            .flex_none()
            .gap_3()
            .child(title(if jira {
                "同步项目"
            } else {
                "同步空间和页面"
            }))
            .child(p.field(
                "keys",
                if jira {
                    "项目 Key，可用逗号分隔"
                } else {
                    "空间 Key，可用逗号分隔"
                },
            ));
        if !p.choices.is_empty() {
            let query = p.choice_query.clone();
            let filtered_choices: Vec<(String, String)> = p
                .choices
                .iter()
                .filter(|(key, name)| {
                    query.is_empty()
                        || key.to_lowercase().contains(&query)
                        || name.to_lowercase().contains(&query)
                })
                .cloned()
                .collect();
            let total_all = p.choices.len();
            let total = filtered_choices.len();
            let loaded = p.scope.loaded(24, total);
            let epoch = p.scope.epoch;
            let groups = loaded.div_ceil(8);
            scope = scope.child(
                row()
                    .flex_wrap()
                    .w_full()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(160.))
                            .child(kit::search(&p.fields["choice_filter"])),
                    )
                    .child(hint(format!("匹配 {total} / {total_all} 项"))),
            );
            let list = p.choice_rows.render(groups + 1, cx, move |s, i, cx| {
                if i >= groups {
                    return kit::more(
                        cx,
                        "scopes-more",
                        loaded,
                        Some(total),
                        s.busy,
                        false,
                        move |s, _, cx| {
                            let p = &mut s.desk.sources_panel;
                            if s.desk.page == Page::Connections
                                && p.edit.is_some()
                                && p.scope.advance(epoch, loaded, 24, total)
                            {
                                cx.notify()
                            }
                        },
                    )
                    .into_any_element();
                }
                let p = &s.desk.sources_panel;
                let keys = split(&p.val("keys", cx));
                let mut options = row().flex_wrap().gap_1().pb_2();
                for (key, name) in filtered_choices.iter().take(loaded).skip(i * 8).take(8) {
                    let selected = keys.contains(key);
                    let k = key.clone();
                    options = options.child(small(
                        cx,
                        format!("scope-{k}"),
                        short(&format!("{}  {name}", k), 24),
                        selected,
                        move |s, w, cx| {
                            let p = &s.desk.sources_panel;
                            let mut keys = split(&p.val("keys", cx));
                            if keys.contains(&k) {
                                keys.retain(|x| x != &k)
                            } else {
                                keys.push(k.clone())
                            }
                            p.set("keys", &keys.join(", "), w, cx);
                            cx.notify()
                        },
                    ));
                }
                options.into_any_element()
            });
            scope = scope.child(col().flex_none().h(px(185.)).child(list));
        }
        if !jira {
            scope = scope.child(p.field(
                "pages",
                "页面 ID，可用逗号分隔。包含指定页面及全部子页，可以与空间合并。",
            ));
        }
        scope = scope.child(
            row()
                .flex_wrap()
                .w_full()
                .gap_3()
                .child(p.field("labels", "筛选标签"))
                .child(p.field(
                    "extra",
                    if jira {
                        "附加 JQL 条件"
                    } else {
                        "附加 CQL 条件"
                    },
                )),
        );
        col()
            .flex_none()
            .w_full()
            .gap_3()
            .when_some(running_notice, |el, msg| {
                el.child(banner(BadgeTone::Accent, msg))
            })
            .child(page_header(
                title(format!(
                    "{} {} 连接器",
                    if c.id == 0 { "接入" } else { "编辑" },
                    provider_label(c.provider)
                )),
                kb_btn_bar()
                    .child(btn(cx, "edit-back", "取消", false, cancel))
                    .child(btn(cx, "edit-save", "保存连接器", true, |s, _, cx| {
                        s.submit_source(2, cx)
                    })),
            ))
            .child(
                card()
                    .flex_none()
                    .w_full()
                    .gap_3()
                    .when(c.id == 0, |r| {
                        r.child(setting_row(
                            "服务类型",
                            "",
                            segmented(
                                cx,
                                "src-provider",
                                ["Confluence", "Jira"],
                                usize::from(jira),
                                |s, i, w, cx| {
                                    s.switch_source_provider(
                                        if i == 1 {
                                            Provider::Jira
                                        } else {
                                            Provider::Confluence
                                        },
                                        w,
                                        cx,
                                    )
                                },
                            ),
                        ))
                        .child(card_divider())
                    })
                    .child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .gap_3()
                            .child(p.field("name", "连接器名称"))
                            .child(p.field("base", "服务地址，支持上下文路径")),
                    )
                    .child(
                        row()
                            .flex_wrap()
                            .gap_3()
                            .child(toggle(cx, "cloud", "Atlassian Cloud", c.cloud, |c| {
                                c.cloud = !c.cloud
                            }))
                            .child(toggle(cx, "basic", "账号密码 / API Token", c.basic, |c| {
                                c.basic = !c.basic
                            }))
                            .child(toggle(cx, "direct", "绕过全局代理", c.direct, |c| {
                                c.direct = !c.direct
                            }))
                            .child(toggle(cx, "http", "允许可信内网 HTTP", c.allow_http, |c| {
                                c.allow_http = !c.allow_http
                            })),
                    )
                    .child(hint(
                        "默认使用自建服务、PAT 和全局代理。使用 HTTP 时，账号和凭据将以明文传输。",
                    ))
                    .child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .gap_3()
                            .when(c.basic, |r| r.child(p.field("account", "用户名或邮箱")))
                            .child(p.field(
                                "token",
                                if c.has_secret {
                                    "凭据已保存，留空保留"
                                } else if c.basic {
                                    "密码或 API Token"
                                } else {
                                    "Personal Access Token"
                                },
                            )),
                    )
                    .child(
                        kb_btn_bar()
                            .child(btn(cx, "src-test", "测试连接", false, |s, _, cx| {
                                s.submit_source(0, cx)
                            }))
                            .child(btn(
                                cx,
                                "src-discover",
                                if jira {
                                    "拉取项目列表"
                                } else {
                                    "拉取空间列表"
                                },
                                false,
                                |s, _, cx| s.submit_source(1, cx),
                            )),
                    ),
            )
            .child(scope)
            .child(
                card()
                    .flex_none()
                    .w_full()
                    .gap_3()
                    .child(section_title("归档位置"))
                    .child(targets)
                    .child(templates)
                    .child(hint("试跑取此来源最近一条本地原文，使用当前模板草稿。不会读取新站点、调用模型或写入资料。"))
                    .when_some(self.desk.sources.trial.as_ref(),|panel,text|{
                        panel.child(col().gap_1().children(text.lines().map(|line|hint(line.to_owned()))))
                    })
                    .child(hint(rules))
                    .child(types)
                    .child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .gap_3()
                            .child(p.field("space", "知识库空间"))
                            .child(p.field("category", "分类前缀"))
                            .child(p.field("kind", "条目类型")),
                    )
                    .child(card_divider())
                    .child(
                        row()
                            .flex_wrap()
                            .gap_3()
                            .child(toggle(cx, "private", "默认私密", c.private, |c| {
                                c.private = !c.private;
                                if c.private {
                                    c.ai = false
                                }
                            }))
                            .when(jira, |r| {
                                r.child(toggle(cx, "comments", "包含评论", c.comments, |c| {
                                    c.comments = !c.comments
                                }))
                            })
                            .when(!jira, |r| {
                                r.child(toggle(
                                    cx,
                                    "mirror",
                                    "按页面树镜像分类",
                                    c.mirror,
                                    |c| c.mirror = !c.mirror,
                                ))
                            })
                            .when(self.desk.sources.ai_enabled && !c.private && !self.desk.options.private_first, |r| {
                                r.child(toggle(
                                    cx,
                                    "rerun",
                                    "更新后请求 AI 摘要",
                                    c.ai,
                                    |c| c.ai = !c.ai,
                                ))
                            }),
                    )
                    .child(hint(if self.desk.options.private_first {
                        "全局私密开关已启用，所有新资料均按私密收录。"
                    } else if !self.desk.sources.ai_enabled {
                        "知识库 AI 已关闭，保留来源设置，同步时只收录原文。"
                    } else {
                        "普通资料仍须审核。AI 摘要仅在手动确认时使用全局归类总结模型，跳过私密或敏感内容。"
                    })),
            )
            .child(
                card()
                    .flex_none()
                    .w_full()
                    .gap_3()
                    .child(setting_row(
                        "定时同步",
                        "每 5–1440 分钟同步一次，最多 50000 条；截断结果不标记缺失或推进游标",
                        switch(cx, "timer", c.enabled, false, |s, next, _, cx| {
                            if let Some(c) = &mut s.desk.sources_panel.edit {
                                c.enabled = next;
                            }
                            cx.notify();
                        }),
                    ))
                    .when(!p.num_error.is_empty(), |r| {
                        r.child(banner(BadgeTone::Danger, p.num_error.clone()))
                    })
                    .child(
                        row()
                            .flex_wrap()
                            .w_full()
                            .gap_3()
                            .child(p.field("minutes", "轮询间隔（分钟）"))
                            .child(p.field("limit", "条数上限"))
                            .child(p.field("delay", "请求间隔（毫秒）")),
                    ),
            )
            .child(
                row()
                    .w_full()
                    .justify_end()
                    .gap_2()
                    .child(btn(cx, "edit-cancel", "取消", false, cancel))
                    .child(btn(cx, "edit-submit", "保存连接器", true, |s, _, cx| {
                        s.submit_source(2, cx)
                    })),
            )
    }
    fn switch_source_provider(&mut self, provider: Provider, w: &mut Window, cx: &mut Ctx) {
        let p = &mut self.desk.sources_panel;
        if let Some(current) = &p.edit {
            if current.provider == provider || current.id != 0 {
                return;
            }
            if p.val("name", cx) == provider_label(current.provider) {
                p.set("name", provider_label(provider), w, cx);
            }
        }
        for id in ["keys", "pages", "extra", "labels"] {
            p.set(id, "", w, cx);
        }
        p.clear_token(w, cx);
        p.choices.clear();
        p.scope.reset();
        p.choice_rows.reset();
        if let Some(current) = &mut p.edit {
            current.provider = provider;
        }
        cx.notify();
    }
}
