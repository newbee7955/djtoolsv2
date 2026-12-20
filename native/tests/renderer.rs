use dj_native::{resolve_ui, sign_ui, Runtime};
use ed25519_dalek::SigningKey;
use std::fs;
#[test]
fn selects_signed_compatible_engine_only() -> anyhow::Result<()> {
    let home = tempfile::tempdir()?;
    let k = SigningKey::from_bytes(&[4; 32]);
    let api = Runtime {
        api: 1,
        abi: None,
        min: "1.1.0".into(),
    };
    let find = || resolve_ui(home.path(), &api, &k.verifying_key());
    assert!(find().is_err());
    let add = |v: &str| -> anyhow::Result<_> {
        let dir = home.path().join(v);
        fs::create_dir(&dir)?;
        let exe = dir.join("dj-ui.exe");
        fs::write(&exe, v)?;
        if v.starts_with("2.") {
            fs::write(dir.join(dj_native::GPUI_DLL), "kit")?;
            fs::write(dir.join("std-0123456789abcdef.dll"), "std")?;
        }
        sign_ui(&dir, v, &k)?;
        Ok(exe)
    };
    add("1.0.0")?;
    add("2.0.0")?;
    assert!(find().is_err());
    let old = add("1.1.1")?;
    assert_eq!(find()?, old);
    let new = add("1.10.0")?;
    assert_eq!(find()?, new);
    fs::write(&new, b"tamper")?;
    assert!(find().is_err());
    assert!(resolve_ui(
        home.path(),
        &Runtime {
            api: 1,
            abi: None,
            min: "../x".into()
        },
        &k.verifying_key()
    )
    .is_err());
    Ok(())
}
