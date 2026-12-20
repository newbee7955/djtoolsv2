use super::*;
use crate::face::{self, DetectedFace};
use anyhow::Result;

fn fixture() -> Result<(tempfile::TempDir, AlbumDb)> {
    let root = tempfile::tempdir()?;
    let db = AlbumDb::open(root.path())?;
    for sid in ["a", "b"] {
        db.upsert_source(sid, SourceKind::Local, sid, sid)?;
    }
    Ok((root, db))
}
fn photo(db: &AlbumDb, sid: &str, i: usize) -> Result<i64> {
    let name = format!("{i}.jpg");
    db.upsert_photo_meta(
        sid,
        &name,
        &name,
        "image",
        1024,
        1,
        &PhotoExif::default(),
        "",
        None,
        None,
    )
}
fn detection(x: f32, v: &[f32]) -> DetectedFace {
    DetectedFace {
        x,
        y: 0.2,
        w: 0.2,
        h: 0.25,
        score: 0.97,
        embedding: v.to_vec(),
    }
}
fn regroup(db: &AlbumDb) -> Result<usize> {
    db.regroup_faces("a", 0.45, false, || false)
}
#[test]
fn hundreds_of_legacy_groups_converge_once_and_restore_exactly() -> Result<()> {
    let (_root, db) = fixture()?;
    let tx = db.conn.unchecked_transaction()?;
    let n = 320;
    let mut expected = Vec::new();
    for i in 0..n {
        let p = photo(&db, "a", i)?;
        let pid = db.create_person("a", &format!("人物 {}", i + 1), "", false, false)?;
        let vector = encode_sig(&[1.0, (i as f32 * 0.02).sin() * 0.14, 0.02]);
        db.conn.execute("INSERT INTO faces(source_id,photo_id,person_id,x,y,w,h,embedding) VALUES('a',?1,?2,0.1,0.2,0.2,0.3,?3)",params![p,pid,vector])?;
        expected.push((db.conn.last_insert_rowid(), pid));
    }
    db.conn.execute("INSERT INTO faces(source_id,photo_id,person_id,x,y,w,h,embedding) SELECT source_id,photo_id,person_id,x+0.001,y,w,h,embedding FROM faces LIMIT 1",[])?;
    let unknown = photo(&db, "a", 1000)?;
    let pid = db.create_person("a", "人物 900", "", false, false)?;
    db.conn.execute(
        "INSERT INTO faces(source_id,photo_id,person_id) VALUES('a',?1,?2)",
        params![unknown, pid],
    )?;
    let p2 = photo(&db, "b", 0)?;
    db.assign_photo_to_person("b", p2, db.create_person("b", "其他相册", "", false, true)?)?;
    tx.commit()?;
    assert!(db.needs_face_repair("a")?);
    let start = std::time::Instant::now();
    assert_eq!(regroup(&db)?, 1);
    eprintln!(
        "cached regroup of {n} synthetic groups in {:?}",
        start.elapsed()
    );
    assert!(!db.needs_face_repair("a")?);
    let people = db.list_people("a")?;
    assert_eq!(people.len(), 2);
    assert_eq!(
        (people[0].id, people[0].photo_count, people[0].face_count),
        (expected[0].1, n, n)
    );
    assert_eq!(people[1].id, pid);
    assert_eq!(regroup(&db)?, 1);
    assert_eq!(db.list_people("a")?[0].id, expected[0].1);
    let backups = db.list_cluster_backups("a")?;
    assert_eq!(backups.len(), 1);
    db.restore_cluster_backup(backups[0].id)?;
    assert_eq!(db.list_people("a")?.len(), n + 1);
    let samples = db.load_face_samples("a")?;
    assert_eq!(samples.len(), n + 2);
    for (fid, pid) in expected {
        assert!(samples
            .iter()
            .any(|s| s.id == fid && s.person_id == Some(pid) && s.embedding.len() == 3));
    }
    assert_eq!(db.list_people("b")?[0].name, "其他相册");
    assert!(!db.needs_face_repair("a")?);
    Ok(())
}
#[test]
fn repeated_photo_scan_preserves_ids_separates_faces_and_keeps_manual_split() -> Result<()> {
    let (_root, db) = fixture()?;
    let p = photo(&db, "a", 1)?;
    let q = photo(&db, "a", 2)?;
    let faces = [
        detection(0.1, &[1., 0.]),
        detection(0.102, &[1., 0.]),
        detection(0.61, &[1., 0.]),
    ];
    db.record_detected_faces("a", p, &faces)?;
    db.record_detected_faces("a", q, &faces[..1])?;
    let before = db.load_face_samples("a")?;
    assert_eq!(before.len(), 3);
    assert_eq!(regroup(&db)?, 2);
    let people = db.list_people("a")?;
    let both = people.iter().find(|p| p.photo_count == 2).unwrap().id;
    let other = people.iter().find(|p| p.photo_count == 1).unwrap().id;
    db.rename_person(both, "家人")?;
    db.set_person_birthday(both, "2011-02-03", true)?;
    db.set_person_cover(both, p)?;
    let split = db.split_photos("a", both, "家人", &[q])?;
    db.record_detected_faces("a", p, &faces)?;
    db.record_detected_faces("a", q, &faces[..1])?;
    regroup(&db)?;
    let after = db.load_face_samples("a")?;
    assert_eq!(
        before.iter().map(|s| s.id).collect::<Vec<_>>(),
        after.iter().map(|s| s.id).collect::<Vec<_>>()
    );
    assert!(after
        .iter()
        .any(|s| s.photo_id == p && s.person_id == Some(other)));
    assert!(after
        .iter()
        .any(|s| s.photo_id == p && s.person_id == Some(both) && s.is_manual));
    assert!(after
        .iter()
        .any(|s| s.photo_id == q && s.person_id == Some(split) && s.is_manual));
    db.reset_auto_faces("a")?;
    assert_eq!(db.list_people("a")?.len(), 2);
    let snap = db.list_cluster_backups("a")?[0].id;
    db.restore_cluster_backup(snap)?;
    let people = db.list_people("a")?;
    assert_eq!(people.len(), 3);
    assert!(people
        .iter()
        .any(|p| p.id == both && p.is_family && p.birthday == "2011-02-03"));
    assert!(people.iter().any(|p| p.id == split && p.photo_count == 1));
    Ok(())
}
#[test]
fn removal_and_invalid_features_never_rebound_and_abort_is_retryable() -> Result<()> {
    let (_root, db) = fixture()?;
    let p = photo(&db, "a", 1)?;
    let f = [detection(0.2, &[1., 0.])];
    db.record_detected_faces("a", p, &f)?;
    assert!(db.regroup_faces("a", 0.45, true, || true).is_err());
    assert!(db.needs_face_repair("a")?);
    assert!(db.list_cluster_backups("a")?.is_empty());
    assert_eq!(regroup(&db)?, 1);
    let person = db.list_people("a")?[0].id;
    db.remove_photo_from_person(p, person)?;
    db.record_detected_faces("a", p, &f)?;
    assert_eq!(regroup(&db)?, 0);
    assert_eq!(db.load_face_samples("a")?.len(), 1);
    assert!(db.load_face_samples("a")?[0].person_id.is_none());
    assert!(!face::usable(&[0., 0.]));
    assert!(!face::usable(&[f32::NAN, 1.]));
    assert!(db.record_detected_faces("b", p, &f).is_err());
    Ok(())
}
#[test]
fn reciprocal_centers_reduce_fragmentation_without_bridging_cooccurrence() {
    let sample = |id: i64, photo: i64, degree: f32| FaceSample {
        id,
        photo_id: photo,
        person_id: None,
        is_manual: false,
        embedding: vec![degree.to_radians().cos(), degree.to_radians().sin()],
    };
    let mut data = [
        sample(1, 1, 0.),
        sample(2, 2, 80.),
        sample(3, 3, 30.),
        sample(4, 4, 50.),
    ];
    assert_eq!(face::cluster_auto_faces(&data, 0.45).len(), 1);
    data[1].photo_id = 1;
    assert_eq!(face::cluster_auto_faces(&data, 0.45).len(), 2);
    data[3].is_manual = true;
    assert!(face::cluster_auto_faces(&data, 0.45)
        .iter()
        .all(|(_, ids)| !ids.contains(&4)));
}

