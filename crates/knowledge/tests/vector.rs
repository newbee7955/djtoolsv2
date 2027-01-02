use anyhow::Result;
use dj_knowledge::*;

fn draft(title: &str, body: &str) -> Draft {
    Draft {
        title: title.into(),
        body: body.into(),
        ..Default::default()
    }
}

fn publish(kb: &mut Knowledge, body: &str) -> Result<i64> {
    let id = kb
        .handle(Op::Capture(draft("手册", body)))?
        .selected
        .unwrap()
        .id;
    kb.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    Ok(id)
}

#[test]
fn rebuild_only_sends_the_current_eligible_revision_and_revocation_purges_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    kb.handle(Op::Capture(draft("不可发送", "未审核正文")))?;
    kb.handle(Op::Capture(draft("保密", "password=fixture")))?;
    for (n, action) in [
        Action::Private(true),
        Action::Pause,
        Action::Archive,
        Action::Trash,
    ]
    .into_iter()
    .enumerate()
    {
        let id = publish(&mut kb, &format!("禁用样本 {n}"))?;
        kb.handle(Op::Change { id, action })?;
    }
    let id = publish(&mut kb, "道路施工请绕行")?;
    kb.handle(Op::Edit {
        id,
        draft: draft("待审标题", "内测替换版本"),
    })?;
    assert_eq!(
        kb.rebuild_vectors("local", |texts| {
            assert_eq!(texts, ["手册\n道路施工请绕行"]);
            Ok(vec![vec![3., 4.]])
        })?,
        1
    );
    drop(kb);
    let mut kb = Knowledge::open(dir.path())?;
    assert_eq!(kb.vector_count("local")?, 1);
    assert_eq!(kb.vector_count("other")?, 0);
    let query = &[0.6, 0.8];
    let hit = kb.vector_search("local", "封路", query)?;
    assert_eq!(hit.total, 1);
    let card = &hit.cards[0];
    assert_eq!((card.id, card.version), (id, 1));
    assert!(card.body.is_empty() && card.source.is_empty() && !card.review);
    assert_eq!(kb.vector_search("other", "封路", query)?.total, 0);
    kb.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    assert_eq!(kb.vector_count("local")?, 0);
    assert_eq!(kb.vector_search("local", "封路", query)?.total, 0);
    kb.rebuild_vectors("local", |texts| {
        assert_eq!(texts, ["待审标题\n内测替换版本"]);
        Ok(vec![query.to_vec()])
    })?;
    kb.handle(Op::Change {
        id,
        action: Action::Private(true),
    })?;
    assert_eq!(kb.vector_count("local")?, 0);
    assert_eq!(
        kb.rebuild_vectors("local", |_| panic!("nothing eligible"))?,
        0
    );
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    assert_eq!(
        db.query_row("SELECT count(*) FROM vectors", [], |r| r.get::<_, usize>(0))?,
        0
    );
    Ok(())
}

#[test]
fn hybrid_search_fuses_rankings_deduplicates_and_cites_matching_passages() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    let both = publish(
        &mut kb,
        &format!("{}报销发票贴在右侧。", "文字占位".repeat(260)),
    )?;
    let lexical = publish(&mut kb, "报销清单")?;
    let semantic = publish(&mut kb, "差旅凭证周五前上交")?;
    publish(&mut kb, "无关文字")?;
    let count = kb.rebuild_vectors("local", |texts| {
        Ok(texts
            .iter()
            .map(|text| {
                if text.contains("差旅") {
                    vec![9., 0.]
                } else if text.contains("发票") {
                    vec![2., 1.]
                } else {
                    vec![0., 1.]
                }
            })
            .collect())
    })?;
    assert!(count > 4);
    let query = &[10., 0.];
    let hits = kb.vector_search("local", "报销", query)?;
    assert_eq!(hits.total, 3);
    assert_eq!(hits.cards[0].id, both);
    assert!(hits.cards.iter().any(|c| c.id == lexical));
    assert!(hits.cards.iter().any(|c| c.id == semantic));
    let local = kb
        .ask_with_vectors(None, "费用申请", "local", query)?
        .chat
        .unwrap();
    assert_eq!(local.turns[0].citations[0].id, semantic);
    assert!(local.turns[0].answer.contains("发票贴在右侧"));
    let chat = kb
        .answer_with_vectors(Some(local.id), "费用申请", "local", query, |prompt| {
            assert!(prompt.contains("差旅凭证周五前上交"));
            assert!(!prompt.contains("无关文字"));
            assert!(!prompt.contains("报销清单"));
            Ok("周五 [1]".into())
        })?
        .chat
        .unwrap();
    assert_eq!(chat.turns[1].answer, "周五 [1]");
    kb.handle(Op::Change {
        id: semantic,
        action: Action::Pause,
    })?;
    assert!(kb
        .handle(Op::Chat { id: chat.id })?
        .chat
        .unwrap()
        .turns
        .is_empty());
    kb.handle(Op::Change {
        id: semantic,
        action: Action::Resume,
    })?;
    assert_eq!(kb.vector_count("local")?, count - 1);
    kb.handle(Op::Change {
        id: both,
        action: Action::Archive,
    })?;
    kb.answer_with_vectors(None, "费用申请", "local", query, |_| {
        panic!("revoked context")
    })?;
    Ok(())
}

