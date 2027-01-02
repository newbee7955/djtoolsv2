use super::*;

#[test]
fn model_confirmation_rechecks_current_settings_before_dispatch() -> Result<()> {
    use dj_studio::ai::{Provider, Roles};
    let temp = tempfile::tempdir()?;
    let root = temp.path();
    let path = root.join(dj_profile::MODELS);
    let provider = Provider {
        id: "mock".into(),
        model: "before".into(),
        base_url: "http://127.0.0.1".into(),
        vision: true,
        ..Default::default()
    };
    let roles = Roles {
        chat: provider.id.clone(),
        ..Default::default()
    };
    let binding = dj_studio::selection(&provider);
    let mut config = serde_json::json!({"providers": [{"provider": provider}], "roles": roles});
    vault::save(&path, &config)?;
    let cached = crate::ai::Service::public_view(root)?;
    for scene in ["vision-ingest", "classify"] {
        check_capture_model(root, root, &cached, scene, &binding)?;
    }
    config["providers"][0]["provider"]["model"] = "after".into();
    vault::save(&path, &config)?;
    for scene in ["vision-ingest", "classify"] {
        assert!(check_capture_model(root, root, &cached, scene, &binding).is_err());
    }
    Ok(())
}

fn capture_studio() -> Result<(tempfile::TempDir, Studio)> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("profile");
    fs::create_dir(&root)?;
    let studio = Studio::new(
        &root,
        "capture-test",
        &temp.path().join("bundle"),
        dj_native::public_key()?,
    )?;
    studio.kb.portable_library()?;
    Ok((temp, studio))
}

// Link-only captures exercise the real writer without requiring a bundled text worker.
fn save_test_link(s: &mut Studio, index: usize) -> Result<()> {
    let meta = Metadata::default();
    s.process(index, None, None, None, &meta)?;
    let trial = s.scan.preview.take().context("missing link trial")?;
    let result = s
        .read_document(index, None, None, None, &meta, Some((&trial, true)))?
        .context("missing link")?;
    s.record_outcome(index, &meta, Ok(result))?;
    Ok(())
}

#[test]
fn capture_log_failure_rolls_back_file_and_quick_capture() -> Result<()> {
    let (temp, mut studio) = capture_studio()?;
    let path = temp.path().join("atomic.unknown");
    fs::write(&path, "first version")?;
    let input = || vec![path.to_string_lossy().into_owned()];
    studio.scan.collect(&studio.home, input())?;
    let db = database(&studio.home)?;
    let deny = "CREATE TRIGGER deny_log BEFORE INSERT ON capture_log
                BEGIN SELECT RAISE(ABORT,'test log unavailable'); END";
    let meta = Metadata::default();
    db.execute_batch(deny)?;
    assert!(save_test_link(&mut studio, 0).is_err());
    assert!(studio
        .record_text("text".into(), "body".into(), false, "剪贴板", &meta)
        .is_err());
    for table in ["entries", "revisions", "capture_log"] {
        let n: i64 = db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
        assert_eq!(n, 0, "{table}");
    }
    db.execute_batch("DROP TRIGGER deny_log")?;
    save_test_link(&mut studio, 0)?;
    let job = jobs(&db)?.remove(0);
    assert!(job.undo && job.entry.is_some());
    fs::write(path.as_path(), "modified version")?;
    studio.scan.collect(&studio.home, input())?;
    db.execute_batch(deny)?;
    assert!(save_test_link(&mut studio, 0).is_err());
    assert_eq!(jobs(&db)?.len(), 1);
    assert!(jobs(&db)?[0].undo, "failed update changed the head");
    db.execute_batch("DROP TRIGGER deny_log")?;
    save_test_link(&mut studio, 0)?;
    let history = jobs(&db)?;
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].entry, job.entry);
    assert!(history[0].version > job.version && history[0].undo);
    Ok(())
}

