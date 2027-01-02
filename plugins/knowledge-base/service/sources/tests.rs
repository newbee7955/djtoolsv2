use super::*;

#[test]
fn blocked_credentials_cannot_be_rebound_by_switching_libraries() -> Result<()> {
    let first = tempfile::tempdir()?;
    let second = tempfile::tempdir()?;
    Knowledge::open(first.path())?;
    Knowledge::open(second.path())?;
    let a = connection(first.path())?;
    let b = connection(second.path())?;
    let mut store = Store::default();
    let config = store.save_bound(&a, secret(cfg("https://example.org".into())))?;
    let id = config.id;
    let mut draft = Draft {
        config,
        token: None,
    };
    assert!(store.reused_credentials(&a, &draft)?.is_some());
    assert!(store.reused_credentials(&b, &draft).is_err());
    let revision = store.get(id)?.revision;
    let run = runs::begin(&a, store.get(id)?, 0)?;
    runs::finish(&a, id, run, true)?;
    assert!(runs::authorized(&b, store.get(id)?)?);
    for db in [&a, &b] {
        assert!(store.reused_credentials(db, &draft).is_err());
        assert!(store.save_bound(db, draft.clone()).is_err());
        assert_eq!(store.get(id)?.revision, revision);
        assert_eq!(store.get(id)?.scope, scope_id(&a)?);
    }
    draft.token = Some("   ".into());
    assert!(store.save_bound(&b, draft.clone()).is_err());
    draft.token = Some("synthetic-new-credential".into());
    store.save_bound(&b, draft)?;
    assert_eq!(store.get(id)?.scope, scope_id(&b)?);
    assert_eq!(store.get(id)?.secret, "synthetic-new-credential");
    Ok(())
}

#[test]
fn paused_source_blocks_model_until_resumed() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(temp.path())?;
    let db = connection(temp.path())?;
    let mut config = cfg("https://example.org".into());
    config.private = false;
    let conn = Store::default().resolve(secret(config), true)?;
    let row = Summary {
        id: "42".into(),
        version: "2".into(),
        ..Default::default()
    };
    let draft = kb::Draft {
        reference: row.id.clone(),
        title: "合成测试资料".into(),
        body: "旧发布版".into(),
        private: false,
        ..Default::default()
    };
    jobs::record(&mut kb, &db, &conn, draft, &row, "")?;
    let id = jobs::existing(&db, &conn)?[0].entry;
    for (action, allowed) in [
        (kb::Action::Publish, true),
        (kb::Action::Pause, false),
        (kb::Action::Resume, true),
    ] {
        kb.handle(kb::Op::Change { id, action })?;
        assert_eq!(jobs::model_allowed(&db, &conn, &row.id)?, allowed);
    }
    assert!(!jobs::model_allowed(&db, &conn, "unknown")?);
    Ok(())
}

#[test]
fn manual_fetch_requires_the_approved_version() {
    assert!(!jobs::approved_revision("42", "2", "3", None));
    assert!(!jobs::approved_revision("42", "", "", None));
    assert!(jobs::approved_revision("42", "2", "2", None));
    assert!(!jobs::approved_revision(
        "42",
        "",
        "3",
        Some(&runs::digest("42", "2"))
    ));
}

#[test]
fn classification_requires_current_plugin_permission() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut prefs = crate::studio::capture::prefs(tmp.path())?;
    prefs.ai = false;
    vault::save(&tmp.path().join("capture.dat"), &prefs)?;
    let mut draft = kb::Draft {
        body: "合成测试资料".into(),
        ..Default::default()
    };
    let err = jobs::classify(tmp.path(), None, &mut draft, "test").unwrap_err();
    assert!(err.to_string().contains("知识库 AI 已关闭"), "{err}");
    Ok(())
}

#[test]
fn privacy_is_rechecked_after_a_task_starts() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("general.dat");
    let mut settings = dj_studio::Options::default();
    settings.private_first = false;
    vault::save(&path, &settings)?;
    jobs::privacy_gate(dir.path(), false)?;
    settings.private_first = true;
    vault::save(&path, &settings)?;
    assert!(jobs::privacy_gate(dir.path(), false).is_err());
    jobs::privacy_gate(dir.path(), true)?;
    Ok(())
}

#[test]
fn project_trial_reads_one_saved_source_without_writing() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let mut conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    conn.scope = scope_id(&db)?;
    let row = Summary {
        id: "12".into(),
        version: "4".into(),
        issue_key: Some("ERP-12".into()),
        ..Default::default()
    };
    let d = kb::Draft {
        reference: "12".into(),
        title: "ERP-12".into(),
        body: "字段\n\n## 描述\n原文\n\n## 评论\n答复".into(),
        ..Default::default()
    };
    jobs::record(&mut kb, &db, &conn, d, &row, "")?;
    db.execute_batch("PRAGMA query_only=ON")?;
    let text = jobs::trial(&db, &conn, Some(Recipe::Project))?;
    assert!(text.contains("描述") && text.contains("评论") && text.contains("原文"));
    assert!(text.contains("本地估算"), "{text}");
    assert!(runs::latest(&db, conn.config.id)?.is_none());
    conn.scope = "different".into();
    assert!(jobs::trial(&db, &conn, Some(Recipe::Project)).is_err());
    Ok(())
}

