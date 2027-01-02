use anyhow::Result;
use dj_knowledge::*;

fn draft(title: &str, body: &str) -> Draft {
    Draft {
        title: title.into(),
        body: body.into(),
        ..Default::default()
    }
}
fn list(kb: &mut Knowledge, filter: Filter, query: &str) -> View {
    kb.handle(Op::List {
        filter,
        query: query.into(),
        offset: 0,
    })
    .unwrap()
}
fn change(kb: &mut Knowledge, id: i64, action: Action) -> Card {
    kb.handle(Op::Change { id, action })
        .unwrap()
        .selected
        .unwrap()
}
fn publish(kb: &mut Knowledge, title: &str, body: &str) -> Card {
    let item = kb
        .handle(Op::Capture(draft(title, body)))
        .unwrap()
        .selected
        .unwrap();
    change(kb, item.id, Action::Publish)
}
fn ask(kb: &mut Knowledge, conversation: Option<i64>, question: &str) -> Chat {
    kb.handle(Op::Ask {
        conversation,
        question: question.to_owned(),
    })
    .unwrap()
    .chat
    .unwrap()
}

#[test]
fn only_approved_revision_is_retrievable_and_old_citations_expire() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let first = kb
        .handle(Op::Capture(draft("版本", "存货规则 第一版")))?
        .selected
        .unwrap();
    let id = first.id;
    assert!(first.review);
    assert_eq!(list(&mut kb, Filter::Review, "").total, 1);
    assert_eq!(list(&mut kb, Filter::Search, "存货").total, 0);
    assert!(!change(&mut kb, id, Action::Withdraw).review);
    assert!(kb
        .handle(Op::Change {
            id,
            action: Action::Publish
        })
        .is_err());
    change(&mut kb, id, Action::Submit);
    change(&mut kb, id, Action::Publish);
    let mut edit = draft("待审新标题", "数量规则 第二版");
    edit.category = "业务".into();
    edit.tags = vec!["仓库".into(), "仓库".into()];
    let second = kb
        .handle(Op::Edit {
            id,
            draft: edit.clone(),
        })?
        .selected
        .unwrap();
    assert_eq!(second.tags, ["仓库"]);
    assert!(second.review);
    assert_eq!(second.published, Some(1));
    let hits = list(&mut kb, Filter::Search, "存货");
    assert_eq!(hits.cards[0].version, 1);
    assert!(!serde_json::to_string(&hits)?.contains("待审"));
    assert_eq!(list(&mut kb, Filter::Search, "数量规则").total, 0);
    assert!(kb.handle(Op::Citation { id, version: 2 }).is_err());
    let rejected = kb.handle(Op::Change {
        id,
        action: Action::Reject,
    })?;
    assert_eq!(rejected.selected.unwrap().version, 1);
    assert!(!rejected.historical);
    assert!(!kb.handle(Op::Open { id })?.historical);
    assert!(kb.handle(Op::Version { id, version: 2 })?.historical);
    let res = kb.handle(Op::Edit { id, draft: edit })?;
    assert_eq!(res.selected.unwrap().version, 3);
    assert_eq!(res.versions.len(), 3);
    assert!(res.timeline.len() >= 6);
    change(&mut kb, id, Action::Publish);
    assert!(kb.handle(Op::Citation { id, version: 1 }).is_err());
    assert!(kb.export_markdown(id, 1).is_err());
    assert!(kb.export_markdown(id, 3)?.contains("第二版"));
    assert_eq!(
        kb.handle(Op::Version { id, version: 1 })?
            .selected
            .unwrap()
            .body,
        first.body
    );
    assert_eq!(list(&mut kb, Filter::Search, "仓库").total, 1);
    Ok(())
}

#[test]
fn structured_credentials_must_not_be_publishable() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    for sample in [
        r#"{"api_key": "test-only"}"#,
        "api_key: test-only",
        "  'password' : test-only",
        r#"{"nested":{"accessToken":"fixture"}}"#,
        "client_secret = 'fixture'",
    ] {
        let c = kb
            .handle(Op::Capture(draft("测试配置", sample)))?
            .selected
            .unwrap();
        assert!(c.private, "{sample}");
        assert!(kb
            .handle(Op::Change {
                id: c.id,
                action: Action::Private(false)
            })
            .is_err());
        assert!(kb
            .handle(Op::Change {
                id: c.id,
                action: Action::Publish
            })
            .is_err());
    }
    Ok(())
}