#[test]
fn reselect_directory_replaces_its_subtree_and_keeps_siblings() -> Result<()> {
    let (temp, studio) = capture_studio()?;
    let dir = temp.path().join("docs");
    let other = temp.path().join("docs2");
    fs::create_dir_all(dir.join("nested"))?;
    fs::create_dir(&other)?;
    let change = dir.join("nested/a.md");
    let old = dir.join("b.md");
    let keep = other.join("c.md");
    fs::write(&change, "old")?;
    fs::write(&old, "deleted")?;
    fs::write(&keep, "unrelated")?;
    let mut scan = Scan::default();
    let request = || vec![dir.to_string_lossy().into_owned()];
    scan.collect(&studio.home, request())?;
    scan.collect(&studio.home, vec![keep.to_string_lossy().into_owned()])?;
    fs::write(&change, "new")?;
    fs::remove_file(&old)?;
    fs::write(dir.join("d.md"), "additional")?;
    assert_eq!(
        scan.collect(&studio.home, request())?,
        api::Queued::Batch { start: 1 }
    );
    assert_eq!(scan.files.len(), 3);
    assert_eq!(scan.files[0].path, keep);
    assert!(scan.files.iter().any(|f| f.path == change));
    for f in &scan.files {
        f.check()?;
    }
    Ok(())
}

#[test]
fn reselect_duplicate_keeps_one_candidate_until_persisted() -> Result<()> {
    let (temp, mut s) = capture_studio()?;
    let a = temp.path().join("a.unknown");
    let b = temp.path().join("b.unknown");
    fs::write(&a, "same")?;
    fs::write(&b, "same")?;
    let path = |p: &Path| p.to_string_lossy().into_owned();
    s.scan.collect(&s.home, vec![path(&a), path(&b)])?;
    for file in [&a, &b] {
        assert_eq!(
            s.scan.collect(&s.home, vec![path(file)])?,
            api::Queued::File(1)
        );
        assert!(s.scan.files[0].card.duplicate && !s.scan.files[1].card.duplicate);
        assert_eq!(s.scan.files[1].path, *file);
    }
    save_test_link(&mut s, 1)?;
    s.scan.collect(&s.home, vec![path(&a)])?;
    assert!(s
        .scan
        .files
        .iter()
        .all(|f| f.card.blocked || f.card.duplicate));
    Ok(())
}

#[test]
fn failed_explorer_scan_preserves_request_and_previous_selection() -> Result<()> {
    let (temp, mut s) = capture_studio()?;
    let file = temp.path().join("candidate.md");
    fs::write(&file, "original")?;
    let input = || vec![file.to_string_lossy().into_owned()];
    s.scan.collect(&s.home, input())?;
    let original = s.scan.token;
    shell::queue(&s.root, input())?;
    let db = database(&s.home)?;
    db.execute_batch("ALTER TABLE capture_log RENAME COLUMN done TO unavailable")?;
    assert!(s.receive_queue().is_err());
    assert_eq!(s.scan.token, original);
    assert_eq!(s.scan.files.len(), 1);
    db.execute_batch("ALTER TABLE capture_log RENAME COLUMN unavailable TO done")?;
    s.receive_queue()?;
    assert_ne!(s.scan.token, original);
    assert_eq!(fs::read_dir(s.root.join("inbox"))?.count(), 0);
    Ok(())
}

#[test]
fn cancelled_explorer_scan_can_resume_without_replacing_the_old_preview() -> Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        sync::{atomic::AtomicBool, Arc, Mutex},
    };
    let (temp, mut s) = capture_studio()?;
    let old = temp.path().join("old.md");
    let next = temp.path().join("next.md");
    fs::write(&old, "previous")?;
    fs::write(&next, "incoming")?;
    s.scan
        .collect(&s.home, vec![old.to_string_lossy().into_owned()])?;
    let token = s.scan.token;
    shell::queue(&s.root, vec![next.to_string_lossy().into_owned()])?;
    // Supply a real request-scoped cancellation token, with a disposable sink.
    let mut reader =
        Command::new(PathBuf::from(std::env::var("SystemRoot")?).join("System32/more.com"))
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
    let cancelled = {
        let pipe = Arc::new(Mutex::new(reader.stdin.take().unwrap()));
        let stop = Arc::new(AtomicBool::new(true));
        let _request = crate::progress::Guard::start(&pipe, &stop, false);
        s.receive_queue()
    };
    reader.wait()?;
    assert!(cancelled
        .err()
        .is_some_and(|e| e.to_string().contains("已取消")));
    assert_eq!(s.scan.token, token);
    assert_eq!(s.scan.files[0].path, old);
    assert_eq!(shell::pending(&s.root)?.paths.len(), 1);
    s.receive_queue()?;
    assert_eq!(s.scan.files[1].path, next);
    assert!(shell::pending(&s.root)?.paths.is_empty());
    Ok(())
}