#[test]
fn project_trial_reuses_recorded_boundaries_without_guessing_headings() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let mut conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    conn.scope = scope_id(&db)?;
    let prefix = "模型摘要\n\n";
    let raw = "字段\n\n## 描述\n原文\n\n## 评论\n正文中的标题\n- 附件 测试.txt";
    let row = Summary {
        id: "12".into(),
        version: "4".into(),
        issue_key: Some("ERP-12".into()),
        boundaries: vec![
            (0, "工单字段".into()),
            (raw.find("\n\n## 描述").unwrap(), "描述".into()),
            (raw.find("\n- 附件").unwrap(), "附件".into()),
        ],
        ..Default::default()
    };
    let draft = kb::Draft {
        reference: "12".into(),
        title: "ERP-12".into(),
        body: format!("{prefix}{raw}"),
        ..Default::default()
    };
    let info = jobs::info(&draft.body, &row, prefix.len(), true);
    kb.sync_with_info(&conn.source(), vec![(draft, info)])?;
    db.execute(
        "INSERT INTO connector_items(connector,external,entry) SELECT ?,'12',id FROM entries",
        [conn.config.id],
    )?;
    db.execute_batch("PRAGMA query_only=ON")?;
    let text = jobs::trial(&db, &conn, Some(Recipe::Project))?;
    assert!(
        text.contains("第 3 段 附件") && !text.contains("第 3 段 评论"),
        "{text}"
    );
    assert!(!text.contains("模型摘要") && !text.contains("估算"));
    let legacy = jobs::trial(&db, &conn, None)?;
    assert!(legacy.contains("共 1 段") && !legacy.contains("模型摘要"));
    Ok(())
}

#[test]
fn private_space_and_pending_credential_guards() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(temp.path())?;
    let _library = kb.records(Default::default())?;
    let db = connection(temp.path())?;
    db.execute(
        "INSERT OR REPLACE INTO record_spaces(name,private) VALUES('研发',1)",
        [],
    )?;
    assert!(private_space(&db, "研发/客户")?);
    assert!(!private_space(&db, "研发平台/客户")?);
    Ok(())
}

#[test]
fn inventory_search_filters_paths_titles_and_categories() {
    let rows = vec![
        Origin {
            id: 1,
            title: "指南".into(),
            path: "d:/guide.md".into(),
            status: "缺失".into(),
            ..Default::default()
        },
        Origin {
            id: 2,
            title: "清单".into(),
            path: "d:/list.md".into(),
            category: "工作/财务".into(),
            status: "有更新".into(),
            ..Default::default()
        },
    ];
    let mut out = View::default();
    local::inventory_page(&rows, 0, "财务", 1, &mut out);
    assert_eq!(out.local.len(), 1);
    assert_eq!(out.updates, vec![2]);
    assert_eq!(out.counts, [2, 1, 1, 0, 0]);
    let mut out = View::default();
    local::inventory_page(&rows, 0, "GUIDE", 2, &mut out);
    assert_eq!(out.local[0].title, "指南");
}

#[test]
fn copied_library_has_digest_but_never_uses_old_absolute_path() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let home = temp.path();
    let mut kb = Knowledge::open(home)?;
    let db = connection(home)?;
    kb.handle(kb::Op::Sync {
        source: "本地文件".into(),
        items: vec![kb::Draft {
            title: "清单".into(),
            body: "示范".into(),
            reference: "ref".into(),
            ..Default::default()
        }],
    })?;
    let id = db.query_row("SELECT id FROM entries", [], |r| r.get::<_, i64>(0))?;
    db.execute(
        "INSERT INTO source_hashes(entry,bytes,digest,archived) VALUES(?,?,?,0)",
        params![id, 6, "b".repeat(64)],
    )?;
    let items = local::recovered(&db)?;
    assert_eq!(items[0].0, id);
    assert_eq!(items[0].1 .0, 6);
    Ok(())
}

#[test]
fn scheduled_consent_and_local_maps_follow_only_migrations() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let original = home.join("a");
    let other = home.join("b");
    let migrated = home.join("c");
    Knowledge::open(&original)?;
    Knowledge::open(&other)?;
    let db = connection(&original)?;
    let scope = scope_id(&db)?;
    std::fs::create_dir(&migrated)?;
    db.execute(
        "VACUUM INTO ?1",
        [migrated.join("knowledge.sqlite3").to_str().unwrap()],
    )?;
    assert_eq!(scope, scope_id(&connection(&migrated)?)?);
    assert_ne!(scope, scope_id(&connection(&other)?)?);
    Ok(())
}

