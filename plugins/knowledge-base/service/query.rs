use super::*;

// Only the first, explicitly approved search may contact an embedding model.
// Keep its result (including a local fallback) for the next batches.
pub(super) struct EmbeddingPage {
    key: String,
    query: String,
    vector: Option<Vec<f32>>,
}
impl Studio {
    fn vector_key(&self, key: &str) -> Result<()> {
        ensure!(
            !key.is_empty() && self.ai.view().embedding_id() == key,
            "向量模型已变化，请重新确认"
        );
        Ok(())
    }
    fn query_embedding(&mut self, key: &str, text: &str) -> Result<Vec<f32>> {
        self.vector_key(key)?;
        ensure!(
            !text.trim().is_empty() && text.len() <= 4096 && !dj_knowledge::sensitive(text),
            "查询为空、过长或可能包含敏感信息，请使用本地全文检索"
        );
        ensure!(
            self.kb.vector_count(key)? > 0,
            "请在知识库设置中重建当前模型的索引，或关闭混合检索"
        );
        self.ai.embed_query(text)
    }
    pub(super) fn query(&mut self, op: Op) -> Result<Update> {
        self.library.ensure_ready()?;
        if matches!(
            &op,
            Op::Rebuild(_)
                | Op::Digest { .. }
                | Op::Hybrid { key: Some(_), .. }
                | Op::AskModel {
                    selection: Some(_),
                    ..
                }
                | Op::AskModel {
                    vectors: Some(_),
                    ..
                }
        ) {
            ensure!(
                capture::prefs(&self.root)?.ai,
                "知识库 AI 已停用。请启用或选择全文检索与原文摘录"
            );
        }
        let mut fallback = false;
        let mut view = match op {
            Op::IndexStatus => {
                return Ok(Update::Index {
                    count: self.count()?,
                    notice: String::new(),
                })
            }
            Op::Rebuild(key) => {
                self.vector_key(&key)?;
                let articles = self.kb.pause_index(false)?;
                let mut processed = 0usize;
                crate::progress::report(&format!("正在重建向量索引（全文 {articles} 篇）…"));
                let count = self.kb.rebuild_vectors(&key, |texts| {
                    crate::progress::check()?;
                    let v = self.ai.embed(texts)?;
                    processed += texts.len();
                    crate::progress::report(&format!("正在重建向量索引（已处理 {processed} 个片段）…"));
                    crate::progress::check()?;
                    Ok(v)
                });
                return self.cap_view(
                    match count {
                        Ok(count) => format!("已恢复并重建全文 {articles} 篇、向量 {count} 个片段"),
                        Err(e) => format!("全文已恢复 {articles} 篇，向量重建未完成 · {e}"),
                    },
                    false,
                );
            }
            Op::RenameChat(id, name) => {
                self.kb.rename_chat(id, &name)?;
                self.kb.handle(Note::Chat { id })?
            }
            Op::ChatPage(id, n) => self.kb.chat_page(id, n)?,
            Op::Digest {
                selection: binding,
                query,
                items,
            } => {
                ensure!(
                    self.ai.view().chat("chat-summary").map(selection).as_ref() == Some(&binding),
                    "模型已变化，请重新确认"
                );
                let turn = self.kb.summarize(&query, &items, |p| {
                    crate::progress::check()?;
                    let answer = self.ai.chat("chat-summary", p)?;
                    crate::progress::check()?;
                    Ok(answer)
                })?;
                self.summary = Some(turn.clone());
                return Ok(Update::Digest(Box::new(turn)));
            }
            Op::ContinueDigest => {
                let result = self.summary.take().context("摘要已失效，请重新生成")?;
                self.kb.promote(&result)?
            }
            Op::Hybrid {
                key,
                query,
                offset,
                facets,
            } => {
                ensure!(!facets.invalid_dates, "日期格式不正确");
                if offset == 0 {
                    self.query_cache = key.as_ref().map(|id| EmbeddingPage {
                        key: id.clone(),
                        query: query.clone(),
                        vector: self.query_embedding(id, &query).ok(),
                    });
                }
                let vectors = if let Some(id) = &key {
                    let cached = self
                        .query_cache
                        .as_ref()
                        .filter(|page| page.key == *id && page.query == query)
                        .context("检索条件已变化，请重新检索")?;
                    cached.vector.as_deref()
                } else {
                    None
                };
                fallback = key.is_some() && vectors.is_none();
                crate::progress::check()?;
                self.kb
                    .scoped_search(&query, offset, key.as_deref().zip(vectors), &facets)?
            }
            Op::AskModel {
                private,
                rewrite,
                facets,
                selection: binding,
                vectors,
                conversation,
                question,
            } => {
                if let Some(ref selected) = binding {
                    ensure!(
                        self.ai.view().chat("ask").map(selection).as_ref() == Some(selected),
                        "问答模型已变更，请重新确认"
                    );
                }
                ensure!(!facets.invalid_dates, "日期格式不正确");
                if rewrite {
                    ensure!(
                        !private && vectors.is_none() && facets.empty(),
                        "改写追问仅可使用未筛选的普通对话"
                    );
                    let view = self.kb.assisted_followup(
                        conversation.context("请先开始对话")?,
                        &question,
                        &binding.context("请配置问答模型")?,
                        |prompt| {
                            crate::progress::check()?;
                            let answer = self.ai.chat("ask", prompt)?;
                            crate::progress::check()?;
                            Ok(answer)
                        },
                    )?;
                    return Ok(Update::Knowledge(Box::new(view)));
                }
                if private {
                    ensure!(
                        vectors.is_none() && conversation.is_none(),
                        "私密问答不允许向量服务或会话历史"
                    );
                    let view = if binding.is_some() {
                        let config = self.ai.view();
                        let p = config.chat("ask").context("未配置问答模型")?;
                        ensure!(
                            p.local && private_endpoint(&p.base_url),
                            "私密问答仅支持 127.0.0.1 或 [::1] 上的问答模型"
                        );
                        self.kb.private_answer(
                            &question,
                            &facets,
                            Some(Box::new(|prompt| {
                                crate::progress::check()?;
                                let answer = self.ai.chat("ask", prompt)?;
                                crate::progress::check()?;
                                Ok(answer)
                            })),
                        )?
                    } else {
                        self.kb.private_answer(&question, &facets, None)?
                    };
                    return Ok(Update::Knowledge(Box::new(view)));
                }
                let embedding = vectors
                    .as_ref()
                    .and_then(|key| self.query_embedding(key, &question).ok());
                fallback = vectors.is_some() && embedding.is_none();
                crate::progress::check()?;
                let vec = vectors.as_deref().zip(embedding.as_deref());
                if binding.is_some() {
                    self.kb.scoped_dialog(
                        conversation,
                        &question,
                        vec,
                        &facets,
                        Some(Box::new(|p| {
                            crate::progress::check()?;
                            let answer = self.ai.chat("ask", p)?;
                            crate::progress::check()?;
                            Ok(answer)
                        })),
                    )?
                } else {
                    self.kb
                        .scoped_dialog(conversation, &question, vec, &facets, None)?
                }
            }
            _ => bail!("无效检索请求"),
        };
        if fallback {
            view.notice = "向量模型或当前索引不可用，本次已改用本地全文检索".into();
        }
        Ok(Update::Knowledge(Box::new(view)))
    }
    // Only the built-in allowlist supplies URLs, file names, sizes and hashes.
    // Redirects are for these public files alone and carry no model secrets.
}

// p.local disables proxies; net::agent refuses redirects.
fn private_endpoint(base: &str) -> bool {
    url::Url::parse(base).is_ok_and(|u| {
        matches!(u.scheme(), "http" | "https")
            && matches!(u.host_str(), Some("127.0.0.1" | "[::1]"))
            && u.username().is_empty()
            && u.password().is_none()
    })
}
#[test]
fn private_endpoints_only() {
    for endpoint in [
        "https://localhost:8080",
        "http://127.0.0.1.example.com",
        "https://127.0.0.1@remote.example",
        "https://192.168.1.2",
    ] {
        assert!(!private_endpoint(endpoint));
    }
    assert!(private_endpoint("http://127.0.0.1:1234/v1"));
    assert!(private_endpoint("http://[::1]/v1"));
}
