use dj_native::*;
use ed25519_dalek::SigningKey;
use std::fs;

#[test]
fn native_view_requires_signed_module_and_matching_gpui_image() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[7; 32]);
    let public = key.verifying_key();
    let root = tmp.path();
    let runtime = root.join("2.0.0");
    fs::create_dir(&runtime)?;
    fs::write(runtime.join("dj-ui.exe"), "test runner")?;
    assert!(sign_ui(&runtime, "2.0.0", &key).is_err());
    fs::write(runtime.join("dj_gpui_v1.dll"), "shared widgets")?;
    let stdlib = runtime.join("std-0123456789abcdef.dll");
    fs::write(&stdlib, "test std")?;
    sign_ui(&runtime, "2.0.0", &key)?;
    let rt = Runtime {
        api: 2,
        min: "2.0.0".into(),
        abi: Some(gpui_digest(&runtime)?),
    };
    resolve_ui(root, &rt, &public)?;
    fs::write(&stdlib, "changed")?;
    assert!(resolve_ui(root, &rt, &public).is_err());
    fs::write(&stdlib, "test std")?;
    fs::write(runtime.join("dj_gpui_v1.dll"), "changed widgets")?;
    assert!(resolve_ui(root, &rt, &public).is_err());
    sign_ui(&runtime, "2.0.0", &key)?;
    assert!(resolve_ui(root, &rt, &public).is_err());
    let app = App {
        id: "studio".into(),
        api: 3,
        version: "2.3.0".into(),
        title: "视图".into(),
        runtime: Some(rt),
        ..Default::default()
    };
    let controller = root.join("test.exe");
    fs::write(&controller, b"controller")?;
    let module = root.join("view.dll");
    fs::write(&module, b"view")?;
    let bundle = root.join("test.djn");
    assert!(pack(&bundle, app.clone(), &controller, &[], &key).is_err());
    let mut wrong = app.clone();
    wrong.api = 2;
    assert!(pack(
        &bundle,
        wrong,
        &controller,
        std::slice::from_ref(&module),
        &key
    )
    .is_err());
    pack(&bundle, app.clone(), &controller, &[module], &key)?;
    let store = Store::new(root.join("profile"), public);
    store.install(&bundle)?;
    let installed = store.entry("studio")?.with_file_name("view.dll");
    assert_eq!(fs::read(&installed)?, b"view");
    fs::write(&installed, "not signed")?;
    assert!(store.entry("studio").is_err());
    // Keep the healthy controller pinned. A view repair must not move it.
    use std::os::windows::fs::OpenOptionsExt;
    let _controller = fs::File::options()
        .read(true)
        .share_mode(1)
        .open(installed.with_file_name("app.exe"))?;
    store.install(&bundle)?;
    assert_eq!(fs::read(&installed)?, b"view");
    fs::remove_file(&installed)?;
    store.install(&bundle)?;
    assert_eq!(fs::read(&installed)?, b"view");
    store.entry("studio")?;
    Ok(())
}

#[test]
fn pinned_runtime_reuses_only_a_matching_signed_image() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let key = SigningKey::from_bytes(&[5; 32]);
    let root = tmp.path();
    let dir = root.join("2.1.0");
    fs::create_dir(&dir)?;
    fs::write(dir.join("dj-ui.exe"), "test runner")?;
    fs::write(dir.join(GPUI_DLL), "widgets")?;
    fs::write(dir.join("std-0123456789abcdef.dll"), "standard")?;
    sign_ui(&dir, "2.1.0", &key)?;
    let rt = Runtime {
        api: 2,
        min: "2.0.0".into(),
        abi: Some(gpui_digest(&dir)?),
    };
    let session = UiSession::new(root.to_owned(), key.verifying_key());
    let image = session.resolve(&rt)?;
    assert_eq!(session.resolve(&rt)?, image);
    let mut panel = rt.clone();
    panel.abi = None;
    assert_eq!(session.resolve(&panel)?, image);
    assert_eq!(session.verifications(), 1);
    assert!(fs::write(dir.join(GPUI_DLL), "replacement").is_err());
    assert!(fs::rename(dir.join("ui.sig"), dir.join("old.sig")).is_err());
    let mut wrong = rt.clone();
    wrong.abi = Some("f".repeat(64));
    assert!(session.resolve(&wrong).is_err());
    wrong.abi = None;
    wrong.min = "2.2.0".into();
    assert!(session.resolve(&wrong).is_err());
    fs::write(dir.join("unknown.DLL"), "extra")?;
    assert!(session.resolve(&panel).is_err());
    fs::remove_file(dir.join("unknown.DLL"))?;
    assert_eq!(session.resolve(&rt)?, image);
    let newer = root.join("2.2.0");
    fs::create_dir(&newer)?;
    assert!(session.resolve(&panel).is_err());
    drop(session);
    fs::write(dir.join(GPUI_DLL), "replacement")?;
    fs::remove_dir(&newer)?;
    assert!(UiSession::new(root.to_owned(), key.verifying_key())
        .resolve(&panel)
        .is_err());
    Ok(())
}
