use super::*;
use dj_studio::records::Facets;

#[test]
fn page_only_authorizes_the_shown_versions() {
    let root = Path::new("A");
    let facets = Facets {
        space: "财务".into(),
        ..Default::default()
    };
    let mut page = EmbeddingPage::new(root, Some("m"), "流程", &facets, false);
    page.items = vec![(4, 1), (7, 3)];
    assert!(page.accepts(root, page.nonce, &[(7, 3)]));
    assert!(!page.accepts(root, page.nonce, &[]));
    assert!(!page.accepts(root, page.nonce, &[(7, 3), (7, 3)]));
    assert!(!page.accepts(root, page.nonce, &[(7, 4)]));
    assert!(!page.accepts(root, page.nonce.wrapping_add(1), &[(7, 3)]));
    assert!(!page.accepts(Path::new("B"), page.nonce, &[(7, 3)]));
    assert!(page.same_search(root, Some("m"), "流程", &facets, false));
    assert!(!page.same_search(root, Some("m"), "流程", &Facets::default(), false));
    assert!(!page.same_search(root, Some("m"), "流程", &facets, true));
    assert!(!page.same_search(root, Some("n"), "流程", &facets, false));
    page.ambiguous = true;
    assert!(!page.accepts(root, page.nonce, &[(4, 1), (7, 3)]));
    assert!(page.accepts(root, page.nonce, &[(7, 3)]));
    page.created -= std::time::Duration::from_secs(901);
    assert!(!page.accepts(root, page.nonce, &[(7, 3)]));
    assert!(!page.same_search(root, Some("m"), "流程", &facets, false));
}

#[test]
fn coverage_consent_is_specific_and_short_lived() {
    let scope = Facets {
        space: "财务".into(),
        ..Default::default()
    };
    let mut grant = FillGrant::new(Path::new("A"), "m", &scope, 2, [1; 32]);
    assert!(grant.matches(Path::new("A"), "m", grant.nonce, 2));
    assert!(!grant.matches(Path::new("B"), "m", grant.nonce, 2));
    assert!(!grant.matches(Path::new("A"), "m", grant.nonce, 3));
    assert!(!grant.matches(Path::new("A"), "n", grant.nonce, 2));
    assert!(!grant.matches(Path::new("A"), "m", grant.nonce.wrapping_add(1), 2));
    grant.created -= std::time::Duration::from_secs(301);
    assert!(!grant.matches(Path::new("A"), "m", grant.nonce, 2));
}

#[test]
fn expired_page_still_matches_request_for_refresh() {
    let root = Path::new("A");
    let facets = Facets {
        space: "研发".into(),
        ..Default::default()
    };
    let mut page = EmbeddingPage::new(root, Some("m"), "规范", &facets, false);
    assert!(!page.is_expired());
    assert!(page.matches_request(root, Some("m"), "规范", &facets, false));
    assert!(page.same_search(root, Some("m"), "规范", &facets, false));
    page.created -= std::time::Duration::from_secs(901);
    assert!(page.is_expired());
    assert!(page.matches_request(root, Some("m"), "规范", &facets, false));
    assert!(!page.same_search(root, Some("m"), "规范", &facets, false));
    assert!(!page.matches_request(root, Some("n"), "规范", &facets, false));
    assert!(!page.matches_request(root, Some("m"), "其他", &facets, false));
    assert!(!page.matches_request(Path::new("B"), Some("m"), "规范", &facets, false));
}

#[test]
fn coverage_notice_gates_and_weights_partial_indexes() {
    let full = dj_knowledge::VectorCoverage {
        expected: 10,
        valid: 10,
        missing: 0,
        ..Default::default()
    };
    assert!(coverage_notice(&full).is_empty());

    let gated = dj_knowledge::VectorCoverage {
        expected: 100,
        valid: 5,
        missing: 95,
        ..Default::default()
    };
    let gated_msg = coverage_notice(&gated);
    assert!(gated_msg.contains("5%") && gated_msg.contains("暂不融合"), "{gated_msg}");
    assert_eq!(gated.semantic_weight(), 0.0);

    let downweighted = dj_knowledge::VectorCoverage {
        expected: 10,
        valid: 5,
        missing: 5,
        ..Default::default()
    };
    let dw_msg = coverage_notice(&downweighted);
    assert!(dw_msg.contains("50%") && dw_msg.contains("降权融合"), "{dw_msg}");
    assert!(downweighted.semantic_weight() > 0.0 && downweighted.semantic_weight() < 1.0);

    let nearly_full = dj_knowledge::VectorCoverage {
        expected: 10,
        valid: 9,
        missing: 1,
        ..Default::default()
    };
    let nf_msg = coverage_notice(&nearly_full);
    assert!(nf_msg.contains("90%") && nf_msg.contains("仅用全文检索"), "{nf_msg}");
    assert_eq!(nearly_full.semantic_weight(), 1.0);

    let errored = dj_knowledge::VectorCoverage {
        expected: 10,
        valid: 5,
        missing: 5,
        reason: "向量维度不一致".into(),
        ..Default::default()
    };
    assert!(coverage_notice(&errored).is_empty());
}

