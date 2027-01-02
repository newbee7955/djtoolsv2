use anyhow::Result;
use dj_knowledge::*;
#[test]
fn pausing_keeps_existing_access_filters_and_resumes_indexing() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let count = |k: &mut Knowledge| {
        k.handle(Op::List {
            filter: Filter::Search,
            query: "原生验收".into(),
            offset: 0,
        })
        .map(|v| v.total)
    };
    kb.pause_index(true)?;
    let id = kb
        .handle(Op::Capture(Draft {
            title: "验收记录".into(),
            body: "原生验收确认".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    assert_eq!(count(&mut kb)?, 0);
    kb.pause_index(false)?;
    assert_eq!(count(&mut kb)?, 1);
    kb.pause_index(true)?;
    kb.handle(Op::Change {
        id,
        action: Action::Private(true),
    })?;
    kb.pause_index(false)?;
    assert_eq!(count(&mut kb)?, 0);
    Ok(())
}
#[test]
fn renamed_chats_survive_reopen_and_only_public_history_enters_prompts() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let id = kb
        .handle(Op::Capture(Draft {
            title: "发布规范".into(),
            body: "原生验收确认".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    let chat = kb
        .handle(Op::Ask {
            question: "原生验收".into(),
            conversation: None,
        })?
        .chat
        .unwrap()
        .id;
    kb.rename_chat(chat, "  验收跟进  ")?;
    drop(kb);
    let mut kb = Knowledge::open(tmp.path())?;
    assert_eq!(kb.handle(Op::Chats)?.conversations[0].title, "验收跟进");
    assert!(kb.rename_chat(chat, " ").is_err());
    assert!(kb.chat_context(chat)?.contains("原生验收"));
    kb.handle(Op::Change {
        id,
        action: Action::Pause,
    })?;
    assert!(kb.chat_context(chat)?.is_empty());
    let turns = kb.chat_page(chat, 0)?.chat.unwrap().turns;
    assert!(turns[0].retired);
    assert_eq!(turns[0].citations[0].id, id);
    kb.handle(Op::Change {
        id,
        action: Action::Private(true),
    })?;
    assert!(kb.chat_page(chat, 0)?.chat.unwrap().turns.is_empty());
    Ok(())
}

#[test]
fn follow_up_answers_retire_with_prior_dependencies() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let mut ids = Vec::new();
    for label in ["violetfruit", "azurefish"] {
        let c = kb
            .handle(Op::Capture(Draft {
                title: label.into(),
                body: format!("{label} memo"),
                ..Default::default()
            }))?
            .selected
            .unwrap();
        kb.handle(Op::Change {
            id: c.id,
            action: Action::Publish,
        })?;
        ids.push(c.id);
    }
    let chat = kb
        .dialog(None, "violetfruit", None, |_| Ok("earlier".into()))?
        .chat
        .unwrap()
        .id;
    kb.dialog(Some(chat), "azurefish", None, |p| {
        assert!(p.contains("earlier"));
        Ok("later".into())
    })?;
    assert_eq!(
        kb.handle(Op::Chat { id: chat })?.chat.unwrap().turns.len(),
        2
    );
    kb.handle(Op::Change {
        id: ids[0],
        action: Action::Pause,
    })?;
    assert!(kb
        .handle(Op::Chat { id: chat })?
        .chat
        .unwrap()
        .turns
        .is_empty());
    Ok(())
}

#[test]
fn filtered_search_dialog_and_summary_only_see_revalidated_matches() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    for i in 0..8 {
        let c = kb
            .handle(Op::Capture(Draft {
                title: format!("巡检报告 {i}"),
                body: format!("巡检 memo {i}"),
                tags: vec![format!("筛选{i}")],
                ..Default::default()
            }))?
            .selected
            .unwrap();
        kb.handle(Op::Change {
            id: c.id,
            action: Action::Publish,
        })?;
    }
    let mut f = dj_knowledge_model::records::Facets::default();
    f.tags.push("筛选7".into());
    let hits = kb.scoped_search("巡检", 0, None, &f)?;
    assert_eq!(hits.total, 1);
    let c = &hits.cards[0];
    assert_eq!(c.title, "巡检报告 7");
    let chat = kb
        .scoped_dialog(None, "巡检", None, &f, None)?
        .chat
        .unwrap();
    assert_eq!(chat.turns[0].citations.len(), 1);
    let later = kb
        .scoped_dialog(Some(chat.id), "巡检", None, &f, None)?
        .chat
        .unwrap();
    assert_eq!(later.turns.len(), 2);
    assert_eq!(kb.chat_page(chat.id, 1)?.chat.unwrap().turns.len(), 1);
    let result = kb.summarize("巡检", &[(c.id, c.version)], |p| {
        assert!(p.contains("巡检报告 7"));
        Ok("本地测试摘要".into())
    })?;
    assert_eq!(
        kb.promote(&result)?.chat.unwrap().turns[0].citations.len(),
        1
    );
    kb.handle(Op::Change {
        id: c.id,
        action: Action::Pause,
    })?;
    assert!(kb.promote(&result).is_err());
    assert!(kb
        .summarize("巡检", &[(c.id, c.version)], |_| panic!(
            "过期引用不可转出"
        ))
        .is_err());
    Ok(())
}

#[test]
fn private_answers_never_enter_chat_history_or_public_search() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let id = kb
        .handle(Op::Capture(Draft {
            title: "私密".into(),
            body: "cardinalfruit 日期是周二".into(),
            private: true,
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    let view = kb.private_answer(
        "cardinalfruit",
        &Default::default(),
        Some(Box::new(|prompt| {
            assert!(prompt.contains("周二"));
            Ok("周二".into())
        })),
    )?;
    assert_eq!(view.chat.unwrap().turns[0].citations[0].id, id);
    assert!(kb.handle(Op::Chats)?.conversations.is_empty());
    assert_eq!(
        kb.handle(Op::List {
            filter: Filter::Search,
            query: "cardinalfruit".into(),
            offset: 0
        })?
        .total,
        0
    );
    kb.handle(Op::Change {
        id,
        action: Action::Trash,
    })?;
    assert!(kb
        .private_answer("cardinalfruit", &Default::default(), None)?
        .chat
        .unwrap()
        .turns[0]
        .citations
        .is_empty());
    Ok(())
}

#[test]
fn assisted_followup_checks_prefix_and_retires_with_original_evidence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let id = kb
        .handle(Op::Capture(Draft {
            title: "projectolive".into(),
            body: "projectolive starts on Monday".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    let mut conversation = None;
    for _ in 0..4 {
        conversation = Some(
            kb.handle(Op::Ask {
                conversation,
                question: "projectolive".into(),
            })?
            .chat
            .unwrap()
            .id,
        );
    }
    let chat = conversation.unwrap();
    for i in 0..2 {
        let mut calls = 0;
        let view = kb.assisted_followup(chat, "它什么时候开始", "test", |prompt| {
            calls += 1;
            if calls == 1 {
                assert_eq!(prompt.contains("earlier-memo"), i > 0);
                Ok(r#"{"query":"projectolive","summary":"earlier-memo"}"#.into())
            } else {
                assert!(prompt.contains("Monday"));
                Ok("周一".into())
            }
        })?;
        assert_eq!(calls, 2);
        assert!(view.notice.contains("projectolive"));
        assert_eq!(
            view.chat.unwrap().turns.last().unwrap().question,
            "它什么时候开始"
        );
    }
    kb.handle(Op::Change {
        id,
        action: Action::Pause,
    })?;
    assert!(kb
        .assisted_followup(chat, "它什么时候开始", "test", |_| panic!())
        .is_err());
    Ok(())
}

#[test]
fn assisted_followup_strips_fences_respects_scope_and_keeps_lock_free() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("knowledge.sqlite3");
    let mut kb = Knowledge::open(dir.path())?;
    let id = kb
        .handle(Op::Capture(Draft {
            title: "projectmint".into(),
            category: "研发".into(),
            body: "projectmint 发布日期是周五".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    let other_id = kb
        .handle(Op::Capture(Draft {
            title: "projectmint 财务版".into(),
            category: "财务".into(),
            body: "projectmint 财务日期是周六".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Change {
        id: other_id,
        action: Action::Publish,
    })?;
    let scope = dj_knowledge_model::records::Facets {
        space: "研发".into(),
        ..Default::default()
    };
    let chat = kb
        .scoped_dialog(None, "projectmint", None, &scope, None)?
        .chat
        .unwrap()
        .id;
    let mut calls = 0;
    let view = kb.assisted_followup_scoped(chat, "它哪天发布", "fence-test", None, &scope, |prompt| {
        let other = rusqlite::Connection::open(&db_path)?;
        other.busy_timeout(std::time::Duration::from_millis(0))?;
        other.execute("INSERT INTO events(id,version,label) VALUES(?1,1,'并发')", [id])?;
        calls += 1;
        if calls == 1 {
            Ok("```json\n{\"query\":\"projectmint\",\"summary\":\"\"}\n```".into())
        } else {
            assert!(prompt.contains("周五") && !prompt.contains("周六"));
            Ok("周五 [1]".into())
        }
    })?;
    assert_eq!(calls, 2);
    assert!(view.notice.contains("projectmint"));
    Ok(())
}

#[test]
fn private_answer_validates_citations_checks_raw_start_and_ranks_titles() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db_path = dir.path().join("knowledge.sqlite3");
    let mut kb = Knowledge::open(dir.path())?;
    let mixed = "AI生成摘要 PRIVATEAI99\n\n";
    let raw = "真实私密正文 PRIVATERAW77";
    let _mixed_id = kb
        .capture_with_info(
            Draft {
                title: "混合私密".into(),
                body: format!("{mixed}{raw}"),
                private: true,
                ..Default::default()
            },
            RevisionInfo {
                source_kind: "mixed".into(),
                raw_start: mixed.len(),
                ..Default::default()
            },
        )?
        .selected
        .unwrap()
        .id;
    let low_id = kb
        .handle(Op::Capture(Draft {
            title: "杂项记录".into(),
            body: "这里偶尔提到 rankkey".into(),
            private: true,
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    let high_id = kb
        .handle(Op::Capture(Draft {
            title: "rankkey 核心".into(),
            body: "核心正文包含 rankkey".into(),
            private: true,
            ..Default::default()
        }))?
        .selected
        .unwrap()
        .id;
    // AI prefix must never be returned as private evidence.
    let no_ai = kb.private_answer("PRIVATEAI99", &Default::default(), None)?;
    assert!(no_ai.chat.unwrap().turns[0].citations.is_empty());

    // Invalid [9] must be replaced by validate_numbers; model runs without write lock.
    let bad = kb.private_answer(
        "rankkey",
        &Default::default(),
        Some(Box::new(|prompt| {
            let other = rusqlite::Connection::open(&db_path)?;
            other.busy_timeout(std::time::Duration::from_millis(0))?;
            other.execute("INSERT INTO events(id,version,label) VALUES(?1,1,'并发')", [high_id])?;
            assert!(prompt.contains("[系统指令]") && prompt.contains("<!--CONFLICT:"));
            Ok("瞎编 [9]".into())
        })),
    )?;
    let t = &bad.chat.unwrap().turns[0];
    assert!(t.visible_answer().contains("引用编号无效"));
    assert_eq!(t.citations[0].id, high_id);
    assert_eq!(t.citations[1].id, low_id);
    Ok(())
}

#[test]
fn pause_index_excludes_paused_archived_trashed_and_sensitive_entries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let make = |k: &mut Knowledge, title: &str, body: &str| -> Result<i64> {
        let id = k
            .handle(Op::Capture(Draft {
                title: title.into(),
                body: body.into(),
                ..Default::default()
            }))?
            .selected
            .unwrap()
            .id;
        k.handle(Op::Change {
            id,
            action: Action::Publish,
        })?;
        Ok(id)
    };
    let paused_id = make(&mut kb, "暂停", "idxcheck paused")?;
    let archived_id = make(&mut kb, "归档", "idxcheck archived")?;
    let trashed_id = make(&mut kb, "删除", "idxcheck trashed")?;
    let active_id = make(&mut kb, "正常", "idxcheck active")?;
    kb.handle(Op::Change { id: paused_id, action: Action::Pause })?;
    kb.handle(Op::Change { id: archived_id, action: Action::Archive })?;
    kb.handle(Op::Change { id: trashed_id, action: Action::Trash })?;
    // Simulate a legacy DB row with stale sensitive=0 and secret in title.
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    let secret_id = make(&mut kb, "正常标题", "idxcheck secret")?;
    db.execute(
        "UPDATE revisions SET title='password=supersecretvalue123', sensitive=0 WHERE id=?",
        [secret_id],
    )?;
    assert_eq!(kb.pause_index(false)?, 1);
    let hits = kb.scoped_search("idxcheck", 0, None, &Default::default())?;
    assert_eq!(hits.total, 1);
    assert_eq!(hits.cards[0].id, active_id);
    Ok(())
}
