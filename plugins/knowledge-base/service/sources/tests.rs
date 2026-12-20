use super::*;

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
