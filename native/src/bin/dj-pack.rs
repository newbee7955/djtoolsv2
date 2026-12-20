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
    if args[1].as_os_str() == "--release" {
        return dj_native::sign_release(&args[2], &args[3], &key);
    }
    if args[1].as_os_str() == "--runtime" {
        return dj_native::sign_ui(&args[2], &args[3].to_string_lossy(), &key);
    }
    let app: App = serde_json::from_slice(&fs::read(&args[1])?)?;
    pack(&args[3], app, &args[2], &args[4..], &key)
}
