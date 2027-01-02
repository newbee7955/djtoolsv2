use anyhow::Result;
use dj_knowledge::{Action, Draft, Knowledge, Op};
use dj_knowledge_model::records::Facets;

fn publish(k: &mut Knowledge, name: &str, space: &str, body: String) -> Result<i64> {
    let item = k
        .handle(Op::Capture(Draft {
            title: name.into(),
            category: space.into(),
            body,
            ..Default::default()
        }))?
        .selected
        .unwrap();
    k.handle(Op::Change {
        id: item.id,
        action: Action::Publish,
    })?;
    Ok(item.id)
}

#[test]
fn scope_precedes_limit() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let f = Facets {
        space: "目标".into(),
        ..Default::default()
    };
    let id = publish(
        &mut k,
        "使用说明",
        "目标",
        format!("{} nebula 正确记录", "说明".repeat(120)),
    )?;
    for n in 0..8 {
        publish(
            &mut k,
            "nebula",
            "干扰",
            format!("{} {n}", "nebula ".repeat(38000)),
        )?;
    }
    let result = k.scoped_search("nebula", 0, None, &f)?;
    assert_eq!(result.total, 1);
    assert_eq!(result.cards[0].id, id);
    let chat = k
        .scoped_dialog(None, "nebula", None, &f, None)?
        .chat
        .unwrap();
    assert_eq!(chat.turns[0].citations[0].id, id);
    Ok(())
}

#[test]
fn issue_miss_never_uses_neighbors() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let f = Facets {
        source: "jira".into(),
        ..Default::default()
    };
    for (reference, key) in [("900", "KBDM-471"), ("901", "ZETA-472")] {
        let source = "Jira-synthetic";
        k.handle(Op::Sync {
            source: source.into(),
            items: vec![Draft {
                title: format!("{key} 测试工单"),
                body: format!("工单 {key} 状态待验收"),
                category: format!("工作/Jira/{}", key.split_once('-').unwrap().0),
                reference: reference.into(),
                ..Default::default()
            }],
        })?;
        let id = k.by_source(source, reference)?.unwrap().id;
        k.handle(Op::Change {
            id,
            action: Action::Publish,
        })?;
    }
    assert_eq!(k.scoped_search("kbdm-471", 0, None, &f)?.total, 1);
    let all = Facets::default();
    assert!(k.exact_issue("刚才 KBDM-472 呢", &all)?);
    let first = k
        .scoped_dialog(None, "KBDM-471", None, &all, None)?
        .chat
        .unwrap();
    assert!(!first.turns[0].citations.is_empty());
    let next = k
        .scoped_dialog(
            Some(first.id),
            "刚才 KBDM-472 呢",
            None,
            &all,
            Some(Box::new(|_| {
                panic!("a missing issue must not reach the model")
            })),
        )?
        .chat
        .unwrap();
    assert!(next.turns.last().unwrap().citations.is_empty());
    let rewritten = k.assisted_followup(first.id, "请继续。", "model", |_| {
        panic!("must not rewrite a continuation across a ticket miss")
    })?;
    assert!(rewritten
        .chat
        .unwrap()
        .turns
        .last()
        .unwrap()
        .citations
        .is_empty());
    let followup = k.dialog(Some(first.id), "继续", None, |_| {
        panic!("must not switch back to the earlier ticket after a miss")
    })?;
    assert!(followup
        .chat
        .unwrap()
        .turns
        .last()
        .unwrap()
        .citations
        .is_empty());
    for q in [
        "刚才 KBDM-472 怎么样？",
        "KBDM-472 的报告人是谁？",
        "请帮我查一下 kbdm-472。",
        "请问 KBDM-472 的描述是什么？",
    ] {
        assert!(k.exact_issue(q, &all)?, "{q}");
        let page = k.scoped_search(q, 0, Some(("vectors", &[1.])), &all)?;
        assert!(page.exact && page.cards.is_empty(), "{q}");
        let view = k.assisted_followup(first.id, q, "binding", |_| {
            panic!("missing ticket must bypass rewrite and answer: {q}")
        })?;
        assert!(view
            .chat
            .unwrap()
            .turns
            .last()
            .unwrap()
            .citations
            .is_empty());
    }
    for q in [
        "KBDM-472 型号的使用说明",
        "查一下 2026-12-23",
        "JIRAX-472",
        "请问 MODEL-472 怎么样",
    ] {
        assert!(!k.exact_issue(q, &all)?, "{q}");
    }
    for q in ["KBDM-472", "KBDM-472 的状态是什么？", "刚才 KBDM-472 呢"] {
        assert_eq!(k.scoped_search(q, 0, None, &f)?.total, 0);
        let chat = k.scoped_dialog(None, q, None, &f, None)?.chat.unwrap();
        assert!(chat.turns[0].citations.is_empty());
    }
    Ok(())
}

