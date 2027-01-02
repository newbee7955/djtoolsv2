use dj_knowledge::records::*;
use dj_knowledge::{Action, Card, Draft, Knowledge, Op};
use tempfile::tempdir;

fn setup() -> (tempfile::TempDir, Knowledge) {
    let dir = tempdir().unwrap();
    let k = Knowledge::open(dir.path()).unwrap();
    (dir, k)
}

#[test]
fn publication_changes_invalidate_pause_confirmation() {
    let (_dir, mut k) = setup();
    let old = doc(&mut k, "旧发布标题", "工作");
    let newer = doc(&mut k, "新规则", "工作");
    change(&mut k, &old, Action::Publish);
    change(&mut k, &newer, Action::Publish);
    k.handle(Op::Edit {
        id: old.id,
        draft: Draft {
            title: "待审标题".into(),
            body: "待审".into(),
            ..Default::default()
        },
    })
    .unwrap();
    let head = get(&mut k, &old);
    let pair = [&newer, &head];
    let request = |k: &mut Knowledge| {
        apply(k, &pair, Edit::Link(Relation::Replaces))
            .unwrap()
            .pause
            .unwrap()
    };
    let preview = request(&mut k);
    assert!(preview.message.contains("旧发布标题") && preview.message.contains("v1"));
    assert!(!get(&mut k, &old).paused);
    change(&mut k, &head, Action::Publish);
    assert!(apply(&mut k, &pair, preview.edit).is_err());
    let preview = request(&mut k);
    change(&mut k, &head, Action::Pause);
    assert!(apply(&mut k, &pair, preview.edit).is_err());
}
#[test]
fn classification_context_is_limited_to_available_public_taxonomy() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "待整理", "收件箱");
    let b = doc(&mut k, "资料正文保留在本地", "工作/行情");
    change(&mut k, &b, Action::Publish);
    let c = doc(&mut k, "私密数据", "工作/秘密子目录");
    change(&mut k, &c, Action::Private(true));
    k.record_assist(Query::default(), vec![(a.id, 1)], |s| {
        assert!(s.contains("工作/行情") && s.contains("绿茶"));
        assert!(!s.contains("资料正文保留在本地") && !s.contains("秘密子目录"));
        Ok(r#"{"space":"工作","type":"knowledge","title":"建议"}"#.into())
    })
    .unwrap();
}
#[test]
fn suggestions_are_adopted_only_by_consent_and_invalid_output_does_not_edit() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "讨论纪要", "收件箱");
    let selected = vec![(a.id, 1)];
    assert!(k
        .record_assist(Query::default(), selected.clone(), |_| Ok("非 JSON".into()))
        .is_err());
    let v=k.record_assist(Query::default(),selected,|_|Ok(r#"{"space":"工作","type":"knowledge","title":"纪要","suggestedNewType":{"id":"meeting","label":"会议","fields":[{"key":"todo","label":"事项","kind":"list"}]},"fields":{"todo":["检查进度"]}}"#.into())).unwrap();
    assert_eq!(v.config.templates.len(), 5);
    let accepted = apply(&mut k, &[&a], Edit::Accept(v.suggestion.unwrap(), true)).unwrap();
    assert_eq!(accepted.config.templates.len(), 6);
    assert!(get(&mut k, &a).body.contains("## 事项\n- 检查进度"));
}
fn doc(k: &mut Knowledge, title: &str, category: &str) -> Card {
    k.handle(Op::Capture(Draft {
        title: title.into(),
        body: format!("原文 {title}"),
        category: category.into(),
        tags: vec!["绿茶".into(), "目录".into()],
        ..Default::default()
    }))
    .unwrap()
    .selected
    .unwrap()
}
fn change(k: &mut Knowledge, c: &Card, a: Action) {
    k.handle(Op::Change {
        id: c.id,
        action: a,
    })
    .unwrap();
}
fn get(k: &mut Knowledge, c: &Card) -> Card {
    k.handle(Op::Open { id: c.id }).unwrap().selected.unwrap()
}
fn view(k: &mut Knowledge, mode: Mode) -> View {
    k.records(Query {
        mode,
        ..Default::default()
    })
    .unwrap()
}
fn apply(k: &mut Knowledge, cards: &[&Card], act: Edit) -> anyhow::Result<View> {
    k.record_edit(
        Query::default(),
        cards.iter().map(|c| (c.id, c.version)).collect(),
        act,
    )
}

#[test]
fn provenance_legacy_image_description_is_not_a_source_even_after_retagging() -> anyhow::Result<()>
{
    let (dir, mut k) = setup();
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    k.records(Query::default())?;
    for (i, prefix) in ["", "> **摘要**：归类\n\n## 原文\n"].iter().enumerate() {
        let reference = format!("image{i}");
        let d = Draft {
            reference: reference.clone(),
            body: format!("{prefix}图 {i}\n\n## 图片说明（AI 生成，请复核）\nORCHID589"),
            ..Default::default()
        };
        k.handle(Op::Sync {
            source: "本地文件".into(),
            items: vec![d],
        })?;
        let a = k.by_source("本地文件", &reference)?.unwrap();
        db.execute("DELETE FROM kb_revision_info WHERE id=?", [a.id])?;
        if !prefix.is_empty() {
            db.execute(
                "INSERT INTO record_generated VALUES(?,1,?)",
                rusqlite::params![a.id, prefix.len()],
            )?;
        }
        change(&mut k, &a, Action::Publish);
        for v in 1..=2 {
            if v == 2 {
                apply(&mut k, &[&a], Edit::AddTag("已整理".into()))?;
                change(&mut k, &a, Action::Publish);
            }
            assert_eq!(k.vector_coverage("fixed", &Facets::default())?.expected, 0);
            assert!(k
                .summarize("ORCHID589", &[(a.id, v)], |_| panic!("生成内容外发"))
                .is_err());
            assert!(k
                .answer_with(None, "ORCHID589", |_| panic!("生成内容外发"))?
                .chat
                .unwrap()
                .turns[0]
                .citations
                .is_empty());
        }
    }
    Ok(())
}

#[test]
fn provenance_removing_only_a_legacy_heading_does_not_validate_the_summary() -> anyhow::Result<()> {
    let (dir, mut k) = setup();
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    let mixed = "ORCHID905 生成内容\n\n真实原文";
    k.handle(Op::Sync {
        source: "Confluence-fixture".into(),
        items: vec![Draft {
            body: format!("## AI 摘要\n{mixed}"),
            reference: "p".into(),
            ..Default::default()
        }],
    })?;
    let a = k.by_source("Confluence-fixture", "p")?.unwrap();
    db.execute("DELETE FROM kb_revision_info WHERE id=?", [a.id])?;
    k.handle(Op::Edit {
        id: a.id,
        draft: Draft {
            body: mixed.into(),
            ..Default::default()
        },
    })?;
    change(&mut k, &a, Action::Publish);
    assert_eq!(k.vector_coverage("fixed", &Facets::default())?.expected, 0);
    Ok(())
}

#[test]
fn provenance_legacy_image_allows_only_the_reviewed_ocr_after_manual_removal() -> anyhow::Result<()>
{
    for prefix in ["", "> **摘要**：归类\n\n## 原文\n"] {
        let (dir, mut k) = setup();
        let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
        k.records(Query::default())?;
        let raw = "发票图像原文 ORCHID228";
        let caption = "模型识别 ORCHID889";
        let d = Draft {
            reference: "image".into(),
            body: format!("{prefix}{raw}\n\n## 图片说明（AI 生成，请复核）\n{caption}"),
            ..Default::default()
        };
        k.handle(Op::Sync {
            source: "本地文件".into(),
            items: vec![d],
        })?;
        let a = k.by_source("本地文件", "image")?.unwrap();
        db.execute("DELETE FROM kb_revision_info WHERE id=?", [a.id])?;
        if !prefix.is_empty() {
            db.execute(
                "INSERT INTO record_generated VALUES(?,1,?)",
                rusqlite::params![a.id, prefix.len()],
            )?;
        }
        apply(&mut k, &[&a], Edit::AddTag("原件".into()))?;
        for (i, body) in [caption, raw].into_iter().enumerate() {
            if i > 0 {
                let last = get(&mut k, &a);
                apply(&mut k, &[&last], Edit::RestoreVersion(2))?;
            }
            k.handle(Op::Edit {
                id: a.id,
                draft: Draft {
                    title: "图".into(),
                    body: body.into(),
                    ..Default::default()
                },
            })?;
            change(&mut k, &a, Action::Publish);
            assert_eq!(k.vector_coverage("fixed", &Facets::default())?.expected, i);
        }
    }
    Ok(())
}

#[test]
fn provenance_classification_and_restore_preserve_utf8_segments() -> anyhow::Result<()> {
    let (dir, mut k) = setup();
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    let raw = "# 差旅\n金额 350 元\n# 期限\n返程后七天 NEBULA218 🌙";
    let segments = dj_knowledge::segments::document(raw);
    assert_eq!(segments.len(), 2);
    let a = k
        .capture_with_info(
            Draft {
                title: "制度".into(),
                body: raw.into(),
                ..Default::default()
            },
            dj_knowledge::RevisionInfo {
                segments: segments.clone(),
                ..Default::default()
            },
        )?
        .selected
        .unwrap();
    let classify = |title: &str| {
        Edit::Accept(
            Suggestion {
                title: title.into(),
                category: "工作".into(),
                kind: "knowledge".into(),
                summary: format!("{title} ORCHID899"),
                ..Default::default()
            },
            false,
        )
    };
    apply(&mut k, &[&a], classify("短"))?;
    let b = get(&mut k, &a);
    apply(&mut k, &[&b], classify("另一段长摘要"))?;
    let c = get(&mut k, &a);
    apply(&mut k, &[&c], Edit::RestoreVersion(1))?;
    let d = get(&mut k, &a);
    apply(&mut k, &[&d], Edit::RestoreVersion(2))?;
    let e = get(&mut k, &a);
    assert_eq!(e.body, b.body);
    assert!(!k.generated(d.id, d.version)?);
    assert!(k.generated(e.id, e.version)?);
    for card in [&b, &c, &d, &e] {
        let n = card.body.len() - raw.len();
        let mut q = db.prepare(
            "SELECT lo,hi,label FROM kb_segments WHERE id=? AND version=? ORDER BY ordinal",
        )?;
        let positions = q
            .query_map([card.id, card.version], |r| {
                Ok((
                    r.get::<_, usize>(0)?,
                    r.get::<_, usize>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(
            positions,
            segments
                .iter()
                .map(|s| (s.range.start + n, s.range.end + n, s.label.clone()))
                .collect::<Vec<_>>()
        );
    }
    change(&mut k, &e, Action::Publish);
    let result = k.scoped_search("NEBULA218", 0, None, &Facets::default())?;
    assert_eq!(result.hits[0].label, "期限");
    assert!(k
        .answer_with(None, "ORCHID899", |_| panic!("归类摘要不应当作原文"))?
        .chat
        .unwrap()
        .turns[0]
        .citations
        .is_empty());
    Ok(())
}

#[test]
fn provenance_merge_does_not_promote_a_generated_prefix_to_source_text() -> anyhow::Result<()> {
    let (_dir, mut k) = setup();
    let prefix = "## AI 摘要\nORCHID459\n\n";
    let mixed = k
        .capture_with_info(
            Draft {
                title: "意见".into(),
                body: format!("{prefix}真实内容"),
                ..Default::default()
            },
            dj_knowledge::RevisionInfo {
                raw_start: prefix.len(),
                source_kind: "mixed".into(),
                ..Default::default()
            },
        )?
        .selected
        .unwrap();
    let target = doc(&mut k, "目标", "工作");
    apply(&mut k, &[&mixed, &target], Edit::Merge)?;
    let merged = get(&mut k, &target);
    assert!(merged.body.contains("真实内容"));
    assert!(!merged.body.contains("ORCHID459"));
    assert_eq!(get(&mut k, &mixed).body, mixed.body);
    Ok(())
}
#[test]
fn current_profile_only_and_undo_window() {
    let (dir, mut k) = setup();
    let (_, other) = setup();
    let d = Draft {
        reference: "notes/one.md".into(),
        body: "入库".into(),
        ..Default::default()
    };
    k.handle(Op::Sync {
        source: "工作区-1".into(),
        items: vec![d],
    })
    .unwrap();
    assert!(other
        .by_source("工作区-1", "notes/one.md")
        .unwrap()
        .is_none());
    let c = k.by_source("工作区-1", r"NOTES\One.md").unwrap().unwrap();
    assert_eq!(view(&mut k, Mode::Recent).total, 1);
    rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))
        .unwrap()
        .execute("UPDATE revisions SET created_at=unixepoch()-86401", [])
        .unwrap();
    assert!(apply(&mut k, &[&c], Edit::Undo).is_err());
    let b = doc(&mut k, "可撤销", "未分类");
    apply(&mut k, &[&b], Edit::Undo).unwrap();
    assert!(get(&mut k, &b).trashed);
}
#[test]
fn rename_recursively_retains_published_revision_and_tags_collapsed() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "茶", "开发/工具/基础");
    let b = doc(&mut k, "风", "开发/工具集");
    change(&mut k, &a, Action::Publish);
    let v = view(&mut k, Mode::All);
    assert!(v.categories.contains(&("开发/工具".into(), 1)));
    assert!(apply(
        &mut k,
        &[],
        Edit::Rename("开发/工具".into(), "工具/下级".into())
    )
    .is_err());
    apply(
        &mut k,
        &[],
        Edit::Rename("开发/工具".into(), "基础工具".into()),
    )
    .unwrap();
    assert_eq!(get(&mut k, &a).category, "开发/基础工具/基础");
    assert_eq!(get(&mut k, &b).version, 1);
    apply(&mut k, &[], Edit::Retag("绿茶".into(), "目录".into())).unwrap();
    assert_eq!(get(&mut k, &a).tags, ["目录"]);
    assert_eq!(get(&mut k, &a).published, Some(1));
    assert!(apply(&mut k, &[&a], Edit::Act(Action::Publish)).is_err());
    apply(&mut k, &[], Edit::Retag("目录".into(), "".into())).unwrap();
    assert!(get(&mut k, &a).tags.is_empty());
}
#[test]
fn batch_is_atomic_and_respects_private_space() {
    let (_, mut k) = setup();
    apply(&mut k, &[], Edit::Space("保密".into(), Some(true))).unwrap();
    let a = doc(&mut k, "青", "开发");
    let b = doc(&mut k, "里", "保密/部门");
    assert!(get(&mut k, &b).private);
    assert!(apply(&mut k, &[&a, &b], Edit::Act(Action::Publish)).is_err());
    assert!(get(&mut k, &a).published.is_none());
    apply(&mut k, &[&a], Edit::Move("保密".into())).unwrap();
    assert!(get(&mut k, &a).private);
}
#[test]
fn graph_has_bidirectional_edges_excludes_private_and_safe_supersession() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "旧政策", "工作");
    let b = doc(&mut k, "修订", "工作");
    let c = doc(&mut k, "补充材料", "开发");
    for x in [&a, &b, &c] {
        change(&mut k, x, Action::Publish)
    }
    let pair = &[&b, &a];
    let pause = apply(&mut k, pair, Edit::Link(Relation::Conflict))
        .unwrap()
        .pause
        .unwrap();
    apply(&mut k, pair, pause.edit).unwrap();
    assert!(get(&mut k, &a).paused);
    assert!(k.export_markdown(a.id, 1).is_err());
    assert_eq!(view(&mut k, Mode::Conflicts).total, 2);
    apply(&mut k, &[&c, &b], Edit::Link(Relation::Related)).unwrap();
    let pair = &[&b, &a];
    let pause = apply(&mut k, pair, Edit::Link(Relation::Replaces))
        .unwrap()
        .pause
        .unwrap();
    apply(&mut k, pair, pause.edit).unwrap();
    assert!(k.export_markdown(a.id, 1).is_err());
    assert!(k
        .handle(Op::Change {
            id: a.id,
            action: Action::Resume
        })
        .is_err());
    let chain = view(&mut k, Mode::Topic(a.id));
    assert_eq!(chain.total, 3);
    assert_eq!(chain.edges.len(), 2);
    change(&mut k, &c, Action::Private(true));
    let visible = k
        .records(Query {
            mode: Mode::Topic(a.id),
            public_only: true,
            ..Default::default()
        })
        .unwrap();
    assert_eq!(visible.total, 2);
    assert_eq!(visible.edges.len(), 1);
    assert!(view(&mut k, Mode::Timeline)
        .events
        .iter()
        .any(|e| e.id == a.id && e.label.contains("取代")));
    apply(&mut k, &[&b, &a], Edit::Unlink).unwrap();
    change(&mut k, &a, Action::Resume);
}
#[test]
fn candidates_and_merge_are_reviewed_and_keep_sources() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "设计方案一", "工作");
    let b = doc(&mut k, "设计方案二", "工作");
    assert_eq!(view(&mut k, Mode::Similar(a.id)).rows[0].card.id, b.id);
    let pair = &[&b, &a];
    let pause = apply(&mut k, pair, Edit::Link(Relation::Conflict))
        .unwrap()
        .pause
        .unwrap();
    apply(&mut k, pair, pause.edit).unwrap();
    apply(&mut k, &[&a, &b], Edit::Merge).unwrap();
    assert!(get(&mut k, &b).body.contains("原文 设计方案一"));
    assert!(get(&mut k, &b).review);
    assert!(!get(&mut k, &a).trashed);
    assert_eq!(view(&mut k, Mode::Topic(a.id)).total, 2);
    let merged = get(&mut k, &b);
    apply(&mut k, &[&a, &merged], Edit::UndoMerge).unwrap();
    assert_eq!(get(&mut k, &b).version, b.version);
    assert_eq!(get(&mut k, &b).body, b.body);
    let edge = view(&mut k, Mode::Topic(a.id)).edges.remove(0);
    assert_eq!(edge.source.0, b.id);
    assert_eq!(edge.relation, Relation::Conflict);
    assert!(apply(&mut k, &[&a, &merged], Edit::UndoMerge).is_err());
}
#[test]
fn classification_sends_no_path_and_excludes_private() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "抄录", "未分类");
    assert_eq!(view(&mut k, Mode::Pending).total, 1);
    let v=k.record_assist(Query::default(),vec![(a.id,1)],|prompt|{
        assert!(prompt.contains("原文 抄录"));
        Ok(r#"{"title":"工作纪要","space":"工作","category":"会议","type":"knowledge","summary":"会议内容","fields":{"keyPoints":["要点甲"]},"tags":["会议"]}"#.into())
    }).unwrap();
    let suggestion = v.suggestion.unwrap();
    assert_eq!(get(&mut k, &a).version, 1);
    apply(&mut k, &[&a], Edit::Accept(suggestion, false)).unwrap();
    let revised = get(&mut k, &a);
    assert!(revised.body.contains("要点甲") && revised.body.contains("原文 抄录"));
    assert_eq!(revised.category, "工作/会议");
    change(&mut k, &revised, Action::Private(true));
    assert!(k
        .record_assist(Query::default(), vec![(a.id, 2)], |_| panic!())
        .is_err());
}
#[test]
fn similarly_embedded_titles_can_be_related_without_sending_a_query() {
    let (_, mut k) = setup();
    let make = |k: &mut Knowledge, title: &str, body: &str| {
        k.handle(Op::Capture(Draft {
            title: title.into(),
            body: body.into(),
            category: "工作".into(),
            ..Default::default()
        }))
        .unwrap()
        .selected
        .unwrap()
    };
    let a = make(&mut k, "下雨", "出门带把伞");
    let b = make(&mut k, "雷阵天气", "携带防水衣物");
    let c = make(&mut k, "春天", "新芽萌发");
    for item in [&a, &b, &c] {
        change(&mut k, item, Action::Publish);
    }
    assert_eq!(view(&mut k, Mode::Similar(a.id)).total, 0);
    k.rebuild_vectors("fixture", |batch| {
        Ok(batch
            .iter()
            .map(|s| {
                if s.contains("春天") {
                    vec![0., 1.]
                } else {
                    vec![1., 0.]
                }
            })
            .collect())
    })
    .unwrap();
    let result = view(&mut k, Mode::Similar(a.id));
    assert_eq!(result.total, 1);
    assert_eq!(result.rows[0].card.id, b.id);
    assert_eq!(result.rows[0].score, 100);
    k.handle(Op::Edit {
        id: b.id,
        draft: Draft {
            title: "水杉".into(),
            body: "待审园艺维护".into(),
            category: "工作".into(),
            ..Default::default()
        },
    })
    .unwrap();
    assert_eq!(view(&mut k, Mode::Similar(a.id)).total, 0);
    change(&mut k, &b, Action::Reject);
    assert_eq!(view(&mut k, Mode::Similar(a.id)).total, 1);
    change(&mut k, &b, Action::Private(true));
    assert_eq!(view(&mut k, Mode::Similar(a.id)).total, 0);
}
#[test]
fn published_facets_apply_every_tag_and_only_full_category_segments() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "查找", "开发/前端/React");
    let mut q = Facets::default();
    assert!(q.empty());
    assert!(!q.accepts(&a));
    change(&mut k, &a, Action::Publish);
    let mut c = get(&mut k, &a);
    c.tags.extend(["WIN".into(), "类型:meeting".into()]);
    c.source = "Jira-abcdef".into();
    q = Facets {
        space: "开发".into(),
        category: "前端/".into(),
        kind: "meeting".into(),
        source: "jira".into(),
        tags: vec!["绿茶".into(), "win".into()],
        from: Some(c.updated_at),
        until: Some(c.updated_at + 1),
        ..Default::default()
    };
    assert!(q.accepts(&c));
    assert!(!q.empty());
    q.tags.push("缺失".into());
    assert!(!q.accepts(&c));
    q.tags.pop();
    q.category = "前".into();
    assert!(!q.accepts(&c));
    q.category.clear();
    c.private = true;
    assert!(!q.accepts(&c));
    c.private = false;
    c.paused = true;
    assert!(!q.accepts(&c));
}
#[test]
fn session_evidence_facets_use_the_event_date_and_exact_project() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "材料", "AI 会话/Codex");
    change(&mut k, &a, Action::Publish);
    let mut c = get(&mut k, &a);
    c.source = "AI 会话".into();
    c.tags = vec![
        "Codex".into(),
        "发生时间:300".into(),
        "项目:DouJiao".into(),
        "设计方案（实施未核实）".into(),
    ];
    let mut q = Facets {
        source: "agent".into(),
        agent: "codex".into(),
        project: "doujiao".into(),
        claim: "proposal".into(),
        implementation: "unknown".into(),
        from: Some(300),
        until: Some(301),
        ..Default::default()
    };
    assert!(q.accepts(&c));
    q.project = "dou".into();
    assert!(!q.accepts(&c));
    q.project.clear();
    q.until = Some(300);
    assert!(!q.accepts(&c));
    q.until = Some(301);
    c.tags.retain(|s| !s.starts_with("发生时间:"));
    assert!(!q.accepts(&c));
    q.from = None;
    q.until = None;
    q.claim = "decision".into();
    assert!(!q.accepts(&c));
}
#[test]
fn local_review_routes_show_missing_invalid_and_history_without_republishing() {
    let (dir, mut k) = setup();
    let old = doc(&mut k, "旧", "工作");
    let new = doc(&mut k, "新", "工作");
    change(&mut k, &old, Action::Publish);
    change(&mut k, &new, Action::Publish);
    let pair = &[&new, &old];
    let pause = apply(&mut k, pair, Edit::Link(Relation::Replaces))
        .unwrap()
        .pause
        .unwrap();
    apply(&mut k, pair, pause.edit).unwrap();
    assert_eq!(view(&mut k, Mode::History).rows[0].card.id, old.id);
    let mut d = Draft {
        title: "已移除".into(),
        body: "来自远程".into(),
        reference: "abc".into(),
        private: true,
        ..Default::default()
    };
    k.handle(Op::Sync {
        source: "Jira-site".into(),
        items: vec![d.clone()],
    })
    .unwrap();
    let id = k.by_source("Jira-site", "abc").unwrap().unwrap().id;
    assert_eq!(view(&mut k, Mode::Missing).total, 0);
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3")).unwrap();
    db.execute(
        "CREATE TABLE connector_items(entry INTEGER,missing INTEGER)",
        [],
    )
    .unwrap();
    db.execute("INSERT INTO connector_items VALUES(?,1)", [id])
        .unwrap();
    assert_eq!(view(&mut k, Mode::Missing).rows[0].card.id, id);
    d.title = "错误的会话".into();
    d.body = "会话没有来源类型".into();
    k.handle(Op::Sync {
        source: "AI 会话".into(),
        items: vec![d],
    })
    .unwrap();
    assert_eq!(view(&mut k, Mode::Invalid).total, 1);
    assert!(k.export_markdown(old.id, 1).is_err());
    assert!(k.export_markdown(id, 1).is_err());
}
#[test]
fn search_directory_counts_only_approved_revision_metadata() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "已发布", "开发/工具/二级");
    let b = doc(&mut k, "保密", "工作/机密");
    change(&mut k, &a, Action::Publish);
    change(&mut k, &b, Action::Private(true));
    apply(&mut k, &[&a], Edit::Move("开发/尚未公开".into())).unwrap();
    let v = view(&mut k, Mode::Directory);
    assert!(v.rows.is_empty() && v.events.is_empty() && v.edges.is_empty());
    assert!(v.categories.contains(&("开发/工具".into(), 1)));
    assert!(v
        .categories
        .iter()
        .all(|(name, _)| !name.contains("尚未公开") && !name.contains("机密")));
    assert!(v.tags.contains(&("绿茶".into(), 1)));
    change(&mut k, &a, Action::Pause);
    assert!(view(&mut k, Mode::Directory).tags.is_empty());
}

