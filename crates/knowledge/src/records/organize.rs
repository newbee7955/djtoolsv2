use super::*;

fn defaults() -> Vec<Template> {
    [
        (
            "problem",
            "问题解决",
            "排查故障、报错现象、原因与解决方案记录",
            "phenomenon 现象,environment 环境,cause 原因,solution 解决方案,references 参考*",
        ),
        (
            "knowledge",
            "知识笔记",
            "概念梳理、技术要点与结构化知识沉淀",
            "keyPoints 要点*,details 详细内容",
        ),
        (
            "reference",
            "参考资料",
            "命令速查、规范手册与工具参考资料",
            "useCase 适用场景",
        ),
        (
            "journal",
            "日志总结",
            "日记、周报、复盘与阶段性进展总结",
            "date 日期,items 事项*,reflection 结论或感想,followUps 待跟进*",
        ),
        (
            "idea",
            "想法待办",
            "灵感记录、方案构想与下一步行动清单",
            "content 内容,nextSteps 下一步*",
        ),
    ]
    .into_iter()
    .map(|(id, label, description, fields)| Template {
        id: id.into(),
        label: label.into(),
        description: description.into(),
        fields: fields
            .split(',')
            .map(|f| {
                let (key, name) = f.split_once(' ').unwrap();
                Field {
                    key: key.into(),
                    label: name.trim_end_matches('*').into(),
                    kind: if name.ends_with('*') { "list" } else { "text" }.into(),
                }
            })
            .collect(),
    })
    .collect()
}

pub(super) fn library(db: &Connection) -> Result<Library> {
    let spaces = db
        .prepare("SELECT name,private FROM record_spaces ORDER BY name")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut templates = defaults();
    let mut statement = db.prepare("SELECT template FROM record_types ORDER BY id")?;
    for value in statement.query_map([], |r| r.get::<_, String>(0))? {
        templates.push(serde_json::from_str(&value?)?);
    }
    Ok(Library { spaces, templates })
}

fn valid(s: &str, n: usize) -> bool {
    !s.is_empty() && s.trim() == s && s.chars().count() <= n && !s.chars().any(char::is_control)
}

pub(super) fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 128
        && p.split('/').all(|s| {
            valid(s, 40)
                && !s.starts_with('.')
                && !s.ends_with('.')
                && !s.contains(['<', '>', ':', '"', '\\', '|', '?', '*'])
        })
}

fn valid_tag(t: &str) -> bool {
    valid(t, 50)
        && t.len() <= 96
        && !t.starts_with("类型:")
        && !t.starts_with("发生时间:")
        && !t.contains([',', '，'])
}

