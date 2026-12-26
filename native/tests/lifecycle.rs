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

#[test]
fn interrupted_first_install_reuses_only_signed_files_and_commits_once() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    let mut packages = Vec::new();
    for id in ["alpha", "beta", "gamma"] {
        let file = package(d, id, "1.2.3");
        packages.push((store.inspect(&file)?, file));
    }
    let conflict = d.join("native-v1/apps/beta/1.2.3");
    fs::create_dir_all(&conflict)?;
    assert!(store.init_bundled(&packages).is_err());
    assert!(!store.initialized() && store.list()?.is_empty());
    fs::remove_dir(conflict)?;
    store.init_bundled(&packages)?;
    assert_eq!(store.list()?.len(), 3);
    for (app, _) in &packages {
        store.entry(&app.id)?;
    }
    store.change("alpha", Action::Remove)?;
    assert!(store.init_bundled(&packages).is_err());
    assert!(!store.list()?.contains_key("alpha"));
    Ok(())
}

#[test]
fn repair_after_rollback_keeps_the_newer_image_and_rejects_a_replacement() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    let a = package(d, "example", "1.0.0");
    let b = package(d, "example", "1.1.0");
    store.install(&a)?;
    let old = store.entry("example")?;
    let newer = store.install(&b)?;
    let newer_dir = store.entry("example")?.parent().unwrap().to_owned();
    store.change("example", Action::Rollback)?;
    let index = d.join("native-v1/apps.json");
    let before = fs::read(&index)?;
    fs::remove_file(&old)?;
    store.install(&a)?;
    assert_eq!(fs::read(&index)?, before);
    assert_eq!(fs::read(&old)?, b"MZexample 1.0.0");
    let other = d.join("replacement.djn");
    fs::write(d.join("demo.exe"), "replacement")?;
    pack(&other, newer, &d.join("demo.exe"), &[], &key())?;
    assert!(store.install(&other).is_err());
    assert_eq!(fs::read(newer_dir.join("app.exe"))?, b"MZexample 1.1.0");
    let hidden = d.join("not-installed");
    fs::rename(&newer_dir, &hidden)?;
    assert!(
        store.install(&other).is_err(),
        "lost the rollback signature"
    );
    fs::rename(hidden, newer_dir)?;
    assert_eq!(fs::read(index)?, before);
    store.install(&b)?;
    assert_eq!(fs::read(store.entry("example")?)?, b"MZexample 1.1.0");
    store.change("example", Action::Rollback)?;
    assert_eq!(store.entry("example")?, old);
    Ok(())
}

#[cfg(windows)]
#[test]
fn a_sharing_violation_does_not_authorize_removal_or_repair() -> anyhow::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    let package = package(d, "example", "1.0.0");
    let app = store.install(&package)?;
    let exe = store.entry("example")?;
    let lock = fs::File::options().read(true).share_mode(0).open(&exe)?;
    assert!(store.needs_repair(&app).is_err());
    assert!(store
        .install_validated(&package, None, |_| panic!("unexpected repair"))
        .is_err());
    store.change("example", Action::Remove)?;
    assert!(exe.is_file() && exe.with_file_name("index.sig").is_file());
    drop(lock);
    store.install(&package)?;
    assert_eq!(store.entry("example")?, exe);
    Ok(())
}