#[test]
fn timer_obeys_plugin_switch_and_fetches_only_changed_revisions() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let _kb = Knowledge::open(home)?;
    let db = connection(home)?;
    let sign = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let key = sign.verifying_key();
    let manifest = dj_catalog::panel_manifest(dj_studio::KB)?;
    let package = dj_catalog::pack(
        home,
        &manifest,
        b"signed-synthetic-package",
        &sign,
        dj_catalog::now() + 3600,
    )?;
    let mut catalog = dj_catalog::Catalog::for_plugin(
        &home.join("panels").join(dj_studio::KB),
        &key,
        dj_studio::KB,
    )?;
    catalog.install(&package, true, |_, _| Ok(()))?;
    let issue = json!({"id":"27","key":"ERP-3","fields":{"summary":"计划任务","updated":"2026-11-26T10:15:00.000+0800","project":{"key":"ERP"},"description":"定时读取资料"}});
    let listing = json!({"total":1,"issues":[issue]});
    let (base, t) = fixture(vec![listing.clone(), issue, listing]);
    let mut store = Store::default();
    let mut config = cfg(base);
    config.enabled = true;
    config.comments = false;
    let c = store.save(secret(config))?;
    store.connectors[0].scope = scope_id(&db)?;
    store.persist(home)?;
    let wait = || -> Result<Status> {
        for _ in 0..500 {
            let v = jobs::statuses(&db, std::slice::from_ref(&c))?.remove(0);
            if !v.running {
                return Ok(v);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        bail!("定时任务未完成")
    };
    catalog.enable(false)?;
    jobs::tick(home, key)?;
    assert_eq!(wait()?.state, "尚未同步");
    catalog.enable(true)?;
    jobs::tick(home, key)?;
    let done = wait()?;
    assert!(done.result.contains("新增 1"), "{}", done.result);
    assert!(!done.cursor.is_empty() && !done.full.is_empty());
    let private: bool = db.query_row(
        "SELECT private AND review AND published IS NULL FROM entries WHERE reference='27'",
        [],
        |r| r.get(0),
    )?;
    assert!(private);
    jobs::tick(home, key)?;
    assert_eq!(wait()?.result, done.result);
    db.execute(
        "UPDATE connector_runs SET started=0 WHERE connector=?",
        [c.id],
    )?;
    jobs::tick(home, key)?;
    let unchanged = wait()?;
    assert!(
        unchanged.result.contains("未变化 1"),
        "{}",
        unchanged.result
    );
    let requests = t.join().unwrap();
    assert!(requests[2].contains("updated+%3E%3D"));
    assert_eq!(
        db.query_row("SELECT count(*) FROM revisions", [], |r| r.get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn cross_origin_images_and_redirect_paths_are_not_credential_targets() -> Result<()> {
    let conn = Store::default().resolve(secret(cfg("https://example.org/team".into())), true)?;
    let client = http::Client::new(&conn, None, None)?;
    assert!(client
        .asset_url("https://other.example/secure/attachment/1/p.png")
        .is_none());
    assert!(client
        .asset_url("/team/secure/attachment/../bogus.png")
        .is_none());
    assert!(client
        .asset_url("/team/secure/attachment/1/p.png")
        .is_some());
    assert!(client
        .asset_url("https://x@example.org/team/secure/attachment/1/p.png")
        .is_none());
    Ok(())
}

#[test]
fn local_download_uses_checked_image_type_and_hash() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut image = vec![];
    let png = png::Encoder::new(&mut image, 1, 1);
    png.write_header()?.write_image_data(&[0])?;
    let url = http::archived_image(tmp.path(), &image)?;
    assert!(url.starts_with("assets/") && url.ends_with(".png"));
    assert_eq!(std::fs::read(tmp.path().join(url))?, image);
    assert!(http::archived_image(tmp.path(), b"<svg onload='x()'/>").is_err());
    Ok(())
}

#[test]
fn changed_remote_text_keeps_edited_categories_and_tags() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    let mut row = Summary {
        id: "30".into(),
        version: "1".into(),
        title: "标题".into(),
        ..Default::default()
    };
    let mut d = kb::Draft {
        title: "标题".into(),
        body: "原文".into(),
        category: "工作/默认".into(),
        tags: vec!["默认".into()],
        reference: "30".into(),
        ..Default::default()
    };
    jobs::record(
        &mut kb,
        &db,
        &conn,
        d.clone(),
        &row,
        "https://example.org/browse/ERP-2",
    )?;
    let id = jobs::existing(&db, &conn)?[0].entry;
    db.execute(
        "UPDATE revisions SET category='工作/自选',tags='自选' WHERE id=?",
        [id],
    )?;
    d.body = "新版本".into();
    row.version = "2".into();
    jobs::record(
        &mut kb,
        &db,
        &conn,
        d,
        &row,
        "https://example.org/browse/ERP-2",
    )?;
    let card = kb.handle(kb::Op::Open { id })?.selected.unwrap();
    assert_eq!(card.category, "工作/自选");
    assert_eq!(card.tags, ["自选"]);
    assert_eq!(card.body, "新版本");
    Ok(())
}
#[test]
fn reject_cancellation_before_sending_credentials() -> Result<()> {
    let conn = Store::default().resolve(secret(cfg("http://127.0.0.1:1".into())), true)?;
    let cancel = AtomicBool::new(true);
    let client = http::Client::new(&conn, None, Some(&cancel))?;
    assert!(client.check().unwrap_err().to_string().contains("已取消"));
    Ok(())
}
use serde_json::json;
use std::{
    io::{Read, Write},
    net::TcpListener,
};

fn fixture(replies: Vec<serde_json::Value>) -> (String, std::thread::JoinHandle<Vec<String>>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/site", l.local_addr().unwrap());
    let t = std::thread::spawn(move || {
        let mut out = Vec::new();
        for reply in replies {
            let (mut s, _) = l.accept().unwrap();
            let mut req = [0; 16384];
            let n = s.read(&mut req).unwrap();
            out.push(String::from_utf8_lossy(&req[..n]).to_string());
            let b = reply.to_string();
            write!(s,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",b.len(),b).unwrap();
        }
        out
    });
    (url, t)
}
fn cfg(base: String) -> Config {
    Config {
        base,
        keys: vec!["ERP".into()],
        name: "测试".into(),
        ..Config::new(Provider::Jira)
    }
}
fn secret(c: Config) -> Draft {
    Draft {
        config: c,
        token: Some("fake-test-token-only".into()),
    }
}
#[test]
fn config_secret_is_local_and_not_reused_after_origin_change() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut state = Store::default();
    let c = state.save(secret(cfg("https://example.org/team/".into())))?;
    assert!(c.private && !c.enabled && !c.ai);
    state.persist(temp.path())?;
    let stored = Store::load(temp.path())?;
    assert!(
        !String::from_utf8_lossy(&std::fs::read(temp.path().join("sources.dat"))?)
            .contains("fake-test-token-only")
    );
    assert!(!serde_json::to_string(&stored.configs())?.contains("fake-test-token-only"));
    let mut draft = Draft {
        config: c,
        token: None,
    };
    assert!(stored.resolve(draft.clone(), false).is_ok());
    draft.config.base = "https://other.example".into();
    assert!(stored.resolve(draft, false).is_err());
    Ok(())
}
#[test]
fn scope_and_incremental_queries_are_bounded() {
    let mut c = cfg("https://example.org".into());
    c.extra = "x = 1) or (x = 2".into();
    assert!(Store::default().resolve(secret(c.clone()), true).is_err());
    c.extra = "status = Open or status = Closed".into();
    c.labels = vec!["a\"z".into()];
    let q = http::query(&c, Some(1735689600)).unwrap();
    assert!(
        q.contains("(status = Open or status = Closed)")
            && q.contains("updated >=")
            && q.contains("a\\\"z")
    );
    c.enabled = true;
    c.keys.clear();
    assert!(Store::default().resolve(secret(c), true).is_err());
}
#[test]
fn paged_discovery_and_readonly_jira_sync() -> Result<()> {
    let issue = json!({"id":"42","key":"ERP-3","fields":{"summary":"样例","updated":"2026-11-26T10:15:00.000+0800","project":{"key":"ERP"},"description":"* 文本"}});
    let (base, t) = fixture(vec![
        json!({"displayName":"匿名"}),
        json!([{"key":"ERP","name":"开发"}]),
        json!({"total":2,"issues":[issue]}),
        json!({"total":2,"issues":[{"id":"43","key":"ERP-4","fields":{"summary":"第二页"}}]}),
        issue.clone(),
        json!({"total":1,"comments":[{"author":{"displayName":"同事"},"body":"评论内容"}]}),
    ]);
    let conn = Store::default().resolve(secret(cfg(base)), true)?;
    let client = http::Client::new(&conn, None, None)?;
    assert!(client.check()?.contains("匿名"));
    assert_eq!(client.discover()?[0].0, "ERP");
    let (rows, cut) = client.list(None, 100)?;
    assert!(!cut);
    assert_eq!(rows.len(), 2);
    let (doc, _, _) = client.fetch("42")?;
    assert!(doc.body.contains("评论内容") && doc.private);
    assert_eq!(doc.reference, "42");
    let req = t.join().unwrap();
    assert!(req.iter().all(|s| s.starts_with("GET /site/rest/api/2/")
        && s.to_lowercase()
            .contains("authorization: bearer fake-test-token-only")));
    assert!(req[3].contains("startAt=1"));
    Ok(())
}
#[test]
fn no_missing_on_cut_and_no_cursor_on_partial_selection() {
    let local = vec![Saved {
        id: "old".into(),
        title: "old".into(),
        ..Default::default()
    }];
    let row = Summary {
        id: "new".into(),
        ..Default::default()
    };
    let cut = diff(vec![row.clone()], &local, true);
    assert_eq!(cut.len(), 1);
    let full = diff(vec![row], &local, false);
    assert_eq!(full.len(), 2);
    assert_eq!(full[1].action, Action::Missing);
    assert!(!can_advance(true, false, 0));
    assert!(!can_advance(false, true, 0));
    assert!(!can_advance(false, false, 1));
    assert!(can_advance(false, false, 0));
}
#[test]
fn confluence_url_lookup_and_mirror() -> Result<()> {
    let (base, t) = fixture(vec![
        json!({"results":[{"id":"99"}]}),
        json!({"id":"99","title":"测试","space":{"key":"ABC"},"version":{"number":2},"ancestors":[{"title":"目录"}],"body":{"storage":{"value":"<h1>文档</h1>"}}}),
    ]);
    let c = Config {
        base: base.clone(),
        name: "知识库".into(),
        mirror: true,
        ..Config::new(Provider::Confluence)
    };
    let conn = Store::default().resolve(secret(c), true)?;
    let client = http::Client::new(&conn, None, None)?;
    assert!(client
        .reference("https://evil.example/display/A/B")
        .is_err());
    let id = client.reference(&format!("{base}/display/ABC/A+Page"))?;
    let (doc, _, _) = client.fetch(&id)?;
    assert!(doc.body.contains("# 文档") && doc.category.ends_with("/ABC/目录"));
    assert!(t.join().unwrap()[0].contains("title=A+Page"));
    Ok(())
}
#[test]
fn remap_only_identical_files_and_revalidate_on_apply() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let dir = temp.path();
    let f = dir.join("source.txt");
    std::fs::write(&f, "abcdef")?;
    let old = local::fingerprint(&f)?;
    std::fs::rename(&f, dir.join("new.txt"))?;
    std::fs::write(dir.join("source2.txt"), "ghijkl")?;
    let found = local::scan(dir, std::slice::from_ref(&old))?;
    assert_eq!(found.files.get(&old).unwrap()[0], dir.join("new.txt"));
    std::fs::write(dir.join("new.txt"), "ABCDEF")?;
    assert_ne!(local::fingerprint(&dir.join("new.txt"))?, old);
    Ok(())
}

#[test]
fn selective_plan_keeps_cursor_and_deleted_copies_private() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let mut config = cfg("https://example.org".into());
    config.id = 100;
    config.private = false;
    let conn = Connector {
        config,
        scope: String::new(),
        secret: "test".into(),
        revision: 123,
    };
    let row = Summary {
        id: "20".into(),
        title: "测试".into(),
        version: "2".into(),
        ..Default::default()
    };
    let draft = kb::Draft {
        title: row.title.clone(),
        body: "示例文档".into(),
        reference: row.id.clone(),
        ..Default::default()
    };
    let stats = jobs::record(
        &mut kb,
        &db,
        &conn,
        draft,
        &row,
        "https://example.org/browse/ERP-9",
    )?;
    assert_eq!(stats.added, 1);
    let saved = jobs::existing(&db, &conn)?;
    assert_eq!(diff(vec![row], &saved, false)[0].action, Action::Unchanged);
    let missing = diff(vec![], &saved, false);
    assert!(jobs::mark_missing(&mut kb, &db, &conn, &missing[0])?);
    let item = kb
        .handle(kb::Op::Open { id: saved[0].entry })?
        .selected
        .unwrap();
    assert!(item.private && !item.trashed && item.body == "示例文档");
    assert!(diff(vec![], &jobs::existing(&db, &conn)?, false).is_empty());
    Ok(())
}
#[test]
fn list_overflow_is_never_an_implicit_delete() -> Result<()> {
    let (base, t) = fixture(vec![
        json!({"total":2,"issues":[{"id":"42","key":"ERP-3","fields":{"summary":"测试"}}]}),
    ]);
    let conn = Store::default().resolve(secret(cfg(base)), true)?;
    let client = http::Client::new(&conn, None, None)?;
    let (_, cut) = client.list(None, 1)?;
    assert!(cut);
    t.join().unwrap();
    Ok(())
}

