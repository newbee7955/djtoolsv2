use super::{db, engine, has_background_sync, save_rule};
use crate::studio::samba_svc::{store, Service};
use anyhow::Result;
use dj_smb2::mock::{MockSmbPolicy, MockSmbServer};
use dj_studio::samba::{ConflictResolution, Op, SambaProfileDraft, SyncDirection, SyncRuleDraft};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
    time::{Duration, UNIX_EPOCH},
};

fn setup_env() -> Result<(tempfile::TempDir, PathBuf, PathBuf, PathBuf, MockSmbServer)> {
    let dir = tempfile::tempdir()?;
    let prof_root = dir.path().join("profile");
    let share_root = dir.path().join("share");
    let local_sync = dir.path().join("local_sync");
    fs::create_dir_all(&prof_root)?;
    fs::create_dir_all(&share_root)?;
    fs::create_dir_all(&local_sync)?;
    let srv = MockSmbServer::start(
        share_root.clone(),
        MockSmbPolicy {
            share: "work".into(),
            username: "tester".into(),
            password: "pw".into(),
            allow_anonymous: false,
            denied_names: vec![],
            require_signing: true,
        },
    )?;
    Ok((dir, prof_root, share_root, local_sync, srv))
}

fn add_profile(prof_root: &Path, port: u16) -> Result<(String, dj_smb2::SmbConfig)> {
    let (_, rec) = store::upsert_profile(
        prof_root,
        None,
        "测试 NAS".into(),
        SambaProfileDraft {
            host: "127.0.0.1".into(),
            port,
            share: "work".into(),
            base_path: String::new(),
            username: "tester".into(),
            password: Some("pw".into()),
            domain: String::new(),
        },
    )?;
    Ok((rec.id.clone(), rec.to_smb_config()))
}

fn bump_mtime(path: &Path, secs_offset: u64) -> Result<()> {
    let f = fs::File::options().write(true).open(path)?;
    let cur = f.metadata()?.modified().unwrap_or(UNIX_EPOCH);
    f.set_modified(cur + Duration::from_secs(secs_offset))?;
    Ok(())
}

#[test]
fn background_sync_flag_and_profile_rollback_compat() -> Result<()> {
    let (_dir, prof_root, _share, local_sync, srv) = setup_env()?;
    // No DB yet -> false, and must not create samba-sync directory.
    assert!(!has_background_sync(&prof_root));
    assert!(!db::sync_dir(&prof_root).exists());

    let (pid, _cfg) = add_profile(&prof_root, srv.port)?;
    let raw_before = fs::read(store::profiles_path(&prof_root))?;

    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "文档同步".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::Bidirectional,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    assert!(has_background_sync(&prof_root));
    // samba-profiles.dat must remain untouched (deny_unknown_fields rollback safety).
    assert_eq!(fs::read(store::profiles_path(&prof_root))?, raw_before);

    super::toggle_rule(&prof_root, &rule_id, false)?;
    assert!(!has_background_sync(&prof_root));

    super::toggle_rule(&prof_root, &rule_id, true)?;
    assert!(has_background_sync(&prof_root));

    super::delete_rule(&prof_root, &rule_id)?;
    assert!(!has_background_sync(&prof_root));
    Ok(())
}

