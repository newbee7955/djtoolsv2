use super::*;
use dj_studio::album::{PhotoFilter, S3Provider, SourceKind};
use image::{DynamicImage, GenericImageView, ImageBuffer, Rgb};
use std::collections::BTreeMap;

fn make_sample_image(w: u32, h: u32, rgb: [u8; 3]) -> DynamicImage {
    let mut img: ImageBuffer<Rgb<u8>, Vec<u8>> = ImageBuffer::new(w, h);
    for (x, y, p) in img.enumerate_pixels_mut() {
        let shift = ((x * 7 + y * 13) % 25) as u8;
        *p = Rgb([
            rgb[0].saturating_sub(shift),
            rgb[1].saturating_sub(shift),
            rgb[2].saturating_sub(shift),
        ]);
    }
    DynamicImage::ImageRgb8(img)
}

#[test]
fn video_search_matches_before_limiting_and_normalizes_existing_frames() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = AlbumDb::open(tmp.path())?;
    db.upsert_source("a", SourceKind::Local, "A", "C:/A")?;
    db.upsert_source("b", SourceKind::Local, "B", "C:/B")?;
    let old = db.add_video_source("a", "Early.mp4", "early", 2.)?;
    let long = db.add_video_source("a", "Long.mp4", "long", 500.)?;
    let other = db.add_video_source("b", "Other.mp4", "other", 2.)?;
    db.insert_video_frame(old, 0., "", &[], 0, "绿 · 自然/绿植", "")?;
    for i in 0..220 {
        db.insert_video_frame(long, i as f64 * 2., "", &[], 0, "红 · 暖色/生活", "")?;
    }
    for video in [long, other] {
        db.insert_video_frame(video, 440., "", &[], 0, "蓝 · 天空/风景", "站 台\nGate 7")?;
    }
    let find = |s| db.search_video_frames("a", s, tmp.path());
    for q in [
        "天空",
        "蓝色",
        "蓝色的天空",
        "蓝色天空",
        "蓝色 风景",
        "站台",
        "gate7",
    ] {
        let hits = find(q)?;
        assert_eq!(hits.len(), 1, "{q}");
        assert_eq!((hits[0].video_id, hits[0].timestamp_secs), (long, 440.));
    }
    assert_eq!(find("EARLY")?[0].video_id, old);
    assert_eq!(find("红色")?.len(), 48);
    assert_eq!(find("")?.len(), 48);
    assert!(find("红色汽车")?.is_empty());
    assert!(find("Other")?.is_empty());
    assert!(db
        .ranked_video_frames("a", "蓝", tmp.path(), None, || true)
        .is_err());
    Ok(())
}

#[test]
fn video_vectors_require_consent_and_follow_immutable_frame_ids() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let db = AlbumDb::open(tmp.path())?;
    db.upsert_source("a", SourceKind::Local, "A", "C:/A")?;
    db.upsert_source("b", SourceKind::Local, "B", "C:/B")?;
    let id = db.add_video_source("a", "001.mp4", "file", 4.)?;
    let add = |time| db.insert_video_frame(id, time, "", &[], 0, "灰", "");
    add(0.)?;
    add(2.)?;
    let pending = db.pending_video_frames("a", 0)?;
    let mut v = vec![0.; 768];
    v[0] = 1.;
    let find = || db.ranked_video_frames("a", "一只猫", tmp.path(), Some(&v), || false);
    assert!(!db.save_video_vector("a", pending[1].id, &v)?);
    db.set_bool("ai_consent_enabled", true)?;
    assert!(!db.save_video_vector("b", pending[1].id, &v)?);
    assert!(db.save_video_vector("a", pending[1].id, &v)?);
    assert_eq!(find()?[0].timestamp_secs, 2.);
    assert_eq!(db.pending_video_frames("a", 0)?.len(), 1);
    db.set_bool("ai_consent_enabled", false)?;
    assert!(find()?.is_empty());
    db.set_bool("ai_consent_enabled", true)?;
    db.clear_video_frames(id)?;
    add(0.)?;
    assert!(!db.save_video_vector("a", pending[0].id, &v)?);
    assert!(find()?.is_empty());
    assert_eq!(db.video_frame_count("a")?, 1);
    db.remove_video(id)?;
    assert_eq!(db.video_frame_count("a")?, 0);
    Ok(())
}