#[test]
fn failed_batches_and_invalid_vectors_keep_previous_index_intact() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = Knowledge::open(dir.path())?;
    publish(&mut kb, &"甲".repeat(20000))?;
    let count = kb.rebuild_vectors("e", |texts| Ok(vec![vec![1., 0.]; texts.len()]))?;
    let mut sent = 0;
    assert!(kb
        .rebuild_vectors("e", |texts| {
            if sent > 0 {
                anyhow::bail!("offline");
            }
            sent += texts.len();
            Ok(vec![vec![0., 1.]; texts.len()])
        })
        .is_err());
    assert!(sent > 0 && sent < count);
    for bad in [vec![f32::NAN, 1.], vec![0., 0.], vec![], vec![1.; 65537]] {
        assert!(kb
            .rebuild_vectors("e", |texts| Ok(vec![bad.clone(); texts.len()]))
            .is_err());
        assert!(kb.vector_search("e", "测试", &bad).is_err());
    }
    assert!(kb.rebuild_vectors("e", |_| Ok(vec![])).is_err());
    assert!(kb
        .rebuild_vectors("e", |texts| {
            let mut rows = vec![vec![1.]; texts.len()];
            rows[0].push(0.);
            Ok(rows)
        })
        .is_err());
    assert!(kb.vector_search("e", "测试", &[1.]).is_err());
    assert_eq!(kb.vector_count("e")?, count);
    assert_eq!(kb.vector_search("e", "测试", &[1., 0.])?.total, 1);
    assert_eq!(kb.vector_search("e", "测试", &[0., 1.])?.total, 0);
    assert!(kb
        .answer_with_vectors(None, "password=fixture", "e", &[1., 0.], |_| panic!(
            "sensitive question"
        ))
        .is_err());
    Ok(())
}

#[test]
fn add_one_embeds_one() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    publish(&mut k, &"旧".repeat(1300))?;
    let key = "stub";
    assert_eq!(
        k.rebuild_vectors(key, |s| Ok(vec![vec![1., 0.]; s.len()]))?,
        6
    );
    publish(&mut k, "新增条款 K37B")?;
    let f = dj_knowledge_model::records::Facets::default();
    let n = k.fill_vectors(key, &f, |texts| {
        assert_eq!(texts, ["手册\n新增条款 K37B"]);
        Ok(vec![vec![0., 1.]])
    })?;
    assert_eq!(n, 1);
    assert_eq!(k.vector_count(key)?, 7);
    assert_eq!(k.fill_vectors(key, &f, |_| panic!("不应重复发送"))?, 0);
    Ok(())
}

