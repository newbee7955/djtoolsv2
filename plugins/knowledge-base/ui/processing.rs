use super::*;
use dj_studio::{
    capture::Op as Action,
    processing::{Policy, Recipe, Status},
};
#[derive(Default)]
pub(super) struct Form {
    pub space: String,
    pub draft: Option<Policy>,
    pub once: Option<Recipe>,
    pub ai_reset_notice: bool,
}

impl Form {
    pub(super) fn refresh(&mut self, policies: &[(String, Policy)]) {
        // A save replaces the revision, and restoring inheritance returns it
        // to zero. A draft for the old revision must never become active again.
        if let Some(draft) = self.draft {
            if !policies.iter().any(|(name, saved)| {
                name == &self.space && saved.rev == draft.rev && *saved != draft
            }) {
                self.draft = None;
                self.ai_reset_notice = false;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Form, Policy, Recipe};
    #[test]
    fn saved_draft_stays_cleared_after_reset_to_inherited_policy() {
        let initial = Policy::default();
        let draft = Policy {
            recipe: Some(Recipe::Document),
            ..initial
        };
        let mut form = Form {
            space: "工作".into(),
            draft: Some(draft),
            ..Default::default()
        };
        form.refresh(&[("工作".into(), initial)]);
        assert_eq!(form.draft, Some(draft));
        form.refresh(&[("工作".into(), Policy { rev: 17, ..draft })]);
        form.refresh(&[("工作".into(), initial)]);
        assert_eq!(form.draft, None);
    }
}

fn description(recipe: Option<Recipe>) -> &'static str {
    match recipe {
        Some(Recipe::Document) => "文件按标题、段落或工作表行分段。请从文件预览确认收录。",
        Some(Recipe::Project) => "适用于 Jira 和 Confluence。请先配置对应来源，在数据来源编辑页试跑。仅有字段时不能预览正文。",
        Some(Recipe::Conversation) => {
            "到 AI 会话勾选一条已扫描会话，在「试跑会话」中选择本空间。未保存的规则也可试跑。"
        }
        _ => "使用原有处理方式。新资料仍须审核发布后才能参与公开问答。",
    }
}
impl Desktop {
    pub(super) fn policy_draft(&self) -> Option<(String, Policy)> {
        let form = &self.desk.capture_panel.policy;
        let p = form.draft?;
        self.desk
            .capture
            .policies
            .iter()
            .find(|(name, stored)| *name == form.space && p.rev == stored.rev && p != *stored)
            .map(|(name, _)| (name.clone(), p))
    }
    pub(super) fn processing_settings(&self, cx: &mut Ctx) -> Div {
        let d = &self.desk;
        let form = &d.capture_panel.policy;
        let policies = &d.capture.policies;
        let i = policies
            .iter()
            .position(|(name, _)| *name == form.space)
            .unwrap_or(0);
        let panel = card()
            .flex_none()
            .w_full()
            .gap_3()
            .child(section_title("处理策略"));
        let Some((name, stored)) = policies.get(i) else {
            return panel.child(hint("请先在资料管理中新建空间"));
        };
        let p = form
            .draft
            .filter(|p| form.space == *name && p.rev == stored.rev)
            .unwrap_or(*stored);
        let space = name.clone();
        let options = [
            None,
            Some(Recipe::Legacy),
            Some(Recipe::Document),
            Some(Recipe::Project),
            Some(Recipe::Conversation),
        ];
        let label = |r: Option<Recipe>| r.map_or("继承默认", Recipe::label);
        let mut panel = panel
            .child(setting_row(
                "空间",
                format!("当前规则 · {}", label(stored.recipe)),
                select(
                    cx,
                    "policy-space",
                    name.clone(),
                    policies.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>(),
                    Some(i),
                    |s, i, _, cx| {
                        let Some(target) = s.desk.capture.policies.get(i).map(|(n, _)| n.clone())
                        else {
                            return;
                        };
                        if target == s.desk.capture_panel.policy.space {
                            return;
                        }
                        if s.policy_draft().is_some() {
                            s.confirm(
                                format!(
                                    "当前空间的策略草稿尚未保存，切换到「{target}」将丢弃这些改动。继续？"
                                ),
                                cx,
                                move |s, _, cx| {
                                    s.desk.capture_panel.policy.space = target;
                                    s.desk.capture_panel.policy.draft = None;
                                    s.desk.capture_panel.policy.ai_reset_notice = false;
                                    cx.notify();
                                },
                            );
                        } else {
                            s.desk.capture_panel.policy.space = target;
                            s.desk.capture_panel.policy.draft = None;
                            s.desk.capture_panel.policy.ai_reset_notice = false;
                            cx.notify();
                        }
                    },
                ),
            ))
            .child(setting_row(
                "模板",
                description(p.recipe),
                select(
                    cx,
                    "policy-recipe",
                    label(p.recipe),
                    options.map(label),
                    options.iter().position(|r| *r == p.recipe),
                    move |s, i, _, cx| {
                        let next_recipe = options[i];
                        let ai_was_on = p.ask_ai;
                        let form = &mut s.desk.capture_panel.policy;
                        form.space = space.clone();
                        form.draft = Some(Policy {
                            recipe: next_recipe,
                            ask_ai: false,
                            ..p
                        });
                        if ai_was_on {
                            form.ai_reset_notice = true;
                            s.notice = "切换模板已将「AI 整理」重置为关闭，如需启用请重新确认开启。".into();
                        } else {
                            form.ai_reset_notice = false;
                        }
                        cx.notify()
                    },
                ),
            ))
            .when(form.ai_reset_notice, |el| {
                el.child(banner(
                    BadgeTone::Warning,
                    "切换模板已将「AI 整理」重置为关闭，如需启用请在下方重新选择。",
                ))
            });
        if p.recipe.is_some() {
            let space = name.clone();
            if !matches!(p.recipe, Some(Recipe::Project)) {
                panel = panel.child(setting_row(
                    "AI 整理",
                    "仅限手动操作并逐次确认。试跑和定时同步不会调用模型。",
                    segmented(
                        cx,
                        "policy-ai",
                        ["关闭", "手动时询问"],
                        usize::from(p.ask_ai),
                        move |s, i, _, cx| {
                            let f = &mut s.desk.capture_panel.policy;
                            f.space = space.clone();
                            f.draft = Some(Policy {
                                ask_ai: i == 1,
                                ..p
                            });
                            if i == 1 {
                                f.ai_reset_notice = false;
                            }
                            cx.notify()
                        },
                    ),
                ));
            }
            let space = name.clone();
            panel = panel.child(setting_row(
                "语义索引",
                "仅控制发布后的提醒，不自动发送正文。",
                segmented(
                    cx,
                    "policy-vector",
                    ["仅全文", "提醒补建"],
                    usize::from(p.remind_vector),
                    move |s, i, _, cx| {
                        let f = &mut s.desk.capture_panel.policy;
                        f.space = space.clone();
                        f.draft = Some(Policy {
                            remind_vector: i == 1,
                            ..p
                        });
                        cx.notify()
                    },
                ),
            ));
        }
        let space = name.clone();
        let token = d.capture.token;
        let mut buttons = kb_btn_bar().child(btn(
            cx,
            "policy-save",
            format!("保存到{name}"),
            true,
            move |s, _, cx| {
                s.request(
                    Op::Capture(Box::new(Action::SavePolicy {
                        space: space.clone(),
                        token,
                        policy: p,
                    })),
                    None,
                    cx,
                )
            },
        ));
        let space = name.clone();
        buttons = buttons.child(small(
            cx,
            "policy-reset",
            "恢复继承",
            false,
            move |s, _, cx| {
                if p.rev == 0 {
                    // No saved override exists. Discard the local edit only.
                    s.desk.capture_panel.policy.draft = None;
                    cx.notify();
                    return;
                }
                s.request(
                    Op::Capture(Box::new(Action::SavePolicy {
                        space: space.clone(),
                        token,
                        policy: Policy {
                            rev: p.rev,
                            ..Default::default()
                        },
                    })),
                    None,
                    cx,
                )
            },
        ));
        let space = name.clone();
        let sample = d.capture.files.iter().position(|f| !f.blocked);
        if matches!(p.recipe, None | Some(Recipe::Document | Recipe::Legacy)) {
            buttons = buttons.child(small(
                cx,
                "policy-try",
                if sample.is_some() {
                    "试跑首个文件"
                } else {
                    "选择试跑文件"
                },
                false,
                move |s, _, cx| {
                    if let Some(index) = sample {
                        s.request(
                            Op::Capture(Box::new(Action::Preview {
                                token,
                                index,
                                category: space.clone(),
                                private: false,
                                settings: true,
                                once: Some(p.recipe.unwrap_or(Recipe::Legacy)),
                            })),
                            None,
                            cx,
                        )
                    } else {
                        s.pick(Pick::Open, cx, |s, path, _, cx| {
                            s.request(Op::Capture(Box::new(Action::Scan(vec![path]))), None, cx)
                        })
                    }
                },
            ));
        }
        panel = panel.child(buttons);
        if d.capture.preview.as_ref().is_some_and(|v| {
            v.settings
                && v.category == *name
                && v.input.once == Some(p.recipe.unwrap_or(Recipe::Legacy))
        }) {
            panel = panel.child(self.preview_panel(cx, false))
        }
        panel
    }
    pub(super) fn preview_panel(&self, cx: &mut Ctx, allow_save: bool) -> Div {
        let d = &self.desk;
        let mut panel = col().gap_2().w_full().flex_none();
        let Some(v) = &d.capture.preview else {
            return panel;
        };
        if allow_save && v.settings {
            return panel.child(hint("设置页试跑仅供参考，请在此重新预览后收录"));
        }
        let name = d
            .capture
            .files
            .get(v.index)
            .and_then(|f| f.name.rsplit(['\\', '/']).next())
            .unwrap_or("文件");
        panel = panel
            .child(label(format!(
                "{} · {} · {} · {} · {} 段",
                name,
                v.category,
                v.recipe.label(),
                v.status.label(),
                v.count
            )))
            .child(hint(format!(
                "{} · 本机试跑，无模型请求。{}",
                if v.private {
                    "私密，仅在本机保留"
                } else {
                    "审核后可发布"
                },
                v.reason
            )));
        panel = panel.child(hint(
            "策略只用于新增或内容变化的版本，已收录且内容相同的资料保留原分段。",
        ));
        for (loc, body) in &v.samples {
            panel = panel.child(hint(loc.clone())).child(label(body.clone()))
        }
        if allow_save {
            let (token, nonce) = (d.capture.token, v.nonce);
            let confirmed = v.from_confirmation.then_some(v.index);
            panel = panel.child(small(
                cx,
                "preview-skip",
                "跳过本次",
                false,
                move |s, _, cx| {
                    if let Some(index) = confirmed.filter(|_| s.desk.capture.token == token) {
                        s.desk.capture_panel.skip_confirmed_row(index);
                    }
                    s.request(
                        Op::Capture(Box::new(Action::DismissPreview { token, nonce })),
                        None,
                        cx,
                    )
                },
            ));
        }
        if allow_save && v.input != d.capture_panel.preview_input(cx) {
            return panel.child(hint("空间、私密或本次规则已变化，请重新预览后确认。"));
        }
        if allow_save && v.status != Status::Blocked {
            let (token, index, nonce) = (d.capture.token, v.index, v.nonce);
            let link = v.status != Status::Text;
            let ask_ai = d.capture.offer_capture_ai(&v.category);
            if d.capture.files.get(index).is_some_and(|f| f.image)
                && matches!(v.status, Status::Text | Status::Empty)
                && !v.private
                && d.capture.prefs.ai
                && ask_ai
            {
                panel=panel.child(small(cx,"preview-vision","确认视觉模型收录",false,move|s,_,cx|{
                    let Some(model)=s.desk.ai.chat("vision-ingest") else{return s.alert("请先配置图片收录模型",cx)};
                    let msg=format!("允许向 {} 的 {} 发送这一张图片的缩略图？请确认画面没有敏感或私密内容。",model.base_url,model.model);
                    let vision=Some(dj_studio::selection(model));
                    s.confirm(msg,cx,move |s,_,cx|{
                        let p=&s.desk.capture_panel;
                        let action=Action::ApplyPreview{token,index,nonce,input:p.preview_input(cx),vision,archive:p.archive,link:false};
                        s.request(Op::Capture(Box::new(action)),None,cx)
                    })
                }));
            }
            if !link && ask_ai && !v.private && d.capture.prefs.ai {
                panel=panel.child(small(cx,"preview-ai","收录并 AI 归类",false,move|s,_,cx|{
                    let Some(model)=s.desk.ai.chat("classify") else{return s.alert("请先配置归类模型",cx)};
                    let msg=format!("允许向 {} 的 {} 发送标题、正文最多 8000 字及普通分类模板和标签？自动采纳归类和摘要，原文仍待审核。",model.base_url,model.model);

                    let meta=dj_studio::capture::Metadata{classify:Some(dj_studio::selection(model)),..Default::default()};
                    s.confirm(msg,cx,move|s,_,cx|{
                        let p=&s.desk.capture_panel;
                        let op=Action::ApplyPreview{token,index,nonce,input:p.preview_input(cx),vision:None,archive:p.archive,link:false};
                        s.request(Op::Capture(Box::new(Action::Confirm(Box::new(op),meta))),None,cx)
                    })
                }));
            }
            panel = panel.child(btn(
                cx,
                "preview-apply",
                if link {
                    "仅保存链接（不参与问答）"
                } else {
                    "按预览收录待审"
                },
                true,
                move |s, _, cx| {
                    let archive = s.desk.capture_panel.archive;
                    s.request(
                        Op::Capture(Box::new(Action::ApplyPreview {
                            input: s.desk.capture_panel.preview_input(cx),
                            vision: None,
                            token,
                            index,
                            nonce,
                            archive,
                            link,
                        })),
                        None,
                        cx,
                    )
                },
            ));
        }
        panel
    }
}
