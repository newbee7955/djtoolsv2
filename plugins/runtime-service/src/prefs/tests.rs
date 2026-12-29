use super::*;
use std::{fs, io::Write};
use tempfile::tempdir;

fn manual(address: &str, user: &str, password: &str) -> Op {
    Op::Manual {
        address: address.into(),
        user: user.into(),
        password: password.into(),
    }
}

#[test]
fn proxy_is_encrypted_persists_and_never_echoes_secrets() -> Result<()> {
    let root = tempdir()?;
    let mut prefs = Service::open(root.path())?;
    assert_eq!(prefs.proxy()?, None);
    prefs.handle(Op::Switch(Mode::Direct))?;
    assert_eq!(prefs.proxy()?.as_deref(), Some(""));
    let url = "socks5://127.0.0.1:1080";
    let secret = "x#秘密/@:%+pass";
    let reply = prefs.handle(manual(url, "proxy_user", secret))?;
    assert!(reply.authenticated);
    assert_eq!(reply.address, url);
    let raw = String::from_utf8_lossy(&fs::read(root.path().join(FILE))?).into_owned();
    for text in [serde_json::to_string(&reply)?, raw] {
        assert!(!text.contains("proxy_user") && !text.contains(secret));
    }
    let mut prefs = Service::open(root.path())?;
    let proxy = ureq::Proxy::new(&prefs.proxy()?.unwrap())?;
    assert_eq!(proxy.username(), Some("proxy_user"));
    assert_eq!(proxy.password(), Some(secret));
    prefs.handle(Op::Switch(Mode::System))?;
    assert_eq!(prefs.proxy()?, None);
    prefs.handle(Op::Switch(Mode::Manual))?;
    assert!(prefs.handle(manual(url, "", ""))?.authenticated);
    // Never forward the previous credentials to a new host.
    let reply = prefs.handle(manual("http://localhost:7890", "", ""))?;
    assert!(!reply.authenticated);
    assert_eq!(prefs.proxy()?.as_deref(), Some("http://localhost:7890"));
    prefs.handle(Op::ClearProxy)?;
    assert!(prefs.handle(Op::Switch(Mode::Manual)).is_err());
    assert_eq!(prefs.proxy()?, None);
    Ok(())
}

#[test]
fn invalid_proxy_or_backup_preserves_previous_state() -> Result<()> {
    let root = tempdir()?;
    let mut prefs = Service::open(root.path())?;
    prefs.handle(Op::Switch(Mode::Direct))?;
    for invalid in [
        "https://u:sensitive@proxy.invalid:443",
        "http://127.0.0.1:0",
        "http://proxy/../",
        "socks5://server:1234?api_key=sensitive",
        "file:///C:/test",
        "socks4://server",
        "http://server:80/#x",
        "http://server\r\nInjected: bad",
    ] {
        let e = prefs.handle(manual(invalid, "", "")).unwrap_err();
        assert!(!e.to_string().contains("sensitive"));
    }
    let mut json = prefs.export()?;
    json["address"] = "http://leak:sensitive@foo".into();
    assert!(prefs.validate_import(&json).is_err());
    assert!(prefs.import(json).is_err());
    assert_eq!(Service::open(root.path())?.proxy()?.as_deref(), Some(""));
    Ok(())
}

#[test]
fn workspace_and_downloads_deny_aliases_and_stay_in_one_profile() -> Result<()> {
    let temp = tempdir()?;
    let dir = |name: &str| -> Result<PathBuf> {
        let path = temp.path().join(name);
        fs::create_dir(&path)?;
        Ok(path)
    };
    let root = dir("profile")?;
    let documents = dir("docs")?;
    let downloads = dir("out")?;
    let mut prefs = Service::open(&root)?;
    for path in [
        r"\\server\share",
        r"C:\Doujiao-1\private",
        r"C:\Doujiao2\profiles\other",
        r"C:\Windows",
        r"D:\",
        root.to_str().unwrap(),
        temp.path().to_str().unwrap(),
    ] {
        assert!(
            prefs.handle(Op::Workspace(Some(path.to_owned()))).is_err(),
            "{path}"
        );
        assert!(
            prefs.handle(Op::Downloads(Some(path.to_owned()))).is_err(),
            "{path}"
        );
    }
    let link = temp.path().join("link");
    if std::os::windows::fs::symlink_dir(&documents, &link).is_ok() {
        assert!(prefs
            .handle(Op::Workspace(Some(link.display().to_string())))
            .is_err());
    }
    prefs.handle(Op::Workspace(Some(documents.display().to_string())))?;
    prefs.handle(Op::Downloads(Some(downloads.display().to_string())))?;
    let mut other = Service::open(&dir("other")?)?;
    assert!(other.workspace().is_none());
    other.import(prefs.export()?)?;
    assert_eq!(other.workspace().as_ref(), Some(&documents));
    assert_eq!(other.view().downloads, downloads.display().to_string());
    let mut prefs = Service::open(&root)?;
    assert_eq!(prefs.workspace().as_ref(), Some(&documents));
    prefs.handle(Op::Workspace(None))?;
    prefs.handle(Op::Downloads(None))?;
    assert_eq!(prefs.workspace(), None);
    assert!(prefs.view().downloads.is_empty());
    fs::remove_dir(&downloads)?;
    assert!(other.view().downloads.is_empty());
    Ok(())
}

