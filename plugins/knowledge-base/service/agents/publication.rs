use super::*;
use claims::{affected, conflict, has_support, normalized, numbers_supported};

const SOURCE: &str = "AI 会话";
fn reference(t: &Task, c: &Claim) -> String {
    format!("{}/{}/{}", t.kind.name(), t.id.key, c.id)
}
fn suspend(entry: &mut Entry, kb: &mut Knowledge) -> Result<()> {
    let c = kb
        .handle(kb::Op::Open { id: entry.note })?
        .selected
        .context("历史知识已不存在")?;
    ensure!(
        c.source == SOURCE && c.reference.ends_with(&entry.claim.id),
        "历史知识来源已变更"
    );
    if !c.trashed && !c.archived && !c.paused {
        if c.published.is_some() {
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Pause,
            })?;
        } else {
            ensure!(c.version == entry.version, "历史资料已由用户编辑，请先核对");
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Archive,
            })?;
        }
    }
    entry.suspended = true;
    Ok(())
}
pub(super) fn suspend_affected(
    history: &mut History,
    m: &privacy::Material,
    kb: &mut Knowledge,
    manual_review: bool,
) -> Result<bool> {
    let mut touched = false;
    for e in history.entries.iter_mut().filter(|e| {
        !e.suspended
            && !e.withdrawn
            && if manual_review {
                claims::missing_evidence(&e.claim, m)
            } else {
                affected(&e.claim, m)
            }
    }) {
        suspend(e, kb)?;
        touched = true;
    }
    Ok(touched)
}
fn store(
    task: &Task,
    claim: &Claim,
    h: &mut History,
    private: bool,
    auto: bool,
    kb: &mut Knowledge,
) -> Result<()> {
    ensure!(
        has_support(claim) && (!auto || claim.reviewed && private && claim.kind != "fact"),
        "候选缺少支持证据"
    );
    ensure!(!h.review.private_only || private, "私密会话只允许私密收录");
    let key = reference(task, claim);
    let label = if claim.implementation.is_empty() {
        claim.label().to_owned()
    } else {
        format!("{}（{}）", claim.label(), claim.implementation)
    };
    let at = claim
        .evidence
        .iter()
        .find(|e| e.at > 0)
        .map(|e| e.at)
        .unwrap_or_default();
    let at_label = chrono::DateTime::from_timestamp(at, 0)
        .filter(|_| at > 0)
        .map(|d| d.to_rfc3339())
        .unwrap_or_else(|| "来源时间未知".into());
    let mut tags = vec![
        "类型:knowledge".into(),
        task.kind.name().into(),
        label.clone(),
    ];
    if at > 0 {
        tags.push(format!("发生时间:{at}"))
    }
    if !task.project.is_empty() && task.project.len() <= 70 && !task.project.starts_with('[') {
        tags.push(format!("项目:{}", task.project))
    }
    let mut draft = kb::Draft {
        title: format!(
            "{label} · {}",
            claim
                .text
                .replace(['\r', '\n', '\t'], " ")
                .chars()
                .take(54)
                .collect::<String>()
        ),
        category: format!("AI 会话/{}", task.kind.name()),
        tags,
        private,
        reference: key.clone(),
        body: format!(
            "{label} · {at_label}\n\n{}\n\n来源 {} · {} {} 条证据",
            claim.text,
            task.kind.name(),
            if auto { "模型复核" } else { "已审核" },
            claim.evidence.len()
        ),
    };
    let mut info = dj_knowledge::RevisionInfo::default();
    if let Some((space, _)) = &h.target {
        ensure!(!auto, "会话提炼只允许人工确认");
        draft.category = format!("{space}/AI 会话/{}", task.kind.name());
        draft.body = draft.body.replace("\r\n", "\n");
        info.raw_start = draft.body.len() + 2;
        info.source_kind = "mixed".into();
        let mut boundaries = vec![];
        for evidence in &claim.evidence {
            let index = h
                .ids
                .iter()
                .position(|id| *id == evidence.id)
                .context("会话证据已变更")?;
            ensure!(
                matches!(evidence.role.as_str(), "user" | "assistant"),
                "非会话片段"
            );
            draft.body.push_str("\n\n");
            let start = draft.body.len();
            draft.body.push_str(&evidence.text.replace("\r\n", "\n"));
            let role = if evidence.role == "user" {
                "用户请求"
            } else {
                "助手建议"
            };
            boundaries.push(dj_knowledge::segments::Segment {
                range: start..draft.body.len(),
                label: format!("{} · 第 {} 条片段 · {role}", task.kind.name(), index + 1),
            });
        }
        info.segments = dj_knowledge::segments::blocks(&draft.body, boundaries);
    }
    let previous = h.entries.iter().position(|p| p.claim.id == claim.id);
    if let Some(i) = previous {
        if !h.entries[i].withdrawn {
            return Ok(());
        }
        ensure!(!auto, "已撤销的结论需要重新人工核实");
    }
    let existing = kb.by_source(SOURCE, &key)?;
    if let Some(c) = existing.as_ref() {
        ensure!(
            !c.trashed
                && c.version == 1
                && c.reference == key
                && (previous.is_some() || c.body == draft.body),
            "目标资料已被修改或删除，请先核对"
        );
        if c.archived && previous.is_some() {
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Restore,
            })?;
        } else {
            ensure!(!c.archived && !c.paused, "当前资料已暂停或归档")
        }
    }
    let view = kb.sync_with_info(SOURCE, vec![(draft.clone(), info)])?;
    ensure!(
        view.sync.is_some_and(|s| s.skipped == 0),
        "存在重复或人工修改的资料，未自动覆盖"
    );
    let mut c = kb
        .by_source(SOURCE, &key)?
        .context("收录失败，未定位到来源")?;
    ensure!(
        c.body == draft.body && !c.trashed && !c.archived,
        "目标资料已变化，请重新核对"
    );
    if private {
        ensure!(c.private, "已有知识并非私密，请先核对");
        if c.review {
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Withdraw,
            })?;
        }
    } else if h.target.is_some() {
        ensure!(
            !c.private && c.published.is_none() && !c.paused,
            "当前资料已发布或受限，请核对"
        );
        if !c.review {
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Submit,
            })?;
        }
    } else {
        if c.private {
            ensure!(previous.is_some() && !auto, "请先移除敏感信息");
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Private(false),
            })?;
        }
        if c.published != Some(c.version) {
            if !c.review {
                kb.handle(kb::Op::Change {
                    id: c.id,
                    action: kb::Action::Submit,
                })?;
            }
            c = kb
                .handle(kb::Op::Change {
                    id: c.id,
                    action: kb::Action::Publish,
                })?
                .selected
                .context("知识发布失败")?;
        }
        if c.paused {
            kb.handle(kb::Op::Change {
                id: c.id,
                action: kb::Action::Resume,
            })?;
        }
    }
    if !auto && h.target.is_none() {
        for e in &mut h.entries {
            if e.suspended || e.withdrawn {
                continue;
            }
            let old = e.claim.evidence.first().map_or(0, |v| v.at);
            if ((old <= at || at == 0) && conflict(&e.claim, claim))
                || (same(&e.claim, claim) && rank(claim) > rank(&e.claim))
            {
                suspend(e, kb)?;
            }
        }
    }
    let entry = Entry {
        note: c.id,
        version: c.version,
        claim: claim.clone(),
        revision: task.id.revision,
        auto,
        suspended: false,
        withdrawn: false,
    };
    if let Some(i) = previous {
        h.entries[i] = entry
    } else {
        h.entries.push(entry)
    }
    Ok(())
}
fn rank(c: &Claim) -> usize {
    match c.implementation.as_str() {
        "已实施" => 2,
        "计划实施" => 1,
        _ => 0,
    }
}
fn same(a: &Claim, b: &Claim) -> bool {
    a.kind == b.kind && normalized(&a.text) == normalized(&b.text)
}
impl Runtime {
    fn others(&self, id: &Ref) -> Result<Vec<Claim>> {
        let project = &self.items[&id.key].project;
        let mut result = vec![];
        if project.is_empty() {
            return Ok(result);
        }
        for h in self
            .items
            .values()
            .filter(|h| h.task.id.key != id.key && &h.project == project && h.task.published > 0)
        {
            let history = History::load(&self.base, &h.task.id)?;
            result.extend(
                history
                    .entries
                    .into_iter()
                    .filter(|p| !p.suspended && !p.withdrawn)
                    .map(|p| p.claim),
            );
        }
        Ok(result)
    }
    pub(super) fn review(&self, id: &Ref) -> Result<Review> {
        let header = self.current(id, false)?;
        ensure!(
            matches!(header.task.state, State::Review | State::Done),
            "会话尚未生成候选"
        );
        let h = History::load(&self.base, id)?;
        ensure!(h.review.item == *id, "审核版本已过期");
        let mut r = h.review;
        let others = self.others(id)?;
        for p in h.entries.into_iter().filter(|p| !p.withdrawn) {
            if !p.suspended && p.auto && p.revision == id.revision {
                if let Some(c) = r.claims.iter_mut().find(|c| c.id == p.claim.id) {
                    c.automatic = true
                } else {
                    r.claims.push(Claim {
                        automatic: true,
                        ..p.claim.clone()
                    })
                }
            }
            r.previous.push(Previous {
                id: p.note,
                text: p.claim.text,
                at: p.claim.evidence.first().map_or(0, |e| e.at),
                suspended: p.suspended,
            });
        }
        for c in &mut r.claims {
            for p in others
                .iter()
                .filter(|p| conflict(c, p))
                .take(3)
                .cloned()
                .collect::<Vec<_>>()
            {
                let time = p.evidence.first().map_or(0, |e| e.at);
                let date = chrono::DateTime::from_timestamp(time, 0)
                    .filter(|_| time > 0)
                    .map(|d| d.to_rfc3339())
                    .unwrap_or_else(|| "时间未知".into());
                c.notes.push(format!(
                    "同项目已有不同决策（{date}），请核对时间和适用范围"
                ));
            }
        }
        Ok(r)
    }
    pub(super) fn auto(&self, t: &mut Task, h: &mut History, kb: &mut Knowledge) -> Result<()> {
        let mut active = self.others(&t.id)?;
        active.extend(
            h.entries
                .iter()
                .filter(|e| !e.withdrawn && !e.suspended)
                .map(|e| e.claim.clone()),
        );
        let mut pending = false;
        let mut written = false;
        let mut duplicates = false;
        let candidates = std::mem::take(&mut h.review.claims);
        for mut c in candidates.clone() {
            if has_support(&c) {
                if active.iter().any(|p| same(p, &c) && rank(p) >= rank(&c)) {
                    duplicates = true;
                    continue;
                }
                let conflicts = active
                    .iter()
                    .chain(&candidates)
                    .chain(
                        h.entries
                            .iter()
                            .filter(|p| p.suspended && !p.withdrawn)
                            .map(|p| &p.claim),
                    )
                    .any(|p| conflict(p, &c));
                let supported = numbers_supported(&c);
                let old = h
                    .entries
                    .iter()
                    .any(|p| p.withdrawn && (p.claim.id == c.id || same(&p.claim, &c)));
                if conflicts
                    || !supported
                    || old
                    || active.iter().any(|p| same(p, &c))
                    || c.kind == "fact"
                    || !c.reviewed
                {
                    c.notes.push(
                        if conflicts {
                            "可能存在冲突决策，请人工选择"
                        } else if !supported {
                            "部分数值未出现在引用证据中，请核对"
                        } else {
                            "已有相似或曾被撤销的知识，请人工核对"
                        }
                        .into(),
                    );
                    pending = true;
                } else {
                    store(t, &c, h, true, true, kb)?;
                    h.save(&self.base, &t.id)?;
                    c.automatic = true;
                    written = true;
                    active.push(c.clone())
                }
            }
            h.review.claims.push(c);
        }
        if !pending {
            t.state = State::Done;
            t.outcome = if written {
                "已入库"
            } else if duplicates {
                "已跳过"
            } else {
                "无有效知识"
            }
            .into()
        }
        Ok(())
    }
    pub(super) fn publish(
        &mut self,
        id: &Ref,
        claims: Vec<String>,
        private: bool,
        kb: &mut Knowledge,
    ) -> Result<()> {
        let task = self.current(id, false)?.task.clone();
        let mut h = History::load(&self.base, id)?;
        ensure!(
            task.state == State::Review && h.review.item == *id && h.mode != Mode::Summary,
            "当前版本不允许入库"
        );
        ensure!(private || !h.review.private_only, "私密会话只允许私密收录");
        if let Some((space, rev)) = &h.target {
            ensure!(
                !self.check_target(space, *rev, false)? || private,
                "目标空间仅允许私密收录"
            );
        }
        let selected = h
            .review
            .claims
            .iter()
            .filter(|c| claims.contains(&c.id))
            .cloned()
            .collect::<Vec<_>>();
        ensure!(
            !claims.is_empty()
                && selected.len() == claims.len()
                && selected.iter().all(has_support),
            "仅可收录已核实、有证据的结论"
        );
        self.verify(id, h.docs, &h.hash)?;
        for claim in selected {
            store(&task, &claim, &mut h, private, false, kb)?;
            h.save(&self.base, id)?;
        }
        h.done = true;
        h.save(&self.base, id)?;
        let t = &mut self.items.get_mut(&id.key).unwrap().task;
        h.counts(t);
        t.state = State::Done;
        t.outcome = if h.target.is_some() && !private {
            "已收录待审"
        } else {
            "已入库"
        }
        .into();
        self.save(Some(id))
    }
    pub(super) fn undo(&mut self, id: &Ref, kb: &mut Knowledge) -> Result<()> {
        ensure!(
            self.current(id, true)?.task.automatic > 0,
            "当前版本没有自动收录"
        );
        let mut h = History::load(&self.base, id)?;
        ensure!(h.review.item == *id, "撤销版本已过期");
        for p in h
            .entries
            .iter_mut()
            .filter(|p| p.revision == id.revision && p.auto && !p.withdrawn)
        {
            if !p.suspended {
                suspend(p, kb)?
            }
            p.withdrawn = true;
            if let Some(c) = h.review.claims.iter_mut().find(|c| c.id == p.claim.id) {
                c.automatic = false
            } else {
                h.review.claims.push(p.claim.clone())
            }
        }
        h.review
            .claims
            .retain(|c| !h.entries.iter().any(|p| p.claim.id == c.id && !p.withdrawn));
        h.mode = Mode::Manual;
        h.done = false;
        h.save(&self.base, id)?;
        let t = &mut self.items.get_mut(&id.key).unwrap().task;
        h.counts(t);
        t.state = State::Review;
        t.outcome.clear();
        self.save(Some(id))
    }
}