#[test]
fn bidirectional_incremental_and_delete_ignore_with_recovery() -> Result<()> {
    let (_dir, prof_root, share_root, local_sync, srv) = setup_env()?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;

    fs::write(local_sync.join("local_only.txt"), b"from local")?;
    fs::write(share_root.join("remote_only.txt"), b"from remote")?;

    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "双向测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::Bidirectional,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let rule = db::get_rule(&conn, &rule_id)?.unwrap();
    let cancel = AtomicBool::new(false);

    // 1. Initial sync uploads local_only and downloads remote_only.
    let r1 = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!((r1.uploaded, r1.downloaded, r1.conflicts), (1, 1, 0));
    assert_eq!(fs::read(share_root.join("local_only.txt"))?, b"from local");
    assert_eq!(
        fs::read(local_sync.join("remote_only.txt"))?,
        b"from remote"
    );

    // 2. Second run with no changes transfers nothing.
    let r2 = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!((r2.uploaded, r2.downloaded, r2.ignored), (0, 0, 0));

    // 3. Delete local_only locally, delete remote_only remotely -> ignore both sides!
    fs::remove_file(local_sync.join("local_only.txt"))?;
    fs::remove_file(share_root.join("remote_only.txt"))?;

    let r3 = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!((r3.uploaded, r3.downloaded, r3.ignored), (0, 0, 2));
    assert!(!local_sync.join("local_only.txt").exists());
    assert!(share_root.join("local_only.txt").exists());
    assert!(local_sync.join("remote_only.txt").exists());
    assert!(!share_root.join("remote_only.txt").exists());

    // 4. Subsequent run stays silent and does not re-download or re-upload deleted files.
    let r4 = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!((r4.uploaded, r4.downloaded, r4.ignored), (0, 0, 0));
    assert!(!local_sync.join("local_only.txt").exists());
    assert!(!share_root.join("remote_only.txt").exists());

    // 5. Manual recovery pulls local_only back and re-uploads remote_only.
    engine::recover_ignored(&prof_root, &rule, &cfg, "local_only.txt")?;
    assert_eq!(fs::read(local_sync.join("local_only.txt"))?, b"from local");
    engine::recover_ignored(&prof_root, &rule, &cfg, "remote_only.txt")?;
    assert_eq!(
        fs::read(share_root.join("remote_only.txt"))?,
        b"from remote"
    );
    assert!(db::list_ignored(&conn, &rule_id)?.is_empty());
    Ok(())
}