#[test]
fn media_checks_format_and_detects_replacement_without_execution() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("profile");
    fs::create_dir(&root)?;
    let mut prefs = Service::open(&root)?;
    let exe = temp.path().join("ffmpeg.exe");
    let select = || Op::Media(Some(exe.display().to_string()));
    fs::write(&exe, b"MZ simple renamed file")?;
    assert!(prefs.handle(select()).is_err());
    let mut bytes = vec![0u8; 2048];
    bytes[..2].copy_from_slice(b"MZ");
    bytes[60..64].copy_from_slice(&128u32.to_le_bytes());
    bytes[128..134].copy_from_slice(b"PE\0\0\x64\x86");
    bytes[150..154].copy_from_slice(&[2, 0, 0x0b, 2]);
    bytes.extend_from_slice(b"ffmpeg version %s\0libavcodec\0libavformat\0");
    fs::write(&exe, &bytes)?;
    assert!(prefs.handle(select())?.media.unwrap().ok);
    bytes.push(1);
    fs::write(&exe, &bytes)?;
    let report = Service::open(&root)?.handle(Op::CheckMedia)?.media.unwrap();
    assert!(!report.ok && report.message.contains("变化"));
    let copied = prefs.handle(Op::ImportMedia(exe.display().to_string()))?;
    let private = Path::new(&copied.media_path);
    assert!(private.starts_with(root.join("media")));
    assert_eq!(fs::read(private)?, bytes);
    assert!(media::store(&root, &bytes[..], Some(&"0".repeat(64))).is_err());
    fs::remove_file(&exe)?;
    assert!(prefs.handle(Op::CheckMedia)?.media.unwrap().ok);
    fs::write(private, b"changed")?;
    assert!(!prefs.handle(Op::CheckMedia)?.media.unwrap().ok);
    assert!(prefs.handle(Op::Media(None))?.media_path.is_empty());
    Ok(())
}

fn bundle(file: &Path, version: &str, altered: bool) -> Result<()> {
    let mut archive = zip::ZipWriter::new(fs::File::create(file)?);
    let mut sums = String::new();
    for name in [
        "version.txt",
        "dj-core.exe",
        "dj-desktop.exe",
        "plugins/knowledge-base-2.0.0.djn",
    ] {
        let content = if name == "version.txt" {
            version.as_bytes()
        } else {
            b"MZsample"
        };
        let checksum = hex::encode(sha2::Sha256::digest(content));
        sums.push_str(&format!("{checksum}  {}\r\n", name.replace('/', "\\")));
        archive.start_file(
            format!("Doujiao2-Preview3/{name}"),
            zip::write::SimpleFileOptions::default(),
        )?;
        archive.write_all(content)?;
        if altered && name == "dj-core.exe" {
            archive.write_all(b"altered")?;
        }
    }
    archive.start_file(
        "Doujiao2-Preview3/SHA256SUMS.txt",
        zip::write::SimpleFileOptions::default(),
    )?;
    archive.write_all(sums.as_bytes())?;
    archive.finish()?;
    Ok(())
}