#[test]
fn exif_orientation_and_jpeg_parser_work() {
    let img = make_sample_image(40, 20, [200, 40, 40]);
    let rotated = exif::apply_orientation(img.clone(), 6);
    assert_eq!(rotated.dimensions(), (20, 40));

    // Minimal valid EXIF TIFF inside APP1
    let mut app1 = Vec::new();
    app1.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    // TIFF payload: "II" 42 + offset 8 + 1 IFD0 entry (Orientation = 6) + next 0
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"Exif\0\0II");
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes());
    tiff.extend_from_slice(&1u16.to_le_bytes()); // count
    tiff.extend_from_slice(&0x0112u16.to_le_bytes()); // Orientation
    tiff.extend_from_slice(&3u16.to_le_bytes()); // SHORT
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&6u16.to_le_bytes());
    tiff.extend_from_slice(&0u16.to_le_bytes());
    tiff.extend_from_slice(&0u32.to_le_bytes());
    let len = (tiff.len() + 2) as u16;
    app1.extend_from_slice(&len.to_be_bytes());
    app1.extend_from_slice(&tiff);
    app1.extend_from_slice(&[0xFF, 0xD9]);

    let info = exif::extract_from_bytes(&app1, "test.jpg");
    assert_eq!(info.orientation, 6);
    assert_eq!(
        exif::parse_exif_date("2025:06:15 09:30:00"),
        Some(1_749_979_800)
    );
}

