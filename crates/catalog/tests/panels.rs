use dj_catalog::*;
use ed25519_dalek::SigningKey;
#[test]
fn structured_preview_replaces_the_plain_text_worker() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[21; 32]);
    let m = panel_manifest("knowledge-base")?;
    pack(root.path(), &m, b"new-extractor", &key, now() + 300)?;
    let newer = candidate_for(root.path(), &key.verifying_key(), Some("2.0.1"), &m.id);
    assert_eq!(newer.map(|row| row.0), Some(m.version.clone()));
    assert!(candidate_for(root.path(), &key.verifying_key(), Some(&m.version), &m.id).is_none());
    Ok(())
}
#[test]
fn panel_has_own_publisher_slot_and_permissions() {
    let root = tempfile::tempdir().unwrap();
    let key = SigningKey::from_bytes(&[7; 32]);
    let mut md = panel_manifest("markdown-editor").unwrap();
    let path = pack(root.path(), &md, b"test", &key, now() + 300).unwrap();
    let mut wrong = Catalog::open(root.path(), &key.verifying_key()).unwrap();
    assert!(wrong
        .install(&path, true, |_, _| panic!("wrong slot"))
        .is_err());
    let mut scoped = Catalog::for_plugin(
        &root.path().join("md"),
        &key.verifying_key(),
        "markdown-editor",
    )
    .unwrap();
    scoped.install(&path, true, |_, _| Ok(())).unwrap();
    assert_eq!(scoped.verified().unwrap().0, md);
    md.permissions.push(dj_contract::Permission {
        op: "network".into(),
        scope: "all".into(),
        required: false,
    });
    assert!(validate(&md).is_err());
    assert!(panel_manifest("browser").is_err());
}

#[test]
fn long_worker_cache_can_install_and_reopen() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let cache = root
        .path()
        .join("deep-profile-".repeat(6))
        .join("a".repeat(64))
        .join("panels/knowledge-base");
    let key = SigningKey::from_bytes(&[17; 32]);
    let manifest = panel_manifest("knowledge-base")?;
    let package = pack(root.path(), &manifest, b"image", &key, now() + 300)?;
    let open = || Catalog::for_plugin(&cache, &key.verifying_key(), "knowledge-base");
    let mut db = open()?;
    db.install(&package, true, |_, _| Ok(()))?;
    drop(db);
    let db = open()?;
    assert_eq!(db.verified()?.1, b"image");
    Ok(())
}