#[test]
fn interrupted_sql_commit_preserves_prior_assignments_and_version() -> Result<()> {
    let (_root, db) = fixture()?;
    let p = photo(&db, "a", 1)?;
    let q = photo(&db, "a", 2)?;
    let f = [detection(0.2, &[1., 0.])];
    db.record_detected_faces("a", p, &f)?;
    db.record_detected_faces("a", q, &f)?;
    let samples = db.load_face_samples("a")?;
    db.apply_face_clusters(
        "a",
        vec![(0, vec![samples[0].id]), (1, vec![samples[1].id])],
    )?;
    let old = db.list_people("a")?;
    assert_eq!(old.len(), 2);
    db.conn.execute_batch("CREATE TEMP TRIGGER interrupt_repair BEFORE INSERT ON face_group_versions BEGIN SELECT RAISE(ABORT,'synthetic failure'); END;")?;
    assert!(regroup(&db).is_err());
    assert!(db.needs_face_repair("a")?);
    assert_eq!(db.list_people("a")?.len(), 2);
    assert!(db.list_cluster_backups("a")?.is_empty());
    db.conn.execute_batch("DROP TRIGGER interrupt_repair;")?;
    assert_eq!(regroup(&db)?, 1);
    assert_eq!(db.list_people("a")?.len(), 1);
    assert!(!db.needs_face_repair("a")?);
    let cross = photo(&db, "b", 4)?;
    assert!(db.assign_photo_to_person("a", cross, old[0].id).is_err());
    Ok(())
}

