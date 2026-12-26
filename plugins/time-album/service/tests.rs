use super::*;
use dj_studio::album::{Op, S3ProfileDraft, S3Provider};
use image::{DynamicImage, ImageBuffer, Rgb};

fn wait_scan_done(
    svc: &mut Service,
    prefs: &crate::prefs::Service,
) -> anyhow::Result<dj_studio::album::View> {
    let start = std::time::Instant::now();
    loop {
        let running = svc
            .job_progress
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|j| j.running);
        if !running {
            return svc.view(prefs);
        }
        assert!(
            start.elapsed() < std::time::Duration::from_secs(60),
            "scan timed out: {:?}",
            svc.job_progress
                .lock()
                .unwrap()
                .as_ref()
                .map(|j| &j.message)
        );
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
}

#[test]
fn time_album_local_scan_tagging_people_and_trash_roundtrip() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let photos = tmp.path().join("album-src");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&photos)?;

    let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(64, 64, Rgb([40, 120, 220])));
    img.save(photos.join("holiday.png"))?;

    let mut prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);

    let initial = svc.handle(
        Op::AddLocalSource(photos.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    assert!(initial.job.as_ref().is_some_and(|j| j.kind == "scan"));
    let view = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(view.total_photos, 1);
    let pid = view.sections[0].photos[0].id;

    // Custom tags + Person creation & association
    let v2 = svc.handle(
        Op::AddCustomTag {
            photo_id: pid,
            tag: "海边".into(),
        },
        &mut ai,
        &prefs,
    )?;
    assert!(v2.sections[0].photos[0]
        .custom_tags
        .contains(&"海边".to_string()));

    let v3 = svc.handle(
        Op::CreatePerson {
            name: "小豆".into(),
            birthday: "2022-05-01".into(),
            is_family: true,
        },
        &mut ai,
        &prefs,
    )?;
    let person_id = v3.people[0].id;
    svc.handle(
        Op::AssignPhotoToPerson {
            photo_id: pid,
            person_id,
        },
        &mut ai,
        &prefs,
    )?;
    let v4 = svc.handle(Op::QueryGroupPhotos(vec![person_id]), &mut ai, &prefs)?;
    assert_eq!(v4.group_photos.len(), 1);
    assert!(!v4.growth.is_empty());

    // Trash & restore
    let v5 = svc.handle(Op::TrashPhotos(vec![pid]), &mut ai, &prefs)?;
    assert_eq!(v5.total_photos, 0);
    // The trash grid still needs a thumbnail for a photo that has never been viewed.
    let db = AlbumDb::open(&root)?;
    assert!(db
        .visual_stamp(view.active_source_id.as_deref().unwrap(), pid)
        .is_err());
    assert!(!thumb::ensure_thumb(&root, &db, None, None, pid)?.is_empty());
    let v6 = svc.handle(Op::RestorePhotos(vec![pid]), &mut ai, &prefs)?;
    assert_eq!(v6.total_photos, 1);

    // Encrypted S3 credentials persistence without secret echo
    let draft = S3ProfileDraft {
        id: None,
        name: "OSS Test".into(),
        provider: S3Provider::AliyunOss,
        endpoint: "https://oss-cn-hangzhou.aliyuncs.com".into(),
        region: "cn-hangzhou".into(),
        bucket: "demo".into(),
        prefix: "".into(),
        access_key: Some("SECRET_AK".into()),
        secret_key: Some("SECRET_SK".into()),
        path_style: false,
    };
    let v7 = svc.handle(Op::SaveS3Profile(draft), &mut ai, &prefs)?;
    let dumped = serde_json::to_string(&v7)?;
    assert!(!dumped.contains("SECRET_AK") && !dumped.contains("SECRET_SK"));
    let _ = &mut prefs;
    Ok(())
}

#[test]
fn photo_rename_rejects_stale_target_and_preserves_identity_on_rescan() -> anyhow::Result<()> {
    check_photo_rename(false)
}

#[test]
fn photo_rename_restores_original_on_commit_failure() -> anyhow::Result<()> {
    check_photo_rename(true)
}

#[test]
fn photo_rename_never_overwrites_a_competing_writer() -> anyhow::Result<()> {
    use std::fs;
    let dir = tempfile::tempdir()?;
    let from = dir.path().join("a.png");
    let to = dir.path().join("b.png");
    fs::write(&from, b"original")?;
    fs::write(&to, b"other")?;
    assert!(
        dj_workspace::rename_file_with_commit(&from, &to, || panic!("must not commit")).is_err()
    );
    assert_eq!(fs::read(&from)?, b"original");
    assert_eq!(fs::read(&to)?, b"other");
    fs::remove_file(&to)?;
    let error = dj_workspace::rename_file_with_commit(&from, &to, || {
        fs::write(&from, b"other")?;
        anyhow::bail!("commit failed")
    })
    .unwrap_err()
    .to_string();
    assert!(
        error.contains("a.png") && error.contains("b.png") && error.contains("扫描"),
        "{error}"
    );
    assert_eq!(fs::read(&from)?, b"other");
    assert_eq!(fs::read(&to)?, b"original");
    Ok(())
}

fn check_photo_rename(fail_commit: bool) -> anyhow::Result<()> {
    use std::fs;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let photos = tmp.path().join("sample");
    fs::create_dir_all(&root)?;
    fs::create_dir_all(&photos)?;
    let a = photos.join("a.png");
    let b = photos.join("b.png");
    let pic = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(4, 4, Rgb([40, 120, 220])));
    pic.save(&a)?;
    if !fail_commit {
        pic.save(&b)?;
    }
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    svc.handle(
        Op::AddLocalSource(photos.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    let view = wait_scan_done(&mut svc, &prefs)?;
    let id = view
        .sections
        .iter()
        .flat_map(|s| &s.photos)
        .find(|p| p.rel_key == "a.png")
        .unwrap()
        .id;
    let db = AlbumDb::open(&root)?;
    db.add_custom_tag(id, "原照片")?;
    if fail_commit {
        // A deferred violation only fires on COMMIT, after the disk rename succeeds.
        rusqlite::Connection::open(root.join("time-album/album.db"))?.execute_batch(
            "CREATE TABLE fault(photo INTEGER REFERENCES photos(id) DEFERRABLE INITIALLY DEFERRED);
             CREATE TRIGGER fail_rename AFTER UPDATE OF rel_key ON photos
             BEGIN INSERT INTO fault VALUES(-1); END;",
        )?;
    } else {
        fs::remove_file(&b)?;
    }
    let rename = |name: &str| Op::RenamePhoto {
        photo_id: id,
        new_name: name.into(),
    };
    let error = svc
        .handle(rename("b.png"), &mut ai, &prefs)
        .err()
        .expect("rename should fail");
    assert!(a.is_file() && !b.exists(), "{error}");
    assert_eq!(db.photo_detail(id)?.unwrap().card.rel_key, "a.png");
    if fail_commit {
        assert!(error.to_string().contains("已恢复"), "{error}");
        return Ok(());
    }
    assert!(error.to_string().contains("扫描"), "{error}");
    fs::write(photos.join("busy.png"), b"other")?;
    assert!(svc.handle(rename("busy.png"), &mut ai, &prefs).is_err());
    assert_eq!(fs::read(photos.join("busy.png"))?, b"other");
    svc.handle(rename("new.png"), &mut ai, &prefs)?;
    assert!(!a.exists() && photos.join("new.png").is_file());
    svc.handle(
        Op::RescanActive {
            source_gen: view.source_gen,
        },
        &mut ai,
        &prefs,
    )?;
    wait_scan_done(&mut svc, &prefs)?;
    let card = db.photo_detail(id)?.unwrap().card;
    assert_eq!(card.rel_key, "new.png");
    assert_eq!(card.custom_tags, ["原照片"]);
    Ok(())
}

#[test]
fn background_local_scan_reports_progress_skips_unchanged_and_cancels() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let photos = tmp.path().join("album-multi");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&photos)?;
    let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(32, 32, Rgb([10, 80, 160])));
    for i in 0..3 {
        img.save(photos.join(format!("p{i}.png")))?;
    }
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);

    let v0 = svc.handle(
        Op::AddLocalSource(photos.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    assert!(v0.job.as_ref().is_some_and(|j| j.kind == "scan"));
    let v1 = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(v1.total_photos, 3);

    // Rescan should skip unchanged files and report count.
    let _ = svc.handle(
        Op::RescanActive {
            source_gen: v1.source_gen,
        },
        &mut ai,
        &prefs,
    )?;
    let v2 = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(v2.total_photos, 3);
    assert!(v2
        .job
        .as_ref()
        .is_some_and(|j| !j.running && j.message.contains("跳过未变动 3 个")));

    // Cancel clears job cleanly without blocking.
    svc.handle(Op::CancelJob, &mut ai, &prefs)?;
    assert!(svc.job_progress.lock().unwrap().is_none());
    Ok(())
}

#[test]
fn invalid_local_source_cleans_up_empty_entry() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    std::fs::create_dir_all(&root)?;
    let missing = tmp.path().join("does-not-exist-dir");

    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);

    let _ = svc.handle(
        Op::AddLocalSource(missing.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    let done = wait_scan_done(&mut svc, &prefs)?;
    assert!(done.sources.is_empty());
    assert!(done.active_source_id.is_none());
    assert!(done
        .job
        .as_ref()
        .is_some_and(|j| !j.running && j.message.contains("任务中止")));
    Ok(())
}

#[test]
fn list_sources_does_not_block_on_missing_path() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    std::fs::create_dir_all(&root)?;
    let db = AlbumDb::open(&root)?;
    db.upsert_source(
        "local-missing",
        dj_studio::album::SourceKind::Local,
        "离线盘",
        r"Z:\definitely-unmounted-smb-share\photos",
    )?;
    let list = db.list_sources()?;
    assert_eq!(list.len(), 1);
    assert!(!list[0].offline_cached);
    Ok(())
}