#[test]
fn failed_fill_preserves_batches_and_checks_approval() -> Result<()> {
    use dj_knowledge_model::records::Facets;
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    let f = Facets::default();
    let stale = k.vector_coverage("m", &f)?.stamp;
    publish(&mut k, &"甲".repeat(2500))?;
    assert!(k
        .fill_vectors_checked("m", &f, stale, |_| panic!("确认已失效"), || Ok(()))
        .is_err());
    let mut calls = 0;
    assert!(k
        .fill_vectors("m", &f, |texts| {
            calls += 1;
            anyhow::ensure!(calls == 1, "offline");
            Ok(vec![vec![1., 0.]; texts.len()])
        })
        .is_err());
    let c = k.vector_coverage("m", &f)?;
    assert_eq!((c.valid, c.missing), (8, 3));
    assert!(k
        .fill_vectors("m", &f, |texts| Ok(vec![vec![1.]; texts.len()]))
        .is_err());
    assert_eq!(k.vector_count("m")?, 8);
    k.pause_index(true)?;
    assert!(k
        .fill_vectors("m", &f, |_| panic!("暂停时不得发送"))
        .is_err());
    k.pause_index(false)?;
    assert_eq!(
        k.fill_vectors("m", &f, |texts| Ok(vec![vec![1., 0.]; texts.len()]))?,
        3
    );
    assert_eq!(k.vector_coverage("m", &f)?.valid, 11);
    Ok(())
}

#[test]
fn scope_pause_and_cancel_never_dispatch_other_spaces() -> Result<()> {
    use dj_knowledge_model::records::Facets;
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    let allowed = Facets {
        space: "甲".into(),
        ..Default::default()
    };
    for space in ["甲", "乙"] {
        let c = k
            .handle(Op::Capture(Draft {
                title: "制度".into(),
                body: format!("{space}方条款"),
                category: space.into(),
                ..Default::default()
            }))?
            .selected
            .unwrap();
        k.handle(Op::Change {
            id: c.id,
            action: Action::Publish,
        })?;
    }
    let c = k.vector_coverage("one", &allowed)?;
    assert_eq!(c.expected, 1);
    assert_eq!(k.vector_coverage("one", &allowed)?.stamp, c.stamp);
    let sent = std::cell::Cell::new(0);
    assert!(k
        .fill_vectors_checked(
            "one",
            &allowed,
            c.stamp,
            |texts| {
                assert_eq!(texts, ["制度\n甲方条款"]);
                sent.set(1);
                Ok(vec![vec![1.]])
            },
            || {
                anyhow::ensure!(sent.get() == 0, "授权已撤回");
                Ok(())
            }
        )
        .is_err());
    assert_eq!(sent.get(), 1);
    assert_eq!(k.vector_count("one")?, 0);
    assert_eq!(
        k.fill_vectors("one", &allowed, |texts| Ok(vec![vec![1.]; texts.len()]))?,
        1
    );
    assert_eq!(k.vector_coverage("one", &allowed)?.missing, 0);
    assert_eq!(k.vector_coverage("two", &allowed)?.missing, 1);
    assert_eq!(k.vector_coverage("one", &Facets::default())?.missing, 1);
    Ok(())
}

#[test]
fn partial_coverage_gates_semantic_rrf_boost() -> Result<()> {
    use dj_knowledge_model::records::Facets;
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    let embedded = publish(&mut k, "报销 流程摘要")?;
    let mut lexical_best = 0;
    for i in 0..9 {
        let body = if i == 0 {
            "报销 申请单 报销审批 报销明细".to_owned()
        } else {
            format!("其他无关资料记录 编号{i}")
        };
        let id = publish(&mut k, &body)?;
        if i == 0 {
            lexical_best = id;
        }
    }
    // Embed ONLY 1 of 10 docs (10% coverage < 20% threshold).
    let scope = Facets {
        space: "".into(),
        ..Default::default()
    };
    k.handle(Op::Change {
        id: embedded,
        action: Action::Pause,
    })?;
    k.handle(Op::Change {
        id: embedded,
        action: Action::Resume,
    })?;
    let all = Facets::default();
    let cov_before = k.vector_coverage("local", &all)?;
    assert_eq!(cov_before.ratio(), 0.0);
    // Insert a single vector directly for `embedded` (simulating 10% partial coverage).
    {
        use sha2::{Digest, Sha256};
        let model: [u8; 32] = Sha256::digest(b"local").into();
        let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
        let blob: Vec<u8> = [1.0f32, 0.0f32]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        db.execute(
            "INSERT INTO vectors(model,id,version,start,embedding) VALUES(?,?,?,?,?)",
            rusqlite::params![model, embedded, 1, 0, blob],
        )?;
    }
    let cov = k.vector_coverage("local", &all)?;
    assert!(cov.is_partial());
    assert!((cov.ratio() - 0.1).abs() < 1e-6);
    assert_eq!(cov.semantic_weight(), 0.0);
    // Exact lexical hit must beat the 10%-covered doc (no 2x RRF boost skew).
    let res = k.vector_search("local", "报销", &[1.0, 0.0])?;
    assert_eq!(res.cards[0].id, lexical_best);
    let _ = scope;
    Ok(())
}