#[test]
fn explicit_source_sync_is_atomic_idempotent_and_does_not_restore_trash() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let item = |reference: &str, body: &str| Draft {
        reference: reference.into(),
        ..draft("同步", body)
    };
    let sync = |items| Op::Sync {
        source: "项目文档".into(),
        items,
    };
    let items = vec![item("kb/a.md", "一致性"), item("kb/b.md", "幂等性")];
    assert_eq!(kb.handle(sync(items.clone()))?.sync.unwrap().added, 2);
    assert_eq!(kb.handle(sync(items.clone()))?.sync.unwrap().unchanged, 2);
    assert_eq!(list(&mut kb, Filter::Review, "").total, 2);
    assert!(kb
        .handle(sync(vec![
            item("new.md", "全新"),
            item("../escape", "escape")
        ]))
        .is_err());
    assert_eq!(list(&mut kb, Filter::Review, "").total, 2);
    let id = list(&mut kb, Filter::Review, "")
        .cards
        .iter()
        .find(|c| c.reference == "kb/a.md")
        .unwrap()
        .id;
    change(&mut kb, id, Action::Publish);
    let changed = vec![item(r"kb\A.md", "新知识")];
    assert_eq!(kb.handle(sync(changed))?.sync.unwrap().updated, 1);
    assert_eq!(list(&mut kb, Filter::Search, "一致性").total, 1);
    assert_eq!(list(&mut kb, Filter::Search, "新知识").total, 0);
    change(&mut kb, id, Action::Trash);
    assert_eq!(kb.handle(sync(items))?.sync.unwrap().skipped, 1);
    assert_eq!(list(&mut kb, Filter::Trash, "").total, 1);
    let restored = change(&mut kb, id, Action::Restore);
    assert!(!restored.trashed);
    assert!(restored.paused);
    let d = draft("手工", "重复内容");
    kb.handle(Op::Capture(d.clone()))?;
    kb.handle(Op::Capture(d))?;
    assert_eq!(list(&mut kb, Filter::All, "").total, 3);
    Ok(())
}

#[test]
fn bilingual_hybrid_rank_and_excerpt_cover_document_tail() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    publish(&mut kb, "其它", "SQLite 相关笔记");
    let best = publish(
        &mut kb,
        "SQLite 事务",
        &format!("{}事务冲突后等待 300 毫秒重试", "注意事项。".repeat(1000)),
    );
    let hits = list(&mut kb, Filter::Search, "sqlite 事务冲突");
    assert_eq!(hits.cards[0].id, best.id);
    assert!(hits.cards[0].summary.contains("300 毫秒"));
    assert!(hits.cards[0].body.is_empty());
    assert_eq!(list(&mut kb, Filter::Search, "\" or '*'").total, 0);
    let chat = ask(&mut kb, None, "事务冲突后如何重试？");
    let t = &chat.turns[0];
    assert!(t.answer.contains("300 毫秒"));
    let c = &t.citations[0];
    let citation = kb.handle(Op::Citation {
        id: c.id,
        version: c.version,
    })?;
    assert!(citation.selected.unwrap().body.contains(&c.excerpt));
    assert!(citation.timeline.is_empty() && citation.versions.is_empty());
    Ok(())
}