pub(super) fn validate_template(t: &Template) -> Result<()> {
    ensure!(!t.builtin(), "不能修改内置模板");
    ensure!(
        (2..=32).contains(&t.id.len())
            && t.id.as_bytes()[0].is_ascii_lowercase()
            && t.id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')),
        "类型标识请用 2 至 32 位小写英文、数字、连字符或下划线，以字母开头"
    );
    ensure!(
        valid(&t.label, 24) && (t.description.is_empty() || valid(&t.description, 200)),
        "请检查类型名称或说明"
    );
    ensure!(
        (1..=8).contains(&t.fields.len()),
        "请配置 1 至 8 个模板小节"
    );
    let mut seen = HashSet::new();
    for f in &t.fields {
        ensure!(
            valid(&f.label, 24)
                && matches!(f.kind.as_str(), "text" | "list")
                && (1..=32).contains(&f.key.len())
                && f.key.as_bytes()[0].is_ascii_alphabetic()
                && f.key
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                && seen.insert(&f.key),
            "小节键名需唯一且以英文字母开头，最多 32 个英文字母、数字或下划线，类型为 text 或 list"
        );
    }
    ensure!(
        !sensitive(&serde_json::to_string(t)?),
        "模板疑似含有敏感信息"
    );
    Ok(())
}
pub(super) fn save_template(db: &Connection, t: &Template) -> Result<()> {
    validate_template(t)?;
    let config = library(db)?;
    ensure!(
        config.templates.len() < 30 || config.templates.iter().any(|k| k.id == t.id),
        "条目类型最多 30 个"
    );
    db.execute("INSERT INTO record_types(id,template) VALUES(?,?) ON CONFLICT(id) DO UPDATE SET template=excluded.template",params![t.id,serde_json::to_string(t)?])?;
    Ok(())
}
pub(super) fn configure(db: &Connection, edit: Edit) -> Result<String> {
    match edit {
        Edit::Space(name, private) => {
            ensure!(
                safe_path(&name)
                    && !name.contains('/')
                    && !matches!(name.as_str(), "未分类" | "收件箱")
                    && !sensitive(&name),
                "空间名无效，收件箱和未分类为保留名称"
            );
            let config = library(db)?;
            if let Some(private) = private {
                ensure!(
                    config.spaces.contains_key(&name) || config.spaces.len() < 100,
                    "空间已满"
                );
                db.execute("INSERT INTO record_spaces(name,private) VALUES(?,?) ON CONFLICT(name) DO UPDATE SET private=excluded.private",params![name,private])?;
            } else {
                ensure!(config.spaces.len() > 1, "至少保留一个空间");
                ensure!(
                    db.execute("DELETE FROM record_spaces WHERE name=?", [name])? == 1,
                    "空间不存在"
                );
            }
            Ok("空间设置已保存，既有资料未变更".into())
        }
        Edit::SaveTemplate(t) => {
            save_template(db, &t)?;
            Ok("模板已保存".into())
        }
        Edit::DeleteTemplate(id) => {
            ensure!(
                db.execute("DELETE FROM record_types WHERE id=?", [id])? == 1,
                "不能删除内置或不存在的模板"
            );
            Ok("自定义模板已移除，既有资料保持不变".into())
        }
        _ => bail!("未识别的配置项"),
    }
}