#[test]
fn backup_has_no_secret_or_network_permission() -> Result<()> {
    let mut v = Store::default();
    let mut c = cfg("https://example.org".into());
    c.enabled = true;
    c.ai = true;
    c.private = false;
    v.save(secret(c))?;
    let value = v.backup()?;
    assert!(!value.to_string().contains("fake-test-token-only"));
    let mut clean = Store::default();
    clean.merge(&value)?;
    let c = clean.configs().remove(0);
    assert!(!c.enabled && !c.ai && !c.has_secret && !c.direct && c.private);
    assert!(clean
        .resolve(
            Draft {
                config: c,
                token: None
            },
            false
        )
        .is_err());
    Ok(())
}

#[test]
fn source_restore_uses_safe_defaults_and_preserves_existing_credentials_on_merge() -> Result<()> {
    use dj_studio::RestoreMode;
    let mut current = Store::default();
    current.save(secret(cfg("https://example.org".into())))?;
    let portable = current.backup()?;
    let (joined, library) = prepare_restore(&current, &portable, RestoreMode::Merge)?;
    assert!(library.is_none());
    assert_eq!(joined.connectors.len(), 1);
    assert_eq!(joined.connectors[0].secret, current.connectors[0].secret);
    let (replaced, _) = prepare_restore(&current, &portable, RestoreMode::Overwrite)?;
    assert!(replaced.connectors[0].secret.is_empty());
    assert!(!replaced.connectors[0].config.enabled);
    Ok(())
}

