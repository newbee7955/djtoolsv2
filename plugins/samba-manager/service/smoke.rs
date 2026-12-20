use super::samba_svc::{store, Service};
use anyhow::{ensure, Result};
use dj_smb2::mock::{MockSmbPolicy, MockSmbServer};
use dj_studio::samba::{ConnStatus, Op, SambaProfileDraft};
use ed25519_dalek::VerifyingKey;
use std::path::Path;

pub fn check(_dir: &Path, _key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let share_root = temp.path().join("share");
    let prof_root = temp.path().join("profile");
    std::fs::create_dir_all(share_root.join("sub"))?;
    std::fs::create_dir_all(&prof_root)?;
    std::fs::write(
        share_root.join("sub/hello.txt"),
        "豆角 Samba 自检".as_bytes(),
    )?;

    let srv = MockSmbServer::start(
        share_root,
        MockSmbPolicy {
            share: "work".into(),
            username: "user1".into(),
            password: "pw1".into(),
            allow_anonymous: false,
            denied_names: vec![],
            require_signing: true,
        },
    )?;

    let prefs = crate::prefs::Service::open(&prof_root)?;
    let mut svc = Service::new(&prof_root);
    let view = svc.handle(
        Op::SaveProfile {
            id: None,
            name: "自检 NAS".into(),
            config: SambaProfileDraft {
                host: "127.0.0.1".into(),
                port: srv.port,
                share: "work".into(),
                base_path: "sub".into(),
                username: "user1".into(),
                password: Some("pw1".into()),
                domain: String::new(),
            },
        },
        &prefs,
    )?;
    ensure!(view.profiles.len() == 1);
    let id = view.profiles[0].id.clone();

    let view = svc.handle(Op::Connect { id: id.clone() }, &prefs)?;
    ensure!(view.conn_status == ConnStatus::Connected && view.current_path == "sub");
    ensure!(view.entries.iter().any(|e| e.name == "hello.txt"));

    let view = svc.handle(
        Op::PreviewText {
            profile_id: id.clone(),
            path: "sub/hello.txt".into(),
        },
        &prefs,
    )?;
    ensure!(view
        .text_preview
        .as_ref()
        .is_some_and(|t| t.content == "豆角 Samba 自检"));

    svc.handle(Op::DeleteProfile { id }, &prefs)?;
    ensure!(store::load_profiles(&prof_root)?.is_empty());
    svc.shutdown();
    Ok(())
}