#[test]
fn continuation_cannot_jump_over_a_retired_turn() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "first", "工作", "alpha".into())?;
    let id = publish(&mut k, "second", "工作", "delta".into())?;
    let f = Facets::default();
    let chat = k
        .scoped_dialog(None, "alpha", None, &f, None)?
        .chat
        .unwrap();
    k.scoped_dialog(Some(chat.id), "delta", None, &f, None)?;
    k.rebuild_vectors("fixed", |texts| {
        Ok(texts
            .iter()
            .map(|s| {
                if s.contains("alpha") {
                    vec![1., 0.]
                } else {
                    vec![0., 1.]
                }
            })
            .collect())
    })?;
    let follow = k.ask_with_vectors(Some(chat.id), "继续", "fixed", &[1., 0.])?;
    let refs = &follow
        .chat
        .as_ref()
        .unwrap()
        .turns
        .last()
        .unwrap()
        .citations;
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].id, id);
    k.dialog(Some(chat.id), "请继续", None, |prompt| {
        assert!(prompt.contains("delta"));
        assert!(!prompt.contains("alpha"));
        Ok("delta [1]".into())
    })?;
    k.handle(Op::Change {
        id,
        action: Action::Pause,
    })?;
    let stopped = k.dialog(Some(chat.id), "继续", None, |_| {
        panic!("must not jump over the retired answer")
    })?;
    assert!(stopped
        .chat
        .unwrap()
        .turns
        .last()
        .unwrap()
        .citations
        .is_empty());
    Ok(())
}

#[test]
fn saved_turn_and_local_history_share_offsets_after_retirement() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "open", "工作", "alpha bravo charlie echo".into())?;
    let id = publish(&mut k, "other", "工作", "delta SENTINEL".into())?;
    let f = Facets::default();
    let mut chat = k
        .scoped_dialog(None, "alpha", None, &f, None)?
        .chat
        .unwrap();
    for q in ["bravo", "charlie", "delta"] {
        chat = k
            .scoped_dialog(Some(chat.id), q, None, &f, None)?
            .chat
            .unwrap();
    }
    k.handle(Op::Change {
        id,
        action: Action::Pause,
    })?;
    let view = k.dialog(Some(chat.id), "echo", None, |prompt| {
        assert!(!prompt.contains("SENTINEL"));
        Ok("ok [1]".into())
    })?;
    let recent = view.chat.unwrap();
    let older = k.chat_page(chat.id, recent.turns.len())?.chat.unwrap();
    let questions: Vec<_> = older
        .turns
        .iter()
        .chain(&recent.turns)
        .map(|t| t.question.as_str())
        .collect();
    assert_eq!(questions, ["alpha", "bravo", "charlie", "delta", "echo"]);
    assert!(recent.turns[1].retired);
    assert_eq!(view.positions, k.chat_page(chat.id, 0)?.positions);
    assert!(!k.chat_context(chat.id)?.contains("SENTINEL"));
    Ok(())
}

