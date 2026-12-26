use super::*;
#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;

#[path = "search_page.rs"]
mod search_page;
#[path = "vector_plan.rs"]
mod vector_plan;
pub(super) use search_page::EmbeddingPage;
pub(super) use vector_plan::FillGrant;
impl Studio {
    pub(super) fn remind_vectors(&self, items: &[(i64, i64)]) -> bool {
        if items.is_empty() || self.ai.view().embedding_id().is_empty() {
            return false;
        }
        // Publishing already succeeded. A failed optional reminder should never
        // turn that into an ambiguous failure or retrieve full document bodies.
        rusqlite::Connection::open_with_flags(
            self.home.join("knowledge.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .ok()
        .and_then(|db| published_reminder(&db, items).ok())
        .unwrap_or(false)
    }
    fn vector_key(&self, key: &str) -> Result<()> {
        ensure!(
            !key.is_empty() && self.ai.view().embedding_id() == key,
            "向量模型已变化，请重新确认"
        );
        Ok(())
    }
    fn approved_embedding(
        &mut self,
        key: &str,
        text: &str,
        facets: &dj_studio::records::Facets,
    ) -> Result<(Option<Vec<f32>>, String)> {
        if key.is_empty() {
            return Ok((None, "未配置向量模型 · 仅使用全文检索".into()));
        }
        self.vector_key(key)?;
        if text.trim().is_empty() || text.len() > 4096 || dj_knowledge::sensitive(text) {
            return Ok((None, "检索词为空、过长或可能敏感 · 已保留在本地".into()));
        }
        crate::progress::check()?;
        let c = self.kb.vector_coverage(key, facets)?;
        if c.valid == 0 || !c.reason.is_empty() {
            let why = if c.reason.is_empty() {
                "当前范围没有可用的语义索引"
            } else {
                &c.reason
            };
            return Ok((None, format!("{why} · 仅使用全文检索")));
        }
        crate::progress::check()?;
        check_embedding(&self.root, &self.home, key)?;
        let v = self.ai.embed_query(text);
        check_embedding(&self.root, &self.home, key)?;
        Ok(match v {
            Ok(vector) if c.dimensions != Some(vector.len()) => (
                None,
                "向量维度已变化 · 本次仅使用全文检索，请重建语义索引".into(),
            ),
            Ok(vector) => (
                Some(vector),
                if c.missing == 0 {
                    String::new()
                } else {
                    format!(
                        "语义覆盖 {}/{} 段，未覆盖的资料仅用全文检索",
                        c.valid, c.expected
                    )
                },
            ),
            Err(_) => (None, "向量模型调用失败 · 本次已改用全文检索".into()),
        })
    }
    pub(super) fn query(&mut self, op: Op) -> Result<Update> {
        self.library.ensure_ready()?;
        if matches!(
            &op,
            Op::Rebuild(_)
                | Op::DigestPage { .. }
                | Op::FillVectors { .. }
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
        let mut notice = String::new();
        let mut view = match op {
            Op::IndexStatus => {
                return Ok(Update::Index {
                    count: self.count()?,
                    notice: String::new(),
                })
            }
            Op::CheckCoverage { key, facets } => {
                return self.coverage(&key, &facets, String::new())
            }
            Op::FillVectors { key, nonce } => return self.fill_missing(&key, nonce),
            Op::Rebuild(key) => {
                self.vector_key(&key)?;
                let articles = self.kb.pause_index(false)?;
                let mut processed = 0usize;
                crate::progress::report(&format!("正在重建向量索引（全文 {articles} 篇）…"));
                let count = self.kb.rebuild_vectors(&key, |texts| {
                    check_embedding(&self.root, &self.home, &key)?;
                    let v = self.ai.embed(texts)?;
                    processed += texts.len();
                    crate::progress::report(&format!(
                        "正在重建向量索引（已处理 {processed} 个片段）…"
                    ));
                    check_embedding(&self.root, &self.home, &key)?;
                    Ok(v)
                });
                return self.cap_view(
                    match count {
                        Ok(count) => format!("已恢复并重建全文 {articles} 篇、向量 {count} 个片段"),
                        Err(e) => format!("全文已恢复 {articles} 篇，向量重建未完成 · {e}"),
                    },
                    false,
                    None,
                );
            }
            Op::RenameChat(id, name) => {
                self.kb.rename_chat(id, &name)?;
                self.kb.chat_page(id, 0)?
            }
            Op::ChatPage(id, n) => self.kb.chat_page(id, n)?,
            Op::Digest { .. } => bail!("旧检索结果已失效，请重新检索"),
            Op::DigestPage {
                selection: binding,
                nonce,
                items,
            } => {
                ensure!(
                    self.ai.view().chat("chat-summary").map(selection).as_ref() == Some(&binding),
                    "模型已变化，请重新确认"
                );
                let page = self.query_cache.as_ref().context("请重新检索")?;
                ensure!(
                    page.accepts(&self.home, nonce, &items) && self.home == kb_home(&self.root)?,
                    "资料、范围或当前知识库已变更，请重新检索"
                );
                if let Some(key) = &page.key {
                    ensure!(
                        self.ai.view().embedding_id() == *key,
                        "向量模型已变化，请重新检索"
                    );
                }
                let (turn, positions) =
                    self.kb
                        .summarize_hits(&page.query, &items, &page.facets, &page.hits, |p| {
                            let check = || -> Result<()> {
                                crate::progress::check()?;
                                let models = crate::ai::Service::public_view(&self.root)?;
                                ensure!(
                                    page.accepts(&self.home, nonce, &items)
                                        && capture::prefs(&self.root)?.ai
                                        && kb_home(&self.root)? == self.home
                                        && models.chat("chat-summary").map(selection).as_ref()
                                            == Some(&binding)
                                        && page
                                            .key
                                            .as_ref()
                                            .is_none_or(|key| models.embedding_id() == *key),
                                    "检索已过期、授权或模型已变更，请重新检索"
                                );
                                Ok(())
                            };
                            check()?;
                            let answer = self.ai.chat("chat-summary", p)?;
                            check()?;
                            Ok(answer)
                        })?;
                self.summary = Some((turn.clone(), positions));
                return Ok(Update::Digest(Box::new(turn)));
            }
            Op::ContinueDigest => {
                let (result, positions) = self.summary.take().context("摘要已失效，请重新生成")?;
                ensure!(
                    self.home == kb_home(&self.root)?,
                    "知识库已切换，请重新检索"
                );
                self.kb.promote_at(&result, &positions)?
            }
            Op::Hybrid {
                key,
                query,
                offset,
                facets,
            } => self.search_page(&query, offset, key.as_deref(), &facets, false)?,
            Op::RelatedText {
                query,
                offset,
                facets,
            } => self.search_page(&query, offset, None, &facets, true)?,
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
                let root = self.root.clone();
                let current = self.home.clone();
                let check_ask = || -> Result<()> {
                    crate::progress::check()?;
                    ensure!(
                        capture::prefs(&root)?.ai && kb_home(&root)? == current,
                        "知识库已切换或 AI 授权已撤销"
                    );
                    let config = crate::ai::Service::public_view(&root)?;
                    let model = config.chat("ask").context("请重新确认问答模型")?;
                    ensure!(
                        Some(selection(model)) == binding
                            && (!private || (model.local && private_endpoint(&model.base_url))),
                        "问答模型已变化，请重新确认"
                    );
                    Ok(())
                };
                let exact = !private && self.kb.exact_issue(&question, &facets)?;
                if rewrite && !exact {
                    ensure!(
                        !private && vectors.is_none() && facets.empty(),
                        "改写追问仅可使用未筛选的普通对话"
                    );
                    let view = self.kb.assisted_followup(
                        conversation.context("请先开始对话")?,
                        &question,
                        binding.as_ref().context("请配置问答模型")?,
                        |prompt| {
                            check_ask()?;
                            let answer = self.ai.chat("ask", prompt)?;
                            check_ask()?;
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
                                check_ask()?;
                                let answer = self.ai.chat("ask", prompt)?;
                                check_ask()?;
                                Ok(answer)
                            })),
                        )?
                    } else {
                        self.kb.private_answer(&question, &facets, None)?
                    };
                    return Ok(Update::Knowledge(Box::new(view)));
                }
                let continuation = conversation.is_some() && Knowledge::is_continuation(&question);
                let embedding =
                    if let Some(key) = vectors.as_ref().filter(|_| !exact && !continuation) {
                        let (vec, msg) = self.approved_embedding(key, &question, &facets)?;
                        notice = msg;
                        vec
                    } else {
                        None
                    };
                crate::progress::check()?;
                let vec = vectors.as_deref().zip(embedding.as_deref());
                if binding.is_some() {
                    self.kb.scoped_dialog(
                        conversation,
                        &question,
                        vec,
                        &facets,
                        Some(Box::new(|p| {
                            check_ask()?;
                            let answer = self.ai.chat("ask", p)?;
                            check_ask()?;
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
        if !notice.is_empty() {
            view.notice = [view.notice.as_str(), &notice]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
        }
        Ok(Update::Knowledge(Box::new(view)))
    }
    // Only the built-in allowlist supplies URLs, file names, sizes and hashes.
    // Redirects are for these public files alone and carry no model secrets.
}

fn check_embedding(root: &Path, home: &Path, key: &str) -> Result<()> {
    crate::progress::check()?;
    ensure!(
        kb_home(root)? == home && capture::prefs(root)?.ai,
        "知识库已切换或 AI 已停用"
    );
    ensure!(
        crate::ai::Service::public_view(root)?.embedding_id() == key,
        "向量模型已变化，请重新确认"
    );
    Ok(())
}

fn published_reminder(db: &rusqlite::Connection, items: &[(i64, i64)]) -> Result<bool> {
    use rusqlite::OptionalExtension;
    if !db.table_exists(None, "kb_policy")? {
        return Ok(false);
    }
    let mut category = db.prepare(
        "SELECT r.category FROM eligible e JOIN revisions r ON r.id=e.id AND r.version=e.published
         WHERE e.id=? AND e.published=?",
    )?;
    let mut seen = std::collections::BTreeSet::new();
    for &(id, version) in items {
        let Some(name) = category
            .query_row([id, version], |r| r.get::<_, String>(0))
            .optional()?
        else {
            continue;
        };
        let space = name.split('/').next().unwrap_or_default().trim();
        if seen.insert(space.to_owned()) && processing::policy(db, space)?.remind_vector {
            return Ok(true);
        }
    }
    Ok(false)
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