#[test]
fn update_only_checks_selected_v2_archives_and_detects_tampering() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("profile");
    fs::create_dir(&root)?;
    let mut prefs = Service::open(&root)?;
    assert!(prefs.view().auto_start.is_none());
    // Outside a real named profile the request must fail before accessing the registry.
    assert!(platform::startup(&root).is_err());
    let package = temp.path().join("update.zip");
    let select = || Op::Package(Some(package.display().to_string()));
    bundle(&package, "1.7.3", false)?;
    assert!(prefs.handle(select()).is_err());
    bundle(&package, "2.1.0", false)?;
    let report = prefs.handle(select())?.update.unwrap();
    assert!(report.ok && report.message.contains("更高版本"));
    prefs.handle(Op::AutoCheck(true))?;
    bundle(&package, "2.1.0", true)?;
    let report = Service::open(&root)?.view().update.unwrap();
    assert!(!report.ok);
    prefs.handle(Op::AutoCheck(false))?;
    assert!(Service::open(&root)?.view().update.is_none());
    assert!(prefs.handle(Op::Package(None))?.package.is_empty());
    Ok(())
}

#[test]
fn legacy_preferences_and_backup_drop_feed_without_escalating_host_update() -> Result<()> {
    use dj_native::host_release::Edition;
    use serde_json::json;
    let temp = tempdir()?;
    let root = temp.path().join("profile");
    fs::create_dir(&root)?;

    // 1. Legacy preferences.dat containing non-empty feed and auto_feed: true.
    let legacy_json = json!({
        "mode": "System",
        "address": "",
        "user": "",
        "password": "",
        "workspace": null,
        "downloads": null,
        "media_path": "",
        "media_hash": "",
        "package": "",
        "auto_check": false,
        "auto_feed": true,
        "feed": "https://example.invalid/old-feed.json"
    });
    crate::vault::save(&root.join(FILE), &legacy_json)?;
    let mut prefs = Service::open(&root)?;
    assert_eq!(prefs.settings.feed, "https://example.invalid/old-feed.json");
    assert!(prefs.settings.auto_feed);
    assert_eq!(prefs.settings.auto_host_update, None);

    // Export/save must no longer emit legacy feed fields.
    let exported = prefs.export()?;
    assert!(exported.get("feed").is_none() && exported.get("auto_feed").is_none());
    prefs.handle(Op::AutoCheck(false))?;
    let reloaded: serde_json::Value = crate::vault::load(&root.join(FILE))?;
    assert!(reloaded.get("feed").is_none() && reloaded.get("auto_feed").is_none());

    // 2. effective_auto_host_update defaults.
    let mut cfg = Settings::default();
    assert!(effective_auto_host_update(&cfg, Edition::Online));
    assert!(!effective_auto_host_update(&cfg, Edition::Offline));
    assert!(!effective_auto_host_update(&cfg, Edition::Standalone));
    cfg.auto_host_update = Some(false);
    assert!(!effective_auto_host_update(&cfg, Edition::Online));
    cfg.auto_host_update = Some(true);
    assert!(effective_auto_host_update(&cfg, Edition::Offline));

    // 3. Legacy .dj2backup group selection accepts & drops feed/auto_feed,
    // and import never escalates auto_host_update to Some(true).
    let mut legacy_backup = legacy_json;
    legacy_backup["auto_check"] = json!(true);
    let updates_group = Service::select_backup(legacy_backup, [false, false, true])?.unwrap();
    assert!(updates_group.get("feed").is_none() && updates_group.get("auto_feed").is_none());
    assert!(updates_group.get("auto_host_update").is_some());
    prefs.import(updates_group)?;
    assert!(prefs.settings.auto_check);
    assert!(!prefs.settings.auto_feed && prefs.settings.feed.is_empty());
    assert_eq!(prefs.settings.auto_host_update, None);

    // Backup with auto_host_update: true must not escalate fresh (None) or opted-out (Some(false)).
    let escalated = json!({"auto_host_update": true});
    prefs.import(escalated.clone())?;
    assert_eq!(prefs.settings.auto_host_update, None);
    prefs.handle(Op::AutoHostUpdate(false))?;
    prefs.import(escalated)?;
    assert_eq!(prefs.settings.auto_host_update, Some(false));
    // Backup with auto_host_update: null must not reset explicit opt-out.
    prefs.import(json!({"auto_host_update": null}))?;
    assert_eq!(prefs.settings.auto_host_update, Some(false));
    Ok(())
}

#[test]
fn diagnostics_uses_a_disposable_sample_without_writing_real_settings() -> Result<()> {
    let tmp = tempdir()?;
    let mut prefs = Service::open(tmp.path())?;
    let view = prefs.handle(Op::Diagnose)?;
    assert!(view.diagnostics.len() >= 3);
    assert!(view.diagnostics[0].ok && view.diagnostics[2].ok);
    assert_eq!(fs::read_dir(tmp.path())?.count(), 0);
    Ok(())
}