#[test]
fn timeline_pages_keep_oldest_date_and_limit_payload() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let db = AlbumDb::open(root)?;
    db.upsert_source("s", dj_studio::album::SourceKind::Local, "test", "C:/album")?;
    for i in 0..65 {
        let name = format!("{i}.jpg");
        let ts = 1_740_000_000 - i * 86400;
        let mut ex = dj_time_album::exif::PhotoExif::default();
        ex.taken_at = Some(ts);
        db.upsert_photo_meta("s", &name, &name, "image", 1, ts, &ex, "", None, None)?;
    }
    let prefs = crate::prefs::Service::open(root)?;
    let mut svc = Service::new(root);
    let v = svc.view(&prefs)?;
    assert_eq!(v.timeline_ids.len(), 65);
    assert_eq!(v.sections.len(), 60);
    assert!(v.timeline_months.len() >= 3);
    svc.timeline_start = 60;
    let tail = svc.view(&prefs)?;
    assert_eq!(tail.sections.len(), 5);
    assert_eq!(tail.sections[4].photos[0].file_name, "64.jpg");
    Ok(())
}

/// Uses the signed controller's worker and a temporary, isolated profile.
/// No installed profile, private images or network requests are needed.
#[test]
#[ignore = "requires DJ_ALBUM_FIXTURES and DJ_ALBUM_TEST_CONTROLLER"]
fn retrieval_roundtrip() -> anyhow::Result<()> {
    use std::{
        fs, thread,
        time::{Duration, Instant},
    };
    fn wait_for(svc: &Service, ok: impl Fn() -> bool) {
        let start = Instant::now();
        while !ok() {
            assert!(
                start.elapsed() < Duration::from_secs(45),
                "{:?}",
                svc.job_progress
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map(|j| &j.message)
            );
            thread::sleep(Duration::from_millis(20));
        }
    }
    let files = PathBuf::from(std::env::var_os("DJ_ALBUM_FIXTURES").unwrap());
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("profile");
    let models = root.join("album-models");
    let photos = temp.path().join("samples");
    fs::create_dir_all(&models)?;
    fs::create_dir_all(&photos)?;
    fs::copy(
        files.join("visual.litertlm"),
        models.join("visual.litertlm"),
    )?;
    for (name, src) in [
        ("01.png", "chelsea.png"),
        ("02.png", "coffee.png"),
        ("03.png", "astronaut.png"),
        ("04.jpg", "rocket.jpg"),
        ("05.png", "chelsea.png"),
    ] {
        fs::copy(files.join("samples").join(src), photos.join(name))?;
    }
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    let _ = svc.handle(
        Op::AddLocalSource(photos.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    let view = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(view.total_photos, 5);
    let sid = view.active_source_id.unwrap();
    let source_gen = view.source_gen;
    let db = AlbumDb::open(&root)?;
    let text = |s: &str| Op::VisualSearchText {
        query: s.into(),
        year: String::new(),
        person_ids: vec![],
    };
    let image = || Op::VisualSearchImage {
        path: photos.join("02.png").to_string_lossy().into_owned(),
        year: String::new(),
        person_ids: vec![],
    };
    let matching = |svc: &Service, expected: &str, semantic: bool| {
        wait_for(svc, || !svc.results.lock().unwrap().busy);
        let results = svc.results.lock().unwrap();
        assert_eq!(
            results.note.contains("本地语义检索"),
            semantic,
            "{}",
            results.note
        );
        assert_eq!(
            results.cards.first().map(|c| c.file_name.as_str()),
            Some(expected),
            "{}",
            results.note
        );
        eprintln!("{} {}", results.note, expected);
        results.cards[0].id
    };
    svc.handle(text("04.jpg"), &mut ai, &prefs)?;
    matching(&svc, "04.jpg", false);
    assert_eq!(db.vector_counts(&sid)?, (5, 0));
    svc.handle(Op::ToggleAiConsent(true), &mut ai, &prefs)?;
    let index = || Op::RunVisualIndex {
        source_gen,
        resume: true,
    };
    svc.handle(index(), &mut ai, &prefs)?;
    wait_for(&svc, || db.vector_counts(&sid).unwrap().1 > 0);
    svc.handle(Op::PauseJob, &mut ai, &prefs)?;
    thread::sleep(Duration::from_millis(1600));
    let ready = db.vector_counts(&sid)?.1;
    assert!((1..5).contains(&ready));
    svc.handle(Op::CancelJob, &mut ai, &prefs)?;
    assert_eq!(db.vector_counts(&sid)?.1, ready);
    svc.handle(index(), &mut ai, &prefs)?;
    svc.job_handle.take().unwrap().join().unwrap();
    assert_eq!(db.vector_counts(&sid)?, (5, 5));
    svc.handle(image(), &mut ai, &prefs)?;
    matching(&svc, "02.png", true);
    let cat = view
        .sections
        .iter()
        .flat_map(|s| s.photos.iter())
        .find(|p| p.file_name == "01.png")
        .unwrap()
        .id;
    svc.handle(Op::FindSimilarToPhoto(cat), &mut ai, &prefs)?;
    matching(&svc, "05.png", true);
    assert!(!svc
        .results
        .lock()
        .unwrap()
        .cards
        .iter()
        .any(|p| p.id == cat));
    svc.handle(image(), &mut ai, &prefs)?;
    for s in ["火箭", "宇航员", "咖啡", "宇航员"] {
        svc.handle(text(s), &mut ai, &prefs)?;
    }
    matching(&svc, "03.png", true);
    svc.handle(image(), &mut ai, &prefs)?;
    svc.handle(Op::ClearSearch, &mut ai, &prefs)?;
    thread::sleep(Duration::from_millis(1450));
    assert!(svc.results.lock().unwrap().cards.is_empty());
    svc.handle(Op::ToggleAiConsent(false), &mut ai, &prefs)?;
    svc.handle(image(), &mut ai, &prefs)?;
    matching(&svc, "02.png", false);
    svc.stop();
    Ok(())
}

#[test]
fn readd_unavailable_source_retains_annotations() -> anyhow::Result<()> {
    unavailable_source(true)
}

fn unavailable_source(readd: bool) -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let src = tmp.path().join("album-src");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&src)?;
    let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(64, 32, Rgb([40, 120, 220])));
    img.save(src.join("fixture.png"))?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    let add = || Op::AddLocalSource(src.to_string_lossy().to_string());
    svc.handle(add(), &mut ai, &prefs)?;
    let initial = wait_scan_done(&mut svc, &prefs)?;
    let pid = initial.sections[0].photos[0].id;
    svc.handle(
        Op::AddCustomTag {
            photo_id: pid,
            tag: "review".into(),
        },
        &mut ai,
        &prefs,
    )?;
    svc.handle(
        Op::CreatePerson {
            name: "TEST".into(),
            birthday: "".into(),
            is_family: false,
        },
        &mut ai,
        &prefs,
    )?;
    let db = rusqlite::Connection::open(root.join("time-album/album.db"))?;
    let state = || {
        db.query_row("SELECT (SELECT COUNT(*) FROM sources), (SELECT COUNT(*) FROM photos WHERE custom_tags_json LIKE '%review%'), (SELECT COUNT(*) FROM people)", [], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?)))
    };
    let before = state()?;
    assert_eq!(before, (1, 1, 1));
    std::fs::rename(&src, tmp.path().join("offline"))?;
    let op = if readd {
        add()
    } else {
        Op::RescanActive {
            source_gen: initial.source_gen,
        }
    };
    svc.handle(op, &mut ai, &prefs)?;
    let v = wait_scan_done(&mut svc, &prefs)?;
    assert!(v.sources[0].offline_cached);
    assert!(tmp.path().join("offline/fixture.png").is_file());
    let after = state()?;
    assert_eq!(after, before);
    Ok(())
}
#[test]
fn unreadable_photo_recovers_on_rescan() -> anyhow::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let src = tmp.path().join("album-src");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&src)?;
    let path = src.join("fixture.png");
    DynamicImage::ImageRgb8(ImageBuffer::from_pixel(64, 32, Rgb([40, 120, 220]))).save(&path)?;
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    svc.handle(
        Op::AddLocalSource(src.to_string_lossy().to_string()),
        &mut ai,
        &prefs,
    )?;
    let initial = wait_scan_done(&mut svc, &prefs)?;
    let db = rusqlite::Connection::open(root.join("time-album/album.db"))?;
    let state = || {
        db.query_row("SELECT width,height FROM photos", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        })
    };
    let before = state()?;
    assert_eq!(before, (0, 0));
    drop(lock);
    assert_eq!(image::image_dimensions(&path)?, (64, 32));
    svc.handle(
        Op::RescanActive {
            source_gen: initial.source_gen,
        },
        &mut ai,
        &prefs,
    )?;
    let v = wait_scan_done(&mut svc, &prefs)?;
    let after = state()?;
    assert!(v.job.is_some_and(|j| j.message.contains("扫描完成")));
    assert_eq!(after, (64, 32));
    Ok(())
}
#[test]
fn large_album_scans_all_files_on_first_and_second_scan() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let src = tmp.path().join("photos");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&src)?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    let img = DynamicImage::ImageRgb8(ImageBuffer::from_pixel(2, 2, Rgb([40, 120, 220])));
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, image::ImageFormat::Png)?;
    for i in 0..8001 {
        std::fs::write(src.join(format!("{i:05}.png")), png.get_ref())?;
    }
    svc.handle(
        Op::AddLocalSource(src.to_string_lossy().to_string()),
        &mut ai,
        &prefs,
    )?;
    let initial = wait_scan_done(&mut svc, &prefs)?;
    let db = rusqlite::Connection::open(root.join("time-album/album.db"))?;
    let count = || db.query_row("SELECT COUNT(*) FROM photos", [], |r| r.get::<_, i64>(0));
    assert_eq!(count()?, 8001);
    svc.handle(
        Op::RescanActive {
            source_gen: initial.source_gen,
        },
        &mut ai,
        &prefs,
    )?;
    let v = wait_scan_done(&mut svc, &prefs)?;
    assert!(v.job.unwrap().message.contains("跳过未变动 8001 个"));
    assert_eq!(count()?, 8001);
    Ok(())
}
#[test]
fn refresh_unavailable_source_retains_annotations() -> anyhow::Result<()> {
    unavailable_source(false)
}

