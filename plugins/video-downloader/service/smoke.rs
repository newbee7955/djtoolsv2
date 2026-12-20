use super::downloader_svc::Service;
use anyhow::{ensure, Result};
use dj_studio::downloader::{AuthState, Op};
use ed25519_dalek::VerifyingKey;
use std::path::Path;

pub fn check(_dir: &Path, _key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("dl-smoke");
    std::fs::create_dir_all(&root)?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut svc = Service::new(&root);
    let view = svc.handle(Op::Refresh, &prefs)?;
    ensure!(view.auth.state == AuthState::Unauthorized);

    let view = svc.handle(
        Op::SaveDouyinAuth {
            cookie: "ttwid=demo; sessionid=smoke-token-123".into(),
        },
        &prefs,
    )?;
    ensure!(view.auth.state == AuthState::Unknown);
    let view = svc.handle(Op::ClearDouyinAuth, &prefs)?;
    ensure!(view.auth.state == AuthState::Unauthorized);
    svc.shutdown();
    Ok(())
}