#[test]
fn model_thresholds_rrf_weights_and_stale_row_isolation() -> Result<()> {
    use sha2::{Digest, Sha256};

    // One stale/mismatched doc row must not disable semantic search for valid docs.
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    let valid_doc = publish(&mut k, "差旅报销细则说明")?;
    let stale_doc = publish(&mut k, "其他归档制度")?;
    k.rebuild_vectors("qwen3-embedding-0.6b", |texts| {
        Ok(texts
            .iter()
            .map(|t| {
                if t.contains("差旅") {
                    vec![1.0, 0.0]
                } else {
                    vec![0.0, 1.0]
                }
            })
            .collect())
    })?;
    // Corrupt the stale doc's offset & dimension in SQLite.
    {
        let model: [u8; 32] = Sha256::digest(b"qwen3-embedding-0.6b").into();
        let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
        db.execute(
            "DELETE FROM vectors WHERE model=? AND id=?",
            rusqlite::params![model, stale_doc],
        )?;
        let bad_blob: Vec<u8> = [1.0f32, 0.0f32, 0.0f32]
            .into_iter()
            .flat_map(f32::to_le_bytes)
            .collect();
        db.execute(
            "INSERT INTO vectors(model,id,version,start,embedding) VALUES(?,?,?,?,?)",
            rusqlite::params![model, stale_doc, 1, 17, bad_blob],
        )?;
    }
    let res = k.vector_search("qwen3-embedding-0.6b", "费用申请", &[0.45, 0.893])?;
    assert!(
        res.cards.iter().any(|c| c.id == valid_doc),
        "valid doc should still match under qwen3 threshold"
    );
    Ok(())
}

#[test]
fn vector_chunking_uses_segments_and_heading_labels() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    let body = "# 财务制度\n## 差旅报销\n员工出差住宿每日上限四百元。";
    let segs = dj_knowledge::segments::document(body);
    k.capture_with_info(
        draft("员工手册", body),
        RevisionInfo {
            segments: segs,
            ..Default::default()
        },
    )?;
    let id = k
        .handle(Op::List {
            filter: Filter::Review,
            query: String::new(),
            offset: 0,
        })?
        .cards[0]
        .id;
    k.handle(Op::Change {
        id,
        action: Action::Publish,
    })?;
    let mut captured = Vec::new();
    k.rebuild_vectors("local", |texts| {
        captured.extend_from_slice(texts);
        Ok(vec![vec![1.0, 0.0]; texts.len()])
    })?;
    assert_eq!(captured.len(), 1);
    assert!(
        captured[0].starts_with("员工手册 / 财务制度 / 差旅报销\n"),
        "unexpected embedded text: {:?}",
        captured[0]
    );
    let hits = k.vector_search("local", "住宿标准", &[1.0, 0.0])?;
    assert_eq!(hits.total, 1);
    assert_eq!(hits.cards[0].id, id);
    Ok(())
}

#[test]
fn fill_and_rebuild_embed_outside_write_transaction() -> Result<()> {
    use dj_knowledge_model::records::Facets;
    let dir = tempfile::tempdir()?;
    let mut k = Knowledge::open(dir.path())?;
    let doc1 = publish(&mut k, "第一篇并发测试文档")?;
    let db_path = dir.path().join("knowledge.sqlite3");

    let verify_no_write_lock = || -> Result<()> {
        let mut other = rusqlite::Connection::open(&db_path)?;
        other.busy_timeout(std::time::Duration::from_millis(200))?;
        let tx = other.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO events(id,version,label) VALUES(?1,1,'concurrent')",
            [doc1],
        )?;
        tx.commit()?;
        Ok(())
    };

    k.rebuild_vectors("local", |texts| {
        verify_no_write_lock()?;
        Ok(vec![vec![1.0, 0.0]; texts.len()])
    })?;

    publish(&mut k, "第二篇并发补建文档")?;
    k.fill_vectors("local", &Facets::default(), |texts| {
        verify_no_write_lock()?;
        Ok(vec![vec![0.0, 1.0]; texts.len()])
    })?;
    Ok(())
}