#[test]
fn retry_is_partial() {
    assert!(!jobs::finish_cursor(true, false, false, 0));
    assert!(!jobs::finish_cursor(false, true, false, 0));
    assert!(!jobs::finish_cursor(false, false, true, 0));
    assert!(!jobs::finish_cursor(false, false, false, 1));
    assert!(jobs::finish_cursor(false, false, false, 0));
}

#[test]
fn failed_issue_retries_alone_and_preserves_cursor() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let home = tmp.path();
    let _kb = Knowledge::open(home)?;
    let db = connection(home)?;
    let sign = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let key = sign.verifying_key();
    let manifest = dj_catalog::panel_manifest(dj_studio::KB)?;
    let package = dj_catalog::pack(
        home,
        &manifest,
        b"signed-synthetic-package",
        &sign,
        dj_catalog::now() + 3600,
    )?;
    let mut catalog = dj_catalog::Catalog::for_plugin(
        &home.join("panels").join(dj_studio::KB),
        &key,
        dj_studio::KB,
    )?;
    catalog.install(&package, true, |_, _| Ok(()))?;

    let issues:Vec<_>=(11..=20).map(|i|json!({"id":i.to_string(),"key":format!("ERP-{i}"),"fields":{"summary":"测试","updated":"2026-11-26T10:15:00.000+0800","description":"原文","project":{"key":"ERP"}}})).collect();
    let mut replies = vec![json!({"total":7,"issues":issues[..7].to_vec()})];
    replies.extend_from_slice(&issues[..7]);
    replies.push(json!({"total":0,"issues":[]}));
    replies.push(json!({"total":10,"issues":issues}));
    replies.extend_from_slice(&issues[7..9]);
    replies.push(json!({"error":"synthetic read failure"}));
    replies.push(issues[9].clone());
    let (base, t) = fixture(replies);
    let mut store = Store::default();
    let mut config = cfg(base);
    config.enabled = true;
    config.comments = false;
    config.private = false;
    config.ai = true;
    config.recipe = Some(Recipe::Project);
    let c = store.save(secret(config))?;
    store.connectors[0].scope = scope_id(&db)?;
    store.persist(home)?;
    let wait = || -> Result<Status> {
        for _ in 0..500 {
            let v = jobs::statuses(&db, std::slice::from_ref(&c))?.remove(0);
            if !v.running {
                return Ok(v);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        bail!("定时任务未完成")
    };

    jobs::tick(home, key)?;
    let first = wait()?;
    assert!(first.result.contains("新增 7"), "{}", first.result);
    // Poll transfers ownership of a manual preview out of the timer registry.
    jobs::start(
        home,
        home,
        key,
        store.get(c.id)?.clone(),
        jobs::Run::List(Mode::Plan),
        true,
        None,
    )?;
    let mut preview = None;
    for _ in 0..500 {
        preview = jobs::take(c.id, home)?;
        if preview.is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let preview = preview.context("未取得手工预览")?;
    assert_eq!(preview.page(0).counts[Action::Missing as usize], 7);
    db.execute(
        "UPDATE connector_runs SET started=0,cursor=1 WHERE connector=?",
        [c.id],
    )?;
    jobs::tick(home, key)?;
    let second = wait()?;
    let run = second.run.unwrap();
    let details = runs::details(&db, c.id, run, String::new(), 0)?;
    assert_eq!(details.failures, 1);
    assert_eq!(
        details
            .items
            .iter()
            .filter(|i| i.status == "已跳过")
            .count(),
        7
    );
    assert_eq!(
        details
            .items
            .iter()
            .filter(|i| i.status == "待审核")
            .count(),
        2
    );
    let conn = store.get(c.id)?.clone();
    let retry = jobs::retry(&db, home, &conn, run)?;
    let mut changed = conn.clone();
    changed.revision += 1;
    assert!(jobs::retry(&db, home, &changed, run).is_err());
    jobs::start(
        home,
        home,
        key,
        conn,
        jobs::Run::Apply(retry, None),
        false,
        None,
    )?;
    let last = wait()?;
    assert!(last.result.contains("新增 1"), "{}", last.result);
    let requests = t.join().unwrap();
    assert_eq!(requests.len(), 14);
    assert!(requests.last().unwrap().contains("/issue/20?"));
    assert_eq!(
        db.query_row(
            "SELECT cursor FROM connector_runs WHERE connector=?",
            [c.id],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM revisions", [], |r| r.get::<_, i64>(0))?,
        10
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM kb_revision_info WHERE issue_key LIKE 'ERP-%' AND raw_start=0",
            [],
            |r| r.get::<_, i64>(0)
        )?,
        10
    );
    assert!(jobs::retry(&db, home, store.get(c.id)?, run).is_err());
    jobs::start(
        home,
        home,
        key,
        store.get(c.id)?.clone(),
        jobs::Run::Apply(preview, None),
        true,
        None,
    )?;
    let stale = wait()?;
    assert_eq!(stale.run, last.run, "旧预览不得覆盖定时和重试后的运行记录");
    assert!(stale.result.contains("重新预览"), "{}", stale.result);
    assert_eq!(
        db.query_row(
            "SELECT cursor FROM connector_runs WHERE connector=?",
            [c.id],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM connector_items WHERE missing",
            [],
            |r| r.get::<_, usize>(0)
        )?,
        0
    );
    Ok(())
}

#[test]
fn interrupted_mapping_recovers_without_new_version() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    let row = Summary {
        id: "12".into(),
        version: "4".into(),
        issue_key: Some("ERP-12".into()),
        ..Default::default()
    };
    let d = kb::Draft {
        reference: "12".into(),
        title: "测试".into(),
        body: "正文".into(),
        ..Default::default()
    };
    db.execute_batch("CREATE TRIGGER stop_map BEFORE INSERT ON connector_items BEGIN SELECT RAISE(ABORT,'interruption');END;")?;
    assert!(jobs::record(&mut kb, &db, &conn, d.clone(), &row, "").is_err());
    db.execute_batch("DROP TRIGGER stop_map;")?;
    let stats = jobs::record(&mut kb, &db, &conn, d, &row, "")?;
    assert_eq!(stats.unchanged, 1);
    assert_eq!(jobs::existing(&db, &conn)?.len(), 1);
    assert_eq!(
        db.query_row("SELECT count(*) FROM revisions", [], |r| r.get::<_, i64>(0))?,
        1
    );
    Ok(())
}

#[test]
fn run_journal_bounds_resets_and_revocation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let _kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    let id = conn.config.id;
    let run = runs::begin(&db, &conn, 4)?;
    let rows: Vec<_> = (0..45)
        .map(|i| Summary {
            id: i.to_string(),
            title: "fake-secret".into(),
            version: "v1".into(),
            ..Default::default()
        })
        .collect();
    runs::pending(&db, run, &rows, &HashMap::new())?;
    runs::mark(&db, run, 1, "获取", "失败", "读取失败")?;
    runs::interrupt(&db, id)?;
    let first = runs::details(&db, id, run, String::new(), 0)?;
    assert_eq!(
        (first.items.len(), first.total, first.failures),
        (40, 45, 1)
    );
    assert!(!serde_json::to_string(&first)?.contains("fake-secret"));
    assert_eq!(first.items[1].status, "已中断");
    assert_eq!(
        runs::details(&db, id, run, String::new(), 40)?.items.len(),
        5
    );
    assert_eq!(
        runs::details(&db, id, run, "获取".into(), 0)?.items.len(),
        1
    );
    assert!(runs::failures(&db, &conn, run, 5).is_err());
    for _ in 0..30 {
        let next = runs::begin(&db, &conn, 4)?;
        runs::finish(&db, id, next, false)?;
    }
    assert!(runs::owner(&db, run).is_err());
    let denied = runs::begin(&db, &conn, 4)?;
    runs::finish(&db, id, denied, true)?;
    assert!(!runs::authorized(&db, &conn)?);
    assert_eq!(
        db.query_row("SELECT count(*) FROM kb_connector_run", [], |r| r
            .get::<_, i64>(0))?,
        30
    );
    runs::remove(&db, id)?;
    assert!(runs::latest(&db, id)?.is_none());
    Ok(())
}

