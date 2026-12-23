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