#[test]
fn old_schema_reopens_and_protects_mixed_unknown_group() -> Result<()> {
    let (root, db) = fixture()?;
    for i in 0..4 {
        let photo = photo(&db, "a", i)?;
        db.record_detected_faces("a", photo, &[detection(0.25, &[0.99, 0.01])])?;
    }
    let ids = db
        .load_face_samples("a")?
        .iter()
        .map(|f| f.id)
        .collect::<Vec<_>>();
    db.apply_face_clusters(
        "a",
        vec![(0, ids[..2].to_vec()), (1, vec![ids[2]]), (2, vec![ids[3]])],
    )?;
    db.conn
        .execute("UPDATE faces SET embedding=X'' WHERE id=?1", [ids[0]])?;
    let keep = db.list_people("a")?[0].id;
    let empty = db.create_person("a", "未确认", "", false, false)?;
    db.conn.execute_batch("DROP TABLE face_group_versions; DROP TABLE cluster_saved_faces; DROP TABLE cluster_saved_people;")?;
    drop(db);
    let reopened = AlbumDb::open(root.path())?;
    assert!(reopened.needs_face_repair("a")?);
    assert_eq!(regroup(&reopened)?, 1);
    let people = reopened.list_people("a")?;
    assert_eq!(people.len(), 3);
    assert!(people.iter().any(|p| p.id == keep && p.face_count == 2));
    assert!(people.iter().any(|p| p.id == empty));
    drop(reopened);
    let reopened = AlbumDb::open(root.path())?;
    assert!(!reopened.needs_face_repair("a")?);
    reopened.restore_cluster_backup(reopened.list_cluster_backups("a")?[0].id)?;
    assert_eq!(reopened.list_people("a")?.len(), 4);
    Ok(())
}