#[test]
fn revoked_sources_leave_no_chat_summary_history_or_model_context() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let doc = publish(&mut kb, "订单时限", "订单必须一天内审核 REVOKE_SENTINEL");
    let mut chat = ask(&mut kb, None, "订单审核时限");
    for q in ["然后呢", "一天吗", "请继续", "订单审核"] {
        chat = ask(&mut kb, Some(chat.id), q);
    }
    assert_eq!(chat.turns.len(), 3);
    assert!(chat.summary.contains("订单"));
    drop(kb);
    let mut kb = Knowledge::open(dir.path())?;
    assert!(
        serde_json::to_string(&kb.handle(Op::Chat { id: chat.id })?)?.contains("REVOKE_SENTINEL")
    );
    change(&mut kb, doc.id, Action::Pause);
    assert!(kb
        .handle(Op::Citation {
            id: doc.id,
            version: 1
        })
        .is_err());
    let safe = kb.handle(Op::Chat { id: chat.id })?;
    assert!(!serde_json::to_string(&safe)?.contains("REVOKE_SENTINEL"));
    change(&mut kb, doc.id, Action::Resume);
    assert!(
        !serde_json::to_string(&kb.handle(Op::Chat { id: chat.id })?)?.contains("REVOKE_SENTINEL")
    );
    change(&mut kb, doc.id, Action::Private(true));
    assert!(kb.export_markdown(doc.id, 1).is_err());
    assert_eq!(list(&mut kb, Filter::Search, "订单").total, 0);
    kb.answer_with(Some(chat.id), "订单审核", |_| {
        panic!("no public evidence")
    })?;
    publish(&mut kb, "新订单", "订单复核 PUBLIC_OK");
    let view = kb.answer_with(Some(chat.id), "订单审核", |prompt| {
        assert!(!prompt.contains("REVOKE_SENTINEL"));
        assert!(prompt.contains("PUBLIC_OK"));
        Ok("回答 [1]".into())
    })?;
    assert_eq!(view.chat.unwrap().turns.last().unwrap().answer, "回答 [1]");
    kb.handle(Op::DeleteChat { id: chat.id })?;
    assert!(kb.handle(Op::Chat { id: chat.id }).is_err());
    Ok(())
}
#[test]
fn archive_trash_and_private_cannot_leak_or_revive_published_material() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let card = publish(&mut kb, "计划", "进度安排");
    let id = card.id;
    change(&mut kb, id, Action::Favorite(true));
    assert_eq!(list(&mut kb, Filter::Favorite, "").total, 1);
    change(&mut kb, id, Action::Archive);
    assert_eq!(list(&mut kb, Filter::Archived, "").total, 1);
    assert_eq!(list(&mut kb, Filter::All, "").total, 0);
    assert_eq!(list(&mut kb, Filter::Search, "进度").total, 0);
    assert!(kb
        .handle(Op::Change {
            id,
            action: Action::Resume
        })
        .is_err());
    change(&mut kb, id, Action::Restore);
    change(&mut kb, id, Action::Resume);
    assert_eq!(list(&mut kb, Filter::Search, "进度").total, 1);
    change(&mut kb, id, Action::Private(true));
    kb.handle(Op::Edit {
        id,
        draft: draft("修改", "进度数据"),
    })?;
    assert_eq!(list(&mut kb, Filter::Private, "").total, 1);
    assert_eq!(list(&mut kb, Filter::Search, "进度").total, 0);
    assert!(kb
        .handle(Op::Change {
            id,
            action: Action::Publish
        })
        .is_err());
    Ok(())
}

#[test]
fn bounds_cross_profile_and_secret_detection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let card = publish(&mut kb, "计划", "进度安排");
    let mut other = Knowledge::open(&dir.path().join("other"))?;
    publish(&mut other, "计划", "这来自不同的库");
    assert!(other
        .handle(Op::Citation {
            id: card.id,
            version: card.version
        })
        .is_err());
    let secret = kb
        .handle(Op::Capture(draft("账号", "password = abcdefghijk012345")))?
        .selected
        .unwrap();
    assert!(secret.private);
    assert!(kb
        .handle(Op::Change {
            id: secret.id,
            action: Action::Private(false)
        })
        .is_err());
    let big = draft("大文档", &"\"".repeat(MAX_BODY_BYTES));
    let v = kb.handle(Op::Capture(big))?;
    assert!(serde_json::to_vec(&v)?.len() < 10 * 1024 * 1024);
    assert!(kb
        .handle(Op::Capture(draft("过大", &"x".repeat(MAX_BODY_BYTES + 1))))
        .is_err());
    assert!(kb
        .handle(Op::Ask {
            conversation: None,
            question: String::new()
        })
        .is_err());
    Ok(())
}
#[test]
fn failed_model_calls_and_missing_context_leave_no_partial_writes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    publish(&mut kb, "备份", "增量备份策略");
    assert!(kb
        .answer_with(None, "备份", |_| anyhow::bail!("模拟断线"))
        .is_err());
    assert!(list(&mut kb, Filter::All, "").conversations.is_empty());
    assert!(kb
        .answer_with(Some(55), "备份", |_| panic!("missing chat"))
        .is_err());
    let stale = ask(&mut kb, None, "无关问题");
    assert!(stale.turns[0].citations.is_empty());
    Ok(())
}
#[test]
fn source_changes_preserve_manual_edits_and_do_not_change_omitted_records() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let sync = |body: &str| Op::Sync {
        source: "研发".into(),
        items: vec![Draft {
            reference: "docs/runbook.md".into(),
            ..draft("文档", body)
        }],
    };
    kb.handle(sync("初稿"))?;
    let id = list(&mut kb, Filter::Review, "").cards[0].id;
    kb.handle(Op::Edit {
        id,
        draft: draft("本人修订", "保留此处人工编辑"),
    })?;
    assert_eq!(kb.handle(sync("来源改动"))?.sync.unwrap().skipped, 1);
    assert_eq!(
        kb.handle(Op::Open { id })?.selected.unwrap().body,
        "保留此处人工编辑"
    );
    Ok(())
}
#[test]
fn source_metadata_changes_and_privacy_are_not_skipped() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let sync = |title: &str, private: bool| Op::Sync {
        source: "项目".into(),
        items: vec![Draft {
            private,
            reference: "x.md".into(),
            ..draft(title, "外部来源正文")
        }],
    };
    kb.handle(sync("原标题", false))?;
    let id = list(&mut kb, Filter::All, "").cards[0].id;
    change(&mut kb, id, Action::Publish);
    assert_eq!(kb.handle(sync("改名", false))?.sync.unwrap().updated, 1);
    assert_eq!(
        list(&mut kb, Filter::Search, "来源").cards[0].title,
        "原标题"
    );
    assert_eq!(kb.handle(sync("改名", true))?.sync.unwrap().updated, 1);
    assert!(list(&mut kb, Filter::Search, "来源").cards.is_empty());
    assert!(change(&mut kb, id, Action::Private(false)).paused);
    Ok(())
}