#[test]
fn two_passages_one_document() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let body = format!(
        "差旅报销标准，住宿限额每晚350元。{}差旅报销期限为返程后七天。",
        "普通条款。".repeat(240)
    );
    let id = publish(&mut k, "财务制度", "财务", body)?;
    let f = Facets::default();
    let q = "差旅报销标准和期限";
    assert_eq!(k.scoped_search(q, 0, None, &f)?.total, 1);
    let chat = k.scoped_dialog(None, q, None, &f, None)?.chat.unwrap();
    let refs = &chat.turns[0].citations;
    assert!(refs
        .iter()
        .any(|c| c.id == id && c.excerpt.contains("350元")));
    assert!(refs
        .iter()
        .any(|c| c.id == id && c.excerpt.contains("七天")));
    Ok(())
}

#[test]
fn hybrid_keeps_semantic_tail() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(
        &mut k,
        "办事指南",
        "财务",
        format!(
            "报销流程见附件，以下为目录。{}差旅票据须在回程后七日内提交，凭证编码 FIR456。",
            "目录说明。".repeat(260)
        ),
    )?;
    k.rebuild_vectors("stub", |texts| {
        Ok(texts
            .iter()
            .map(|s| {
                if s.contains("FIR456") {
                    vec![1., 0.]
                } else {
                    vec![0., 1.]
                }
            })
            .collect())
    })?;
    let f = Facets::default();
    let v = Some(("stub", &[1.0f32, 0.0][..]));
    let chat = k.scoped_dialog(None, "报销", v, &f, None)?.chat.unwrap();
    assert!(chat.turns[0]
        .citations
        .iter()
        .any(|c| c.excerpt.contains("FIR456")));
    Ok(())
}

#[test]
fn digest_and_history_use_the_same_evidence() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let q = "报销截止日";
    let id = publish(
        &mut k,
        "测试制度",
        "财务",
        format!(
            "{}报销截止日为每月25日，受理编号 JUNIPER42。",
            "制度说明。".repeat(2600)
        ),
    )?;
    let f = Facets::default();
    let hits = k.scoped_search(q, 0, None, &f)?;
    let v = hits.cards[0].version;
    let t = k.summarize(q, &[(id, v)], |prompt| {
        assert!(prompt.contains("JUNIPER42"));
        Ok("每月25日 [1]".into())
    })?;
    assert!(t.citations[0].excerpt.contains("JUNIPER42"));
    let saved = k.promote(&t)?.chat.unwrap();
    assert!(saved.turns[0].citations[0].excerpt.contains("JUNIPER42"));
    k.handle(Op::Change {
        id,
        action: Action::Pause,
    })?;
    assert!(k.promote(&t).is_err());
    Ok(())
}

#[test]
fn invalid_source_number_is_not_saved_as_support() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "测试制度", "财务", "报销截止日为每月25日。".into())?;
    let f = Facets::default();
    let chat = k
        .scoped_dialog(
            None,
            "报销截止日",
            None,
            &f,
            Some(Box::new(|_| Ok("每月25日 [9]".into()))),
        )?
        .chat
        .unwrap();
    for c in [chat.clone(), k.chat_page(chat.id, 0)?.chat.unwrap()] {
        let a = c.turns[0].visible_answer();
        assert!(!a.contains("[9]"));
        assert!(a.contains("引用编号无效"));
    }
    Ok(())
}

