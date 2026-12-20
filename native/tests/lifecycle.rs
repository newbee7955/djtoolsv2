use dj_native::*;
use ed25519_dalek::SigningKey;
use std::{
    fs,
    path::{Path, PathBuf},
};
fn key() -> SigningKey {
    SigningKey::from_bytes(&[7; 32])
}
fn package(dir: &Path, id: &str, v: &str) -> PathBuf {
    let archive = dir.join(format!("{id}-{v}.djn"));
    let file = dir.join("demo.exe");
    fs::write(&file, format!("MZ{id} {v}")).unwrap();
    pack(
        &archive,
        App {
            id: id.into(),
            title: "插件".into(),
            version: v.into(),
            api: 1,
            summary: "独立窗口".into(),
            ..Default::default()
        },
        &file,
        &[],
        &key(),
    )
    .unwrap();
    archive
}
#[test]
fn upgrades_are_per_app_atomic_and_reversible() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let store = Store::new(d.join("portable"), key().verifying_key());
    let a = package(d, "test-app", "1.0.0");
    let b = package(d, "test-app", "1.0.1");
    let c = package(d, "another-app", "1.0.0");
    assert!(store.list().unwrap().is_empty());
    store.install(&a).unwrap();
    store.install(&c).unwrap();
    let other = store.entry("another-app").unwrap();
    store.install(&b).unwrap();
    assert_eq!(
        fs::read_to_string(store.entry("test-app").unwrap()).unwrap(),
        "MZtest-app 1.0.1"
    );
    assert!(store.install(&a).is_err());
    store.change("test-app", Action::Rollback).unwrap();
    assert_eq!(
        fs::read_to_string(store.entry("test-app").unwrap()).unwrap(),
        "MZtest-app 1.0.0"
    );
    store.change("test-app", Action::Disable).unwrap();
    assert!(store.entry("test-app").is_err());
    store.change("test-app", Action::Enable).unwrap();
    store.entry("test-app").unwrap();
    store.change("test-app", Action::Remove).unwrap();
    assert!(store.entry("test-app").is_err());
    assert_eq!(store.entry("another-app").unwrap(), other);
    assert_eq!(store.list().unwrap().len(), 1);
}
#[test]
fn invalid_update_and_modified_install_never_execute() {
    let temp = tempfile::tempdir().unwrap();
    let d = temp.path();
    let store = Store::new(d.join("portable"), key().verifying_key());
    let a = package(d, "test-app", "1.0.0");
    store.install(&a).unwrap();
    let old = store.entry("test-app").unwrap();
    let b = package(d, "test-app", "1.0.1");
    let mut bytes = fs::read(&b).unwrap();
    for pos in [0, 8, 90, bytes.len() - 1] {
        bytes[pos] ^= 1;
        fs::write(&b, &bytes).unwrap();
        assert!(store.install(&b).is_err());
        bytes[pos] ^= 1;
    }
    assert_eq!(store.entry("test-app").unwrap(), old);
    assert!(Store::new(
        d.join("portable"),
        SigningKey::from_bytes(&[8; 32]).verifying_key()
    )
    .entry("test-app")
    .is_err());
    fs::write(&old, b"MZunexpected").unwrap();
    assert!(store.entry("test-app").is_err());
    assert!(store.entry("../outside").is_err());
}
#[test]
fn no_id_or_version_can_escape_store_or_impersonate_device() {
    for id in [
        "CON",
        "nul",
        "aux",
        "a.b",
        "c:/a",
        "..",
        "../evil",
        "plugin\\app",
        "",
        "lpt1",
        "com8",
        "app:stream",
    ] {
        assert!(!valid_id(id), "{}", id);
    }
}

#[test]
fn failed_health_check_keeps_previous_version_and_does_not_close_running_app() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let store = Store::new(d.join("profile"), key().verifying_key());
    let a = package(d, "example", "1.0.0");
    let b = package(d, "example", "1.1.0");
    store.install(&a).unwrap();
    let orig = store.entry("example").unwrap();
    assert!(store
        .install_validated(&b, None, |exe| {
            assert_eq!(fs::read_to_string(exe)?, "MZexample 1.1.0");
            anyhow::bail!("failed self-check")
        })
        .is_err());
    assert_eq!(orig, store.entry("example").unwrap());
    assert!(!orig
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("1.1.0")
        .exists());
    store.install(&b).unwrap();
    assert_eq!(store.list().unwrap()["example"].current.version, "1.1.0");
}

#[cfg(windows)]
#[test]
fn busy_staging_folder_can_be_activated_after_preflight() {
    use std::os::windows::fs::OpenOptionsExt;
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let store = Store::new(d.join("profile"), key().verifying_key());
    let pkg = package(d, "example", "1.0.0");
    let mut holder = None;
    let result = store.install_validated(&pkg, None, |exe| {
        // Simulate a transient Windows handle without FILE_SHARE_DELETE after
        // the validation process exits, before the version folder is moved.
        let handle = fs::File::options().read(true).share_mode(3).open(exe)?;
        holder = Some(std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(145));
            drop(handle);
        }));
        Ok(())
    });
    holder.unwrap().join().unwrap();
    result.unwrap();
    assert!(store.entry("example").unwrap().is_file());
}
