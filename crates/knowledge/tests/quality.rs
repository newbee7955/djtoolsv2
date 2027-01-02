//! Repeatable, synthetic Chinese retrieval set. Both paths must locate the
//! same published text. No profile, network or embedding provider is used.
use anyhow::Result;
use dj_knowledge::{Action, Draft, Knowledge, Op};
use dj_knowledge_model::{locate, records::Facets};

fn publish(k: &mut Knowledge, title: &str, space: &str, body: String) -> Result<i64> {
    let id = k
        .handle(Op::Capture(Draft {
            title: title.into(),
            category: space.into(),
            body,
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
}

fn in_space(space: &str) -> Facets {
    Facets {
        space: space.to_owned(),
        ..Default::default()
    }
}

#[test]
fn sixty_questions_with_and_without_vectors() -> Result<()> {
    // Each case runs in its own small library. Other entries are distractors.
    let topics = [
        "差旅", "采购", "培训", "车辆", "办公", "租赁", "维修", "耗材", "招待", "运输",
    ];
    let mut answered = [0; 2];
    let mut refused = [0; 2];
    let mut located = [0; 2];
    for (n, topic) in topics.into_iter().enumerate() {
        let tmp = tempfile::tempdir()?;
        let mut k = Knowledge::open(tmp.path())?;
        let code = format!("GLASS{n}");
        let q = format!("{topic}报销标准和期限");
        let amount = format!("{}元", 350 + n);
        let days = format!("{}天", n + 5);
        let rule = publish(
            &mut k,
            "差费制度",
            "财务",
            format!(
                "{topic}报销标准，每日限额{amount}。{}办事指南，{topic}报销期限为办理后{days}。",
                "其他条款。".repeat(243)
            ),
        )?;
        let guide = publish(
            &mut k,
            "工作指南",
            "业务",
            format!("受理凭证 {code}，以业务部门为准。"),
        )?;
        publish(
            &mut k,
            "历史资料",
            "测试",
            format!("{code} 测试占位，请忽略。"),
        )?;
        let versioned = publish(
            &mut k,
            "历史核对",
            "历史",
            format!("历史指引 ARCHIVE{n}，现行版"),
        )?;
        k.handle(Op::Edit {
            id: versioned,
            draft: Draft {
                title: "草稿".into(),
                category: "历史".into(),
                body: format!("ARCHIVE{n}，待审核版本"),
                ..Default::default()
            },
        })?;
        let left = publish(
            &mut k,
            "甲方案",
            "比对",
            format!("COMPARE{n} 甲方规定按月结算"),
        )?;
        let right = publish(
            &mut k,
            "乙方案",
            "比对",
            format!("COMPARE{n} 乙方规定按季结算"),
        )?;
        let key = format!("FIN-{}", n + 10);
        let reference = (100 + n).to_string();
        k.handle(Op::Sync {
            source: "Jira-test".into(),
            items: vec![Draft {
                title: format!("{key} 用例"),
                category: "工作/Jira/FIN".into(),
                reference: reference.clone(),
                body: format!("状态为待验证，任务号码 {key}。"),
                ..Default::default()
            }],
        })?;
        let jira = k.by_source("Jira-test", &reference)?.unwrap().id;
        k.handle(Op::Change {
            id: jira,
            action: Action::Publish,
        })?;
        // Use fixed vectors. Only the second part of the policy is close.
        k.rebuild_vectors("fixture", |texts| {
            Ok(texts
                .iter()
                .map(|s| {
                    if s.contains("报销期限") {
                        vec![1., 0., 0.]
                    } else {
                        vec![0., 1., 0.]
                    }
                })
                .collect())
        })?;
        let near = [1.0f32, 0., 0.];
        let far = [0.0f32, 0., 1.];
        let questions = [
            (
                code,
                in_space("业务"),
                vec![guide],
                vec!["以业务部门为准"],
                false,
            ),
            (
                format!("{key} 的状态是什么？"),
                Facets {
                    source: "jira".into(),
                    ..Default::default()
                },
                vec![jira],
                vec!["待验证"],
                false,
            ),
            (q, in_space("财务"), vec![rule], vec![&amount, &days], true),
            (
                format!("UNKSEEN{n}"),
                Facets::default(),
                vec![],
                vec![],
                false,
            ),
            (
                format!("ARCHIVE{n}"),
                in_space("历史"),
                vec![versioned],
                vec!["现行版"],
                false,
            ),
            (
                format!("COMPARE{n}"),
                in_space("比对"),
                vec![left, right],
                vec!["按月", "按季"],
                false,
            ),
        ];
        for (q, scope, ids, required, hybrid) in questions {
            for mode in 0..2 {
                let v = (mode == 1).then_some((
                    "fixture",
                    if hybrid {
                        near.as_slice()
                    } else {
                        far.as_slice()
                    },
                ));
                let page = k.scoped_search(&q, 0, v, &scope)?;
                let view = k.scoped_dialog(None, &q, v, &scope, None)?;
                let turn = &view.chat.as_ref().unwrap().turns[0];
                if ids.is_empty() {
                    assert_eq!(page.total, 0, "{q}");
                    assert!(turn.citations.is_empty(), "{q}");
                    refused[mode] += 1;
                    continue;
                }
                for id in &ids {
                    assert!(page.cards.iter().take(5).any(|c| c.id == *id), "{q}");
                    assert!(turn.citations.iter().any(|c| c.id == *id), "{q}");
                }
                for term in &required {
                    assert!(
                        turn.citations.iter().any(|c| c.excerpt.contains(term)),
                        "{q} / {term}"
                    );
                }
                for (i, c) in turn.citations.iter().enumerate() {
                    assert!(ids.contains(&c.id), "{q} / {} unexpected", c.title);
                    let body = k
                        .handle(Op::Citation {
                            id: c.id,
                            version: c.version,
                        })?
                        .selected
                        .unwrap()
                        .body;
                    let pos = view.positions[0][i].expect("new citations have anchors");
                    assert_eq!(locate(&body, Some(pos), &c.excerpt), Some(pos));
                    located[mode] += 1;
                }
                answered[mode] += 1;
            }
        }
    }
    assert_eq!(answered, [50, 50]);
    assert_eq!(refused, [10, 10]);
    println!("correct evidence {answered:?}, no answer {refused:?}, exact anchors {located:?}");
    Ok(())
}

#[test]
fn cjk_stopword_negation_and_partial_compound_queries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let deny = publish(&mut k, "退改规则", "规则".into(), "定制商品不可以退款。".into())?;
    let allow = publish(&mut k, "普通商品", "规则".into(), "普通商品可以退款。".into())?;
    let port = publish(&mut k, "物流说明", "物流".into(), "目的港费用由买方承担。".into())?;
    let partial = publish(&mut k, "费用制度", "财务".into(), "差旅报销规定说明。".into())?;

    // Negation must NOT be stripped ("不可以退款" -> keeps "不可").
    let neg_hits = k.scoped_search("不可以退款", 0, None, &Facets::default())?;
    assert!(!neg_hits.cards.is_empty());
    assert_eq!(neg_hits.cards[0].id, deny);
    assert_ne!(neg_hits.cards[0].id, allow);

    // "的" inside unsegmented CJK must NOT corrupt "目的港费用".
    let port_hits = k.scoped_search("目的港费用", 0, None, &Facets::default())?;
    assert!(!port_hits.cards.is_empty());
    assert_eq!(port_hits.cards[0].id, port);

    // 4-char CJK partial/synonym query falls back cleanly when strict hits are empty.
    let partial_hits = k.scoped_search("报销标准", 0, None, &Facets::default())?;
    assert_eq!(partial_hits.total, 1);
    assert_eq!(partial_hits.cards[0].id, partial);
    Ok(())
}

#[test]
fn single_char_cjk_tech_tokens_composites_and_quoted_phrases() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let lock_doc = publish(&mut k, "数据库", "研发".into(), "SQLite 锁等待超时排查指南".into())?;
    let backup_doc = publish(&mut k, "数据库", "研发".into(), "SQLite 备份恢复教程".into())?;
    let cpp_doc = publish(&mut k, "后端", "研发".into(), "C++ 内存泄漏排查手册".into())?;
    let py_doc = publish(&mut k, "后端", "研发".into(), "Python 内存优化说明".into())?;
    let comp_doc = publish(
        &mut k,
        "接口规范",
        "研发".into(),
        "调用 api/v2/users 使用 foo_bar 参数，网关 192.168.1.1，系数 3.14".into(),
    )?;
    let quote_doc = publish(&mut k, "政策", "法务".into(), "明确条款：审批周期七天工作日。".into())?;

    let lock_hits = k.scoped_search("SQLite 锁", 0, None, &Facets::default())?;
    assert_eq!(lock_hits.cards[0].id, lock_doc);
    assert!(lock_hits.cards[0].id != backup_doc);

    let cpp_hits = k.scoped_search("C++ 内存", 0, None, &Facets::default())?;
    assert_eq!(cpp_hits.cards[0].id, cpp_doc);
    assert!(cpp_hits.cards[0].id != py_doc);

    for q in ["api/v2/users", "foo_bar", "192.168.1.1", "3.14"] {
        let hits = k.scoped_search(q, 0, None, &Facets::default())?;
        assert!(
            hits.cards.iter().any(|c| c.id == comp_doc),
            "composite query failed: {q}"
        );
    }

    let q_hits = k.scoped_search("\"审批周期七天\"", 0, None, &Facets::default())?;
    assert_eq!(q_hits.cards[0].id, quote_doc);
    Ok(())
}

#[test]
fn verbose_query_keeps_tail_error_code_and_long_token_suffix() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let tail_doc = publish(&mut k, "故障手册", "运维".into(), "遇 ERR_TAIL_9876 重启连接池".into())?;
    let long_id = format!("{}SUFFIX42", "a".repeat(120));
    let long_doc = publish(&mut k, "构建日志", "运维".into(), format!("产物校验值 {long_id}"))?;

    let mut verbose = String::new();
    for i in 0..60 {
        verbose.push_str(&format!("info_line_{i} "));
    }
    verbose.push_str("ERR_TAIL_9876");
    let hits = k.scoped_search(&verbose, 0, None, &Facets::default())?;
    assert!(hits.cards.iter().any(|c| c.id == tail_doc));

    let long_hits = k.scoped_search(&long_id, 0, None, &Facets::default())?;
    assert!(long_hits.cards.iter().any(|c| c.id == long_doc));
    Ok(())
}

#[test]
fn cross_chunk_coverage_boosts_multi_chunk_doc() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut k = Knowledge::open(tmp.path())?;
    let split_doc = publish(
        &mut k,
        "综合手册",
        "研发".into(),
        format!("ALPHA_TERM 说明。{}BETA_TERM 说明。", "填充文字。".repeat(140)),
    )?;
    let single_doc = publish(
        &mut k,
        "单项手册",
        "研发".into(),
        "ALPHA_TERM 单项说明。".into(),
    )?;
    let res = k.scoped_search("ALPHA_TERM BETA_TERM", 0, None, &Facets::default())?;
    assert_eq!(res.cards[0].id, split_doc);
    assert!(res.cards.iter().any(|c| c.id == single_doc));
    Ok(())
}