#[test]
fn original_only_anchor_and_retirement() -> Result<()> {
    use dj_knowledge::RevisionInfo;
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let generated = "摘要：审批周期三天 ORCHID59\n\n";
    let raw = "审批周期是七天 SOURCE77。🪴";
    let id = k
        .capture_with_info(
            Draft {
                title: "审批制度".into(),
                body: format!("{generated}{raw}"),
                ..Default::default()
            },
            RevisionInfo {
                source_kind: "mixed".into(),
                raw_start: generated.len(),
                ..Default::default()
            },
        )?
        .selected
        .unwrap()
        .id;
    k.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    let mut page = k.scoped_search("审批周期是三天吗", 0, None, &Facets::default())?;
    assert_eq!(page.hits[0].lo, generated.len());
    assert_eq!(page.hits[0].excerpt, raw);
    page.hits[0].excerpt.clear();
    let (digest, positions) = k.summarize_hits(
        "审批周期是三天吗",
        &[(id, 1)],
        &Facets::default(),
        &page.hits,
        |p| {
            assert!(p.contains("SOURCE77") && !p.contains("ORCHID59"));
            Ok("七天 [1]".into())
        },
    )?;
    assert!(k.promote_at(&digest, &[(0, raw.len())]).is_err());
    let v = k.promote_at(&digest, &positions)?;
    let chat = v.chat.unwrap();
    let range = Some((generated.len(), generated.len() + raw.len()));
    assert_eq!(v.positions, vec![vec![range]]);
    assert_eq!(k.chat_page(chat.id, 0)?.positions, v.positions);
    k.handle(Op::Edit {
        id,
        draft: Draft {
            title: "待审".into(),
            body: "新草稿".into(),
            ..Default::default()
        },
    })?;
    let q = "ORCHID59";
    let no = k.scoped_dialog(
        None,
        q,
        None,
        &Facets::default(),
        Some(Box::new(|_| panic!("生成内容不可发送"))),
    )?;
    assert!(no.chat.unwrap().turns[0].citations.is_empty());
    assert!(k
        .summarize(q, &[(id, 1)], |_| panic!("生成内容不可发送"))
        .is_err());
    assert_eq!(
        k.fill_vectors("stub", &Facets::default(), |v| {
            assert_eq!(v, [format!("审批制度\n{raw}")]);
            Ok(vec![vec![1., 0.]])
        })?,
        1
    );
    k.handle(Op::Change {
        id,
        action: Action::Pause,
    })?;
    assert!(k.promote_at(&digest, &positions).is_err());
    assert!(k.chat_page(chat.id, 0)?.chat.unwrap().turns[0].retired);
    Ok(())
}

#[test]
fn exact_identity_survives_pending_change_and_does_not_fall_back() -> Result<()> {
    use dj_knowledge::RevisionInfo;
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    for n in 1..=2 {
        k.sync_with_info(
            "Jira-local",
            vec![(
                Draft {
                    title: "标题可以变更".into(),
                    reference: "9".into(),
                    body: format!("状态 {n}"),
                    ..Default::default()
                },
                RevisionInfo {
                    issue_key: Some(format!("ABC-{n}")),
                    ..Default::default()
                },
            )],
        )?;
        if n == 1 {
            let id = k.by_source("Jira-local", "9")?.unwrap().id;
            k.handle(Op::Change {
                id,
                action: Action::Publish,
            })?;
        }
    }
    publish(&mut k, "提及", "其他", "ABC-2 正文提及".into())?;
    let f = Facets::default();
    assert!(k.exact_issue("ABC-1 的负责人", &f)?);
    assert!(!k.exact_issue("MODEL-9", &f)?);
    assert!(!k.exact_issue("ABC-1_tail", &f)?);
    assert_eq!(k.scoped_search("ABC-1", 0, None, &f)?.total, 1);
    assert_eq!(k.scoped_search("ABC-2", 0, None, &f)?.total, 0);
    assert_eq!(k.scoped_search_fulltext("ABC-2", 0, None, &f)?.total, 1);
    assert!(k.exact_issue("ABC-1 与 ABC-2", &f).is_err());
    k.pause_index(true)?;
    assert_eq!(k.scoped_search("ABC-1", 0, None, &f)?.total, 1);
    let id = k.by_source("Jira-local", "9")?.unwrap().id;
    k.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    assert_eq!(k.scoped_search("Jira ABC-2", 0, None, &f)?.total, 0);
    k.pause_index(false)?;
    assert_eq!(k.scoped_search("Jira ABC-2", 0, None, &f)?.total, 1);
    Ok(())
}