// A metadata-only revision must not detach a source. A previous manual
// body edit, merge or history restore still blocks later automatic updates.
fn revise(db: &Connection, id: i64, d: Draft, prefix: Option<usize>) -> Result<()> {
    let (modified,previous):(bool,Option<usize>)=db.query_row("SELECT modified,prefix FROM entries e LEFT JOIN record_generated g ON g.id=e.id AND g.version=e.head WHERE e.id=?",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
    write::edit(db, id, d)?;
    if !modified {
        db.execute("UPDATE entries SET modified=0 WHERE id=?", [id])?;
    }
    if let Some(offset) = prefix.or(previous) {
        db.execute(
            "INSERT INTO record_generated SELECT id,head,?2 FROM entries WHERE id=?1",
            params![id, offset],
        )?;
    }
    Ok(())
}
fn global(db: &Connection, edit: Edit) -> Result<String> {
    let (from, to, category) = match edit {
        Edit::Rename(from, to) => {
            ensure!(
                safe_path(&from) && from.contains('/') && (to.is_empty() || safe_path(&to)),
                "请使用空间下的相对分类路径"
            );
            let target = if to.is_empty() {
                space(&from).to_string()
            } else {
                format!("{}/{to}", space(&from))
            };
            ensure!(!below(&target, &from), "不能移到原位置或其子分类");
            (from, target, true)
        }
        Edit::Retag(from, to) => {
            ensure!(
                valid_tag(&from) && (to.is_empty() || valid_tag(&to)) && from != to,
                "请填写不同的标签，留空表示删除"
            );
            (from, to, false)
        }
        _ => bail!("不支持的整理操作"),
    };
    let ids=db.prepare("SELECT e.id FROM entries e JOIN revisions r ON r.id=e.id AND r.version=e.head
        WHERE NOT (e.trashed OR e.archived) AND CASE WHEN ?1 THEN r.category=?2 OR substr(r.category,1,length(?2)+1)=?2||'/'
        ELSE instr(char(10)||r.tags||char(10),char(10)||?2||char(10))>0 END")?
        .query_map(params![category,from],|r|r.get::<_,i64>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(!ids.is_empty(), "没有可整理的资料");
    for &id in &ids {
        let mut d = draft(store::owner(db, id, None)?);
        if category {
            d.category = format!("{}{}", to, &d.category[from.len()..]);
            ensure!(safe_path(&d.category), "新分类路径过长或含无效字符");
        } else {
            d.tags.retain(|t| t != &from);
            if !to.is_empty() && !d.tags.contains(&to) {
                d.tags.push(to.clone())
            }
        }
        revise(db, id, d, None)?;
    }
    Ok(format!(
        "已整理 {} 篇并送审，关联与来源引用已保留",
        ids.len()
    ))
}

pub(super) fn apply(db: &Connection, selected: &[Revision], edit: Edit) -> Result<String> {
    match edit {
        Edit::Space(..) | Edit::SaveTemplate(_) | Edit::DeleteTemplate(_) => {
            return configure(db, edit)
        }
        Edit::Rename(..) | Edit::Retag(..) => return global(db, edit),
        _ => checked(db, selected)?,
    }
    match edit {
        Edit::Link(_) | Edit::Unlink | Edit::Merge | Edit::UndoMerge => {
            return relations::apply(db, selected, edit)
        }
        Edit::Move(ref cat) => ensure!(safe_path(cat), "请填写空间或空间/多级分类"),
        Edit::Type(ref id) => ensure!(
            library(db)?.templates.iter().any(|t| &t.id == id),
            "请选择有效模板"
        ),
        Edit::AddTag(ref t) | Edit::RemoveTag(ref t) => ensure!(valid_tag(t), "请填写一个有效标签"),
        Edit::Accept(..) | Edit::RestoreVersion(_) => {
            ensure!(selected.len() == 1, "请选择一篇资料")
        }
        _ => {}
    }
    let mut affected = 0;
    for &(id, _) in selected {
        match &edit {
            Edit::Act(action) => {
                write::change(db, id, *action)?;
            }
            Edit::Undo => {
                ensure!(db.prepare("SELECT 1 FROM entries e JOIN revisions r ON e.id=r.id AND r.version=1 WHERE e.id=? AND r.created_at BETWEEN unixepoch()-86400 AND unixepoch() AND e.source NOT LIKE 'AI 会话%' AND e.source NOT LIKE 'Jira-%' AND e.source NOT LIKE 'Confluence-%' AND NOT (e.trashed OR e.archived)")?.exists([id])?,"仅限 24 小时内的普通收录");
                write::change(db, id, Action::Trash)?;
                log(db, id, "撤销收录")?;
            }
            _ => {
                let mut d = draft(store::owner(db, id, None)?);
                let mut prefix = None;
                match &edit {
                    Edit::Move(c) => {
                        if &d.category == c {
                            continue;
                        }
                        d.category = c.clone();
                    }
                    Edit::AddTag(t) => {
                        if d.tags.contains(t) {
                            continue;
                        }
                        d.tags.push(t.clone());
                    }
                    Edit::RemoveTag(t) => {
                        if !d.tags.contains(t) {
                            continue;
                        }
                        d.tags.retain(|s| s != t);
                    }
                    Edit::Type(id) => {
                        if kind(&d.tags) == *id {
                            continue;
                        }
                        set_type(&mut d.tags, id);
                    }
                    Edit::RestoreVersion(n) => {
                        d = draft(store::owner(db, id, Some(*n))?);
                    }
                    Edit::Accept(a, new) => {
                        assist::raw(db, id, &mut d.body)?;
                        let bytes = d.body.len();
                        assist::accept(db, &mut d, a, *new)?;
                        d.body = d.body.replace("\r\n", "\n");
                        prefix = Some(d.body.len() - bytes);
                    }
                    _ => bail!("未识别的操作"),
                }
                if matches!(edit, Edit::RestoreVersion(_)) {
                    write::edit(db, id, d)?;
                } else {
                    revise(db, id, d, prefix)?;
                }
            }
        }
        affected += 1;
    }
    Ok(format!(
        "已处理 {affected} 篇资料{}",
        if matches!(edit, Edit::Act(_) | Edit::Undo) {
            ""
        } else {
            "，修改已送审"
        }
    ))
}