#[test]
fn source_after_failed_add() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let src = tmp.path().join("photos");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&src)?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    svc.handle(
        Op::AddLocalSource(src.to_string_lossy().to_string()),
        &mut ai,
        &prefs,
    )?;
    let first = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(first.active_source_id, svc.active_source_id);
    assert_eq!(first.active_source_id, Service::new(&root).active_source_id);
    svc.handle(
        Op::AddLocalSource(tmp.path().join("missing").to_string_lossy().to_string()),
        &mut ai,
        &prefs,
    )?;
    let _ = wait_scan_done(&mut svc, &prefs)?;
    let v = svc.handle(Op::Refresh, &mut ai, &prefs)?;
    assert!(v.active_source_id.is_some() && v.active_source_id == first.active_source_id);
    assert_eq!(v.active_source_id, svc.active_source_id);
    assert_eq!(v.active_source_id, Service::new(&root).active_source_id);
    let r = svc.handle(
        Op::RescanActive {
            source_gen: v.source_gen,
        },
        &mut ai,
        &prefs,
    );
    r?;
    wait_scan_done(&mut svc, &prefs)?;
    Ok(())
}
#[test]
fn replace_photo_invalidates_old_caption_and_location() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let src = tmp.path().join("photos");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&src)?;
    let path = src.join("same.png");
    DynamicImage::ImageRgb8(ImageBuffer::from_pixel(64, 32, Rgb([245, 100, 12]))).save(&path)?;
    let old_size = path.metadata()?.len();
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    svc.handle(
        Op::AddLocalSource(src.to_string_lossy().to_string()),
        &mut ai,
        &prefs,
    )?;
    let first = wait_scan_done(&mut svc, &prefs)?;
    let id = first.sections[0].photos[0].id;
    let db = AlbumDb::open(&root)?;
    db.add_custom_tag(id, "保留手工标签")?;
    db.update_photo_gps(id, 10., 20., "OLD_PLACE")?;
    db.set_photo_caption_tags(id, "OLD_CAPTION", &["OLD_TAG".to_string()])?;
    db.set_photo_ocr(id, "OLD_OCR")?;
    let sid = first.active_source_id.as_deref().unwrap();
    let stamp = db.visual_stamp(sid, id)?;
    db.save_if_current(sid, &stamp, || db.record_detected_faces(sid, id, &[]))?;
    let person = db.create_person(sid, "手动标记", "", false, true)?;
    db.assign_photo_to_person(sid, id, person)?;
    assert_eq!(db.geo_rows(sid)?.len(), 1);
    assert_eq!(db.search_visual_text(sid, "OLD_OCR", &[], "")?.len(), 1);
    DynamicImage::ImageRgb8(ImageBuffer::from_pixel(200, 180, Rgb([50, 5, 90]))).save(&path)?;
    assert_ne!(path.metadata()?.len(), old_size);
    svc.handle(
        Op::RescanActive {
            source_gen: first.source_gen,
        },
        &mut ai,
        &prefs,
    )?;
    let v = wait_scan_done(&mut svc, &prefs)?;
    let p = &v.sections[0].photos[0];
    let sql = rusqlite::Connection::open(root.join("time-album/album.db"))?;
    let width: i64 = sql.query_row("SELECT width FROM photos", [], |r| r.get(0))?;
    assert_eq!(width, 200);
    assert!(db.geo_rows(sid)?.is_empty());
    assert!(db.search_visual_text(sid, "OLD_OCR", &[], "")?.is_empty());
    assert!(db
        .save_if_current(sid, &stamp, || db.record_detected_faces(sid, id, &[]))
        .is_err());
    assert_eq!(
        sql.query_row("SELECT face_scanned FROM photos", [], |r| r
            .get::<_, i64>(0))?,
        0
    );
    assert_eq!(
        sql.query_row(
            "SELECT count(*) FROM faces WHERE person_id=?1 AND is_manual=1",
            [person],
            |r| r.get::<_, i64>(0)
        )?,
        1
    );
    assert!(p.custom_tags.iter().any(|tag| tag == "保留手工标签"));
    assert!(
        p.ai_caption.is_empty()
            && p.place_name.is_empty()
            && p.ocr_text.is_empty()
            && !p.smart_tags.contains(&"OLD_TAG".to_string())
    );
    Ok(())
}