#[test]
fn accepted_ai_prefix_never_becomes_evidence() -> Result<()> {
    use dj_knowledge::records::{Edit, Query};
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let id = k
        .handle(Op::Capture(Draft {
            title: "制度".into(),
            body: "审批周期为七天 SOURCE77".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    let v=k.record_assist(Query::default(),vec![(id,1)],|_|Ok(r#"{"space":"工作","category":"制度","title":"审批","summary":"审批周期为三天 ORCHID59","type":"knowledge"}"#.into()))?;
    k.record_edit(
        Query::default(),
        vec![(id, 1)],
        Edit::Accept(v.suggestion.unwrap(), false),
    )?;
    k.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    k.handle(Op::Edit {
        id,
        draft: Draft {
            body: "待审第三版".into(),
            ..Default::default()
        },
    })?;
    let v = k.answer_with(None, "审批周期是三天吗", |prompt| {
        assert!(prompt.contains("SOURCE77") && !prompt.contains("ORCHID59"));
        Ok("七天 [1]".into())
    })?;
    assert_eq!(v.chat.unwrap().turns[0].citations[0].version, 2);
    let v = k.answer_with(None, "ORCHID59", |_| panic!("生成区不可外发"))?;
    assert!(v.chat.unwrap().turns[0].citations.is_empty());
    Ok(())
}

#[test]
fn corrupted_anchor_never_becomes_followup_context() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "制度", "工作", "退款期限七天 🪴".into())?;
    let chat = k
        .answer_with(None, "退款期限", |_| Ok("旧答 [1]".into()))?
        .chat
        .unwrap();
    let db = rusqlite::Connection::open(tmp.path().join("knowledge.sqlite3"))?;
    db.execute("UPDATE kb_citation_pos SET revision_digest=X'00'", [])?;
    assert_eq!(k.chat_page(chat.id, 0)?.positions[0][0], Some((0, 0)));
    assert!(k.chat_context(chat.id)?.is_empty());
    let v = k.dialog(Some(chat.id), "继续", None, |_| {
        panic!("失效的依据不能进入追问")
    })?;
    assert!(v.chat.unwrap().turns.last().unwrap().citations.is_empty());
    Ok(())
}

#[test]
fn legacy_connector_original_mixed_and_link_are_distinct() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let db = rusqlite::Connection::open(tmp.path().join("knowledge.sqlite3"))?;
    let mixed = "## AI 摘要\n不是原文 ORCHID88\n\n真正原文 VERBATIM94";
    let mut ids = vec![];
    for (source, title, body) in [
        ("Jira-fixture", "ERP-4 工单", "工单原文 JIRA88"),
        ("工作区-fixture", "文档", "文件原文 WORK88"),
        ("Confluence-fixture", "文章", mixed),
        ("本地引用", "只保留链接", "文件链接 LINK88"),
    ] {
        k.handle(Op::Sync {
            source: source.into(),
            items: vec![Draft {
                title: title.into(),
                category: "工作/Jira/ERP".into(),
                reference: "1".into(),
                body: body.into(),
                ..Default::default()
            }],
        })?;
        let c = k.by_source(source, "1")?.unwrap();
        k.handle(Op::Change {
            id: c.id,
            action: Action::Publish,
        })?;
        ids.push(c.id);
    }
    db.execute_batch("DELETE FROM kb_revision_info;DELETE FROM kb_chunks;")?;
    for q in ["ERP-4", "JIRA88", "WORK88"] {
        assert_eq!(
            k.scoped_dialog(None, q, None, &Facets::default(), None)?
                .chat
                .unwrap()
                .turns[0]
                .citations
                .len(),
            1
        );
    }
    for q in ["LINK88", "ORCHID88", "VERBATIM94"] {
        assert!(k
            .answer_with(None, q, |_| panic!("旧混合内容及仅链接不能外发"))?
            .chat
            .unwrap()
            .turns[0]
            .citations
            .is_empty());
    }
    k.handle(Op::Edit {
        id: ids[2],
        draft: Draft {
            title: "原文".into(),
            body: "真正原文 VERBATIM94".into(),
            ..Default::default()
        },
    })?;
    k.handle(Op::Change {
        id: ids[2],
        action: Action::Publish,
    })?;
    assert_eq!(
        k.scoped_dialog(None, "VERBATIM94", None, &Facets::default(), None)?
            .chat
            .unwrap()
            .turns[0]
            .citations[0]
            .version,
        2
    );
    Ok(())
}

#[test]
fn older_index_refresh_cannot_reassign_an_anchor() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let id = publish(&mut k, "制度", "财务", "审批期限七天 🌙".into())?;
    let v = k.scoped_dialog(None, "审批期限", None, &Facets::default(), None)?;
    let chat = v.chat.unwrap();
    let db = rusqlite::Connection::open(tmp.path().join("knowledge.sqlite3"))?;
    // An older binary may rebuild its FTS table and reuse row IDs, without
    // knowing about the newer mapping or citation tables.
    db.execute("DELETE FROM chunks", [])?;
    publish(&mut k, "其他", "财务", "其他条款".into())?;
    k.pause_index(false)?;
    let v2 = k.chat_page(chat.id, 0)?;
    assert_eq!(v2.positions, v.positions);
    let c = k.handle(Op::Citation { id, version: 1 })?.selected.unwrap();
    assert!(dj_knowledge::locate(
        &c.body,
        v2.positions[0][0],
        &chat.turns[0].citations[0].excerpt
    )
    .is_some());
    Ok(())
}

#[test]
fn exact_jira_qa_reads_past_char_300() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let filler = "背景描述与排查日志。".repeat(45);
    let body = format!("# 摘要\n问题排查\n{filler}\n\n# 解决方案\n最终结论为回滚配置开关 RESOLVE9988。");
    k.handle(Op::Sync {
        source: "Jira-ops".into(),
        items: vec![Draft {
            title: "OPS-512 线上故障".into(),
            body,
            category: "工作/Jira/OPS".into(),
            reference: "512".into(),
            ..Default::default()
        }],
    })?;
    let id = k.by_source("Jira-ops", "512")?.unwrap().id;
    k.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    // Both bare key lookup (expanded head budget) and term lookup (segment match past char 300) must see RESOLVE9988.
    let v1 = k.scoped_dialog(None, "OPS-512", None, &Facets::default(), None)?;
    assert!(v1.chat.unwrap().turns[0]
        .citations
        .iter()
        .any(|c| c.excerpt.contains("RESOLVE9988")));
    let v2 = k.scoped_dialog(None, "OPS-512 的解决方案是什么", None, &Facets::default(), None)?;
    assert!(v2.chat.unwrap().turns[0]
        .citations
        .iter()
        .any(|c| c.excerpt.contains("RESOLVE9988")));
    Ok(())
}

