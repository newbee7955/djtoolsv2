use dj_catalog::*;
use dj_contract::*;
use ed25519_dalek::SigningKey;
use tempfile::tempdir;

fn fixture(ver: &str) -> Manifest {
    let mut m = developer_manifest(
        ver,
        vec![Command {
            id: "dev-toys.format-json".into(),
            title: "JSON".into(),
            group: "格式".into(),
            hint: "输入".into(),
            extra: String::new(),
            example: "{}".into(),
            example_extra: String::new(),
        }],
    );
    m.permissions.clear();
    m.services.clear();
    m
}
#[test]
fn crash_history_survives_window_exit_and_isolated_per_version() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let key = SigningKey::from_bytes(&[45; 32]);
    let mut cat = Catalog::open(dir, &key.verifying_key()).unwrap();
    let a = pack(dir, &fixture("2.0.0"), b"a", &key, now() + 60).unwrap();
    let b = pack(dir, &fixture("2.0.1"), b"b", &key, now() + 60).unwrap();
    cat.install(&a, true, |_, _| Ok(())).unwrap();
    for _ in 0..3 {
        cat.record_crash().unwrap()
    }
    drop(cat);
    let mut cat = Catalog::open(dir, &key.verifying_key()).unwrap();
    assert!(cat.quarantined().unwrap());
    cat.install(&b, true, |_, _| Ok(())).unwrap();
    assert!(!cat.quarantined().unwrap());
    cat.rollback(|_, _| Ok(())).unwrap();
    assert!(cat.quarantined().unwrap());
    cat.enable(false).unwrap();
    cat.enable(true).unwrap();
    assert!(!cat.quarantined().unwrap());
}
#[test]
fn selects_verified_offline_versions_by_semver_and_blocks_replacement_before_launch() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path();
    let key = SigningKey::from_bytes(&[28; 32]);
    let k = key.verifying_key();
    let a = pack(dir, &fixture("2.0.2"), b"a", &key, now() + 60).unwrap();
    let b = pack(dir, &fixture("2.0.10"), b"b", &key, now() + 60).unwrap();
    let _bad = pack(dir, &fixture("2.0.3"), b"c", &key, now() - 1).unwrap();
    assert_eq!(candidate(dir, &k, None).unwrap().0, "2.0.2");
    assert_eq!(candidate(dir, &k, Some("2.0.2")).unwrap().0, "2.0.10");
    assert!(candidate(dir, &k, Some("2.0.10")).is_none());
    let mut cat = Catalog::open(dir, &k).unwrap();
    cat.install(&a, true, |_, _| Ok(())).unwrap();
    cat.install(&b, true, |_, _| Ok(())).unwrap();
    cat.rollback(|_, _| Ok(())).unwrap();
    let alt = pack(dir, &fixture("2.0.10"), b"changed", &key, now() + 60).unwrap();
    assert!(cat
        .install(&alt, true, |_, _| panic!(
            "same version different archive launched"
        ))
        .is_err());
    assert_eq!(cat.current().unwrap().0.version, "2.0.2");
}
#[test]
fn validates_identity_compatibility_and_commands() {
    let mut m = fixture("2.0.0");
    validate(&m).unwrap();
    m.commands.push(m.commands[0].clone());
    assert!(validate(&m).is_err());
    m.commands.pop();
    m.entry = "dist/index.html".into();
    assert!(validate(&m).is_err());
    m.entry = ENTRY.into();
    m.wire.major = 2;
    assert!(validate(&m).is_err());
    m.wire.major = 1;
    m.id = "browser".into();
    assert!(validate(&m).is_err());
    m.id = TOOL_ID.into();
    m.commands[0].id = "another.action".into();
    assert!(validate(&m).is_err());
}
#[test]
fn interrupted_install_preserves_pointers_and_disabled_state() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let key = SigningKey::from_bytes(&[31; 32]);
    let mut cat = Catalog::open(dir, &key.verifying_key()).unwrap();
    let a = pack(dir, &fixture("2.0.0"), b"worker", &key, now() + 600).unwrap();
    let b = pack(dir, &fixture("2.0.1"), b"worker2", &key, now() + 600).unwrap();
    cat.install(&a, true, |_, _| Ok(())).unwrap();
    assert!(cat
        .install(&b, true, |_, _| anyhow::bail!("failed health check"))
        .is_err());
    assert_eq!(cat.state().unwrap().active.as_deref(), Some("2.0.0"));
    cat.enable(false).unwrap();
    cat.install(&b, true, |_, _| panic!("must not launch disabled"))
        .unwrap();
    assert!(!cat.state().unwrap().enabled);
    cat.enable(true).unwrap();
    cat.rollback(|_, _| Ok(())).unwrap();
    assert_eq!(cat.current().unwrap().0.version, "2.0.0");
    let modded = cat.current().unwrap().1;
    std::fs::write(modded, b"X").unwrap();
    assert!(cat.current().is_err());
    cat.uninstall().unwrap();
    assert!(cat.state().unwrap().active.is_none());
}
#[test]
fn reject_tamper_repack_expiry_and_permission_growth() {
    let root = tempdir().unwrap();
    let dir = root.path();
    let key = SigningKey::from_bytes(&[32; 32]);
    let mut cat = Catalog::open(dir, &key.verifying_key()).unwrap();
    let a = pack(dir, &fixture("2.0.0"), b"test", &key, now() + 600).unwrap();
    cat.install(&a, false, |_, _| Ok(())).unwrap();
    let a = pack(dir, &fixture("2.0.0"), b"changed", &key, now() + 600).unwrap();
    assert!(cat.install(&a, true, |_, _| Ok(())).is_err());
    let b = pack(
        dir,
        &developer_manifest("2.0.1", fixture("2.0.1").commands),
        b"test",
        &key,
        now() + 600,
    )
    .unwrap();
    assert!(cat.install(&b, false, |_, _| Ok(())).is_err());
    std::fs::write(&b, b"broken").unwrap();
    assert!(cat.install(&b, true, |_, _| Ok(())).is_err());
    let c = pack(dir, &fixture("2.0.2"), b"other", &key, now() - 1).unwrap();
    assert!(cat.install(&c, true, |_, _| Ok(())).is_err());
    let d = pack(
        dir,
        &fixture("2.0.3"),
        b"worker",
        &SigningKey::from_bytes(&[1; 32]),
        now() + 600,
    )
    .unwrap();
    assert!(cat.install(&d, true, |_, _| Ok(())).is_err());
    assert_eq!(cat.current().unwrap().0.version, "2.0.0");
}