#[test]
fn remote_scan_follows_all_pages() -> anyhow::Result<()> {
    use dj_time_album::mock_s3::{MockS3Server, MockS3State};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let server = MockS3Server::start(MockS3State {
        buckets: vec!["photos".into()],
        objects: (0..4001)
            .map(|i| (("photos".into(), format!("clip-{i}.mp4")), vec![1]))
            .collect(),
        ..Default::default()
    })?;
    let prefs = crate::prefs::Service::open(root)?;
    let mut ai = crate::ai::Service::open(root)?;
    let mut svc = Service::new(root);
    let view = svc.handle(
        Op::SaveS3Profile(S3ProfileDraft {
            id: None,
            name: "本地测试".into(),
            provider: S3Provider::Minio,
            endpoint: server.endpoint.clone(),
            region: "us-east-1".into(),
            bucket: "photos".into(),
            prefix: String::new(),
            access_key: Some("fixture".into()),
            secret_key: Some("fixture".into()),
            path_style: true,
        }),
        &mut ai,
        &prefs,
    )?;
    svc.handle(
        Op::ConnectS3Source(view.s3_profiles[0].id.clone()),
        &mut ai,
        &prefs,
    )?;
    let view = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(view.total_photos, 4001, "{:?}", view.job);
    Ok(())
}