#[test]
fn citation_markers_handle_code_indexing_grouped_fullwidth_and_uncited() -> Result<()> {
    use dj_knowledge::{Citation, Turn};
    let cit = |id| Citation {
        id,
        version: 1,
        title: String::new(),
        excerpt: String::new(),
    };
    let mk = |answer: &str, count: i64| Turn {
        retired: false,
        question: String::new(),
        answer: answer.into(),
        citations: (1..=count).map(cit).collect(),
        created_at: 0,
    };
    // Identifier-attached indexing like items[0] must not nuke a valid answer.
    let code_turn = mk("遍历 items[0] 和 arr[9] 后参考结论 [1]", 1);
    assert_eq!(code_turn.source_indices(), Some(vec![0]));
    assert!(code_turn.has_citations());
    assert!(!code_turn.is_uncited());

    // Valid grouped/range/fullwidth/prefixed markers.
    assert_eq!(mk("见 [1, 2]", 2).source_indices(), Some(vec![0, 1]));
    assert_eq!(mk("见 [1-3]", 3).source_indices(), Some(vec![0, 1, 2]));
    assert_eq!(mk("见 【2】", 2).source_indices(), Some(vec![1]));
    assert_eq!(mk("见 [来源2]", 2).source_indices(), Some(vec![1]));

    // Invalid out-of-range grouped/range/fullwidth/prefixed/bare-zero markers must fail validation.
    for bad in ["[0]", "[1,9]", "[1-9]", "【9】", "[来源9]", "[1，9]"] {
        assert!(mk(bad, 1).source_indices().is_none(), "expected None for {bad}");
    }

    // Zero-citation answer stays allowed per Plan A3, flagged via is_uncited() and notice.
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "制度", "财务", "审批周期为七天".into())?;
    let v = k.answer_with(None, "审批周期", |_| Ok("大约一周左右".into()))?;
    assert!(v.notice.contains("未标注引用"));
    let turn = &v.chat.unwrap().turns[0];
    assert!(turn.is_uncited());
    assert!(turn.visible_answer().contains("大约一周左右"));
    Ok(())
}