#[test]
fn processing_another_file_discards_settings_preview() -> Result<()> {
    let (temp, mut studio) = capture_studio()?;
    let sample = temp.path().join("sample.unknown");
    let file = temp.path().join("next.png");
    fs::write(&sample, b"trial")?;
    fs::write(&file, b"first")?;
    studio.scan.collect(
        &studio.home,
        vec![
            sample.to_string_lossy().into(),
            file.to_string_lossy().into(),
        ],
    )?;
    let input = dj_studio::processing::PreviewInput {
        category: "工作".into(),
        private: false,
        once: None,
    };
    studio.preview_file(studio.scan.token, 0, input, true, None, None)?;
    assert!(studio.scan.preview.is_some());
    fs::write(&file, b"changed")?;
    studio.process(1, None, None, None, &Metadata::default())?;
    assert!(
        studio.scan.preview.is_none(),
        "旧的设置试跑不应阻塞批量队列"
    );
    Ok(())
}

#[test]
fn sensitive_destination_is_private_in_preview() -> Result<()> {
    let (temp, mut studio) = capture_studio()?;
    let path = temp.path().join("sample.unknown");
    fs::write(&path, b"sample")?;
    studio
        .scan
        .collect(&studio.home, vec![path.to_string_lossy().into()])?;
    let input = dj_studio::processing::PreviewInput {
        category: "-----BEGIN PRIVATE KEY-----".into(),
        private: false,
        once: None,
    };
    studio.preview_file(studio.scan.token, 0, input, false, None, None)?;
    assert!(studio.scan.preview.as_ref().unwrap().view.private);
    Ok(())
}

#[test]
fn damaged_image_waits_for_link_confirmation_without_writing() -> Result<()> {
    let (temp, mut studio) = capture_studio()?;
    let path = temp.path().join("broken.png");
    fs::write(&path, b"invalid image")?;
    studio
        .scan
        .collect(&studio.home, vec![path.to_string_lossy().into()])?;
    let meta = Metadata {
        tags: vec!["资料".into()],
        classify: Some("must-not-send".into()),
        ..Default::default()
    };
    studio.process(0, Some(true), None, Some(("工作".into(), false)), &meta)?;
    let trial = studio
        .scan
        .preview
        .as_ref()
        .context("解析失败应等待用户确认")?;
    assert_eq!(trial.view.status, Status::Failed);
    assert_eq!(trial.view.category, "工作");
    assert_eq!(trial.view.archive, Some(true));
    assert!(trial.view.from_confirmation && trial.metadata.classify.is_none());
    assert_eq!(trial.metadata.tags, meta.tags);
    assert!(!studio.scan.files[0].card.blocked);
    let db = database(&studio.home)?;
    for table in ["capture_log", "entries", "revisions", "vectors"] {
        assert_eq!(
            db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r
                .get::<_, usize>(0))?,
            0
        );
    }
    assert!(!studio.home.join("assets").exists());
    Ok(())
}