#[test]
fn embedding_errors_are_categorized_and_sanitized() {
    for (raw, expected) in [
        ("HTTP 401", "HTTP 401"),
        ("HTTP 403", "HTTP 403"),
        ("HTTP 404", "HTTP 404"),
        ("HTTP 429", "HTTP 429"),
        ("HTTP 502", "HTTP 502"),
        ("响应超时", "超时"),
        ("request timed out", "超时"),
        ("连接失败", "无法连接"),
        ("dns lookup failed", "无法连接"),
        (
            "系统缺少 ONNX Runtime 1.17 或更高版本",
            "ONNX",
        ),
        (
            "本地模型文件缺失或不完整，请先下载或导入模型",
            "未就绪",
        ),
        ("Bearer sk-secret-should-not-leak", "脱敏"),
        ("bad response format", "bad response format"),
    ] {
        let msg = classify_embedding_error(&anyhow::anyhow!(raw));
        assert!(msg.contains(expected), "raw={raw:?} got={msg:?}");
        assert!(!msg.contains("sk-secret"));
    }
}

#[test]
fn local_truncation_hint_and_join_notice_behave_cleanly() {
    use dj_studio::ai::EmbeddingMode;
    assert!(local_truncation_hint(EmbeddingMode::Local, "短查询").is_none());
    assert!(local_truncation_hint(EmbeddingMode::Local, &"字".repeat(450)).is_some());
    assert!(local_truncation_hint(EmbeddingMode::Remote, &"字".repeat(450)).is_none());
    assert_eq!(join_notice("", "B"), "B");
    assert_eq!(join_notice("A", ""), "A");
    assert_eq!(join_notice("A", "B"), "A · B");
}

#[test]
fn index_paused_reads_native_settings_read_only() -> Result<()> {
    let dir = tempfile::tempdir()?;
    assert!(!is_index_paused(dir.path()));
    let _kb = dj_knowledge::Knowledge::open(dir.path())?;
    assert!(!is_index_paused(dir.path()));
    let db = rusqlite::Connection::open(dir.path().join("knowledge.sqlite3"))?;
    db.execute("UPDATE native_settings SET paused=1 WHERE id=1", [])?;
    drop(db);
    assert!(is_index_paused(dir.path()));
    Ok(())
}

#[test]
fn assisted_followup_scoped_preserves_facets_and_vectors() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut kb = dj_knowledge::Knowledge::open(dir.path())?;
    for (title, body, cat) in [
        ("财务审批", "财务差旅报销审批规则为三级审批。", "财务"),
        ("研发审批", "研发发布审批规则为双人复核。", "研发"),
    ] {
        let v = kb.handle(dj_knowledge::Op::Capture(dj_knowledge::Draft {
            title: title.into(),
            body: body.into(),
            category: cat.into(),
            ..Default::default()
        }))?;
        let id = v.selected.unwrap().id;
        kb.handle(dj_knowledge::Op::Change {
            id,
            action: dj_knowledge::Action::Publish,
        })?;
    }
    let facets = Facets {
        space: "财务".into(),
        ..Default::default()
    };
    let first = kb.scoped_dialog(
        None,
        "差旅报销审批规则",
        None,
        &facets,
        Some(Box::new(|_| Ok("财务三级审批[1]。".into()))),
    )?;
    let conv_id = first.chat.unwrap().id;
    let followup = kb.assisted_followup_scoped(
        conv_id,
        "那它要几级审批？",
        "mock-binding",
        None,
        &facets,
        |prompt| {
            if prompt.contains("只输出 JSON") {
                Ok("```json\n{\"query\":\"财务差旅报销审批规则\",\"summary\":\"\"}\n```".into())
            } else {
                Ok("需要三级审批[1]。".into())
            }
        },
    )?;
    assert!(followup.notice.contains("改写检索词"), "{}", followup.notice);
    let turn = followup.chat.unwrap().turns.pop().unwrap();
    assert!(!turn.citations.is_empty());
    assert!(turn.citations.iter().all(|c| c.title == "财务审批"));
    Ok(())
}

#[test]
fn vector_plan_json_is_backward_compatible() -> Result<()> {
    let mut old = serde_json::to_value(VectorPlan {
        key: "m".into(),
        facets: Facets::default(),
        nonce: 1,
        expected: 10,
        valid: 5,
        missing: 5,
        reason: String::new(),
        total_valid: 5,
        notice: String::new(),
        coverage_ratio: 0.5,
        is_partial: true,
        semantic_weight: 0.5,
    })?;
    let obj = old.as_object_mut().unwrap();
    obj.remove("coverage_ratio");
    obj.remove("is_partial");
    obj.remove("semantic_weight");
    let plan: VectorPlan = serde_json::from_value(old)?;
    assert_eq!(plan.coverage_ratio, 0.0);
    assert!(!plan.is_partial);
    assert_eq!(plan.semantic_weight, 0.0);
    Ok(())
}

#[test]
fn sources_view_and_run_item_helpers_are_backward_compatible() -> Result<()> {
    use dj_studio::sources::{Origin, RunItem, View};
    let mut v = View {
        local: vec![Origin {
            connector: 1,
            ..Default::default()
        }],
        ..Default::default()
    };
    assert!(!v.has_local_unlinked());
    v.local_unlinked_total = Some(3);
    assert!(v.has_local_unlinked());
    v.local_unlinked_total = Some(0);
    v.local[0].connector = 0;
    assert!(!v.has_local_unlinked());

    for failed in ["失败", "已阻止", "整理未完成", "已中断"] {
        assert!(RunItem {
            status: failed.into(),
            ..Default::default()
        }
        .is_failure());
    }
    assert!(!RunItem {
        status: "成功".into(),
        ..Default::default()
    }
    .is_failure());
    Ok(())
}
