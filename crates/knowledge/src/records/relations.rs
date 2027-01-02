use super::*;
use std::collections::{BTreeSet, VecDeque};

fn label(relation: Relation) -> &'static str {
    match relation {
        Relation::Related => "related",
        Relation::Conflict => "conflict",
        Relation::Duplicate => "duplicate",
        Relation::Replaces => "replaces",
    }
}

pub(super) fn links(db: &Connection, rows: &[Row]) -> Result<Vec<Edge>> {
    let by_id: HashMap<_, _> = rows.iter().map(|r| (r.card.id, &r.card)).collect();
    let mut s = db.prepare("SELECT src,dst,relation FROM record_links ORDER BY src,dst")?;
    let mut list = vec![];
    let mut data = s.query([])?;
    while let Some(raw) = data.next()? {
        let (Some(a), Some(b)) = (
            by_id.get(&raw.get::<_, i64>(0)?),
            by_id.get(&raw.get::<_, i64>(1)?),
        ) else {
            continue;
        };
        let relation = match raw.get::<_, String>(2)?.as_str() {
            "replaces" => Relation::Replaces,
            "related" => Relation::Related,
            "conflict" => Relation::Conflict,
            "duplicate" => Relation::Duplicate,
            _ => continue,
        };
        list.push(Edge {
            source: (a.id, a.version),
            target: (b.id, b.version),
            first: a.title.clone(),
            second: b.title.clone(),
            relation,
        });
    }
    Ok(list)
}
pub(super) fn neighborhood(id: i64, edges: &[Edge]) -> HashSet<i64> {
    let mut by_id: HashMap<i64, BTreeSet<i64>> = HashMap::new();
    for e in edges {
        by_id.entry(e.source.0).or_default().insert(e.target.0);
        by_id.entry(e.target.0).or_default().insert(e.source.0);
    }
    let mut visited = HashSet::from([id]);
    let mut queue = VecDeque::from([id]);
    while let Some(id) = queue.pop_front() {
        for &other in by_id.get(&id).into_iter().flatten() {
            if visited.insert(other) {
                queue.push_back(other)
            }
        }
    }
    visited
}
pub(super) fn pause_confirmation(
    db: &Connection,
    selected: &[Revision],
    relation: Relation,
) -> Result<PauseConfirmation> {
    ensure!(selected.len() == 2, "请选择两篇资料");
    let new = store::owner(db, selected[0].0, None)?;
    let old = store::owner(db, selected[1].0, None)?;
    ensure!(
        [&new, &old]
            .iter()
            .all(|c| !c.private && !c.archived && !c.trashed),
        "不能关联私密或已移除的资料"
    );
    if relation == Relation::Replaces {
        store::public(db, new.id, new.version, false)?;
    }
    let describe = |c: &Card| -> Result<String> {
        let date:String=db.query_row("SELECT datetime(created_at,'unixepoch','localtime') FROM revisions WHERE id=? AND version=?",[c.id,c.version],|r|r.get(0))?;
        Ok(format!("《{}》 v{} · {date}", c.title, c.version))
    };
    let published = if let Some(v) = old.published {
        let actual = store::owner(db, old.id, Some(v))?;
        format!(
            "{}{}",
            describe(&actual)?,
            if old.paused { "（已暂停）" } else { "" }
        )
    } else {
        "尚无发布版".into()
    };
    let count:i64=db.query_row("SELECT COUNT(*) FROM (SELECT turn FROM citations WHERE id=?1 UNION SELECT turn FROM context_sources WHERE id=?1) refs JOIN active_turns t ON t.seq=refs.turn",[old.id],|r|r.get(0))?;
    Ok(PauseConfirmation{
        message:format!("确认{}并暂停第二篇？\n\n第一篇 {}\n第二篇当前稿 {}\n将暂停的发布版 {}\n\n第二篇将停止检索，涉及的 {count} 轮问答引用失效。解除关系后仍需手动恢复。",relation.name(),describe(&new)?,describe(&old)?,published),
        edit:Edit::ConfirmPause{relation,expected_published:old.published,expected_paused:old.paused}
    })
}
pub(super) fn unlink_with_resume(db: &Connection, selected: &[Revision]) -> Result<String> {
    ensure!(selected.len() == 2, "请依次选择两篇资料");
    let new = store::owner(db, selected[0].0, None)?;
    let old = store::owner(db, selected[1].0, None)?;
    let ids = [new.id, old.id];
    let existing: Option<(i64, String)> = db
        .query_row(
            "SELECT dst,relation FROM record_links WHERE (src=?1 AND dst=?2) OR (src=?2 AND dst=?1)",
            ids,
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let Some((dst_id, rel)) = existing else {
        bail!("该关系已解除");
    };
    db.execute(
        "DELETE FROM record_links WHERE (src=?1 AND dst=?2) OR (src=?2 AND dst=?1)",
        ids,
    )?;
    for id in ids {
        log(db, id, "解除关联")?;
    }
    if matches!(rel.as_str(), "replaces" | "conflict") {
        let still_blocked: bool = db
            .prepare("SELECT 1 FROM record_links WHERE dst=?1 AND relation IN ('replaces','conflict')")?
            .exists([dst_id])?;
        if !still_blocked {
            let target = store::owner(db, dst_id, None)?;
            if target.paused
                && target.published.is_some()
                && !target.private
                && !target.archived
                && !target.trashed
            {
                write::change(db, dst_id, Action::Resume)?;
                return Ok("关系已解除，并已恢复旧版使用".into());
            }
        }
        return Ok("关系已解除，目标仍存在其他阻断关系或不可恢复，保持暂停".into());
    }
    Ok("关联已解除".into())
}

fn would_create_replace_cycle(db: &Connection, new_id: i64, old_id: i64) -> Result<bool> {
    if new_id == old_id {
        return Ok(true);
    }
    // Adding edge `new_id -> old_id` creates a cycle iff `new_id` is reachable from `old_id`.
    let mut visited = HashSet::from([old_id]);
    let mut queue = VecDeque::from([old_id]);
    let mut stmt = db.prepare("SELECT dst FROM record_links WHERE src=?1 AND relation='replaces'")?;
    while let Some(cur) = queue.pop_front() {
        let nexts = stmt
            .query_map([cur], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for nxt in nexts {
            if nxt == new_id {
                return Ok(true);
            }
            if visited.insert(nxt) {
                queue.push_back(nxt);
            }
        }
    }
    Ok(false)
}

pub(super) fn apply(db: &Connection, selected: &[Revision], edit: Edit) -> Result<String> {
    ensure!(selected.len() == 2, "请依次选择两篇资料");
    let new = store::owner(db, selected[0].0, None)?;
    let old = store::owner(db, selected[1].0, None)?;
    let ids = [new.id, old.id];
    let existing: Option<String> = db
        .query_row(
            "SELECT relation FROM record_links WHERE (src=?1 AND dst=?2) OR (src=?2 AND dst=?1)",
            ids,
            |r| r.get(0),
        )
        .optional()?;
    if matches!(edit, Edit::Unlink) {
        ensure!(existing.is_some(), "该关系已解除");
        db.execute(
            "DELETE FROM record_links WHERE (src=?1 AND dst=?2) OR (src=?2 AND dst=?1)",
            ids,
        )?;
        for id in ids {
            log(db, id, "解除关联")?;
        }
        return Ok(
            if matches!(existing.as_deref(), Some("replaces" | "conflict")) {
                "关系已解除，旧版仍暂停，请按需恢复使用"
            } else {
                "关联已解除"
            }
            .into(),
        );
    }
    ensure!(
        [&new, &old]
            .iter()
            .all(|c| !c.private && !c.archived && !c.trashed),
        "不能关联私密或已移除的资料"
    );
    if matches!(edit, Edit::NoteDisagreement | Edit::ClearDisagreement) {
        ensure!(new.id != old.id, "请选择两篇不同的资料");
        let (a, b) = if new.id < old.id {
            (&new, &old)
        } else {
            (&old, &new)
        };
        let pair = [a.id, a.version, b.id, b.version];
        if matches!(edit, Edit::NoteDisagreement) {
            db.execute(
                "INSERT OR IGNORE INTO kb_disagreement(a,av,b,bv) VALUES(?,?,?,?)",
                pair,
            )?;
            return Ok("已记录本次分歧，原发布版与问答引用仍有效".into());
        }
        ensure!(
            db.execute(
                "DELETE FROM kb_disagreement WHERE a=? AND av=? AND b=? AND bv=?",
                pair
            )? == 1,
            "这两个版本没有记录分歧"
        );
        return Ok("已解除本次分歧，原发布状态不变".into());
    }
    ensure!(
        existing.as_deref() != Some("replaces"),
        "请先解除原取代关系"
    );
    if matches!(edit, Edit::UndoMerge) {
        let snapshot = db
            .query_row(
                "SELECT target_head,review,modified,prior_src,prior_kind FROM record_merges
             WHERE src=?1 AND dst=?2 AND source_head=?3 AND merged=?4
             AND last_event=(SELECT max(rowid) FROM events WHERE id IN (?1,?2))
             AND EXISTS(SELECT 1 FROM entries WHERE id=?2 AND review AND published IS NOT head)
             AND EXISTS(SELECT 1 FROM record_links WHERE src=?1 AND dst=?2 AND relation='related')",
                params![new.id, old.id, new.version, old.version],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, bool>(1)?,
                        r.get::<_, bool>(2)?,
                        r.get::<_, Option<i64>>(3)?,
                        r.get::<_, Option<String>>(4)?,
                    ))
                },
            )
            .optional()?
            .context("找不到可撤销的合并。请按原顺序选择，且合并后两篇均未更改")?;
        db.execute(
            "UPDATE entries SET head=?,review=?,modified=? WHERE id=?",
            params![snapshot.0, snapshot.1, snapshot.2, old.id],
        )?;
        db.execute("DELETE FROM record_links WHERE src=? AND dst=?", ids)?;
        if let (Some(src), Some(kind)) = (snapshot.3, snapshot.4) {
            db.execute(
                "INSERT INTO record_links(src,dst,relation) VALUES(?,?,?)",
                params![src, if src == new.id { old.id } else { new.id }, kind],
            )?;
        }
        db.execute("DELETE FROM record_merges WHERE src=? AND dst=?", ids)?;
        for id in ids {
            log(db, id, "撤销合并")?;
        }
        return Ok("已恢复两篇资料的原版本及原有关系".into());
    }
    let merge = matches!(edit, Edit::Merge);
    let relation = match edit {
        Edit::ConfirmPause {
            relation,
            expected_published,
            expected_paused,
        } => {
            ensure!(
                matches!(relation, Relation::Conflict | Relation::Replaces)
                    && old.published == expected_published
                    && old.paused == expected_paused,
                "第二篇的发布版或暂停状态已变化，请重新确认"
            );
            relation
        }
        Edit::Link(r @ (Relation::Related | Relation::Duplicate)) => r,
        Edit::Merge => {
            let lo = crate::evidence::raw_start(db, &new)?
                .context("第一篇没有可核对的原文，请先核对来源再合并")?;
            let raw = new.body[lo..].trim();
            let target_lo = crate::evidence::raw_start(db, &old)?
                .context("第二篇没有可核对的原文，请先核对来源再合并")?;
            ensure!(
                !old.body[target_lo..].contains(raw),
                "目标已包含这段原文，无需重复合并"
            );
            let date: String = db.query_row("SELECT date('now','localtime')", [], |r| r.get(0))?;
            let mut d = draft(old.clone());
            d.body.push_str(&format!("\n\n## 更新（{date}）\n\n"));
            if lo == 0 {
                d.body.push_str(&format!("**{}**\n\n", new.title));
            }
            d.body.push_str(raw);
            d.body.push('\n');
            db.execute("INSERT OR REPLACE INTO record_merges(src,dst,source_head,target_head,review,modified,prior_src,prior_kind)
                SELECT ?1,?2,?3,head,review,modified,l.src,l.relation FROM entries
                LEFT JOIN record_links l ON (l.src=?1 AND l.dst=?2) OR (l.src=?2 AND l.dst=?1)
                WHERE entries.id=?2",params![new.id,old.id,new.version])?;
            write::revise(db, old.id, d, write::EditKind::Append)?;
            ensure!(
                !store::owner(db, old.id, None)?.private,
                "合并结果涉及私密资料，已取消合并"
            );
            Relation::Related
        }
        _ => bail!("请选择关系"),
    };
    db.execute(
        "DELETE FROM record_links WHERE (src=?1 AND dst=?2) OR (src=?2 AND dst=?1)",
        ids,
    )?;
    if relation == Relation::Replaces {
        // Only a currently eligible revision may retire a previous one. Allow
        // replacement chains (C -> A -> B) while preventing cycles.
        store::public(db, new.id, new.version, false)?;
        ensure!(
            !would_create_replace_cycle(db, new.id, old.id)?,
            "不能形成循环取代关系"
        );
    }
    if matches!(relation, Relation::Conflict | Relation::Replaces) {
        db.execute("UPDATE entries SET paused=1 WHERE id=?", [old.id])?;
        chat::revoke(db, old.id)?;
    }
    db.execute(
        "INSERT INTO record_links(src,dst,relation) VALUES (?,?,?)",
        params![new.id, old.id, label(relation)],
    )?;
    log(db, new.id, relation.name())?;
    log(
        db,
        old.id,
        if relation == Relation::Replaces {
            "已被新版取代"
        } else {
            relation.name()
        },
    )?;
    if merge {
        db.execute(
            "UPDATE record_merges SET merged=(SELECT head FROM entries WHERE id=?2),
            last_event=(SELECT max(rowid) FROM events WHERE id IN (?1,?2)) WHERE src=?1 AND dst=?2",
            ids,
        )?;
    }
    Ok(if merge {
        "更新已合并到第二篇并送审，两篇原文均已保留".into()
    } else {
        format!("已记录{}关系", relation.name())
    })
}