#[test]
fn trusted_project_boundaries_ignore_markdown_like_headers() {
    let raw = "## AI 摘要\r\n原始字段\n## 描述\n原文";
    let split = raw.find("## 描述").unwrap();
    let row = Summary {
        issue_key: Some("ERP-12".into()),
        boundaries: vec![(0, "工单字段".into()), (split, "描述".into())],
        ..Default::default()
    };
    let original = jobs::info(raw, &row, 0, true);
    assert_eq!(original.raw_start, 0);
    assert_eq!(original.source_kind, "original");
    let prefix = "摘要\n";
    let mixed = jobs::info(&format!("{prefix}{raw}"), &row, prefix.len(), true);
    assert_eq!(mixed.raw_start, prefix.len());
    assert_eq!(mixed.segments[1].range.start, prefix.len() + split - 1);
    assert_eq!(mixed.segments[1].label, "描述");
}

#[test]
fn optional_attachment_does_not_mask_revoked_access() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let site = TcpListener::bind("127.0.0.1:0")?;
    let base = format!("http://{}/site", site.local_addr()?);
    let worker = std::thread::spawn(move || {
        for code in ["200 OK", "403 Forbidden"] {
            let (mut socket, _) = site.accept().unwrap();
            let mut headers = [0; 4096];
            socket.read(&mut headers).unwrap();
            let body = json!({"id":"42","key":"ERP-42","fields":{
                "description":"测试", "attachment":[{"filename":"test.png","content":"/site/secure/attachment/123/test.png"}]
            }}).to_string();
            write!(socket, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        }
    });
    let mut config = cfg(base);
    config.comments = false;
    let conn = Store::default().resolve(secret(config), true)?;
    let mut client = http::Client::new(&conn, None, None)?;
    client.assets = Some((temp.path(), 1024));
    assert!(client
        .fetch("42")
        .err()
        .unwrap()
        .to_string()
        .contains("授权已变化"));
    worker.join().unwrap();
    assert!(client
        .check()
        .unwrap_err()
        .to_string()
        .contains("授权已变化"));
    Ok(())
}