#[test]
fn user_question_and_short_excerpt_are_the_only_model_data() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let body = format!("退款三天内审核。{}HIDDEN_TAIL", "甲".repeat(2000));
    let doc = publish(&mut kb, "退款制度", &body);
    let previous = ask(&mut kb, None, "退款时限 PERSONAL_HISTORY");
    kb.handle(Op::Edit {
        id: doc.id,
        draft: draft("PENDING_NOTE", "退款改动不可见"),
    })?;
    kb.answer_with(Some(previous.id), "退款三天", |p| {
        assert!(p.contains("退款三天内审核"));
        for forbidden in [
            "HIDDEN_TAIL",
            "PERSONAL_HISTORY",
            "PENDING_NOTE",
            "退款改动不可见",
        ] {
            assert!(!p.contains(forbidden));
        }
        Ok("审核需要三天".into())
    })?;
    assert!(kb
        .answer_with(None, "退款 password=abcde12345", |_| panic!(
            "sensitive outbound question"
        ))
        .is_err());
    Ok(())
}
#[test]
fn chat_sidebar_survives_reopen_without_loading_unpublished_content() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    publish(&mut kb, "验收", "周五验收");
    kb.handle(Op::Capture(draft("尚未发布", "不要放入对话列表")))?;
    let chat = ask(&mut kb, None, "验收");
    drop(kb);
    let mut kb = Knowledge::open(dir.path())?;
    let sidebar = kb.handle(Op::Chats)?;
    assert_eq!(sidebar.conversations[0].id, chat.id);
    assert!(sidebar.cards.is_empty() && sidebar.selected.is_none() && sidebar.chat.is_none());
    assert!(!serde_json::to_string(&sidebar)?.contains("尚未发布"));
    kb.handle(Op::DeleteChat { id: chat.id })?;
    assert!(kb.handle(Op::Chats)?.conversations.is_empty());
    Ok(())
}
#[test]
fn stale_turn_is_hidden_permanently_without_deleting_user_history() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let doc = publish(&mut kb, "发布安排", "发布在星期三");
    let chat = ask(&mut kb, None, "发布");
    change(&mut kb, doc.id, Action::Pause);
    change(&mut kb, doc.id, Action::Resume);
    assert!(kb
        .handle(Op::Chat { id: chat.id })?
        .chat
        .unwrap()
        .turns
        .is_empty());
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    let count = || {
        db.query_row(
            "SELECT count(*) FROM turns WHERE chat=?",
            [chat.id],
            |row| row.get::<_, i64>(0),
        )
    };
    assert_eq!(count()?, 1);
    kb.handle(Op::DeleteChat { id: chat.id })?;
    assert_eq!(count()?, 0);
    Ok(())
}

