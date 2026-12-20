use super::*;
pub fn check(dir: &Path, key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("test-profile");
    let new = || Studio::new(&root, "acceptance", &dir.join("bundled"), key);
    std::fs::create_dir_all(&root)?;
    Studio::prepare(&root, &dir.join("bundled"), &key)?;
    let mut s = new()?;
    let saved_options = Options {
        appearance: Appearance::Blue,
        source_only: true,
        ..Options::default()
    };
    s.apply(Op::Configure(saved_options))?;
    use dj_studio::ai::{Draft as ModelDraft, Op as Model, Provider as ModelProvider};
    let fake_key = "fixture-ai-key-4259";
    let sample = ModelDraft {
        provider: ModelProvider {
            name: "全局服务自测".into(),
            base_url: "https://example.invalid/v1".into(),
            model: "mock".into(),
            ..Default::default()
        },
        key: Some(fake_key.into()),
    };
    let Update::Ai(view) = s.apply(Op::Ai(Box::new(Model::Save(sample))))? else {
        bail!("AI settings missing")
    };
    let model = view.chat("ask").context("missing default model")?;
    ensure!(model.has_key && !serde_json::to_string(&view)?.contains(fake_key));
    let backup = temp
        .path()
        .join("settings.dj2backup")
        .to_string_lossy()
        .into_owned();
    let secret = "sample-12345";
    crate::vault::save(
        &root.join("samba-profiles.dat"),
        &vec![serde_json::json!({
            "id":"smb-1","name":"NAS","host":"192.168.1.10","port":445,
            "share":"media","base_path":"","username":"u","password":"p","domain":"","created_at":1,"last_connected":null
        })],
    )?;
    crate::vault::save(
        &root.join("album-s3-profiles.dat"),
        &vec![serde_json::json!({
            "id":"s3-1","name":"COS","endpoint":"https://cos.example.invalid","region":"ap-beijing",
            "bucket":"photos","prefix":"","access_key":"ak","secret_key":"sk","path_style":false,"created_at":1
        })],
    )?;
    let mut lan = dj_studio::prefs::LanPreferences {
        auto_pin_in_qr: true,
        save_directory: None,
    };
    dj_profile::set_lan(&root, &lan)?;
    s.apply(Op::ExportConfig {
        path: backup.clone(),
        password: secret.into(),
        parts: Parts::default(),
    })?;
    ensure!(!String::from_utf8_lossy(&std::fs::read(&backup)?).contains(fake_key));
    lan.auto_pin_in_qr = false;
    dj_profile::set_lan(&root, &lan)?;
    s.apply(Op::Ai(Box::new(Model::Delete(model.id.clone()))))?;
    ensure!(s.ai.view().chat("ask").is_none());
    crate::vault::save::<Vec<serde_json::Value>>(&root.join("samba-profiles.dat"), &Vec::new())?;
    crate::vault::save::<Vec<serde_json::Value>>(&root.join("album-s3-profiles.dat"), &Vec::new())?;
    s.apply(Op::Configure(Options::default()))?;
    let preview = |password: &str, mode: dj_studio::RestoreMode| Op::PreviewConfig {
        path: backup.clone(),
        password: password.into(),
        parts: Parts::default(),
        mode,
    };
    ensure!(s
        .apply(preview("invalid-pass", dj_studio::RestoreMode::Overwrite))
        .is_err());
    ensure!(s.options == Options::default());
    let Update::Restore { nonce, .. } =
        s.apply(preview(secret, dj_studio::RestoreMode::Overwrite))?
    else {
        bail!("missing preview")
    };
    ensure!(s.options == Options::default());
    s.apply(Op::RestoreConfig(nonce))?;
    ensure!(s
        .ai
        .view()
        .chat("ask")
        .is_some_and(|p| p.id == model.id && p.has_key));
    ensure!(s.options == saved_options);
    ensure!(dj_profile::lan(&root)?.auto_pin_in_qr);
    ensure!(
        crate::vault::load::<Vec<serde_json::Value>>(&root.join("samba-profiles.dat"))?.len() == 1
    );
    ensure!(
        crate::vault::load::<Vec<serde_json::Value>>(&root.join("album-s3-profiles.dat"))?.len()
            == 1
    );
    ensure!(s.apply(Op::RestoreConfig(nonce)).is_err());
    Ok(())
}