#[test]
fn offline_geo_places_and_trips() {
    let place_sh = geo::nearest_place(31.23, 121.47);
    assert!(place_sh.is_some());
    let place_bj = geo::nearest_place(39.90, 116.40);
    assert!(place_bj.is_some());
    assert_ne!(place_sh, place_bj);

    let tmp = tempfile::tempdir().unwrap();
    let db = AlbumDb::open(tmp.path()).unwrap();
    db.upsert_source("local-1", SourceKind::Local, "本地", "C:/Photos")
        .unwrap();
    for (idx, (ts, lat, lng)) in [
        (1_740_000_000, 31.23, 121.47),
        (1_740_003_600, 31.24, 121.48),
        (1_741_000_000, 39.90, 116.40),
        (1_741_003_600, 39.91, 116.41),
    ]
    .into_iter()
    .enumerate()
    {
        let mut ex = exif::PhotoExif::default();
        ex.taken_at = Some(ts);
        ex.lat = Some(lat);
        ex.lng = Some(lng);
        let p = geo::nearest_place(lat, lng).unwrap_or_default();
        db.upsert_photo_meta(
            "local-1",
            &format!("p{idx}.jpg"),
            &format!("p{idx}.jpg"),
            "image",
            1024,
            ts,
            &ex,
            &p,
            None,
            None,
        )
        .unwrap();
    }
    let (pins, trips, missing) = db.map_and_trips("local-1").unwrap();
    assert_eq!(pins.len(), 2);
    for pin in &pins {
        let scoped = db
            .query_photos(
                "local-1",
                &PhotoFilter {
                    photo_ids: pin.photo_ids.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(scoped.len(), pin.count);
        assert_eq!(pin.points.len(), pin.count);
        assert!(pin
            .points
            .iter()
            .all(|(id, _, _, _)| pin.photo_ids.contains(id)));
        assert!(scoped.iter().all(|c| pin.photo_ids.contains(&c.id)));
    }
    assert_eq!(trips.len(), 2);
    assert_eq!(missing, 0);
}

#[test]
fn s3_object_listing_never_skips_malformed_entries() -> anyhow::Result<()> {
    const ITEM: &str = "<Contents><Key>fish&amp;amp;&#x2F;1.png</Key><Size>42</Size><LastModified>2025-06-15T10:00:00Z</LastModified></Contents>";
    let page = format!("<ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Name>photos</Name><IsTruncated>false</IsTruncated><KeyCount>1</KeyCount>{ITEM}</ListBucketResult>");
    let invalid = [
        page.replace(ITEM, "Maintenance")
            .replace("<KeyCount>1</KeyCount>", ""),
        page.replace(ITEM, &format!("<MaxKeys>{ITEM}</MaxKeys>"))
            .replace("<KeyCount>1</KeyCount>", ""),
        page.replace("<Size>42</Size>", ""),
        page.replace("42", "-1"),
        page.replace("2025-06-15T10:00:00Z", "unknown"),
        page.replace("fish&amp;amp;&#x2F;1.png", ""),
        page.replace("<Key>", "<Key>a.png</Key><Key>"),
        page.replace("photos", "other"),
        page.replace(ITEM, &format!("<Wrapper>{ITEM}</Wrapper>")),
        page.replace(
            "<KeyCount>",
            "<NextContinuationToken>token</NextContinuationToken><KeyCount>",
        ),
        page.replace("<KeyCount>", "<IsTruncated>false</IsTruncated><KeyCount>"),
        page.replace(ITEM, "<Error><Code>AccessDenied</Code></Error>"),
    ];
    let srv = mock_s3::MockS3Server::start_with_pages(
        mock_s3::MockS3State::default(),
        std::iter::once(page)
            .chain(invalid.iter().cloned())
            .map(|body| (200, body))
            .collect(),
    )?;
    let cfg = s3::S3EndpointConfig {
        provider: S3Provider::Minio,
        endpoint: srv.endpoint.clone(),
        region: "us-east-1".into(),
        bucket: "photos".into(),
        prefix: String::new(),
        access_key: "fixture".into(),
        secret_key: "fixture".into(),
        path_style: true,
    };
    let good = s3::list_objects_page(&cfg, None, None, 1)?;
    assert_eq!(good.objects[0].key, "fish&amp;/1.png");
    for body in invalid {
        assert!(
            s3::list_objects_page(&cfg, None, None, 1).is_err(),
            "{body}"
        );
    }
    Ok(())
}

#[test]
fn mock_s3_list_pagination_permission_fallback_and_range_exif() {
    let mut objects = BTreeMap::new();
    objects.insert(
        ("photos".into(), "a/1.jpg".into()),
        b"JPEG-PREFIX-123456".to_vec(),
    );
    objects.insert(
        ("photos".into(), "a/2.png".into()),
        b"PNG-PREFIX-ABCDEF".to_vec(),
    );
    objects.insert(("photos".into(), "a/doc.txt".into()), b"ignored".to_vec());

    let srv = mock_s3::MockS3Server::start(mock_s3::MockS3State {
        deny_list_buckets: false,
        buckets: vec!["photos".into(), "archive".into()],
        objects,
        last_auth_header: None,
    })
    .unwrap();

    let cfg = s3::S3EndpointConfig {
        provider: S3Provider::Minio,
        endpoint: srv.endpoint.clone(),
        region: "us-east-1".into(),
        bucket: "photos".into(),
        prefix: "a/".into(),
        access_key: "AKIAEXAMPLE".into(),
        secret_key: "SECRETEXAMPLE".into(),
        path_style: true,
    };

    let buckets = s3::list_buckets(&cfg, None).unwrap();
    assert_eq!(buckets, vec!["archive", "photos"]);
    assert!(srv
        .state
        .lock()
        .unwrap()
        .last_auth_header
        .as_deref()
        .is_some_and(|h| h.starts_with("AWS4-HMAC-SHA256 ")));

    // Deny ListAllMyBuckets -> explicit message + bucket test still passes
    srv.state.lock().unwrap().deny_list_buckets = true;
    assert!(s3::list_buckets(&cfg, None).is_err());
    assert!(s3::test_connection(&cfg, None).is_ok());

    let page1 = s3::list_objects_page(&cfg, None, None, 2).unwrap();
    assert_eq!(page1.objects.len(), 2);
    assert!(page1.next_token.is_some());
    let page2 = s3::list_objects_page(&cfg, None, page1.next_token.as_deref(), 2).unwrap();
    assert_eq!(page2.objects.len(), 1);

    let slice = s3::get_object_range(&cfg, None, "a/1.jpg", 0, 10).unwrap();
    assert_eq!(slice, b"JPEG-PREFIX");
}

#[test]
fn db_isolation_group_photos_cluster_backup_and_duplicates() {
    let tmp = tempfile::tempdir().unwrap();
    let db = AlbumDb::open(tmp.path()).unwrap();
    db.upsert_source("s1", SourceKind::Local, "A", "C:/A")
        .unwrap();
    db.upsert_source("s2", SourceKind::Local, "B", "C:/B")
        .unwrap();

    let img1 = make_sample_image(128, 128, [30, 80, 220]);
    let fp1 = fingerprint::compute(&img1, "sky1.jpg", true);
    let img2 = make_sample_image(128, 128, [220, 40, 40]);
    let fp2 = fingerprint::compute(&img2, "red.png", false);

    let mut ex = exif::PhotoExif::default();
    ex.taken_at = Some(1_735_689_600); // 2025-01-01
    let p1 = db
        .upsert_photo_meta(
            "s1",
            "1.jpg",
            "1.jpg",
            "image",
            100,
            1,
            &ex,
            "上海",
            Some(&fp1),
            Some("1.jpg"),
        )
        .unwrap();
    let p2 = db
        .upsert_photo_meta(
            "s1",
            "2.jpg",
            "2.jpg",
            "image",
            100,
            2,
            &ex,
            "",
            Some(&fp1),
            Some("2.jpg"),
        )
        .unwrap();
    let p3 = db
        .upsert_photo_meta(
            "s2",
            "3.png",
            "3.png",
            "image",
            100,
            3,
            &ex,
            "",
            Some(&fp2),
            Some("3.png"),
        )
        .unwrap();

    assert_eq!(
        db.query_photos("s1", &PhotoFilter::default())
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        db.query_photos("s2", &PhotoFilter::default())
            .unwrap()
            .len(),
        1
    );
    assert!(
        db.query_photos(
            "s1",
            &PhotoFilter {
                color: "蓝".into(),
                ..Default::default()
            }
        )
        .unwrap()
        .len()
            == 2
    );

    // Duplicate grouping on s1
    assert_eq!(db.find_duplicates("s1").unwrap().len(), 1);

    // People & group photo intersection
    let alice = db
        .create_person("s1", "Alice", "2020-01-01", true, true)
        .unwrap();
    let bob = db.create_person("s1", "Bob", "", false, true).unwrap();
    db.assign_photo_to_person("s1", p1, alice).unwrap();
    db.assign_photo_to_person("s1", p1, bob).unwrap();
    db.assign_photo_to_person("s1", p2, alice).unwrap();

    let group_hits = db
        .query_photos(
            "s1",
            &PhotoFilter {
                person_ids: vec![alice, bob],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(group_hits.len(), 1);
    assert_eq!(group_hits[0].id, p1);
    assert_eq!(db.growth_milestones("s1").unwrap().len(), 1);

    // Cluster backup & restore
    db.reset_auto_faces("s1").unwrap();
    assert_eq!(db.list_cluster_backups("s1").unwrap().len(), 1);
    let bid = db.list_cluster_backups("s1").unwrap()[0].id;
    db.delete_person(bob).unwrap();
    db.restore_cluster_backup(bid).unwrap();
    assert!(db
        .list_people("s1")
        .unwrap()
        .iter()
        .any(|p| p.name == "Bob"));

    // Trash & restore isolation
    db.trash_photos(&[p3]).unwrap();
    assert_eq!(
        db.query_photos("s2", &PhotoFilter::default())
            .unwrap()
            .len(),
        0
    );
    assert_eq!(
        db.query_photos(
            "s2",
            &PhotoFilter {
                include_deleted: true,
                ..Default::default()
            }
        )
        .unwrap()
        .len(),
        1
    );
    db.restore_photos(&[p3]).unwrap();
    assert_eq!(
        db.query_photos("s2", &PhotoFilter::default())
            .unwrap()
            .len(),
        1
    );
}