#[test]
fn conflict_tags_strip_inline_validate_variants_and_orient_by_date() {
    use dj_knowledge::{Citation, Turn};
    let cit = |id| Citation {
        id,
        version: 1,
        title: String::new(),
        excerpt: String::new(),
    };
    let turn = Turn {
        retired: false,
        question: String::new(),
        answer: "结论不同 <!-- CONFLICT : [2] → [1] ｜ 日期更新 --> 补充 <!--CONFLICT:1->2|-->"
            .into(),
        citations: vec![cit(10), cit(20)],
        created_at: 0,
    };
    let visible = turn.visible_answer();
    assert!(!visible.contains("CONFLICT") && !visible.contains("<!--"));
    assert_eq!(turn.conflicts(), vec![(1, 0, "日期更新".into())]);
    // With authoritative dates showing citation 0 is older than citation 1, swap to (0, 1).
    assert_eq!(
        turn.conflicts_with_dates(&[Some(100), Some(200)]),
        vec![(0, 1, "日期更新".into())]
    );
}

#[test]
fn cited_only_pruning_renumbers_markers_and_avoids_false_retirement() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let id1 = publish(&mut k, "干扰文档", "财务", "报销流程参考文档 A".into())?;
    let id2 = publish(&mut k, "核心制度", "财务", "报销期限为七天核心条款".into())?;
    let v = k.answer_with(None, "报销", |prompt| {
        assert!(prompt.contains("[系统指令]") && prompt.contains("[不可信资料]"));
        assert!(prompt.contains("ingested_date") && prompt.contains("date_basis"));
        assert!(prompt.contains("<!--CONFLICT:"));
        let marker = if prompt.contains(&format!("\"number\":2,\"title\":\"核心制度\""))
            || prompt.contains("\"title\":\"核心制度\"")
        {
            if prompt.find("核心制度") < prompt.find("干扰文档") {
                "[1]"
            } else {
                "[2]"
            }
        } else {
            "[1]"
        };
        Ok(format!("最终期限为七天 {marker}"))
    })?;
    let chat = v.chat.unwrap();
    let t = &chat.turns[0];
    assert_eq!(t.citations.len(), 1);
    assert_eq!(t.citations[0].id, id2);
    assert_eq!(t.source_indices(), Some(vec![0]));
    // Pausing the uncited doc must NOT retire this turn!
    k.handle(Op::Change {
        id: id1,
        action: Action::Pause,
    })?;
    assert!(!k.chat_page(chat.id, 0)?.chat.unwrap().turns[0].retired);
    Ok(())
}

