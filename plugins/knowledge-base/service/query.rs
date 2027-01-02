use super::*;
#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;

#[path = "search_page.rs"]
mod search_page;
#[path = "vector_plan.rs"]
mod vector_plan;
pub(super) use search_page::{is_index_paused, EmbeddingPage};
pub(super) use vector_plan::FillGrant;

pub(super) const PAUSED_INDEX_NOTICE: &str = "索引已暂停，新发布或修改的资料暂不会进入检索";

pub(super) fn join_notice(base: &str, extra: &str) -> String {
    [base.trim(), extra.trim()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(super) fn coverage_notice(c: &dj_knowledge::VectorCoverage) -> String {
    if c.expected == 0 || !c.reason.is_empty() || !c.is_partial() {
        return String::new();
    }
    let ratio = c.ratio();
    let pct = (ratio * 100.0).round() as u32;
    let weight = c.semantic_weight();
    if weight <= 0.0 {
        format!(
            "向量索引仅覆盖 {pct}%（{}/{} 段），暂不融合以免偏差，建议补建索引",
            c.valid, c.expected
        )
    } else if weight < 1.0 {
        format!(
            "向量索引仅覆盖 {pct}%（{}/{} 段），已按 {:.0}% 权重降权融合，建议补建索引",
            c.valid,
            c.expected,
            weight * 100.0
        )
    } else {
        format!(
            "语义覆盖 {pct}%（{}/{} 段），未覆盖的资料仅用全文检索",
            c.valid, c.expected
        )
    }
}

fn extract_http_status(lower: &str) -> Option<u16> {
    let mut rest = lower;
    while let Some(idx) = rest.find("http") {
        let after = rest[idx + 4..]
            .trim_start_matches([' ', ':', '/', '-'])
            .trim_start();
        let digits: String = after.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.len() == 3 {
            if let Ok(code) = digits.parse::<u16>() {
                if (100..600).contains(&code) {
                    return Some(code);
                }
            }
        }
        rest = &rest[idx + 4..];
    }
    None
}

pub(super) fn classify_embedding_error(err: &anyhow::Error) -> String {
    let mut combined = String::new();
    for cause in err.chain() {
        if !combined.is_empty() {
            combined.push_str(" | ");
        }
        combined.push_str(&cause.to_string());
    }
    let lower = combined.to_ascii_lowercase();
    if let Some(code) = extract_http_status(&lower) {
        return match code {
            401 => "向量服务鉴权失败（HTTP 401），请检查 API Key".into(),
            403 => "向量服务无权访问（HTTP 403），请检查 API Key 或权限".into(),
            404 => "向量服务地址或模型不存在（HTTP 404），请检查配置".into(),
            429 => "向量服务限流（HTTP 429），请稍后重试".into(),
            500..=599 => format!("向量服务暂不可用（HTTP {code}），请稍后重试"),
            _ => format!("向量服务返回异常（HTTP {code}）"),
        };
    }
    if lower.contains("unauthorized") {
        return "向量服务鉴权失败（HTTP 401），请检查 API Key".into();
    }
    if lower.contains("forbidden") {
        return "向量服务无权访问（HTTP 403），请检查 API Key 或权限".into();
    }
    if lower.contains("rate limit") || lower.contains("too many requests") {
        return "向量服务限流（HTTP 429），请稍后重试".into();
    }
    if combined.contains("响应超时") || lower.contains("timeout") || lower.contains("timed out") {
        return "向量服务响应超时，请检查网络或服务负载".into();
    }
    if combined.contains("缺少 ONNX Runtime")
        || lower.contains("onnxruntime")
        || combined.contains("ONNX")
    {
        return "本地 ONNX 运行时缺失或不兼容，请更新 Windows 或改用 Ollama".into();
    }
    if combined.contains("本地模型文件缺失") || combined.contains("不完整") {
        return "本地向量模型未就绪或不完整，请在应用设置中下载或导入".into();
    }
    if combined.contains("连接失败")
        || lower.contains("connection refused")
        || lower.contains("dns")
        || lower.contains("tls")
        || lower.contains("network")
    {
        return "无法连接向量服务，请检查服务地址和网络".into();
    }
    if lower.contains("bearer ")
        || lower.contains("api_key")
        || lower.contains("token=")
        || lower.contains("password=")
        || lower.contains("authorization")
    {
        return "向量模型调用失败（详情已脱敏）".into();
    }
    let sanitized: String = err
        .to_string()
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(80)
        .collect();
    let sanitized = sanitized.trim();
    if sanitized.is_empty() {
        "向量模型调用失败".into()
    } else {
        format!("向量模型调用失败（{sanitized}）")
    }
}

pub(super) fn local_truncation_hint(
    mode: dj_studio::ai::EmbeddingMode,
    text: &str,
) -> Option<&'static str> {
    if mode == dj_studio::ai::EmbeddingMode::Local && text.chars().count() > 420 {
        Some("查询较长，本地模型超过 512 token 的部分可能被截断")
    } else {
        None
    }
}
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
        if c.semantic_weight() <= 0.0 {
            let cov = coverage_notice(&c);
            return Ok((None, join_notice(&cov, "仅使用全文检索")));
        }
        crate::progress::check()?;
        check_embedding(&self.root, &self.home, key)?;
        let mode = self.ai.view().roles.mode;
        let trunc_hint = local_truncation_hint(mode, text);
        let v = self.ai.embed_query(text);
        check_embedding(&self.root, &self.home, key)?;
        Ok(match v {
            Ok(vector) if c.dimensions != Some(vector.len()) => (
                None,
                "向量维度已变化 · 本次仅使用全文检索，请重建语义索引".into(),
            ),
            Ok(vector) => {
                let mut msg = coverage_notice(&c);
                if let Some(hint) = trunc_hint {
                    msg = join_notice(&msg, hint);
                }
                (Some(vector), msg)
            }
            Err(err) => (
                None,
                format!("{} · 本次已改用全文检索", classify_embedding_error(&err)),
            ),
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
        let mut check_paused_notice = false;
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
                    ensure!(!private, "私密问答不允许改写追问");
                    let conv_id = conversation.context("请先开始对话")?;
                    let binding_ref = binding.as_ref().context("请配置问答模型")?;
                    let continuation = Knowledge::is_continuation(&question);
                    let embedding =
                        if let Some(key) = vectors.as_ref().filter(|_| !continuation) {
                            let (vec, msg) = self.approved_embedding(key, &question, &facets)?;
                            notice = msg;
                            vec
                        } else {
                            None
                        };
                    crate::progress::check()?;
                    let vec = vectors.as_deref().zip(embedding.as_deref());
                    let mut view = self.kb.assisted_followup_scoped(
                        conv_id,
                        &question,
                        binding_ref,
                        vec,
                        &facets,
                        |prompt| {
                            check_ask()?;
                            let answer = self.ai.chat("ask", prompt)?;
                            check_ask()?;
                            Ok(answer)
                        },
                    )?;
                    if !notice.is_empty() {
                        view.notice = join_notice(&view.notice, &notice);
                    }
                    if is_index_paused(&self.home) {
                        view.notice = join_notice(&view.notice, PAUSED_INDEX_NOTICE);
                    }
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
                check_paused_notice = true;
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
        if check_paused_notice && is_index_paused(&self.home) {
            notice = join_notice(&notice, PAUSED_INDEX_NOTICE);
        }
        if !notice.is_empty() {
            view.notice = join_notice(&view.notice, &notice);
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