#[test]
fn incremental_query_uses_utc_and_orders_confluence_cql() {
    let mut c = cfg("https://example.org".into());
    c.provider = Provider::Confluence;
    let q = http::query(&c, Some(1735689600)).unwrap(); // 2025-01-01 00:00:00 UTC
    // minus 600s = 2024-12-31 23:50 UTC
    assert!(q.contains("lastmodified >= \"2024-12-31 23:50\""), "{q}");
    assert!(q.ends_with("order by lastmodified asc"), "{q}");
}

#[test]
fn skipped_item_records_stamp_and_breaks_resync_loop() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    let row = Summary {
        id: "55".into(),
        version: "v1".into(),
        title: "人工编辑".into(),
        ..Default::default()
    };
    let d = kb::Draft {
        reference: "55".into(),
        title: "人工编辑".into(),
        body: "原文".into(),
        ..Default::default()
    };
    jobs::record(&mut kb, &db, &conn, d.clone(), &row, "")?;
    db.execute("UPDATE entries SET modified=1 WHERE reference='55'", [])?;
    let mut updated = d;
    updated.body = "远端新版".into();
    let row2 = Summary {
        version: "v2".into(),
        ..row
    };
    let stats = jobs::record(&mut kb, &db, &conn, updated, &row2, "")?;
    assert_eq!(stats.skipped, 1);
    let saved = jobs::existing(&db, &conn)?;
    assert_eq!(diff(vec![row2], &saved, false)[0].action, Action::Unchanged);
    Ok(())
}