#[test]
fn template_validation_edit_deletion_and_builtins() {
    let (_, mut k) = setup();
    let mut v = view(&mut k, Mode::All);
    assert_eq!(v.config.spaces.len(), 3);
    assert_eq!(v.config.templates.len(), 5);
    let mut t = v.config.templates.pop().unwrap();
    assert!(apply(&mut k, &[], Edit::SaveTemplate(t.clone())).is_err());
    t.id = "meeting".into();
    t.label = "会议纪要".into();
    t.fields[0].label = "议题".into();
    v = apply(&mut k, &[], Edit::SaveTemplate(t.clone())).unwrap();
    assert!(v
        .config
        .templates
        .last()
        .unwrap()
        .skeleton()
        .contains("## 议题"));
    t.fields[1].key = t.fields[0].key.clone();
    assert!(apply(&mut k, &[], Edit::SaveTemplate(t)).is_err());
    let c = doc(&mut k, "新会议", "工作/会议");
    apply(&mut k, &[&c], Edit::Type("meeting".into())).unwrap();
    assert_eq!(
        view(&mut k, Mode::All).rows.first().unwrap().kind,
        "meeting"
    );
    apply(&mut k, &[], Edit::DeleteTemplate("meeting".into())).unwrap();
    assert_eq!(get(&mut k, &c).version, 2);
    apply(&mut k, &[], Edit::Space("工作".into(), None)).unwrap();
    assert_eq!(view(&mut k, Mode::All).config.spaces.len(), 2);
}
#[test]
fn release_export_and_history_are_revision_bound() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "草稿", "未分类");
    assert!(k.export_records(&[(a.id, 1)]).is_err());
    change(&mut k, &a, Action::Publish);
    apply(&mut k, &[&a], Edit::AddTag("新标签".into())).unwrap();
    let b = get(&mut k, &a);
    assert!(k
        .export_records(&[(a.id, 1)])
        .unwrap()
        .contains("原文 草稿"));
    assert!(k.export_records(&[(a.id, 2)]).is_err());
    change(&mut k, &b, Action::Publish);
    assert!(k.export_records(&[(a.id, 1)]).is_err());
    apply(&mut k, &[&b], Edit::RestoreVersion(1)).unwrap();
    let back = get(&mut k, &b);
    assert_eq!(back.version, 3);
    assert!(back.review && !back.tags.contains(&"新标签".to_string()));
    assert_eq!(back.published, Some(2));
    change(&mut k, &back, Action::Pause);
    assert!(k.export_records(&[(a.id, 2)]).is_err());
}
#[test]
fn privacy_default_must_not_override_a_deliberate_release() {
    let (_, mut k) = setup();
    apply(&mut k, &[], Edit::Space("社群".into(), Some(true))).unwrap();
    let c = doc(&mut k, "成员手册", "社群/手册");
    assert!(c.private);
    change(&mut k, &c, Action::Private(false));
    assert!(!get(&mut k, &c).private);
    change(&mut k, &c, Action::Publish);
    assert!(k.export_markdown(c.id, c.version).is_ok());
}
#[test]
fn evidence_filters_and_assessments_are_read_only() {
    let (_, mut k) = setup();
    let item = Draft {
        title: "证据".into(),
        body: "会议原文".into(),
        category: "AI 会话/本地".into(),
        tags: vec!["发生时间:1000".into(), "类型:reference".into()],
        reference: "agent/project/a".into(),
        ..Default::default()
    };
    k.handle(Op::Sync {
        source: "AI 会话".into(),
        items: vec![item],
    })
    .unwrap();
    let a = k.by_source("AI 会话", "agent/project/a").unwrap().unwrap();
    let b = doc(&mut k, "二次讨论", "工作");
    let v = k
        .records(Query {
            mode: Mode::Timeline,
            from: Some(1000),
            until: Some(1001),
            kind: "reference".into(),
            source: "AI 会话".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(v.total, 1);
    assert_eq!(v.events[0].label, "会话证据");
    assert!(apply(&mut k, &[&a], Edit::Undo).is_err());
    let rel = k
        .record_assist(Query::default(), vec![(a.id, 1), (b.id, 1)], |s| {
            assert!(!s.contains("agent/project/a"));
            Ok(r#"{"relation":"conflict","reason":"结论不同"}"#.into())
        })
        .unwrap();
    assert_eq!(rel.assessment.unwrap().0, "冲突");
    assert_eq!(view(&mut k, Mode::Conflicts).total, 0);
}

#[test]
fn imported_metadata_stays_syncable_and_ai_retries_retain_the_raw_source() {
    let (_, mut k) = setup();
    let item = Draft {
        title: "样本".into(),
        body: "正文包含 ## 原文\n不可截断".into(),
        category: "本地资料".into(),
        reference: "doc".into(),
        ..Default::default()
    };
    k.handle(Op::Sync {
        source: "本地文件".into(),
        items: vec![item],
    })
    .unwrap();
    let a = k.by_source("本地文件", "doc").unwrap().unwrap();
    assert_eq!(view(&mut k, Mode::Pending).total, 1);
    let model = |_: &str| {
        Ok(r#"{"space":"工作","category":"报告","title":"分析","summary":"重点","type":"knowledge"}"#.to_string())
    };
    let suggestion = k
        .record_assist(Query::default(), vec![(a.id, 1)], model)
        .unwrap()
        .suggestion
        .unwrap();
    apply(&mut k, &[&a], Edit::Accept(suggestion.clone(), false)).unwrap();
    let b = get(&mut k, &a);
    assert!(k.generated(b.id, b.version).unwrap());
    apply(&mut k, &[&b], Edit::AddTag("一季度".into())).unwrap();
    let c = get(&mut k, &b);
    assert!(k.generated(c.id, c.version).unwrap());
    let suggestion = k
        .record_assist(Query::default(), vec![(c.id, c.version)], |s| {
            assert!(!s.contains("重点"));
            model(s)
        })
        .unwrap()
        .suggestion
        .unwrap();
    apply(&mut k, &[&c], Edit::Accept(suggestion, false)).unwrap();
    let revision = get(&mut k, &a);
    assert_eq!(revision.body.matches("重点").count(), 1);
    assert!(revision.body.ends_with(&a.body));
    let refreshed = Draft {
        reference: "doc".into(),
        body: "更新后的源文".into(),
        category: revision.category,
        tags: revision.tags,
        ..Default::default()
    };
    let stats = k
        .handle(Op::Sync {
            source: "本地文件".into(),
            items: vec![refreshed],
        })
        .unwrap()
        .sync
        .unwrap();
    assert_eq!(stats.updated, 1);
    let new = get(&mut k, &a);
    assert!(!k.generated(new.id, new.version).unwrap());
    k.handle(Op::Edit {
        id: new.id,
        draft: Draft {
            body: "人工修改".into(),
            ..Default::default()
        },
    })
    .unwrap();
    let edited = get(&mut k, &a);
    apply(&mut k, &[&edited], Edit::Move("人工分类".into())).unwrap();
    let retry = Draft {
        reference: "doc".into(),
        body: "试图覆盖".into(),
        ..Default::default()
    };
    let stats = k
        .handle(Op::Sync {
            source: "本地文件".into(),
            items: vec![retry],
        })
        .unwrap()
        .sync
        .unwrap();
    assert_eq!(stats.skipped, 1);
    assert_eq!(get(&mut k, &a).body, "人工修改");
}

#[test]
fn replacing_taxonomy_keeps_local_policies_only_for_retained_spaces() -> anyhow::Result<()> {
    let (dir, k) = setup();
    let mut library = k.portable_library()?;
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    // Same delete semantics as the controller's optional policy table.
    db.execute_batch(
        "CREATE TABLE kb_policy(owner_key TEXT PRIMARY KEY);
        INSERT INTO kb_policy VALUES('工作'),('开发');
        CREATE TRIGGER kb_policy_space_removed AFTER DELETE ON record_spaces BEGIN
            DELETE FROM kb_policy WHERE owner_key=OLD.name;
        END;",
    )?;
    library.spaces.remove("开发");
    library.spaces.insert("新空间".into(), false);
    k.restore_library(&library, false, true, || panic!())?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM kb_policy", [], |r| r
            .get::<_, usize>(0))?,
        2
    );
    k.restore_library(&library, false, false, || Ok(()))?;
    assert_eq!(
        db.query_row("SELECT group_concat(owner_key) FROM kb_policy", [], |r| {
            r.get::<_, Option<String>>(0)
        })?
        .as_deref(),
        Some("工作")
    );
    Ok(())
}

#[test]
fn portable_taxonomy_preview_and_failed_companion_write_leave_library_intact() {
    let (_dir, k) = setup();
    let before = k.portable_library().unwrap();
    let mut incoming = before.clone();
    incoming.spaces.clear();
    incoming.spaces.insert("备份空间".into(), true);
    k.restore_library(&incoming, false, true, || panic!())
        .unwrap();
    assert!(k
        .restore_library(&incoming, false, false, || anyhow::bail!("save error"))
        .is_err());
    assert_eq!(k.portable_library().unwrap().spaces, before.spaces);
    k.restore_library(&incoming, true, false, || Ok(()))
        .unwrap();
    assert_eq!(
        k.portable_library().unwrap().spaces.len(),
        before.spaces.len() + 1
    );
    k.restore_library(&incoming, false, false, || Ok(()))
        .unwrap();
    assert_eq!(k.portable_library().unwrap().spaces, incoming.spaces);
}

#[test]
fn review_note_keeps_publication() {
    let (_dir, mut k) = setup();
    let old = doc(&mut k, "绩效规则", "工作");
    change(&mut k, &old, Action::Publish);
    let pending = doc(&mut k, "绩效规则讨论稿", "工作");
    let f = Facets::default();
    let before = k
        .scoped_dialog(None, "绩效规则", None, &f, None)
        .unwrap()
        .chat
        .unwrap();
    apply(&mut k, &[&pending, &old], Edit::NoteDisagreement).unwrap();
    assert!(!get(&mut k, &old).paused);
    let again = apply(&mut k, &[&old, &pending], Edit::NoteDisagreement).unwrap();
    assert_eq!(again.disagreements.len(), 1);
    assert!(!again.disagreements[0].stale);
    assert!(get(&mut k, &pending).published.is_none());
    assert_eq!(k.scoped_search("绩效规则", 0, None, &f).unwrap().total, 1);
    assert_eq!(
        k.handle(Op::Chat { id: before.id })
            .unwrap()
            .chat
            .unwrap()
            .turns
            .len(),
        1
    );
    apply(&mut k, &[&pending, &old], Edit::ClearDisagreement).unwrap();
    assert!(!get(&mut k, &old).paused);
    let pair = &[&pending, &old];
    let pause = apply(&mut k, pair, Edit::Link(Relation::Conflict))
        .unwrap()
        .pause
        .unwrap();
    apply(&mut k, pair, pause.edit).unwrap();
    assert!(get(&mut k, &old).paused);
}

#[test]
fn disagreement_is_revision_bound_and_disappears_on_privacy_change() {
    let (_dir, mut k) = setup();
    let old = doc(&mut k, "旧规", "工作");
    let pending = doc(&mut k, "讨论稿", "工作");
    apply(&mut k, &[&pending, &old], Edit::NoteDisagreement).unwrap();
    let v = apply(&mut k, &[&pending], Edit::AddTag("新版".into())).unwrap();
    assert!(v.disagreements[0].stale);
    assert_eq!(v.disagreements[0].first, "");
    let changed = get(&mut k, &pending);
    assert!(apply(&mut k, &[&changed, &old], Edit::ClearDisagreement).is_err());
    assert!(apply(&mut k, &[&pending, &old], Edit::NoteDisagreement).is_err());
    change(&mut k, &changed, Action::Private(true));
    assert!(view(&mut k, Mode::All).disagreements.is_empty());
}

#[test]
fn duplicate_excludes_trashed_splits_skip_stats_and_preserves_notes_across_sources() {
    let (_, mut k) = setup();
    let old = k
        .handle(Op::Capture(Draft {
            title: String::new(),
            body: "---\nsource: demo\n---\n> 空间：工作\n> 更新时间：2026-01-01\n\n# 规范正文标题\n核心内容 DEDUP88".into(),
            ..Default::default()
        }))
        .unwrap()
        .selected
        .unwrap();
    // Auto-title skips YAML frontmatter and metadata blockquote prefixes.
    assert_eq!(old.title, "规范正文标题");
    // Trashing old record must allow re-capture instead of reopening trashed entry.
    change(&mut k, &old, Action::Trash);
    let fresh = k
        .handle(Op::Capture(Draft {
            title: "新标题".into(),
            body: "---\nsource: other\n---\n> 空间：研发\n\n# 规范正文标题\n核心内容 DEDUP88".into(),
            ..Default::default()
        }))
        .unwrap()
        .selected
        .unwrap();
    assert_ne!(fresh.id, old.id);

    // Cross-source dedup ignores volatile sync headers.
    let stats = k
        .handle(Op::Sync {
            source: "Confluence-site".into(),
            items: vec![Draft {
                title: "另一标题".into(),
                reference: "p1".into(),
                body: "> 空间：测试\n> 同步时间：2026-12-31\n\n# 规范正文标题\n核心内容 DEDUP88".into(),
                ..Default::default()
            }],
        })
        .unwrap()
        .sync
        .unwrap();
    assert_eq!(stats.skipped, 1);
    assert_eq!(stats.skipped_duplicate, 1);

    // Generalized `## 人工补充` preservation works for Confluence too!
    k.handle(Op::Sync {
        source: "Confluence-site".into(),
        items: vec![Draft {
            title: "页面A".into(),
            reference: "p2".into(),
            category: "工作".into(),
            body: "远端正文版本一".into(),
            ..Default::default()
        }],
    })
    .unwrap();
    let p2 = k.by_source("Confluence-site", "p2").unwrap().unwrap();
    k.handle(Op::Edit {
        id: p2.id,
        draft: Draft {
            title: p2.title.clone(),
            category: p2.category.clone(),
            body: "远端正文版本一\n\n## 人工补充\n团队备注".into(),
            ..Default::default()
        },
    })
    .unwrap();
    let stats2 = k
        .handle(Op::Sync {
            source: "Confluence-site".into(),
            items: vec![Draft {
                title: "页面A".into(),
                reference: "p2".into(),
                category: "工作".into(),
                body: "远端正文版本二".into(),
                ..Default::default()
            }],
        })
        .unwrap()
        .sync
        .unwrap();
    assert_eq!(stats2.updated, 1);
    assert!(get(&mut k, &p2).body.contains("## 人工补充\n团队备注"));
}

#[test]
fn records_search_beyond_180_chars_post_filter_counts_and_empty_sections_omitted() {
    let (_, mut k) = setup();
    let tail = format!("{} NEEDLE998", "填充内容。".repeat(80));
    let a = k
        .handle(Op::Capture(Draft {
            title: "长笔记".into(),
            category: "工作/文档".into(),
            body: tail,
            tags: vec!["保留标签".into()],
            ..Default::default()
        }))
        .unwrap()
        .selected
        .unwrap();
    doc(&mut k, "无关笔记", "开发");
    let found = k
        .records(Query {
            text: "NEEDLE998".into(),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(found.total, 1);
    assert_eq!(found.rows[0].card.id, a.id);
    // Post-filter facet count only counts matching rows!
    assert_eq!(found.categories.iter().find(|(n, _)| n == "开发").map(|x| x.1), Some(0));
    assert!(found.tags.contains(&("保留标签".into(), 1)));
    assert!(!found.tags.iter().any(|(t, _)| t == "绿茶"));

    // assist::accept omits empty boilerplate sections ("无\n").
    let s = Suggestion {
        title: "精简笔记".into(),
        category: "工作".into(),
        kind: "problem".into(),
        summary: "有内容".into(),
        fields: [("phenomenon".into(), vec!["报错超时".into()])].into_iter().collect(),
        ..Default::default()
    };
    apply(&mut k, &[&a], Edit::Accept(s, false)).unwrap();
    let revised = get(&mut k, &a);
    assert!(revised.body.contains("## 现象\n报错超时"));
    assert!(!revised.body.contains("## 环境\n无"));
}

#[test]
fn metadata_only_edit_global_undo_and_replacement_chains() {
    let (_, mut k) = setup();
    let a = doc(&mut k, "草稿A", "工作/旧目录");
    let b = doc(&mut k, "草稿B", "工作/旧目录");
    k.record_metadata_only(
        Query::default(),
        vec![(a.id, 1)],
        Some("工作/新目录".into()),
        vec!["新增".into()],
        vec![],
        None,
        false,
    )
    .unwrap();
    assert_eq!(get(&mut k, &a).version, 1);
    assert_eq!(get(&mut k, &a).category, "工作/新目录");

    // Global rename on unpublished draft updates in-place and supports undo.
    apply(&mut k, &[], Edit::Rename("工作/旧目录".into(), "改后目录".into())).unwrap();
    assert_eq!(get(&mut k, &b).version, 1);
    assert_eq!(get(&mut k, &b).category, "工作/改后目录");
    k.undo_global_edit(Query::default()).unwrap();
    assert_eq!(get(&mut k, &b).category, "工作/旧目录");

    // Replacement chains C -> A -> B succeed, cycles fail, unlink_and_resume resumes target.
    let c = doc(&mut k, "草稿C", "工作");
    for x in [&a, &b, &c] {
        change(&mut k, x, Action::Publish);
    }
    let p1 = apply(&mut k, &[&a, &b], Edit::Link(Relation::Replaces)).unwrap().pause.unwrap();
    apply(&mut k, &[&a, &b], p1.edit).unwrap();
    let p2 = apply(&mut k, &[&c, &a], Edit::Link(Relation::Replaces)).unwrap().pause.unwrap();
    apply(&mut k, &[&c, &a], p2.edit).unwrap();
    // Cycle B -> C must fail!
    assert!(apply(&mut k, &[&b, &c], Edit::Link(Relation::Replaces)).is_err());
    // Unlink and resume atomically resumes A.
    k.unlink_and_resume(Query::default(), vec![(c.id, 1), (a.id, 1)]).unwrap();
    assert!(!get(&mut k, &a).paused);
}

#[test]
fn record_assist_does_not_hold_sqlite_write_lock() {
    let (dir, mut k) = setup();
    let db_path = dir.path().join("knowledge.sqlite3");
    let a = doc(&mut k, "锁测试资料", "收件箱");
    k.record_assist(Query::default(), vec![(a.id, 1)], |_| {
        let other = rusqlite::Connection::open(&db_path).unwrap();
        other.busy_timeout(std::time::Duration::from_millis(0)).unwrap();
        other
            .execute("INSERT INTO events(id,version,label) VALUES(?1,1,'并发')", [a.id])
            .expect("record_assist must not hold SQLite write lock");
        Ok(r#"{"space":"工作","type":"knowledge","title":"建议"}"#.into())
    })
    .unwrap();
}