#[test]
fn legacy_v2_repair_respects_named_people_exclusions_and_user_threshold() -> Result<()> {
    let (_temp, db) = fixture()?;
    let old = photo(&db, "a", 1)?;
    let new = photo(&db, "a", 2)?;
    let f = [detection(0.3, &[1., 0.])];
    db.record_detected_faces("a", old, &f)?;
    regroup(&db)?;
    let person = db.list_people("a")?[0].id;
    db.rename_person(person, "家人")?;
    db.set_person_cover(person, old)?;
    db.set_person_birthday(person, "1990-03-01", true)?;
    db.record_detected_faces("a", new, &f)?;
    db.conn.execute(
        "UPDATE face_group_versions SET version=2 WHERE source_id='a'",
        [],
    )?;
    assert!(db.needs_face_repair("a")?);
    db.regroup_faces("a", 0.40, false, || false)?;
    assert!(!db.needs_face_repair("a")?);
    assert_eq!(db.face_threshold("a"), 0.40);
    assert_eq!(db.face_threshold("b"), 0.38);
    let people = db.list_people("a")?;
    assert_eq!(people.len(), 1);
    let p = &people[0];
    assert!(p.id == person && p.name == "家人" && p.birthday == "1990-03-01" && p.is_family);
    assert_eq!((p.cover_photo_id, p.photo_count), (Some(old), 2));
    let backup = db.list_cluster_backups("a")?[0].id;
    db.remove_photo_from_person(new, person)?;
    regroup(&db)?;
    assert_eq!(db.list_people("a")?[0].photo_count, 1);
    db.restore_cluster_backup(backup)?;
    assert_eq!(db.list_people("a")?[0].photo_count, 1);
    assert_eq!(db.load_face_samples("a")?.len(), 2);
    Ok(())
}
#[test]
fn ambiguous_named_examples_do_not_auto_merge_or_create_a_chain() -> Result<()> {
    let (_temp, db) = fixture()?;
    for n in 0..3 {
        let photo = photo(&db, "a", n)?;
        db.record_detected_faces("a", photo, &[detection(0.3, &[1., 0.])])?;
        if n < 2 {
            let pid = db.create_person("a", &format!("家庭 {n}"), "", true, true)?;
            db.assign_photo_to_person("a", photo, pid)?;
        }
    }
    db.regroup_faces("a", 0.38, false, || false)?;
    assert_eq!(db.list_people("a")?.len(), 3);
    assert_eq!(db.face_review("a")?.len(), 1);
    assert!(db.list_people("a")?.iter().all(|p| p.photo_count == 1));
    Ok(())
}

#[test]
fn regroup_rechecks_manual_edits_after_concurrent_write() -> Result<()> {
    let (root, db) = fixture()?;
    let other = AlbumDb::open(root.path())?;
    let a = photo(&db, "a", 1)?;
    let b = photo(&db, "a", 2)?;
    for id in [a, b] {
        db.record_detected_faces("a", id, &[detection(0.2, &[1., 0.])])?;
    }
    let calls = std::cell::Cell::new(0usize);
    let manual = db.create_person("a", "长辈", "1980-01-01", true, true)?;
    db.regroup_faces("a", 0.38, true, || {
        calls.set(calls.get() + 1);
        if calls.get() == 2 {
            other.assign_photo_to_person("a", a, manual).unwrap();
            other.set_person_cover(manual, a).unwrap();
        }
        false
    })?;
    let people = db.list_people("a")?;
    assert_eq!(people.len(), 1);
    assert_eq!(
        (
            people[0].id,
            people[0].cover_photo_id,
            people[0].photo_count
        ),
        (manual, Some(a), 2)
    );
    let snapshots = db.list_cluster_backups("a")?;
    assert_eq!(snapshots.len(), 1);
    // An absent source file must not make the entire snapshot unrestorable.
    db.conn.execute("DELETE FROM photos WHERE id=?1", [b])?;
    db.restore_cluster_backup(snapshots[0].id)?;
    assert_eq!(db.list_people("a")?[0].photo_count, 1);
    Ok(())
}