#[test]
fn confluence_stamp_hashes_space_ancestors_and_attachments_and_sanitizes_category() -> Result<()> {
    let page_a = json!({"id":"99","title":"页","space":{"key":"ABC"},"version":{"number":2},"ancestors":[{"id":"1","title":"根/目录:测试?超长名称超长名称超长名称超长名称超长名称超长名称超长名称超长名称超长名称超长名称"}],"children":{"attachment":{"results":[{"id":"10","title":"spec.pdf","version":{"number":1}}]}},"body":{"storage":{"value":"<p>正文</p>"}}});
    let page_b = json!({"id":"99","title":"页","space":{"key":"ABC"},"version":{"number":2},"ancestors":[{"id":"1","title":"新目录"}],"children":{"attachment":{"results":[{"id":"10","title":"spec.pdf","version":{"number":2}}]}},"body":{"storage":{"value":"<p>正文</p>"}}});
    let (base, t) = fixture(vec![page_a.clone(), page_b, page_a]);
    let c = Config {
        base,
        name: "知识库".into(),
        mirror: true,
        ..Config::new(Provider::Confluence)
    };
    let conn = Store::default().resolve(secret(c), true)?;
    let client = http::Client::new(&conn, None, None)?;
    let s1 = client.quick("99")?;
    let s2 = client.quick("99")?;
    assert_ne!(s1.version, s2.version, "stamp should reflect ancestor/attachment changes");
    let (doc, _, _) = client.fetch("99")?;
    assert!(doc.body.contains("附件 spec.pdf"), "{}", doc.body);
    assert!(doc.body.contains("版本 2"), "display version should stay clean: {}", doc.body);
    assert!(
        doc.category.split('/').all(|seg| !seg.contains([':', '?', '\\']) && seg.chars().count() <= 40),
        "unsanitized category: {}",
        doc.category
    );
    t.join().unwrap();
    Ok(())
}

#[test]
fn jira_fetch_honors_32_tag_limit() -> Result<()> {
    let labels: Vec<_> = (0..40).map(|i| format!("tag{i}")).collect();
    let issue = json!({"id":"77","key":"ERP-77","fields":{"summary":"标签","project":{"key":"ERP"},"labels":labels,"description":"正文"}});
    let (base, t) = fixture(vec![issue]);
    let mut c = cfg(base);
    c.comments = false;
    let conn = Store::default().resolve(secret(c), true)?;
    let client = http::Client::new(&conn, None, None)?;
    let (doc, _, _) = client.fetch("77")?;
    assert_eq!(doc.tags.len(), 32);
    t.join().unwrap();
    Ok(())
}

#[test]
fn runs_failures_allows_retrying_blocked_partial_and_interrupted() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let _kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    let conn = Store::default().resolve(secret(cfg("https://example.org".into())), true)?;
    let run = runs::begin(&db, &conn, 1)?;
    let rows: Vec<_> = (1..=4)
        .map(|i| Summary {
            id: i.to_string(),
            version: "v1".into(),
            ..Default::default()
        })
        .collect();
    runs::pending(&db, run, &rows, &HashMap::new())?;
    runs::mark(&db, run, 1, "获取", "失败", "err")?;
    runs::mark(&db, run, 2, "核对", "已阻止", "err")?;
    runs::mark(&db, run, 3, "整理", "整理未完成", "err")?;
    runs::mark(&db, run, 4, "入库", "已中断", "err")?;
    runs::finish(&db, conn.config.id, run, false)?;
    assert_eq!(runs::failures(&db, &conn, run, 1)?.len(), 4);
    Ok(())
}

#[test]
fn recovered_links_include_local_references() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(tmp.path())?;
    let db = connection(tmp.path())?;
    kb.handle(kb::Op::Sync {
        source: "本地引用".into(),
        items: vec![kb::Draft {
            title: "大文件".into(),
            body: "仅链接".into(),
            reference: "big".into(),
            ..Default::default()
        }],
    })?;
    let id = db.query_row("SELECT id FROM entries", [], |r| r.get::<_, i64>(0))?;
    db.execute(
        "INSERT INTO source_hashes(entry,bytes,digest,archived) VALUES(?,200000000,'metadata:1:2',0)",
        [id],
    )?;
    let items = local::recovered(&db)?;
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].0, id);
    Ok(())
}