#[test]
fn local_source_only_replaces_verified_original_before_manual_notes() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let draft = |text: &str| Draft {
        title: "日报".into(),
        body: text.into(),
        reference: "a".into(),
        ..Default::default()
    };
    let sync = |text: &str| Op::Sync {
        source: "本地文件".into(),
        items: vec![draft(text)],
    };
    kb.handle(sync("周一"))?;
    let id = kb.by_source("本地文件", "a")?.unwrap().id;
    kb.handle(Op::Edit {
        id,
        draft: draft("周一\n\n## 人工补充\n保留"),
    })?;
    for input in ["周二", "周三"] {
        assert_eq!(kb.handle(sync(input))?.sync.unwrap().updated, 1);
        assert_eq!(
            kb.by_source("本地文件", "a")?.unwrap().body,
            format!("{input}\n\n## 人工补充\n保留")
        );
    }
    kb.handle(Op::Edit {
        id,
        draft: draft("手工替换\n\n## 人工补充\n保留"),
    })?;
    assert_eq!(kb.handle(sync("周四"))?.sync.unwrap().skipped, 1);
    Ok(())
}

#[test]
fn fts_indexes_only_raw_start_and_purges_superseded_versions() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let prefix = "## AI 摘要\n生成独有词 PREFIX_ONLY_77\n\n";
    let raw = "正文独有词 VERIFIED_RAW_88";
    let id = kb
        .capture_with_info(
            draft("混合资料", &format!("{prefix}{raw}")),
            RevisionInfo {
                source_kind: "mixed".into(),
                raw_start: prefix.len(),
                ..Default::default()
            },
        )?
        .selected
        .unwrap()
        .id;
    change(&mut kb, id, Action::Publish);
    assert_eq!(list(&mut kb, Filter::Search, "PREFIX_ONLY_77").total, 0);
    assert_eq!(list(&mut kb, Filter::Search, "VERIFIED_RAW_88").total, 1);

    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    let prefix_rows: i64 = db.query_row(
        "SELECT count(*) FROM chunks WHERE chunks MATCH 'prefix_only_77'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(prefix_rows, 0);

    let orig = publish(&mut kb, "原版", "旧版正文 OLD_VER_11");
    kb.handle(Op::Edit {
        id: orig.id,
        draft: draft("新版本", "第二版正文 UPDATED_99"),
    })?;
    change(&mut kb, orig.id, Action::Publish);
    let old_chunks: i64 = db.query_row(
        "SELECT count(*) FROM chunks WHERE entry=? AND version=1",
        [orig.id],
        |r| r.get(0),
    )?;
    assert_eq!(old_chunks, 0);
    assert_eq!(list(&mut kb, Filter::Search, "OLD_VER_11").total, 0);
    assert_eq!(list(&mut kb, Filter::Search, "UPDATED_99").total, 1);
    Ok(())
}

#[test]
fn non_search_list_supports_multi_word_body_filtering() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let target = kb
        .handle(Op::Capture(draft("手册", "包含财务与报销流程的草稿正文")))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Capture(draft("无关", "只有财务没有其他")))?;
    let res = list(&mut kb, Filter::All, "财务 报销");
    assert_eq!(res.total, 1);
    assert_eq!(res.cards[0].id, target);
    Ok(())
}

#[test]
fn issue_lookup_phrases_multi_key_and_ambiguous_acronyms() -> Result<()> {
    use dj_knowledge_model::records::Facets;
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    for (ref_id, key, body) in [
        ("1", "ERP-12", "方案：升级连接池，原因：超时"),
        ("2", "ERP-13", "结论：回滚版本，影响：登录页"),
    ] {
        kb.sync_with_info(
            "Jira-site",
            vec![(
                Draft {
                    title: format!("{key} 工单"),
                    reference: ref_id.into(),
                    category: "工作/Jira/ERP".into(),
                    body: body.into(),
                    ..Default::default()
                },
                RevisionInfo {
                    issue_key: Some(key.into()),
                    ..Default::default()
                },
            )],
        )?;
        let id = kb.by_source("Jira-site", ref_id)?.unwrap().id;
        change(&mut kb, id, Action::Publish);
    }
    publish(&mut kb, "网络排错", "HTTP-404 报错原因排查");
    let all = Facets::default();
    for q in [
        "ERP-12 方案",
        "ERP-12 原因",
        "ERP-12 结论",
        "ERP-12 报错",
        "ERP-12 影响",
    ] {
        assert!(kb.exact_issue(q, &all)?, "{q}");
    }
    let cmp = kb.scoped_search("ERP-12 和 ERP-13 对比", 0, None, &all)?;
    assert!(cmp.exact);
    assert_eq!(cmp.total, 2);

    assert!(!kb.exact_issue("HTTP-404 报错原因", &all)?);
    assert!(!kb.exact_issue("SHA-256 方案", &all)?);
    assert_eq!(kb.scoped_search("HTTP-404 报错原因", 0, None, &all)?.total, 1);
    Ok(())
}