#[test]
fn preview_scope_resets_even_if_the_library_was_copied() {
    let first = Scan::default();
    let restored = Scan::default();
    assert_ne!(first.token, 0);
    assert!(first.matches(first.token));
    assert!(!restored.matches(first.token));
    assert!(!restored.matches(0));
}
#[test]
fn structured_sync_reuses_sheet_positions() -> Result<()> {
    let raw=serde_json::json!({"status":"text","text":"甲\n乙\n","groups":[[0,4,"表 · 第 7 行"],[4,8,"表 · 第 8 行"]]}).to_string();
    let (text, groups) = structured(&raw)?;
    assert_eq!(groups[1].label, "表 · 第 8 行");
    assert_eq!(&text[groups[1].range.clone()], "乙\n");
    assert!(structured(r#"{"status":"text","text":"甲","groups":[[0,1,"越界"]]}"#).is_err());
    assert!(structured(r#"{"status":"empty","reason":"需 OCR"}"#).is_err());
    Ok(())
}
#[test]
fn preview_is_bounded() -> Result<()> {
    use super::preview::*;
    use dj_studio::processing::{Recipe, Status};
    assert!(needs_confirmation(Recipe::Document, false));
    assert!(needs_confirmation(Recipe::Legacy, true));
    assert!(!needs_confirmation(Recipe::Legacy, false));
    assert!(samples(0).is_empty());
    assert_eq!(samples(1), vec![0]);
    assert_eq!(samples(2), vec![0, 1]);
    assert_eq!(samples(10000), vec![0, 5000, 9999]);
    let d = tempfile::tempdir()?;
    let root = d.path().join("library");
    let mut k = Knowledge::open(&root)?;
    let db = database(&root)?;
    let path = d.path().join("demo.md");
    let body = format!("# 政策\n{}\n# 标题\n中间\n# 末尾\n末", "条".repeat(801));
    fs::write(&path, &body)?;
    let mut scan = Scan::default();
    scan.collect(&root, vec![path.to_string_lossy().into()])?;
    let counts = || -> Result<Vec<i64>> {
        ["entries", "revisions", "chunks", "vectors", "capture_log"]
            .iter()
            .map(|t| Ok(db.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get(0))?))
            .collect()
    };
    let before = counts()?;
    let result = parse(&scan.files[0], Recipe::Document, |ext, _| {
        assert_eq!(ext, "k2:txt");
        Ok(serde_json::json!({"status":"text","text":body,"groups":[]}).to_string())
    })?;
    assert_eq!(result.status, Status::Text);
    assert_eq!(result.segments, dj_knowledge::segments::document(&body));
    assert_eq!(result.samples().len(), 3);
    assert!(result
        .samples()
        .iter()
        .all(|(_, s)| s.chars().count() <= 300));
    assert_eq!(counts()?, before);
    assert!(!root.join("assets").exists());
    let draft = kb::Draft {
        body: body.clone(),
        reference: "doc.md".into(),
        title: "政策".into(),
        ..Default::default()
    };
    let info = dj_knowledge::RevisionInfo {
        segments: result.segments.clone(),
        ..Default::default()
    };
    k.sync_with_info("本地文件", vec![(draft.clone(), info.clone())])?;
    let id = k.by_source("本地文件", "doc.md")?.unwrap().id;
    assert_eq!(counts()?[2], 0);
    k.handle(Note::Change {
        id,
        action: kb::Action::Publish,
    })?;
    let positions = db
        .prepare("SELECT lo,hi,label FROM kb_chunks WHERE id=? ORDER BY lo")?
        .query_map([id], |r| {
            Ok((
                r.get::<_, usize>(0)?,
                r.get::<_, usize>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    assert_eq!(positions.len(), result.segments.len());
    for ((lo, hi, label), seg) in positions.iter().zip(&result.segments) {
        assert_eq!(&body[*lo..*hi], body[seg.range.clone()].trim());
        assert_eq!(label, &seg.label);
    }
    assert_eq!(
        k.sync_with_info("本地文件", vec![(draft, info)])?
            .sync
            .unwrap()
            .unchanged,
        1
    );
    assert_eq!(counts()?[1], 1);
    fs::write(&path, "changed")?;
    assert!(parse(&scan.files[0], Recipe::Document, |_, _| panic!()).is_err());
    Ok(())
}
#[test]
fn selected_folder_scans_without_following_duplicates_or_build_output() -> Result<()> {
    let d = tempfile::tempdir()?;
    let root = d.path().join("profile");
    let docs = d.path().join("examples");
    std::fs::create_dir_all(docs.join("build"))?;
    for p in ["a.md", "b.rs", "build/secret.txt", "binary.exe"] {
        std::fs::write(docs.join(p), "天蓝标记对应周五")?
    }
    let _kb = Knowledge::open(&root)?;
    let mut scan = Scan::default();
    scan.collect(
        &root,
        vec![
            docs.to_string_lossy().into(),
            docs.join("a.md").to_string_lossy().into(),
        ],
    )?;
    assert_eq!(scan.files.len(), 2);
    assert_eq!(scan.files.iter().filter(|e| e.card.duplicate).count(), 1);
    std::fs::write(&scan.files[0].path, "preview changed")?;
    assert!(scan.files[0].check().is_err());
    Ok(())
}
#[test]
fn profile_binding_requires_native_marker_and_preserves_both_libraries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let base = tmp.path().join("profile");
    let doc = tmp.path().join("library");
    std::fs::create_dir(&doc)?;
    let mut k = Knowledge::open(&base)?;
    k.handle(Note::Capture(kb::Draft {
        title: "原始".into(),
        body: "示例标记".into(),
        ..Default::default()
    }))?;
    assert!(select(&base, &base, Some(doc.to_str().unwrap()), true, false).is_err());
    std::fs::write(doc.join("knowledge.sqlite3"), "foreign")?;
    assert!(select(&base, &base, Some(doc.to_str().unwrap()), false, true).is_err());
    let dest = tmp.path().join("clean");
    std::fs::create_dir(&dest)?;
    let path = select(&base, &base, Some(dest.to_str().unwrap()), false, true)?;
    let mut copy = Knowledge::open(&path)?;
    let list = || Note::List {
        filter: kb::Filter::All,
        query: String::new(),
        offset: 0,
    };
    assert_eq!(copy.handle(list())?.total, 1);
    copy.handle(Note::Capture(kb::Draft {
        title: "新".into(),
        body: "独立副本".into(),
        ..Default::default()
    }))?;
    assert_eq!(k.handle(list())?.total, 1);
    assert_eq!(select(&base, &path, None, false, false)?, base);
    Ok(())
}

#[test]
fn image_authorization_never_overrides_privacy_and_sensitive_content() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut kb = Knowledge::open(root.path())?;
    let source = "本地文件";
    let unique = "snapshot01";
    let key = format!("{source}\n{unique}");
    let db = database(root.path())?;
    assert!(allow_image(&db, &key, "日常安排", false, true).is_ok());
    assert!(allow_image(&db, &key, "日常安排", true, true).is_err());
    assert!(allow_image(&db, &key, "日常安排", false, false).is_err());
    assert!(allow_image(&db, &key, "-----BEGIN PRIVATE KEY-----", false, true).is_err());
    kb.handle(Note::Sync {
        source: source.into(),
        items: vec![kb::Draft {
            title: "截图".into(),
            body: "本地安排".into(),
            reference: unique.into(),
            private: true,
            ..Default::default()
        }],
    })?;
    assert!(allow_image(&db, &key, "其他内容", false, true).is_err());
    Ok(())
}

#[test]
fn renamed_first_generation_library_is_not_a_source_or_destination() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let _kb = Knowledge::open(&root)?;
    let old = tmp.path().join("custom");
    let nested = old.join("space");
    std::fs::create_dir_all(old.join(".kb"))?;
    std::fs::create_dir_all(&nested)?;
    std::fs::write(old.join(".kb/kb.json"), "{}")?;
    let file = nested.join("hidden.md");
    std::fs::write(&file, "旧版本标记")?;
    assert!(safe_source(&file).is_err());
    assert!(dj_workspace::external(&nested, &root).is_err());
    let mut scan = Scan::default();
    scan.collect(&root, vec![file.to_string_lossy().into_owned()])?;
    assert!(scan.files.is_empty());
    Ok(())
}

#[test]
fn capture_history_tracks_the_current_review_state() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut kb = Knowledge::open(temp.path())?;
    let c = kb
        .handle(Note::Capture(kb::Draft {
            title: "预览更新".into(),
            body: "状态测试".into(),
            ..Default::default()
        }))?
        .selected
        .unwrap();
    let db = database(temp.path())?;
    db.execute("INSERT INTO capture_log(entry,version,title,hash,path,state,done,undo) VALUES(?,?,'测试','','','引用待审',1,1)",params![c.id,c.version])?;
    assert!(jobs(&db)?[0].undo);
    kb.handle(Note::Change {
        id: c.id,
        action: kb::Action::Publish,
    })?;
    assert_eq!(jobs(&db)?[0].state, "已发布");
    assert!(!jobs(&db)?[0].undo);
    kb.handle(Note::Change {
        id: c.id,
        action: kb::Action::Pause,
    })?;
    assert_eq!(jobs(&db)?[0].state, "已暂停");
    Ok(())
}

#[test]
fn explorer_directory_is_a_batch_even_with_one_or_no_eligible_files() -> Result<()> {
    use api::Queued;
    let (temp, studio) = capture_studio()?;
    let dir = temp.path().join("一个目录");
    fs::create_dir(&dir)?;
    let old = temp.path().join("previous.md");
    fs::write(&old, "earlier")?;
    let mut scan = Scan::default();
    let path = |p: &Path| p.to_string_lossy().into_owned();
    assert_eq!(
        scan.collect(&studio.home, vec![path(&old)])?,
        Queued::File(0)
    );
    let first = scan.token;
    fs::write(dir.join("skip.key"), "excluded")?;
    assert_eq!(
        scan.collect(&studio.home, vec![path(&dir)])?,
        Queued::Batch { start: 1 }
    );
    assert_eq!(scan.files.len(), 1);
    assert!(!scan.matches(first));
    fs::write(dir.join("only.md"), "second")?;
    assert_eq!(
        scan.collect(&studio.home, vec![path(&dir)])?,
        Queued::Batch { start: 1 }
    );
    assert_eq!(scan.files.len(), 2);
    let more = temp.path().join("more.md");
    fs::write(&more, "third")?;
    assert_eq!(
        scan.collect(&studio.home, vec![path(&more)])?,
        Queued::File(2)
    );
    let mut scan = Scan::default();
    assert_eq!(
        scan.collect(&studio.home, vec![path(&old), path(&more)])?,
        Queued::Batch { start: 0 }
    );
    assert!(jobs(&database(&studio.home)?)?.is_empty());
    Ok(())
}

#[test]
fn explorer_reselects_a_skipped_file_without_reusing_its_old_contents() -> Result<()> {
    let (temp, studio) = capture_studio()?;
    let path = temp.path().join("retry.md");
    let selection = || vec![path.to_string_lossy().into_owned()];
    fs::write(&path, "before")?;
    let mut scan = Scan::default();
    scan.collect(&studio.home, selection())?;
    let token = scan.token;
    fs::write(&path, "after")?;
    assert_eq!(
        scan.collect(&studio.home, selection())?,
        api::Queued::File(0)
    );
    assert!(!scan.matches(token));
    assert_eq!(scan.files.len(), 1);
    assert!(!scan.files[0].card.duplicate);
    scan.files[0].check()?;
    Ok(())
}

#[test]
fn link_only_preview_rechecks_changed_files_and_skips_hidden_inputs() -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("profile");
    let _kb = Knowledge::open(&root)?;
    let dir = t.path().join("docs");
    std::fs::create_dir(&dir)?;
    std::fs::write(dir.join("a.unknown"), "example")?;
    std::fs::write(dir.join(".secret.txt"), "hidden")?;
    std::fs::File::create(dir.join("large.txt"))?.set_len(104_857_601)?;
    let mut scan = Scan::default();
    scan.collect(&root, vec![dir.to_string_lossy().into()])?;
    assert_eq!(scan.files.len(), 2);
    for f in &scan.files {
        assert!(f.link_only && !f.card.blocked);
        f.check()?;
        std::fs::write(&f.path, "changed")?;
        assert!(f.check().is_err());
    }
    Ok(())
}

#[test]
fn confirmation_fields_preserve_source_and_reject_paths() -> Result<()> {
    let mut draft = kb::Draft {
        tags: vec!["来源:剪贴板".into()],
        ..Default::default()
    };
    let mut meta = Metadata {
        kind: "idea".into(),
        category: "项目/记录".into(),
        tags: vec!["进展".into(), "类型:journal".into()],
        ..Default::default()
    };
    apply_metadata(&mut draft, &meta)?;
    assert_eq!(draft.tags, ["来源:剪贴板", "类型:idea", "进展"]);
    assert_eq!(draft.category, "项目/记录");
    meta.category = "../secret".into();
    assert!(apply_metadata(&mut draft, &meta).is_err());
    Ok(())
}

#[test]
fn recent_sources_only_project_eligible_publications() -> Result<()> {
    let t = tempfile::tempdir()?;
    let mut k = Knowledge::open(t.path())?;
    let db = database(t.path())?;
    for (source, label) in [("AI 会话", "AI 会话"), ("Jira-123", "连接器")] {
        k.handle(Note::Sync {
            source: source.into(),
            items: vec![kb::Draft {
                title: source.into(),
                body: format!("example {source}"),
                reference: "memo".into(),
                ..Default::default()
            }],
        })?;
        let id = k.by_source(source, "memo")?.unwrap().id;
        assert!(jobs(&db)?.is_empty());
        k.handle(Note::Change {
            id,
            action: kb::Action::Publish,
        })?;
        let job = jobs(&db)?.remove(0);
        assert_eq!(job.source, label);
        assert!(!job.undo && !job.path);
        k.handle(Note::Change {
            id,
            action: kb::Action::Pause,
        })?;
        assert!(jobs(&db)?.is_empty());
    }
    Ok(())
}

#[test]
fn clipboard_windows_bitmap_is_normalized_before_archival() -> Result<()> {
    let mut bmp = std::io::Cursor::new(Vec::new());
    image::DynamicImage::new_rgb8(3, 9).write_to(&mut bmp, image::ImageFormat::Bmp)?;
    let png = clipboard_png(bmp.into_inner())?;
    assert_eq!(image::guess_format(&png)?, image::ImageFormat::Png);
    assert_eq!(decode_image(&png)?.height(), 9);
    assert_eq!(clipboard_png(png.clone())?, png);
    assert!(clipboard_png(vec![0; 18]).is_err());
    Ok(())
}

#[test]
fn snapshot_serializes_tags_as_yaml_list() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("profile");
    let out = temp.path().join("export");
    fs::create_dir(&root)?;
    fs::create_dir(&out)?;
    let mut k = Knowledge::open(&root)?;
    let c = k
        .handle(Note::Capture(kb::Draft {
            title: "快照测试".into(),
            body: "内容".into(),
            tags: vec!["标签甲".into(), "标签:乙".into()],
            ..Default::default()
        }))?
        .selected
        .unwrap();
    k.handle(Note::Change {
        id: c.id,
        action: kb::Action::Publish,
    })?;
    let count = storage::snapshot(&root, &database(&root)?, out.to_str().unwrap())?;
    assert_eq!(count, 1);
    let dir = fs::read_dir(&out)?.next().unwrap()?.path();
    let md_path = fs::read_dir(&dir)?.next().unwrap()?.path();
    let md = fs::read_to_string(md_path)?;
    assert!(md.contains("tags: [\"标签甲\",\"标签:乙\"]"), "{md}");
    Ok(())
}

#[test]
fn scan_supports_unified_office_formats_metadata_digest_and_skip_breakdown() -> Result<()> {
    let t = tempfile::tempdir()?;
    let root = t.path().join("profile");
    let _kb = Knowledge::open(&root)?;
    let docs = t.path().join("docs");
    fs::create_dir(&docs)?;
    for name in ["a.xlsb", "b.rtf", "c.odt", "d.odp"] {
        fs::write(docs.join(name), "content")?;
    }
    fs::write(docs.join("bad.exe"), "blocked")?;
    fs::write(docs.join(".hidden.md"), "hidden")?;
    let big = docs.join("big.txt");
    fs::File::create(&big)?.set_len(104_857_601)?;
    let mut scan = Scan::default();
    scan.collect(&root, vec![docs.to_string_lossy().into()])?;
    for name in ["a.xlsb", "b.rtf", "c.odt", "d.odp"] {
        let e = scan
            .files
            .iter()
            .find(|e| e.path.ends_with(name))
            .context(name)?;
        assert!(!e.link_only, "{name} should be supported");
    }
    let big_entry = scan.files.iter().find(|e| e.path.ends_with("big.txt")).unwrap();
    assert!(big_entry.hash.starts_with("metadata:") && big_entry.hash.matches(':').count() == 2, "{}", big_entry.hash);
    assert!(scan.skip_reasons.blocked_ext >= 1);
    assert!(scan.skip_reasons.hidden_or_link >= 1);
    let summary = scan.skip_reasons.summary();
    assert!(summary.contains("禁收扩展名") && summary.contains("隐藏或链接"), "{summary}");
    Ok(())
}

#[test]
fn preview_allows_text_between_512k_and_2m() -> Result<()> {
    use super::preview::*;
    use dj_studio::processing::{Recipe, Status};
    let d = tempfile::tempdir()?;
    let root = d.path().join("library");
    let _kb = Knowledge::open(&root)?;
    let path = d.path().join("big.md");
    let body = "a".repeat(700 * 1024);
    fs::write(&path, &body)?;
    let mut scan = Scan::default();
    scan.collect(&root, vec![path.to_string_lossy().into()])?;
    let parsed = parse(&scan.files[0], Recipe::Legacy, |_, _| {
        Ok(serde_json::json!({"status":"text","text":body,"groups":[]}).to_string())
    })?;
    assert_eq!(parsed.status, Status::Text);
    let (s_text, _) = structured(&serde_json::json!({"status":"text","text":body,"groups":[]}).to_string())?;
    assert_eq!(s_text.len(), body.len());
    Ok(())
}