pub(super) fn disagreements(db: &Connection, rows: &[Row]) -> Result<Vec<Disagreement>> {
    let cards: HashMap<_, _> = rows
        .iter()
        .map(|r| &r.card)
        .filter(|c| !c.private && !c.archived && !c.trashed && !c.paused)
        .map(|c| (c.id, c))
        .collect();
    let mut stmt = db.prepare(
        "SELECT a,av,b,bv FROM kb_disagreement d
        JOIN revisions x ON x.id=d.a AND x.version=d.av
        JOIN revisions y ON y.id=d.b AND y.version=d.bv
        WHERE NOT(x.sensitive OR y.sensitive) ORDER BY d.created_at DESC,av DESC,bv DESC",
    )?;
    let mut cursor = stmt.query([])?;
    let mut out = vec![];
    while let Some(row) = cursor.next()? {
        let a: Revision = (row.get(0)?, row.get(1)?);
        let b: Revision = (row.get(2)?, row.get(3)?);
        let (Some(x), Some(y)) = (cards.get(&a.0), cards.get(&b.0)) else {
            continue;
        };
        let stale = x.version != a.1 || y.version != b.1;
        out.push(Disagreement {
            a,
            b,
            stale,
            first: if stale {
                String::new()
            } else {
                x.title.clone()
            },
            second: if stale {
                String::new()
            } else {
                y.title.clone()
            },
        });
    }
    Ok(out)
}