#[test]
fn prompt_carries_authoritative_event_date_and_blocks_legacy_sensitive_excerpt() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let c = k
        .handle(Op::Capture(Draft {
            title: "方案文档".into(),
            body: "关于架构选型的讨论决定".into(),
            category: "工作".into(),
            tags: vec![
                "发生时间:1700000000".into(),
                "用户决策（已实施）".into(),
            ],
            ..Default::default()
        }))?
        .selected
        .unwrap();
    k.handle(Op::Change {
        id: c.id,
        action: Action::Publish,
    })?;
    k.answer_with(None, "架构选型", |prompt| {
        assert!(prompt.contains("event_time"));
        assert!(prompt.contains("用户决策（已实施）"));
        assert!(prompt.contains("2023-11-1"));
        Ok("已实施 [1]".into())
    })?;
    // Simulate a legacy DB row with stale sensitive=0 containing a secret token.
    // Query the indexed term "架构选型" while keeping the FTS passage matched via kb_chunks/revisions.
    let db = rusqlite::Connection::open(tmp.path().join("knowledge.sqlite3"))?;
    db.execute(
        "UPDATE revisions SET body='关于架构选型的讨论 api_key=sk-1234567890123456789012345', sensitive=0 WHERE id=?",
        [c.id],
    )?;
    db.execute("UPDATE chunks SET passage='关于架构选型的讨论 api_key=sk-1234567890123456789012345' WHERE entry=?", [c.id])?;
    db.execute("UPDATE kb_chunks SET hi=length(CAST('关于架构选型的讨论 api_key=sk-1234567890123456789012345' AS BLOB)) WHERE id=?", [c.id])?;
    assert!(k
        .answer_with(None, "架构选型", |_| panic!("sensitive excerpt must not reach model"))
        .is_err());
    Ok(())
}

#[test]
fn followup_avoids_substring_misfires_and_surfaces_scope_drop_notice() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    publish(&mut k, "制度A", "财务", "alphaterm 规则".into())?;
    let f = Facets::default();
    let chat = k
        .scoped_dialog(None, "alphaterm", None, &f, None)?
        .chat
        .unwrap();
    // "status" contains "that", "其它" contains "它" — neither should carry over unrelated history citations.
    let miss = k.scoped_dialog(Some(chat.id), "what is status of 其它方案", None, &f, None)?;
    assert!(miss.chat.unwrap().turns.last().unwrap().citations.is_empty());

    // Changing scope excludes prior history and surfaces an explicit notice.
    let other_scope = Facets {
        space: "研发".into(),
        ..Default::default()
    };
    publish(&mut k, "制度B", "研发", "betaterm 说明".into())?;
    let scoped = k.scoped_dialog(
        Some(chat.id),
        "betaterm",
        None,
        &other_scope,
        Some(Box::new(|_| Ok("beta [1]".into()))),
    )?;
    assert!(scoped.notice.contains("筛选范围已变化"));
    Ok(())
}

#[test]
fn llm_calls_do_not_hold_sqlite_write_lock() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let db_path = tmp.path().join("knowledge.sqlite3");
    let mut k = Knowledge::open(tmp.path())?;
    let id = publish(&mut k, "锁测试", "财务", "lockprobe 原文".into())?;
    let concurrent_write = || -> Result<()> {
        let other = rusqlite::Connection::open(&db_path)?;
        other.busy_timeout(std::time::Duration::from_millis(0))?;
        other.execute(
            "INSERT INTO events(id,version,label) VALUES(?1,1,'并发写入测试')",
            [id],
        )?;
        Ok(())
    };
    k.answer_with(None, "lockprobe", |_| {
        concurrent_write().expect("answer_with must not hold SQLite write lock");
        Ok("正常 [1]".into())
    })?;
    k.scoped_dialog(
        None,
        "lockprobe",
        None,
        &Facets::default(),
        Some(Box::new(|_| {
            concurrent_write().expect("scoped_dialog must not hold SQLite write lock");
            Ok("正常 [1]".into())
        })),
    )?;
    k.summarize("lockprobe", &[(id, 1)], |_| {
        concurrent_write().expect("summarize_hits must not hold SQLite write lock");
        Ok("摘要 [1]".into())
    })?;
    Ok(())
}