#[test]
fn unidirectional_delete_ignore_uses_exact_reason() -> Result<()> {
    let (_dir, prof_root, share_root, local_sync, srv) = setup_env()?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;
    let cancel = AtomicBool::new(false);

    // LocalToRemote: deleting source file does NOT delete remote target.
    fs::write(local_sync.join("a.txt"), b"v1")?;
    let up_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "单向上传".into(),
            profile_id: pid.clone(),
            remote_path: "/up".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::LocalToRemote,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let up_rule = db::get_rule(&conn, &up_id)?.unwrap();
    let r1 = engine::execute_rule(&prof_root, &up_rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!(r1.uploaded, 1);
    assert_eq!(fs::read(share_root.join("up/a.txt"))?, b"v1");

    fs::remove_file(local_sync.join("a.txt"))?;
    let r2 = engine::execute_rule(&prof_root, &up_rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!((r2.uploaded, r2.downloaded, r2.ignored), (0, 0, 1));
    assert!(share_root.join("up/a.txt").exists());
    let ign_up = db::list_ignored(&conn, &up_id)?;
    assert_eq!(ign_up.len(), 1);
    assert_eq!(
        ign_up[0].reason,
        "单向同步时，源目录删除文件不同步到目标目录"
    );

    // RemoteToLocal: deleting source (remote) file does NOT delete local target.
    let local_down = _dir.path().join("local_down");
    fs::create_dir_all(&local_down)?;
    fs::create_dir_all(share_root.join("dn"))?;
    fs::write(share_root.join("dn/b.txt"), b"remote-v1")?;
    let dn_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "单向下载".into(),
            profile_id: pid,
            remote_path: "/dn".into(),
            local_path: local_down.display().to_string(),
            direction: SyncDirection::RemoteToLocal,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let dn_rule = db::get_rule(&conn, &dn_id)?.unwrap();
    let d1 = engine::execute_rule(&prof_root, &dn_rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!(d1.downloaded, 1);
    assert_eq!(fs::read(local_down.join("b.txt"))?, b"remote-v1");

    fs::remove_file(share_root.join("dn/b.txt"))?;
    let d2 = engine::execute_rule(&prof_root, &dn_rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!((d2.uploaded, d2.downloaded, d2.ignored), (0, 0, 1));
    assert!(local_down.join("b.txt").exists());
    let ign_dn = db::list_ignored(&conn, &dn_id)?;
    assert_eq!(ign_dn.len(), 1);
    assert_eq!(
        ign_dn[0].reason,
        "单向同步时，源目录删除文件不同步到目标目录"
    );
    Ok(())
}

#[test]
fn conflict_creates_copy_and_supports_all_resolutions() -> Result<()> {
    let (_dir, prof_root, share_root, local_sync, srv) = setup_env()?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;
    let cancel = AtomicBool::new(false);

    fs::write(local_sync.join("doc.txt"), b"base")?;
    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "冲突测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::Bidirectional,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let rule = db::get_rule(&conn, &rule_id)?.unwrap();
    engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;

    // Modify both sides with different content and clearly newer mtimes.
    fs::write(local_sync.join("doc.txt"), b"local-edit-aaa")?;
    bump_mtime(&local_sync.join("doc.txt"), 10)?;
    fs::write(share_root.join("doc.txt"), b"remote-edit-bbbb")?;
    bump_mtime(&share_root.join("doc.txt"), 20)?;

    let res = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!(res.conflicts, 1);
    assert_eq!(fs::read(local_sync.join("doc.txt"))?, b"local-edit-aaa");
    let cnf = db::list_conflicts(&conn, &rule_id)?;
    assert_eq!(cnf.len(), 1);
    assert!(cnf[0].conflict_copy_path.contains(".sync-conflict-"));
    assert_eq!(
        fs::read(local_sync.join(&cnf[0].conflict_copy_path))?,
        b"remote-edit-bbbb"
    );

    // Next sync must NOT duplicate conflict copy.
    let res2 = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!(res2.conflicts, 0);

    // Resolve via UseCopyReplaceLocal
    engine::resolve_conflict(
        &prof_root,
        &rule,
        cnf[0].id,
        ConflictResolution::UseCopyReplaceLocal,
    )?;
    assert_eq!(fs::read(local_sync.join("doc.txt"))?, b"remote-edit-bbbb");
    assert!(!local_sync.join(&cnf[0].conflict_copy_path).exists());
    assert!(db::list_conflicts(&conn, &rule_id)?.is_empty());

    // Another conflict -> KeepLocalDeleteCopy
    fs::write(local_sync.join("doc2.txt"), b"v1")?;
    fs::write(share_root.join("doc2.txt"), b"v2")?;
    let res3 = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!(res3.conflicts, 1);
    let cnf2 = db::list_conflicts(&conn, &rule_id)?;
    engine::resolve_conflict(
        &prof_root,
        &rule,
        cnf2[0].id,
        ConflictResolution::KeepLocalDeleteCopy,
    )?;
    assert_eq!(fs::read(local_sync.join("doc2.txt"))?, b"v1");
    assert!(!local_sync.join(&cnf2[0].conflict_copy_path).exists());

    // Third conflict -> KeepBoth
    fs::write(local_sync.join("doc3.txt"), b"l3")?;
    fs::write(share_root.join("doc3.txt"), b"r3")?;
    engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    let cnf3 = db::list_conflicts(&conn, &rule_id)?;
    engine::resolve_conflict(&prof_root, &rule, cnf3[0].id, ConflictResolution::KeepBoth)?;
    assert!(local_sync.join("doc3.txt").exists());
    assert!(local_sync.join(&cnf3[0].conflict_copy_path).exists());
    Ok(())
}

#[test]
fn dry_run_is_non_destructive_and_respects_ignore_rules() -> Result<()> {
    let (_dir, prof_root, share_root, local_sync, srv) = setup_env()?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;
    fs::write(local_sync.join("keep.txt"), b"hello")?;
    fs::write(local_sync.join("~$temp.docx"), b"lock")?;
    fs::write(local_sync.join("skip.bak"), b"bak")?;
    fs::create_dir_all(local_sync.join("cache"))?;
    fs::write(local_sync.join("cache/x.dat"), b"x")?;
    fs::write(share_root.join("remote.txt"), b"world")?;

    let cancel = AtomicBool::new(false);
    let dry = engine::dry_run(
        &prof_root,
        &cfg,
        "试跑".into(),
        None,
        SyncDirection::Bidirectional,
        &local_sync.display().to_string(),
        "/",
        "*.bak\ncache/",
        &cancel,
    )?;
    assert_eq!((dry.uploaded, dry.downloaded), (1, 1));
    assert!(!share_root.join("keep.txt").exists());
    assert!(!local_sync.join("remote.txt").exists());
    assert!(!db::db_path(&prof_root).exists());

    // Reject syncing into profile directory itself.
    assert!(engine::validate_local_dir(&prof_root, &prof_root.display().to_string()).is_err());
    Ok(())
}

#[test]
fn profile_change_and_delete_auto_pause_linked_rules() -> Result<()> {
    let (_dir, prof_root, _share, local_sync, srv) = setup_env()?;
    let prefs = crate::prefs::Service::open(&prof_root)?;
    let mut svc = Service::new(&prof_root);
    let saved = svc.handle(
        Op::SaveProfile {
            id: None,
            name: "NAS".into(),
            config: SambaProfileDraft {
                host: "127.0.0.1".into(),
                port: srv.port,
                share: "work".into(),
                base_path: String::new(),
                username: "tester".into(),
                password: Some("pw".into()),
                domain: String::new(),
            },
        },
        &prefs,
    )?;
    let pid = saved.profiles[0].id.clone();
    svc.handle(
        Op::SyncSaveRule(SyncRuleDraft {
            id: None,
            name: "自动暂停测试".into(),
            profile_id: pid.clone(),
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::Bidirectional,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        }),
        &prefs,
    )?;
    assert!(has_background_sync(&prof_root));

    // Changing host must pause linked sync rule.
    svc.handle(
        Op::SaveProfile {
            id: Some(pid.clone()),
            name: "NAS".into(),
            config: SambaProfileDraft {
                host: "127.0.0.2".into(),
                port: srv.port,
                share: "work".into(),
                base_path: String::new(),
                username: "tester".into(),
                password: Some("pw".into()),
                domain: String::new(),
            },
        },
        &prefs,
    )?;
    assert!(!has_background_sync(&prof_root));

    // Re-enable then delete profile -> auto-paused again.
    let conn = db::open(&prof_root)?;
    let rid = db::list_rules(&conn)?[0].id.clone();
    super::toggle_rule(&prof_root, &rid, true)?;
    assert!(has_background_sync(&prof_root));
    svc.handle(Op::DeleteProfile { id: pid }, &prefs)?;
    assert!(!has_background_sync(&prof_root));
    Ok(())
}

#[test]
fn cancel_and_offline_backoff_are_safe() -> Result<()> {
    let (_dir, prof_root, _share, local_sync, srv) = setup_env()?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;
    fs::write(local_sync.join("big.bin"), vec![1u8; 256 * 1024])?;
    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "取消与离线测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::LocalToRemote,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let rule = db::get_rule(&conn, &rule_id)?.unwrap();

    // Pre-cancelled run writes nothing and finishes cleanly.
    let cancel = AtomicBool::new(true);
    let cancelled = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    assert_eq!(cancelled.status, "cancelled");
    assert!(!_share.join("big.bin").exists());

    // Offline server triggers offline classification instead of panicking.
    let bad_cfg = dj_smb2::SmbConfig {
        host: "127.0.0.1".into(),
        port: 1, // refused immediately
        share: "work".into(),
        timeout_secs: 3,
        ..cfg
    };
    let cancel_off = AtomicBool::new(false);
    let off = engine::execute_rule(&prof_root, &rule, &bad_cfg, "定时后台", &cancel_off, |_| {})?;
    assert!(off.offline);
    assert_eq!(off.status, "offline");
    Ok(())
}

#[test]
fn background_scheduler_executes_due_rule_without_ui() -> Result<()> {
    let (_dir, prof_root, share_root, local_sync, srv) = setup_env()?;
    let (pid, _cfg) = add_profile(&prof_root, srv.port)?;
    fs::write(local_sync.join("bg_auto.txt"), b"synced-in-background")?;

    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "后台定时测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::LocalToRemote,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    // Force the rule to be immediately due.
    {
        let conn = db::open(&prof_root)?;
        conn.execute(
            "UPDATE sync_rules SET next_sync_at = 0 WHERE id = ?1",
            [&rule_id],
        )?;
    }

    super::start_scheduler(prof_root.clone());
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let target = share_root.join("bg_auto.txt");
    while !target.is_file() {
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "background scheduler did not sync due rule in time"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(fs::read(&target)?, b"synced-in-background");

    let stop_start = std::time::Instant::now();
    super::stop_scheduler(&prof_root);
    assert!(
        stop_start.elapsed() < Duration::from_secs(2),
        "scheduler did not stop cleanly within 2s"
    );
    Ok(())
}

#[test]
fn mid_transfer_cancel_cleans_part_and_preserves_target() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let prof_root = dir.path().join("profile");
    let share_root = dir.path().join("share");
    let local_sync = dir.path().join("local_sync");
    fs::create_dir_all(&prof_root)?;
    fs::create_dir_all(&share_root)?;
    fs::create_dir_all(&local_sync)?;

    let srv = MockSmbServer::start_with_read_delay(
        share_root.clone(),
        MockSmbPolicy {
            share: "work".into(),
            username: "tester".into(),
            password: "pw".into(),
            allow_anonymous: false,
            denied_names: vec![],
            require_signing: true,
        },
        Duration::from_millis(120),
    )?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;
    let remote_data = vec![0xABu8; 256 * 1024];
    fs::write(share_root.join("large.bin"), &remote_data)?;
    let original_local = b"keep-me-intact".to_vec();
    fs::write(local_sync.join("large.bin"), &original_local)?;

    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "中途取消测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::RemoteToLocal,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let rule = db::get_rule(&conn, &rule_id)?.unwrap();
    // Seed baseline so planner picks Download instead of ConflictCopy.
    db::upsert_entry(
        &conn,
        &db::EntryRow {
            rule_id: rule.id.clone(),
            rel_path: "large.bin".into(),
            local_size: original_local.len() as u64,
            local_mtime_ms: engine::system_time_to_ms(
                fs::metadata(local_sync.join("large.bin"))?.modified()?,
            ),
            remote_size: 1,
            remote_mtime_ms: 1,
            remote_change_ms: 0,
            remote_file_id: 0,
            content_sha256: String::new(),
            state: "synced".into(),
            state_reason: String::new(),
            updated_at: 1,
        },
    )?;

    let cancel = std::sync::Arc::new(AtomicBool::new(false));
    let cancel_bg = cancel.clone();
    let prof_bg = prof_root.clone();
    let rule_bg = rule.clone();
    let cfg_bg = cfg.clone();
    let handle = std::thread::spawn(move || {
        engine::execute_rule(&prof_bg, &rule_bg, &cfg_bg, "测试", &cancel_bg, |_| {})
    });

    // Wait for a `.part` temp file to appear in `local_sync`, then cancel mid-transfer.
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        let has_part = fs::read_dir(&local_sync)?
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".part"));
        if has_part {
            cancel.store(true, std::sync::atomic::Ordering::Release);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(
        cancel.load(std::sync::atomic::Ordering::Acquire),
        "never observed in-flight .part file before cancelling"
    );

    let outcome = handle.join().unwrap()?;
    assert_eq!(outcome.status, "cancelled");
    assert_eq!(fs::read(local_sync.join("large.bin"))?, original_local);
    let leftover_part = fs::read_dir(&local_sync)?
        .flatten()
        .any(|e| e.file_name().to_string_lossy().ends_with(".part"));
    assert!(!leftover_part, "leftover .part file was not cleaned up");
    Ok(())
}

#[test]
fn upload_network_abort_enters_offline_without_cascading_all_files() -> Result<()> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
    use std::sync::{atomic::Ordering, Arc};

    let (_dir, prof_root, _share_root, local_sync, srv) = setup_env()?;
    let target_port = srv.port;
    let proxy = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let proxy_port = proxy.local_addr()?.port();
    proxy.set_nonblocking(true)?;
    let drop_now = Arc::new(AtomicBool::new(false));
    let drop_accept = drop_now.clone();

    let marker: Vec<u8> = ".dj-sync-"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();

    let proxy_thread = std::thread::spawn(move || {
        let mut workers = Vec::new();
        while !drop_accept.load(Ordering::Acquire) {
            match proxy.accept() {
                Ok((client_stream, _)) => {
                    let drop_flag = drop_accept.clone();
                    let marker = marker.clone();
                    workers.push(std::thread::spawn(move || {
                        let Ok(server_stream) =
                            TcpStream::connect((Ipv4Addr::LOCALHOST, target_port))
                        else {
                            return;
                        };
                        let _ = client_stream.set_nonblocking(false);
                        let _ = client_stream.set_nodelay(true);
                        let _ = client_stream.set_read_timeout(Some(Duration::from_millis(200)));
                        let _ = client_stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let _ = server_stream.set_nonblocking(false);
                        let _ = server_stream.set_nodelay(true);
                        let _ = server_stream.set_read_timeout(Some(Duration::from_millis(200)));
                        let _ = server_stream.set_write_timeout(Some(Duration::from_secs(2)));
                        let Ok(mut c_read) = client_stream.try_clone() else {
                            return;
                        };
                        let Ok(mut s_write) = server_stream.try_clone() else {
                            return;
                        };
                        let Ok(mut s_read) = server_stream.try_clone() else {
                            return;
                        };
                        let Ok(mut c_write) = client_stream.try_clone() else {
                            return;
                        };
                        let drop_c2s = drop_flag.clone();
                        let drop_s2c = drop_flag;
                        let c2s = std::thread::spawn(move || {
                            let mut buf = vec![0u8; 8192];
                            let mut win = Vec::new();
                            while !drop_c2s.load(Ordering::Acquire) {
                                let n = match c_read.read(&mut buf) {
                                    Ok(0) => break,
                                    Ok(n) => n,
                                    Err(e)
                                        if matches!(
                                            e.kind(),
                                            std::io::ErrorKind::WouldBlock
                                                | std::io::ErrorKind::TimedOut
                                        ) =>
                                    {
                                        continue;
                                    }
                                    Err(_) => break,
                                };
                                win.extend_from_slice(&buf[..n]);
                                if win.windows(marker.len()).any(|w| w == marker.as_slice()) {
                                    drop_c2s.store(true, Ordering::Release);
                                    let _ = c_read.shutdown(Shutdown::Both);
                                    let _ = s_write.shutdown(Shutdown::Both);
                                    break;
                                }
                                if win.len() > 256 {
                                    win.drain(..win.len() - 256);
                                }
                                if s_write.write_all(&buf[..n]).is_err() {
                                    break;
                                }
                            }
                        });
                        let s2c = std::thread::spawn(move || {
                            let mut buf = vec![0u8; 8192];
                            while !drop_s2c.load(Ordering::Acquire) {
                                let n = match s_read.read(&mut buf) {
                                    Ok(0) => break,
                                    Ok(n) => n,
                                    Err(e)
                                        if matches!(
                                            e.kind(),
                                            std::io::ErrorKind::WouldBlock
                                                | std::io::ErrorKind::TimedOut
                                        ) =>
                                    {
                                        continue;
                                    }
                                    Err(_) => break,
                                };
                                if c_write.write_all(&buf[..n]).is_err() {
                                    break;
                                }
                            }
                        });
                        let _ = c2s.join();
                        let _ = s2c.join();
                    }));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
        drop(proxy);
        for w in workers {
            let _ = w.join();
        }
    });

    let (pid, cfg) = add_profile(&prof_root, proxy_port)?;
    for i in 0..12 {
        fs::write(local_sync.join(format!("file_{i:02}.sql")), b"select 1;\n")?;
    }
    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "断线快停测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::LocalToRemote,
            interval_mins: 60,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let rule = db::get_rule(&conn, &rule_id)?.unwrap();
    let cancel = AtomicBool::new(false);
    let t0 = std::time::Instant::now();
    let outcome = engine::execute_rule(&prof_root, &rule, &cfg, "测试", &cancel, |_| {})?;
    let elapsed = t0.elapsed();
    drop_now.store(true, Ordering::Release);
    let _ = proxy_thread.join();

    assert!(outcome.offline, "expected offline=true, got {outcome:?}");
    assert_eq!(outcome.status, "offline");
    assert_eq!(
        outcome.errors, 1,
        "should abort after first unrecoverable network drop instead of cascading all 12: {outcome:?}"
    );
    assert!(
        outcome.skipped >= 11,
        "expected remaining files skipped, got {outcome:?}"
    );
    assert!(
        outcome.message.contains("[创建临时文件]"),
        "expected stage tag in message, got: {}",
        outcome.message
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "network abort took too long: {elapsed:?}"
    );
    Ok(())
}

#[test]
fn cancel_with_abort_handle_unblocks_stalled_sync_promptly() -> Result<()> {
    use std::sync::{atomic::Ordering, Arc, Mutex};

    let dir = tempfile::tempdir()?;
    let prof_root = dir.path().join("profile");
    let share_root = dir.path().join("share");
    let local_sync = dir.path().join("local_sync");
    fs::create_dir_all(&prof_root)?;
    fs::create_dir_all(&share_root)?;
    fs::create_dir_all(&local_sync)?;
    let srv = MockSmbServer::start_with_read_delay(
        share_root.clone(),
        MockSmbPolicy {
            share: "work".into(),
            username: "tester".into(),
            password: "pw".into(),
            allow_anonymous: false,
            denied_names: vec![],
            require_signing: true,
        },
        Duration::from_secs(10),
    )?;
    let (pid, cfg) = add_profile(&prof_root, srv.port)?;
    fs::write(share_root.join("stalled.bin"), vec![0xCDu8; 64 * 1024])?;

    let rule_id = save_rule(
        &prof_root,
        SyncRuleDraft {
            id: None,
            name: "阻塞取消测试".into(),
            profile_id: pid,
            remote_path: "/".into(),
            local_path: local_sync.display().to_string(),
            direction: SyncDirection::RemoteToLocal,
            interval_mins: 15,
            custom_ignore: String::new(),
            enabled: true,
        },
    )?;
    let conn = db::open(&prof_root)?;
    let rule = db::get_rule(&conn, &rule_id)?.unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let abort_slot: Arc<Mutex<Option<dj_smb2::SmbAbort>>> = Arc::new(Mutex::new(None));

    let cancel_bg = cancel.clone();
    let abort_bg = abort_slot.clone();
    let prof_bg = prof_root.clone();
    let rule_bg = rule.clone();
    let cfg_bg = cfg.clone();
    let handle = std::thread::spawn(move || {
        engine::execute_rule_with_abort(
            &prof_bg,
            &rule_bg,
            &cfg_bg,
            "测试",
            &cancel_bg,
            Some(&abort_bg),
            |_| {},
        )
    });

    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    let mut fired = false;
    let mut cancelled_at = std::time::Instant::now();
    while std::time::Instant::now() < deadline {
        let has_part = fs::read_dir(&local_sync)?
            .flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".part"));
        if has_part {
            cancel.store(true, Ordering::Release);
            if let Ok(mut g) = abort_slot.lock() {
                if let Some(ab) = g.take() {
                    ab.abort();
                }
            }
            cancelled_at = std::time::Instant::now();
            fired = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(fired, "never observed in-flight .part file");
    let outcome = handle.join().unwrap()?;
    assert!(
        cancelled_at.elapsed() < Duration::from_secs(3),
        "abort handle failed to unblock stalled read promptly: {:?}",
        cancelled_at.elapsed()
    );
    assert_eq!(outcome.status, "cancelled");
    let leftover_part = fs::read_dir(&local_sync)?
        .flatten()
        .any(|e| e.file_name().to_string_lossy().ends_with(".part"));
    assert!(!leftover_part, "leftover .part file was not cleaned up");
    Ok(())
}
