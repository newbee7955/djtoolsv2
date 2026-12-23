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