#[test]
fn diagnostics_checks_offline_signatures_and_detects_changed_payloads() -> Result<()> {
    let root = tempdir()?;
    let dir = root.path();
    let key = ed25519_dalek::SigningKey::from_bytes(&[0x25; 32]);
    let verify = key.verifying_key();
    let expires = dj_catalog::now() + 3600;
    let tool = dj_catalog::developer_manifest(
        "2.0.1",
        vec![dj_contract::Command {
            id: "dev-toys.sample".into(),
            title: "示例".into(),
            group: "测试".into(),
            hint: String::new(),
            extra: String::new(),
            example: String::new(),
            example_extra: String::new(),
        }],
    );
    let path = dj_catalog::pack(dir, &tool, b"fixture only", &key, expires)?;
    assert!(platform::verify_bundles(dir, &verify).is_err());
    for id in ["knowledge-base", "markdown-editor"] {
        dj_catalog::pack(
            dir,
            &dj_catalog::panel_manifest(id)?,
            b"fixture only",
            &key,
            expires,
        )?;
    }
    assert!(platform::verify_bundles(dir, &verify)?.contains("3 个"));
    fs::write(path, b"changed")?;
    assert!(platform::verify_bundles(dir, &verify).is_err());
    Ok(())
}

#[test]
fn cross_machine_import_skips_missing_local_paths_and_douyin_auth_roundtrips() -> Result<()> {
    let temp = tempdir()?;
    let root = temp.path().join("profile");
    fs::create_dir(&root)?;
    let mut prefs = Service::open(&root)?;
    let export = prefs.export()?;
    let mut foreign = export.clone();
    foreign["workspace"] = serde_json::json!(r"Z:\nonexistent-doujiao-ws-987654");
    foreign["downloads"] = serde_json::json!(r"Z:\nonexistent-doujiao-dl-987654");
    let skipped = prefs.import(foreign)?;
    assert!(!skipped.is_empty());
    let view = prefs.handle(Op::DouyinSaveCookie("sessionid=abc123; odin_tt=xyz".into()))?;
    assert!(view.douyin_auth_ok);
    let view = prefs.handle(Op::DouyinClearAuth)?;
    assert!(!view.douyin_auth_ok);
    assert_eq!(view.album_models.len(), 3);
    Ok(())
}

#[test]
fn lan_preferences_are_separate_and_network_consent_does_not_travel() -> Result<()> {
    let temp = tempdir()?;
    let profile = temp.path().join("profile");
    let folder = temp.path().join("drop");
    fs::create_dir(&folder)?;
    fs::create_dir(&profile)?;
    let mut prefs = Service::open(&profile)?;
    prefs.handle(Op::LanPin(true))?;
    prefs.handle(Op::LanDirectory(Some(folder.display().to_string())))?;
    assert!(prefs
        .handle(Op::LanDirectory(Some(profile.display().to_string())))
        .is_err());
    let lan = dj_profile::lan(&profile)?;
    assert!(lan.auto_pin_in_qr);
    assert_eq!(lan.save_directory.as_deref(), folder.to_str());
    prefs.handle(Op::AutoHostUpdate(true))?;
    let backup = prefs.export()?;
    let mut other = Service::open(&temp.path().join("second"))?;
    other.import(backup)?;
    assert_eq!(other.settings.auto_host_update, None);
    assert!(!other.view().auto_host_update);
    assert!(!other.view().lan.auto_pin_in_qr);
    let selected = temp.path().join("unsigned.zip");
    bundle(&selected, "2.2.0", false)?;
    prefs.handle(Op::Package(Some(selected.display().to_string())))?;
    assert!(prefs.handle(Op::InstallUpdate).is_err());
    assert!(fs::read_dir(temp.path())?.flatten().all(|p| {
        let name = p.file_name().to_string_lossy().into_owned();
        !name.starts_with("Doujiao2-Update-") && !name.starts_with(".dj-update-stage-")
    }));
    Ok(())
}

/// Opt-in network exercise. Never execute a downloaded component.
#[test]
#[ignore = "downloads the public ffmpeg-static asset to a disposable directory"]
fn public_media_install_fixture() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (path, hash) = transfer::official_component(dir.path(), None)?;
    assert!(Path::new(&path).starts_with(dir.path()));
    use sha2::{Digest, Sha256};
    let mut check = Sha256::new();
    std::io::copy(&mut std::fs::File::open(&path)?, &mut check)?;
    assert_eq!(hex::encode(check.finalize()), hash);
    Ok(())
}