#[test]
fn same_size_replacement_within_one_second() -> anyhow::Result<()> {
    use std::time::{Duration, UNIX_EPOCH};
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let src = tmp.path().join("photos");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&src)?;
    let file = src.join("same.bmp");
    let save = |color, ms: u64| -> anyhow::Result<()> {
        DynamicImage::ImageRgb8(ImageBuffer::from_pixel(4, 4, Rgb(color))).save(&file)?;
        std::fs::File::options()
            .write(true)
            .open(&file)?
            .set_modified(UNIX_EPOCH + Duration::from_millis(1750000000000 + ms))?;
        Ok(())
    };
    save([0, 22, 44], 100)?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    svc.handle(
        Op::AddLocalSource(src.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    let v = wait_scan_done(&mut svc, &prefs)?;
    let id = v.sections[0].photos[0].id;
    let db = AlbumDb::open(&root)?;
    let sid = v.active_source_id.unwrap();
    let stamp = db.visual_stamp(&sid, id)?;
    db.set_photo_ocr(id, "old text")?;
    save([100, 50, 80], 900)?;
    svc.handle(
        Op::RescanActive {
            source_gen: v.source_gen,
        },
        &mut ai,
        &prefs,
    )?;
    let v = wait_scan_done(&mut svc, &prefs)?;
    assert!(v.sections[0].photos[0].ocr_text.is_empty());
    assert!(db
        .save_if_current(&sid, &stamp, || db.set_photo_ocr(id, "late result"))
        .is_err());
    assert!(!db.save_vector(&sid, &stamp, &[1.; 768])?);
    Ok(())
}

fn video_result(svc: &mut Service, prefs: &crate::prefs::Service) -> anyhow::Result<View> {
    let start = std::time::Instant::now();
    while svc.video_search.busy() {
        ensure!(start.elapsed().as_secs() < 80, "等待视频检索超时");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    svc.view(prefs)
}

#[test]
fn video_query_during_extraction_refreshes_and_is_scoped() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let db = AlbumDb::open(root)?;
    for s in ["a", "b"] {
        db.upsert_source(s, SourceKind::Local, s, "C:/album")?;
    }
    db.set_str("active_source_id", "a")?;
    let prefs = crate::prefs::Service::open(root)?;
    let mut ai = crate::ai::Service::open(root)?;
    let mut svc = Service::new(root);
    let query = || Op::SearchVideos("蓝色".into());
    let v = svc.handle(query(), &mut ai, &prefs)?;
    assert!(v.video_note.contains("添加本地视频"));
    let id = db.add_video_source("a", "001.mp4", "file", 2.)?;
    let v = svc.handle(query(), &mut ai, &prefs)?;
    assert!(v.video_note.contains("抽取关键帧"));
    *svc.job_progress.lock().unwrap() = Some(JobProgress {
        kind: "video".into(),
        running: true,
        ..Default::default()
    });
    assert!(svc.handle(query(), &mut ai, &prefs)?.video_searching);
    db.insert_video_frame(id, 0., "", &[], 0, "蓝 · 天空", "")?;
    *svc.job_progress.lock().unwrap() = None;
    svc.handle(Op::Refresh, &mut ai, &prefs)?;
    let v = video_result(&mut svc, &prefs)?;
    assert_eq!(v.video_hits.len(), 1);
    assert!(v.video_note.contains("关键词"));
    for q in ["蓝色", "绿色", "不存在"] {
        svc.handle(Op::SearchVideos(q.into()), &mut ai, &prefs)?;
    }
    assert!(video_result(&mut svc, &prefs)?.video_hits.is_empty());
    svc.handle(query(), &mut ai, &prefs)?;
    svc.handle(Op::CancelVideoSearch, &mut ai, &prefs)?;
    assert!(video_result(&mut svc, &prefs)?.video_hits.is_empty());
    svc.handle(query(), &mut ai, &prefs)?;
    svc.handle(Op::SelectSource("b".into()), &mut ai, &prefs)?;
    assert!(video_result(&mut svc, &prefs)?.video_hits.is_empty());
    assert!(svc.handle(Op::RemoveVideo(id), &mut ai, &prefs).is_err());
    assert_eq!(db.video_frame_count("a")?, 1);
    svc.stop();
    Ok(())
}

#[test]
#[ignore = "requires DJ_ALBUM_FIXTURES and DJ_ALBUM_TEST_CONTROLLER"]
fn video_semantic_legacy_frames() -> anyhow::Result<()> {
    let assets = PathBuf::from(std::env::var_os("DJ_ALBUM_FIXTURES").unwrap());
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let models = root.join("album-models");
    std::fs::create_dir_all(&models)?;
    std::fs::copy(
        assets.join("visual.litertlm"),
        models.join("visual.litertlm"),
    )?;
    let db = AlbumDb::open(root)?;
    db.upsert_source("a", SourceKind::Local, "A", "C:/A")?;
    let id = db.add_video_source("a", "01.mp4", "file", 8.)?;
    let dir = root.join(format!("time-album/vframes/{id}"));
    std::fs::create_dir_all(&dir)?;
    for (i, file) in ["coffee.png", "rocket.jpg", "chelsea.png", "astronaut.png"]
        .iter()
        .enumerate()
    {
        let img = image::open(assets.join("samples").join(file))?;
        let name = format!("f_{:05}.jpg", i + 1);
        std::fs::write(
            dir.join(&name),
            dj_time_album::fingerprint::make_thumbnail_jpeg(&img, 360)?,
        )?;
        db.insert_video_frame(
            id,
            i as f64 * 2.,
            &format!("vframes/{id}/{name}"),
            &[],
            0,
            "",
            "",
        )?;
    }
    let prefs = crate::prefs::Service::open(root)?;
    let mut ai = crate::ai::Service::open(root)?;
    let mut svc = Service::new(root);
    svc.handle(Op::ToggleAiConsent(true), &mut ai, &prefs)?;
    for (q, time) in [
        ("一只猫", 4.),
        ("一杯咖啡", 0.),
        ("火箭", 2.),
        ("宇航员", 6.),
    ] {
        svc.handle(Op::SearchVideos(q.into()), &mut ai, &prefs)?;
        let v = video_result(&mut svc, &prefs)?;
        eprintln!(
            "{q} {} {:?}",
            v.video_note,
            v.video_hits
                .iter()
                .map(|h| (h.timestamp_secs, h.similarity))
                .collect::<Vec<_>>()
        );
        assert_eq!(v.video_hits.first().map(|h| h.timestamp_secs), Some(time));
        assert!(!v.video_hits[0].thumb_b64.is_empty());
        assert!(db.pending_video_frames("a", 0)?.is_empty());
    }
    svc.handle(Op::ToggleAiConsent(false), &mut ai, &prefs)?;
    svc.handle(Op::SearchVideos("一只猫".into()), &mut ai, &prefs)?;
    assert!(video_result(&mut svc, &prefs)?.video_hits.is_empty());
    svc.stop();
    Ok(())
}

#[test]
#[ignore = "requires DJ_ALBUM_VIDEO_FFMPEG"]
fn video_add_extract_and_search_subsecond_clip() -> anyhow::Result<()> {
    use std::os::windows::process::CommandExt;
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let ffmpeg = tmp.path().join("ffmpeg.exe");
    std::fs::copy(std::env::var_os("DJ_ALBUM_VIDEO_FFMPEG").unwrap(), &ffmpeg)?;
    let video = tmp.path().join("clip.mp4");
    let status = std::process::Command::new(&ffmpeg)
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "lavfi",
            "-i",
            "color=blue:s=160x90:d=0.4",
            "-c:v",
            "mpeg4",
        ])
        .arg(&video)
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .status()?;
    assert!(status.success());
    let db = AlbumDb::open(&root)?;
    db.upsert_source("a", SourceKind::Local, "A", "C:/A")?;
    let mut prefs = crate::prefs::Service::open(&root)?;
    prefs.handle(dj_studio::prefs::Op::Media(Some(
        ffmpeg.to_string_lossy().into_owned(),
    )))?;
    let mut ai = crate::ai::Service::open(&root)?;
    let mut svc = Service::new(&root);
    svc.handle(
        Op::AddLocalVideo(video.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
    svc.handle(Op::SearchVideos("蓝色".into()), &mut ai, &prefs)?;
    let view = wait_scan_done(&mut svc, &prefs)?;
    assert_eq!(view.videos[0].indexed_frames, 1, "{:?}", view.job);
    svc.handle(Op::Refresh, &mut ai, &prefs)?;
    let result = video_result(&mut svc, &prefs)?;
    assert_eq!(result.video_hits.len(), 1, "{}", result.video_note);
    assert_eq!(result.video_hits[0].timestamp_secs, 0.);
    assert!(!result.video_hits[0].thumb_b64.is_empty());
    // Even while the display badge is cached, launching FFmpeg requires a live check.
    std::fs::remove_file(ffmpeg)?;
    assert!(svc
        .handle(
            Op::IndexVideo {
                video_id: result.videos[0].id,
                resume: true
            },
            &mut ai,
            &prefs
        )
        .is_err());
    assert_eq!(db.video_frame_count("a")?, 1);
    svc.stop();
    Ok(())
}
