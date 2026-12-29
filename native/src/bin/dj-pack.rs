use anyhow::{ensure, Result};
use dj_native::{pack, App};
use ed25519_dalek::SigningKey;
use std::{env, fs, path::PathBuf};
fn main() -> Result<()> {
    let args = env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .collect::<Vec<_>>();
    ensure!(
        args.len() >= 4,
        "dj-pack <private.key> <app.json> <app.exe> <out.djn> [worker.djp worker.djp.sig …]"
    );
    let key = SigningKey::from_bytes(fs::read(&args[0])?.as_slice().try_into()?);
    if args[1].as_os_str() == "--catalog" {
        let bytes = fs::read(&args[2])?;
        fs::write(&args[3], dj_native::catalog::sign(&bytes, &key)?)?;
        return Ok(());
    }
    if args[1].as_os_str() == "--verify-catalog" {
        dj_native::catalog::decode(
            &fs::read(&args[2])?,
            &fs::read(&args[3])?,
            &key.verifying_key(),
        )?;
        return Ok(());
    }
    if args[1].as_os_str() == "--verify-plugin" {
        let temp = tempfile::tempdir()?;
        let store = dj_native::Store::new(temp.path().into(), key.verifying_key());
        let app = store.install(&args[2])?;
        fs::write(&args[3], serde_json::to_vec(&app)?)?;
        return Ok(());
    }
    if args[1].as_os_str() == "--release" {
        return dj_native::sign_release(&args[2], &args[3], &key);
    }
    if args[1].as_os_str() == "--verify-release" {
        dj_native::verify_release(
            &fs::read(&args[2])?,
            &fs::read(&args[3])?,
            &key.verifying_key(),
        )?;
        return Ok(());
    }
    if args[1].as_os_str() == "--host-release" {
        let bytes = fs::read(&args[2])?;
        fs::write(&args[3], dj_native::host_release::sign(&bytes, &key)?)?;
        return Ok(());
    }
    if args[1].as_os_str() == "--verify-host-release" {
        dj_native::host_release::decode(
            &fs::read(&args[2])?,
            &fs::read(&args[3])?,
            &key.verifying_key(),
        )?;
        return Ok(());
    }
    if args[1].as_os_str() == "--runtime" {
        return dj_native::sign_ui(&args[2], &args[3].to_string_lossy(), &key);
    }
    let app: App = serde_json::from_slice(&fs::read(&args[1])?)?;
    pack(&args[3], app, &args[2], &args[4..], &key)
}