#[test]
fn same_signature_repairs_only_damaged_files_without_changing_the_slot() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    store.install(&package(d, "example", "1.0.0"))?;
    let package = package(d, "example", "1.1.0");
    let current = store.install(&package)?;
    let exe = store.entry("example")?;
    let notes = exe.with_file_name("notes.txt");
    fs::write(&notes, "keep")?;
    store.change("example", Action::Disable)?;
    let index = d.join("native-v1/apps.json");
    let before = fs::read(&index)?;
    assert!(store.install(&package).is_err(), "healthy duplicate");
    fs::remove_file(&exe)?;
    let alternate = d.join("alternate.djn");
    fs::write(d.join("demo.exe"), "different content")?;
    pack(&alternate, current, &d.join("demo.exe"), &[], &key())?;
    let reject = |file: &Path| {
        assert!(store
            .install_validated(file, None, |_| panic!("unexpected preflight"))
            .is_err());
        assert!(!exe.exists());
    };
    reject(&alternate);
    let corrupt = d.join("corrupt.djn");
    let mut bytes = fs::read(&package)?;
    bytes.pop();
    fs::write(&corrupt, bytes)?;
    reject(&corrupt);
    let mut checked = false;
    assert!(store
        .install_validated(&package, None, |staged| {
            checked = true;
            assert_ne!(staged, exe);
            assert_eq!(fs::read(staged)?, b"MZexample 1.1.0");
            anyhow::bail!("preflight failure")
        })
        .is_err());
    assert!(checked && !exe.exists());
    store.install(&package)?;
    assert_eq!(fs::read(&exe)?, b"MZexample 1.1.0");
    fs::write(&exe, b"MZchanged 1.1.0")?;
    store.install(&package)?;
    assert_eq!(fs::read(&exe)?, b"MZexample 1.1.0");
    assert_eq!(fs::read(index)?, before);
    assert_eq!(fs::read(notes)?, b"keep");
    store.change("example", Action::Enable)?;
    store.change("example", Action::Rollback)?;
    assert_eq!(fs::read(store.entry("example")?)?, b"MZexample 1.0.0");
    Ok(())
}

#[test]
fn repairing_workers_rechecks_the_staged_payload_before_any_replacement() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    let package = package(d, "example", "1.0.0");
    let app = store.inspect(&package)?;
    let worker = d.join("worker.djp");
    fs::write(&worker, "worker")?;
    pack(&package, app, &d.join("demo.exe"), &[worker], &key())?;
    store.install(&package)?;
    let exe = store.entry("example")?;
    let bundled = exe.with_file_name("bundled");
    fs::remove_file(bundled.join("worker.djp"))?;
    fs::remove_dir(&bundled)?;
    fs::remove_file(&exe)?;
    assert!(store
        .install_validated(&package, None, |staged| {
            fs::write(staged.with_file_name("bundled/worker.djp"), "changed")?;
            Ok(())
        })
        .is_err());
    assert!(!exe.exists() && !bundled.exists());
    store.install(&package)?;
    assert_eq!(store.entry("example")?, exe);
    assert_eq!(fs::read(bundled.join("worker.djp"))?, b"worker");
    Ok(())
}

#[test]
fn uninstall_after_missing_entry_allows_a_clean_reinstall() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    let package = package(d, "example", "1.0.0");
    store.install(&package)?;
    let exe = store.entry("example")?;
    fs::remove_file(&exe)?;
    store.change("example", Action::Remove)?;
    assert!(!exe.parent().unwrap().exists());
    store.install(&package)?;
    let keep = exe.with_file_name("note.txt");
    fs::write(&keep, "keep")?;
    store.change("example", Action::Remove)?;
    store.install(&package)?;
    assert_eq!(fs::read(keep)?, b"keep");
    assert_eq!(fs::read(store.entry("example")?)?, b"MZexample 1.0.0");
    Ok(())
}

#[test]
fn invalid_plugin_actions_are_rejected_before_window_dispatch() {
    for id in [SERVICES, "SYSTEM-SERVICES", "../other", ""] {
        for action in [
            Action::Enable,
            Action::Disable,
            Action::Remove,
            Action::Rollback,
        ] {
            assert!(check_action(id, &action).is_err(), "{id}");
        }
    }
}

#[test]
fn invalid_slot_never_requests_shutdown() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let d = temp.path();
    let store = Store::new(d.into(), key().verifying_key());
    let invalid = |id, action| {
        assert!(store
            .change_validated(id, action, |_, _| panic!("unexpected stop"))
            .is_err());
    };
    invalid("missing", Action::Disable);
    invalid("missing", Action::Remove);
    store.install(&package(d, "example", "1.0.0"))?;
    invalid("example", Action::Rollback);
    let prev = store.entry("example")?;
    store.install(&package(d, "example", "1.1.0"))?;
    fs::remove_file(prev)?;
    invalid("example", Action::Rollback);
    assert_eq!(fs::read(store.entry("example")?)?, b"MZexample 1.1.0");
    Ok(())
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
