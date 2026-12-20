use super::*;
use dj_studio::album::{Op, S3ProfileDraft, S3Provider};
use image::{DynamicImage, ImageBuffer, Rgb};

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

    let view = svc.handle(
        Op::AddLocalSource(photos.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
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
    let view = svc.handle(
        Op::AddLocalSource(photos.to_string_lossy().into_owned()),
        &mut ai,
        &prefs,
    )?;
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
