use super::*;
use dj_studio::ai::{EmbeddingMode, LOCAL_MODELS};

impl Desktop {
    pub(super) fn vector_remote(&self) -> bool {
        self.desk.ai.roles.mode != EmbeddingMode::Local
    }
    pub(super) fn vector_label(&self) -> String {
        let ai = &self.desk.ai;
        let r = &ai.roles;
        match r.mode {
            EmbeddingMode::Local => format!("本机 ONNX  ·  {}", r.local_model),
            EmbeddingMode::Ollama => format!("Ollama  ·  {}  ·  {}", r.ollama_model, r.ollama_url),
            EmbeddingMode::Remote => ai
                .provider(&r.remote)
                .filter(|p| p.enabled)
                .map(|p| format!("{}  ·  {}", p.model, p.base_url))
                .unwrap_or_else(|| "尚未分配可用的向量模型".to_string()),
        }
    }
    pub(super) fn knowledge_settings(&self, cx: &mut Ctx) -> impl IntoElement {
        let d = &self.desk;
        let opts = d.options;
        let ai = &d.ai;
        let ready = match ai.roles.mode {
            EmbeddingMode::Local => LOCAL_MODELS
                .iter()
                .position(|id| *id == ai.roles.local_model)
                .is_some_and(|i| ai.local_ready[i]),
            _ => !ai.embedding_id().is_empty(),
        };
        let chat = ai
            .chat("ask")
            .map(|p| format!("{} · {}", p.name, p.model))
            .unwrap_or_else(|| "尚未分配问答模型".to_string());
        col()
            .id("kb-options")
            .overflow_y_scrollbar()
            .flex_1()
            .min_h_0()
            .w_full()
            .p_5()
            .child(
                page_container(860.)
                    .child(title("知识库设置"))
                    .child(self.capture_settings(cx))
                    .child(self.processing_settings(cx))
                    .child(
                        card()
                            .flex_none()
                            .w_full()
                            .gap_3()
                            .child(page_header(
                                section_title("默认问答方式"),
                                btn(cx, "bind-ask", "前往 AI 服务", false, |s, w, cx| {
                                    s.open_ai(1, w, cx)
                                }),
                            ))
                            .child(setting_row(
                                "问答来源",
                                format!(
                                    "当前全局模型：{chat}。可在单次问答时切换，调用前会确认发送范围。"
                                ),
                                segmented(
                                    cx,
                                    "default-answer-mode",
                                    ["原文摘录", "全局模型"],
                                    usize::from(opts.model_first),
                                    move |s, i, _, cx| {
                                        if i == 1 && s.desk.ai.chat("ask").is_none() {
                                            s.alert("请先在 AI 服务中分配问答模型", cx);
                                        } else {
                                            s.set_options(
                                                Options {
                                                    model_first: i == 1,
                                                    ..opts
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                ),
                            )),
                    )
                    .child(
                        card()
                            .flex_none()
                            .w_full()
                            .gap_3()
                            .child(page_header(
                                section_title("检索与索引"),
                                btn(cx, "bind-vectors", "管理向量模型", false, |s, w, cx| {
                                    s.open_ai(2, w, cx)
                                }),
                            ))
                            .child(setting_row(
                                "检索模式",
                                self.vector_label(),
                                segmented(
                                    cx,
                                    "default-search-mode",
                                    ["全文检索", "混合检索"],
                                    usize::from(opts.semantic),
                                    move |s, i, _, cx| {
                                        if i == 1 && (s.desk.count == 0 || !ready) {
                                            s.alert(
                                                if s.desk.count == 0 && ready {
                                                    "请先建立向量索引后再启用混合检索"
                                                } else {
                                                    "请先在应用设置中配置向量模型并建立向量索引"
                                                },
                                                cx,
                                            );
                                        } else {
                                            s.set_options(
                                                Options {
                                                    semantic: i == 1,
                                                    ..opts
                                                },
                                                cx,
                                            );
                                        }
                                    },
                                ),
                            ))
                            .child(self.index_coverage(cx))
                            .child(card_divider())
                            .child(setting_row(
                                "向量与全文索引",
                                format!(
                                    "当前模型已索引 {} 个片段。仅已发布、非私密且可用的版本参与检索。",
                                    d.count
                                ),
                                btn(
                                    cx,
                                    "reindex",
                                    if d.count == 0 {
                                        "建立向量索引"
                                    } else {
                                        "恢复并重建索引"
                                    },
                                    d.count == 0,
                                    move |s, _, cx| {
                                        if !ready {
                                            s.alert(
                                                "请在应用设置的 AI 服务中下载或配置向量模型",
                                                cx,
                                            );
                                            return;
                                        }
                                        let target = s.vector_label();
                                        let key = s.desk.ai.embedding_id();
                                        let first = s.desk.count == 0;
                                        let msg = if s.vector_remote() {
                                            if first {
                                                format!("建立向量索引将分批发送所有可检索资料的标题及正文片段，可能涵盖全文。确认信任此服务并继续？\n\n{target}")
                                            } else {
                                                format!("恢复全文并重建向量时将分批发送所有可检索资料的标题及正文片段，可能涵盖全文。确认信任此服务并继续？\n\n{target}")
                                            }
                                        } else if first {
                                            format!("使用 {target} 在本机建立向量索引？较大的知识库可能需要几分钟。")
                                        } else {
                                            format!("使用 {target} 在本机恢复并重建全文和向量索引？较大的知识库可能需要几分钟。")
                                        };
                                        s.confirm(msg, cx, move |s, _, cx| {
                                            s.request(Op::Rebuild(key), None, cx)
                                        })
                                    },
                                ),
                            )),
                    )
                    .child(
                        card()
                            .flex_none()
                            .w_full()
                            .gap_3()
                            .child(section_title("隐私策略"))
                            .child(setting_row(
                                "新资料默认标为私密",
                                "适用于新建和导入的资料，不更改原有资料。私密内容不参与公开检索和问答。",
                                switch(
                                    cx,
                                    "default-private",
                                    opts.private_first,
                                    false,
                                    move |s, next, _, cx| {
                                        s.set_options(
                                            Options {
                                                private_first: next,
                                                ..opts
                                            },
                                            cx,
                                        )
                                    },
                                ),
                            )),
                    ),
            )
    }
}

use gpui::component::scroll::ScrollableElement as _;
