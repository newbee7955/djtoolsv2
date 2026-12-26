use super::{player, store, stream::StreamServer, thumb, Service};
use anyhow::Result;
use dj_smb2::mock::{MockSmbPolicy, MockSmbServer};
use dj_studio::samba::{ConnStatus, Op, SambaProfileDraft, ThumbRequestItem, TransferStatus};
use image::{codecs::png::PngEncoder, ImageEncoder};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpStream,
    thread,
    time::{Duration, Instant},
};

#[test]
fn download_continues_after_short_nonempty_reads() -> Result<()> {
    use super::transfer::copy_download;
    let mut out = Vec::new();
    let mut offsets = Vec::new();
    copy_download(
        &mut out,
        5,
        4,
        |pos, requested| {
            offsets.push((pos, requested));
            let bytes = &b"abcde"[pos as usize..];
            Ok(bytes[..bytes.len().min(2)].to_vec())
        },
        |_, _| {},
    )?;
    assert_eq!(offsets, [(0, 4), (2, 3), (4, 1)]);
    assert_eq!(out, b"abcde");
    assert!(copy_download(&mut out, 1, 4, |_, _| Ok(vec![1, 2]), |_, _| {}).is_err());
    assert_eq!(out, b"abcde");
    Ok(())
}

#[test]
fn download_checks_open_length_before_publication() -> Result<()> {
    use super::transfer::TransferManager;
    use std::fs;
    let share = tempfile::tempdir()?;
    let dest = tempfile::tempdir()?;
    let file = share.path().join("sample.txt");
    let existing = dest.path().join("sample.txt");
    fs::write(&existing, b"existing")?;
    fs::write(&file, vec![65; 262144])?;
    let server = MockSmbServer::start_with_read_delay(
        share.path().into(),
        MockSmbPolicy::default(),
        Duration::from_millis(300),
    )?;
    let cfg = dj_smb2::SmbConfig {
        host: "127.0.0.1".into(),
        port: server.port,
        share: "share".into(),
        username: "tester".into(),
        password: "secret".into(),
        ..Default::default()
    };
    let manager = TransferManager::new();
    let start = || {
        manager.start_download(
            "test".into(),
            cfg.clone(),
            "sample.txt".into(),
            None,
            dest.path().to_path_buf(),
        )
    };
    let wait_part = || -> Result<()> {
        let deadline = Instant::now() + Duration::from_secs(15);
        while !fs::read_dir(dest.path())?
            .flatten()
            .any(|entry| entry.path().extension().is_some_and(|e| e == "part"))
        {
            anyhow::ensure!(Instant::now() < deadline, "missing .part file");
            thread::sleep(Duration::from_millis(5));
        }
        Ok(())
    };
    let wait_end = || -> Result<dj_studio::samba::TransferTask> {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let task = manager.list().remove(0);
            if task.status != TransferStatus::Transferring {
                return Ok(task);
            }
            anyhow::ensure!(Instant::now() < deadline, "download timed out");
            thread::sleep(Duration::from_millis(10));
        }
    };
    start()?;
    wait_part()?;
    fs::File::options().write(true).open(&file)?.set_len(37)?;
    let failed = wait_end()?;
    assert_eq!(failed.status, TransferStatus::Failed, "{failed:?}");
    assert_eq!((failed.transferred_bytes, failed.total_bytes), (37, 262144));
    assert!(failed.progress < 100 && failed.error.unwrap().contains("变化"));
    assert_eq!(fs::read_dir(dest.path())?.count(), 1);
    assert_eq!(fs::read(&existing)?, b"existing");

    start()?;
    let retry = wait_end()?;
    assert_eq!(retry.status, TransferStatus::Completed);
    assert_eq!(fs::read(retry.local_path)?, vec![65; 37]);
    fs::write(&file, [])?;
    start()?;
    let empty = wait_end()?;
    assert_eq!(empty.status, TransferStatus::Completed);
    assert_eq!(empty.progress, 100);
    assert_eq!(fs::metadata(empty.local_path)?.len(), 0);

    fs::write(&file, b"cancel")?;
    let task = start()?;
    wait_part()?;
    manager.cancel(&task.id)?;
    manager.shutdown();
    assert_eq!(wait_end()?.status, TransferStatus::Cancelled);
    assert_eq!(fs::read_dir(dest.path())?.count(), 3);
    assert_eq!(fs::read(&existing)?, b"existing");
    Ok(())
}

fn make_sample_png() -> Vec<u8> {
    let mut buf = Vec::new();
    let pixels = vec![120u8; 32 * 32 * 3];
    PngEncoder::new(&mut buf)
        .write_image(&pixels, 32, 32, image::ExtendedColorType::Rgb8)
        .unwrap();
    buf
}

fn make_minimal_exif_jpeg() -> Vec<u8> {
    // Valid embedded JPEG SOI..EOI inside APP1 Exif IFD1 (little-endian TIFF)
    let mut inner_jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut inner_jpeg)
        .encode(&[120; 48], 4, 4, image::ExtendedColorType::Rgb8)
        .unwrap();
    let mut tiff = Vec::new();
    tiff.extend_from_slice(b"II"); // LE
    tiff.extend_from_slice(&42u16.to_le_bytes());
    tiff.extend_from_slice(&8u32.to_le_bytes()); // IFD0 offset = 8
                                                 // IFD0: 0 entries, next IFD1 = 14
    tiff.extend_from_slice(&0u16.to_le_bytes());
    tiff.extend_from_slice(&14u32.to_le_bytes());
    // IFD1 at offset 14: 2 entries -> 2 + 24 + 4 = 30 -> thumb starts at 44
    let thumb_off = 44u32;
    tiff.extend_from_slice(&2u16.to_le_bytes());
    // Tag 0x0201 (offset)
    tiff.extend_from_slice(&0x0201u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&thumb_off.to_le_bytes());
    // Tag 0x0202 (length)
    tiff.extend_from_slice(&0x0202u16.to_le_bytes());
    tiff.extend_from_slice(&4u16.to_le_bytes());
    tiff.extend_from_slice(&1u32.to_le_bytes());
    tiff.extend_from_slice(&(inner_jpeg.len() as u32).to_le_bytes());
    // Next IFD = 0
    tiff.extend_from_slice(&0u32.to_le_bytes());
    tiff.extend_from_slice(&inner_jpeg);

    let mut app1 = Vec::new();
    app1.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE1]);
    let seg_len = (2 + 6 + tiff.len()) as u16;
    app1.extend_from_slice(&seg_len.to_be_bytes());
    app1.extend_from_slice(b"Exif\0\0");
    app1.extend_from_slice(&tiff);
    app1.extend_from_slice(&[0xFF, 0xD9]);
    app1
}

#[test]
fn end_to_end_samba_workflows_against_mock_server() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let share_root = dir.path().join("nas_share");
    let prof_root = dir.path().join("profile");
    let local_src = dir.path().join("local_src");
    std::fs::create_dir_all(share_root.join("docs/sub"))?;
    std::fs::create_dir_all(&prof_root)?;
    std::fs::create_dir_all(&local_src)?;

    // UTF-8 & GBK Chinese text files, PNG, EXIF JPEG, and 300 KiB binary media file
    std::fs::write(
        share_root.join("docs/utf8.txt"),
        "中文 UTF-8 预览测试".as_bytes(),
    )?;
    let (gbk_bytes, _, _) = encoding_rs::GB18030.encode("中文 GBK 预览测试");
    std::fs::write(share_root.join("docs/gbk.txt"), gbk_bytes.as_ref())?;
    std::fs::write(share_root.join("docs/pic.png"), make_sample_png())?;
    std::fs::write(share_root.join("docs/exif.jpg"), make_minimal_exif_jpeg())?;
    let video_bytes: Vec<u8> = (0..(300 * 1024)).map(|i| (i % 251) as u8).collect();
    std::fs::write(share_root.join("docs/demo.mp4"), &video_bytes)?;

    let srv = MockSmbServer::start(
        share_root.clone(),
        MockSmbPolicy {
            share: "media".into(),
            username: "nasuser".into(),
            password: "nas-password-999".into(),
            allow_anonymous: true,
            denied_names: vec![],
            require_signing: true,
        },
    )?;

    let prefs = crate::prefs::Service::open(&prof_root)?;
    let mut svc = Service::new(&prof_root);
    // Studio::dispatch(Start) calls stop() before the first Refresh. A
    // stopped pool or HTTP listener must not poison subsequent actions.
    svc.shutdown();
    svc.handle(Op::Refresh, &prefs)?;

    // 1. Test connection diagnostics (wrong password / wrong share / success)
    let bad_pw = svc.handle(
        Op::TestConnection {
            id: None,
            config: SambaProfileDraft {
                host: "127.0.0.1".into(),
                port: srv.port,
                share: "media".into(),
                base_path: "docs".into(),
                username: "nasuser".into(),
                password: Some("wrong".into()),
                domain: String::new(),
            },
        },
        &prefs,
    )?;
    assert!(!bad_pw.test_report.as_ref().unwrap().0);
    assert!(bad_pw
        .test_report
        .as_ref()
        .unwrap()
        .1
        .contains("STATUS_LOGON_FAILURE"));

    let bad_share = svc.handle(
        Op::TestConnection {
            id: None,
            config: SambaProfileDraft {
                host: "127.0.0.1".into(),
                port: srv.port,
                share: "missing".into(),
                base_path: String::new(),
                username: "nasuser".into(),
                password: Some("nas-password-999".into()),
                domain: String::new(),
            },
        },
        &prefs,
    )?;
    assert!(!bad_share.test_report.as_ref().unwrap().0);
    assert!(bad_share
        .test_report
        .as_ref()
        .unwrap()
        .1
        .contains("STATUS_BAD_NETWORK_NAME"));

    // 2. Save profile (DPAPI protected, redacted in View)
    let saved = svc.handle(
        Op::SaveProfile {
            id: None,
            name: "测试 NAS".into(),
            config: SambaProfileDraft {
                host: "127.0.0.1".into(),
                port: srv.port,
                share: "media".into(),
                base_path: "docs".into(),
                username: "nasuser".into(),
                password: Some("nas-password-999".into()),
                domain: String::new(),
            },
        },
        &prefs,
    )?;
    assert!(!serde_json::to_string(&saved)?.contains("nas-password-999"));
    let disk_raw = std::fs::read(prof_root.join("samba-profiles.dat"))?;
    assert!(!String::from_utf8_lossy(&disk_raw).contains("nas-password-999"));
    let pid = saved.profiles[0].id.clone();

    // Editing host with blank password must NOT leak stored password
    let draft_changed_host = SambaProfileDraft {
        host: "127.0.0.2".into(),
        port: srv.port,
        share: "media".into(),
        base_path: "docs".into(),
        username: "nasuser".into(),
        password: None,
        domain: String::new(),
    };
    let recs = store::load_profiles(&prof_root)?;
    assert!(store::resolve_draft_config(&recs, Some(&pid), &draft_changed_host).is_err());

    // 3. Connect -> lands directly in base_path "docs" on custom port
    let view = svc.handle(Op::Connect { id: pid.clone() }, &prefs)?;
    assert_eq!(view.conn_status, ConnStatus::Connected);
    assert_eq!(view.current_path, "docs");
    assert!(view.entries.iter().any(|e| e.name == "demo.mp4"));

    let media = view.entries.iter().find(|e| e.name == "pic.png").unwrap();
    let request = |dir_gen| Op::RequestThumbnails {
        profile_id: pid.clone(),
        dir_gen,
        items: vec![ThumbRequestItem {
            path: media.path.clone(),
            ext: media.ext.clone(),
            size: media.size,
            mtime_ms: media.mtime_ms,
        }],
    };
    svc.handle(request(view.dir_gen - 1), &prefs)?;
    assert!(svc.thumbs.is_none(), "stale request started a worker");
    let ack = svc.handle(request(view.dir_gen), &prefs)?;
    assert!(
        ack.entries.is_empty(),
        "thumbnail ACK repeated the directory"
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    let cache = prof_root.join("samba-thumbs");
    loop {
        if let Some(file) = std::fs::read_dir(&cache).ok().and_then(|mut files| {
            files.find_map(|f| {
                let path = f.ok()?.path();
                (path.extension()? == "jpg").then_some(path)
            })
        }) {
            assert!(image::load_from_memory(&std::fs::read(file)?).is_ok());
            break;
        }
        assert!(Instant::now() < deadline, "no thumbnail after Start");
        thread::sleep(Duration::from_millis(20));
    }

    // 4. Mkdir, rename & collision guards, delete non-empty vs empty
    svc.handle(
        Op::CreateDir {
            profile_id: pid.clone(),
            parent_path: "docs".into(),
            name: "newdir".into(),
        },
        &prefs,
    )?;
    assert!(svc
        .handle(
            Op::CreateDir {
                profile_id: pid.clone(),
                parent_path: "docs".into(),
                name: "newdir".into(),
            },
            &prefs,
        )
        .is_err());
    assert!(svc
        .handle(
            Op::RenameItem {
                profile_id: pid.clone(),
                old_path: "docs/utf8.txt".into(),
                new_name: "gbk.txt".into(),
            },
            &prefs,
        )
        .is_err());
    svc.handle(
        Op::DeleteItem {
            profile_id: pid.clone(),
            path: "docs/newdir".into(),
            is_dir: true,
        },
        &prefs,
    )?;

    // 5. Text (UTF-8 & GBK) + full Image preview
    let t_utf8 = svc.handle(
        Op::PreviewText {
            profile_id: pid.clone(),
            path: "docs/utf8.txt".into(),
        },
        &prefs,
    )?;
    assert_eq!(t_utf8.text_preview.unwrap().content, "中文 UTF-8 预览测试");

    let t_gbk = svc.handle(
        Op::PreviewText {
            profile_id: pid.clone(),
            path: "docs/gbk.txt".into(),
        },
        &prefs,
    )?;
    let gbk_p = t_gbk.text_preview.unwrap();
    assert_eq!(gbk_p.content, "中文 GBK 预览测试");
    assert!(gbk_p.encoding.contains("GBK"));

    let cfg = recs[0].to_smb_config();
    let mut client = dj_smb2::SmbClient::connect(&cfg)?;
    assert!(player::preview_image(&mut client, "docs/pic.png", |_, _| false).is_err());
    let mut complete = false;
    let image = player::preview_image(&mut client, "docs/pic.png", |done, total| {
        complete = done == total;
        true
    })?;
    assert!(image.is_png && complete);
    let stale = Op::PreviewImage {
        profile_id: pid.clone(),
        dir_gen: view.dir_gen,
        id: 77,
        item: ThumbRequestItem {
            path: media.path.clone(),
            ext: media.ext.clone(),
            size: media.size,
            mtime_ms: media.mtime_ms,
        },
    };
    assert!(svc
        .handle(stale, &prefs)
        .unwrap_err()
        .to_string()
        .contains("刷新目录"));

    // 6. Thumbnails: EXIF fast-path & PNG decode
    let stream_srv = StreamServer::new();
    let smb_cfg = recs[0].to_smb_config();
    let exif_thumb = thumb::generate_thumbnail_sync(
        &prof_root,
        &pid,
        &smb_cfg,
        &ThumbRequestItem {
            path: "docs/exif.jpg".into(),
            ext: "jpg".into(),
            size: 100,
            mtime_ms: 1,
        },
        None,
        &stream_srv,
        || false,
    );
    assert!(exif_thumb.is_some());
    let png_thumb = thumb::generate_thumbnail_sync(
        &prof_root,
        &pid,
        &smb_cfg,
        &ThumbRequestItem {
            path: "docs/pic.png".into(),
            ext: "png".into(),
            size: 500,
            mtime_ms: 1,
        },
        None,
        &stream_srv,
        || false,
    );
    assert!(png_thumb.is_some());

    // 7. Streaming HTTP Range server + ticket revocation + closing video preview leaves download intact
    let vid_view = svc.handle(
        Op::OpenVideo {
            profile_id: pid.clone(),
            path: "docs/demo.mp4".into(),
        },
        &prefs,
    )?;
    let video = vid_view.video_info.unwrap();
    let session = video.session_id;
    assert!(svc
        .handle(
            Op::VideoPause {
                session_id: session + 1
            },
            &prefs
        )
        .is_err());
    for (path, position_secs) in [
        ("docs/other.mp4", 1.),
        ("docs/demo.mp4", f64::INFINITY),
        ("docs/demo.mp4", -1.),
    ] {
        assert!(svc
            .handle(
                Op::VideoPlay {
                    profile_id: pid.clone(),
                    path: path.into(),
                    position_secs,
                    session_id: session
                },
                &prefs
            )
            .is_err());
    }
    let stream_url = video.stream_url;
    let url_parsed = url::Url::parse(&stream_url)?;
    let addr = format!("127.0.0.1:{}", url_parsed.port().unwrap());
    let path_q = format!("{}?{}", url_parsed.path(), url_parsed.query().unwrap_or(""));

    // Foreign Origin must get 403
    {
        let mut s = TcpStream::connect(&addr)?;
        write!(
            s,
            "GET {path_q} HTTP/1.1\r\nHost: {addr}\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n"
        )?;
        let mut resp = String::new();
        s.read_to_string(&mut resp)?;
        assert!(resp.starts_with("HTTP/1.1 403"));
    }

    // Range seek bytes=100000-100999 -> 206 Partial Content
    {
        let mut s = TcpStream::connect(&addr)?;
        write!(
            s,
            "GET {path_q} HTTP/1.1\r\nHost: {addr}\r\nRange: bytes=100000-100999\r\nConnection: close\r\n\r\n"
        )?;
        let mut raw = Vec::new();
        s.read_to_end(&mut raw)?;
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let hdr = String::from_utf8_lossy(&raw[..split]);
        assert!(hdr.starts_with("HTTP/1.1 206"));
        assert!(hdr.contains("bytes 100000-100999/307200"));
        assert_eq!(&raw[split + 4..], &video_bytes[100000..101000]);
    }

    // Start download while video preview is open, then close video preview -> download still completes!
    let dl_view = svc.handle(
        Op::StartDownload {
            profile_id: pid.clone(),
            remote_path: "docs/demo.mp4".into(),
            save_path: None,
        },
        &prefs,
    )?;
    let dl_id = dl_view.transfers[0].id.clone();
    svc.handle(
        Op::VideoStop {
            session_id: session,
        },
        &prefs,
    )?;

    // Upload > 128 KiB file too
    let up_payload = vec![0x7Cu8; 160 * 1024];
    let up_local = local_src.join("upload_sample.bin");
    std::fs::write(&up_local, &up_payload)?;
    let up_view = svc.handle(
        Op::StartUpload {
            profile_id: pid.clone(),
            local_path: up_local.display().to_string(),
            remote_dir: "docs".into(),
            overwrite: true,
        },
        &prefs,
    )?;
    let up_id = up_view.transfers[0].id.clone();

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let cur = svc.handle(Op::Refresh, &prefs)?;
        let d = cur.transfers.iter().find(|t| t.id == dl_id).unwrap();
        let u = cur.transfers.iter().find(|t| t.id == up_id).unwrap();
        if d.status == TransferStatus::Completed && u.status == TransferStatus::Completed {
            assert_eq!(
                Sha256::digest(std::fs::read(&d.local_path)?),
                Sha256::digest(&video_bytes)
            );
            assert_eq!(
                Sha256::digest(std::fs::read(share_root.join("docs/upload_sample.bin"))?),
                Sha256::digest(&up_payload)
            );
            break;
        }
        assert!(d.status != TransferStatus::Failed, "{:?}", d.error);
        assert!(u.status != TransferStatus::Failed, "{:?}", u.error);
        assert!(Instant::now() < deadline, "transfer timed out");
        thread::sleep(Duration::from_millis(25));
    }

    // RevokeStreams -> old stream URL returns 403!
    svc.handle(Op::RevokeStreams { profile_id: pid }, &prefs)?;
    {
        let mut s = TcpStream::connect(&addr)?;
        write!(
            s,
            "GET {path_q} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
        )?;
        let mut resp = String::new();
        s.read_to_string(&mut resp)?;
        assert!(resp.starts_with("HTTP/1.1 403"));
    }

    assert!(!player::decode_text_bytes(b"abc").0.is_empty());
    svc.shutdown();
    Ok(())
}

#[test]
fn signed_nas_saved_credentials_and_port_edits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("profile");
    let share = dir.path().join("share");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir_all(&share)?;
    let secret = "  空格 + pass!  ";
    let server = MockSmbServer::start(
        share,
        MockSmbPolicy {
            share: "share".into(),
            username: "合成用户".into(),
            password: secret.into(),
            allow_anonymous: false,
            denied_names: vec![],
            require_signing: true,
        },
    )?;
    assert_ne!(server.port, 445);
    let prefs = crate::prefs::Service::open(&root)?;
    let mut service = Service::new(&root);
    let mut draft = SambaProfileDraft {
        host: "127.0.0.1".into(),
        port: server.port,
        share: "share".into(),
        base_path: String::new(),
        username: "合成用户".into(),
        domain: String::new(),
        password: Some(secret.into()),
    };
    assert!(!format!("{draft:?}").contains(secret));
    let result = service.handle(
        Op::TestConnection {
            id: None,
            config: draft.clone(),
        },
        &prefs,
    )?;
    assert!(result.test_report.unwrap().0);
    let saved = service.handle(
        Op::SaveProfile {
            id: None,
            name: "NAS".into(),
            config: draft.clone(),
        },
        &prefs,
    )?;
    let id = Some(saved.profiles[0].id.clone());
    assert!(!serde_json::to_string(&saved)?.contains(secret));
    assert!(saved.profiles[0].config.has_password);
    assert_eq!(saved.profiles[0].config.port, server.port);
    drop(service);
    let mut service = Service::new(&root);
    draft.password = None;
    let result = service.handle(
        Op::TestConnection {
            id: id.clone(),
            config: draft.clone(),
        },
        &prefs,
    )?;
    assert!(result.test_report.unwrap().0);
    let connected = service.handle(
        Op::Connect {
            id: id.clone().unwrap(),
        },
        &prefs,
    )?;
    assert_eq!(connected.conn_status, ConnStatus::Connected);
    for field in ["port", "share", "domain", "username"] {
        let mut changed = draft.clone();
        match field {
            "port" => changed.port = 0,
            "share" => changed.share = "other".into(),
            "domain" => changed.domain = "LAB".into(),
            _ => changed.username = "changed".into(),
        }
        let rejected = service.handle(
            Op::SaveProfile {
                id: id.clone(),
                name: "edit".into(),
                config: changed,
            },
            &prefs,
        )?;
        let (ok, info) = rejected.test_report.unwrap();
        assert!(!ok && info.contains("重新输入密码") && !info.contains(secret));
        let records = store::load_profiles(&root)?;
        assert_eq!(records[0].port, server.port);
        assert!(records[0].password == secret);
        assert!(!format!("{:?}", records[0].to_smb_config()).contains(secret));
    }
    draft.username = r"LAB\合成用户".into();
    draft.password = Some(secret.into());
    let edited = service.handle(
        Op::SaveProfile {
            id: id.clone(),
            name: "edited".into(),
            config: draft.clone(),
        },
        &prefs,
    )?;
    assert_ne!(edited.conn_status, ConnStatus::Connected);
    assert_eq!(edited.profiles[0].config.username, "合成用户");
    assert_eq!(edited.profiles[0].config.domain, "LAB");
    draft.username = "合成用户".into();
    draft.domain = "LAB".into();
    draft.password = Some(String::new());
    assert!(
        service
            .handle(
                Op::TestConnection {
                    id: id.clone(),
                    config: draft.clone()
                },
                &prefs
            )?
            .test_report
            .unwrap()
            .0
    );
    draft.password = Some("  新密码 ".into());
    store::upsert_profile(&root, id.clone(), "changed".into(), draft.clone())?;
    let records = store::load_profiles(&root)?;
    assert!(records[0].password == "  新密码 ");
    assert!(store::resolve_draft_config(&records, Some("removed"), &draft).is_err());
    Ok(())
}

#[test]
fn bounded_thumbnails_on_signed_loopback() -> Result<()> {
    use std::fs;
    let share = tempfile::tempdir()?;
    let profile = tempfile::tempdir()?;
    let server = MockSmbServer::start(share.path().into(), MockSmbPolicy::default())?;
    let cfg = dj_smb2::SmbConfig {
        host: "127.0.0.1".into(),
        port: server.port,
        share: "share".into(),
        username: "tester".into(),
        password: "secret".into(),
        ..Default::default()
    };
    let stream = StreamServer::new();
    let item = |path: &str| ThumbRequestItem {
        path: path.into(),
        ext: path.split('.').next_back().unwrap().into(),
        size: fs::metadata(share.path().join(path)).unwrap().len(),
        mtime_ms: 1,
    };
    let generate = |name: &str, ff: Option<&std::path::Path>, stop: bool| {
        thumb::generate_thumbnail_sync(
            profile.path(),
            "test",
            &cfg,
            &item(name),
            ff,
            &stream,
            move || stop,
        )
    };
    fs::write(share.path().join("bad.jpg"), b"broken")?;
    assert!(generate("bad.jpg", None, false).is_none());
    fs::File::create(share.path().join("large.png"))?.set_len(25 << 20)?;
    assert!(generate("large.png", None, false).is_none());
    image::RgbImage::from_pixel(1600, 1200, image::Rgb([255, 0, 0]))
        .save(share.path().join("red.bmp"))?;
    assert!(generate("red.bmp", None, true).is_none());
    let red = generate("red.bmp", None, false).unwrap();
    let rgb = image::load_from_memory(&red)?.to_rgb8();
    assert_eq!(rgb.dimensions(), (240, 180));
    assert!(rgb.get_pixel(10, 10)[0] > 230);
    let Some(ffmpeg) = std::env::var_os("DJ_SAMBA_TEST_FFMPEG") else {
        return Ok(());
    };
    let ffmpeg = std::path::Path::new(&ffmpeg);
    assert!(ffmpeg.is_absolute());
    assert!(std::process::Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=blue:size=320x180:duration=0.25",
            "-c:v",
            "mpeg4"
        ])
        .arg(share.path().join("blue.mp4"))
        .status()?
        .success());
    fs::write(share.path().join("broken.mp4"), b"not a video")?;
    assert!(generate("broken.mp4", None, false).is_none());
    assert!(std::process::Command::new(ffmpeg)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=red:size=320x180:duration=0.25",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p"
        ])
        .arg(share.path().join("native.mp4"))
        .status()?
        .success());
    assert!(generate("native.mp4", None, true).is_none());
    let native = generate("native.mp4", None, false).expect("H.264 thumbnail without FFmpeg");
    let rgb = image::load_from_memory(&native)?.to_rgb8();
    // H.264 decoders may pad a 180-row frame to 192 rows. Keep only the
    // visible area, including its last row, for the thumbnail.
    assert_eq!(rgb.dimensions(), (240, 135));
    assert!(rgb.get_pixel(10, 10)[0] > 220);
    assert!(rgb.get_pixel(120, 134)[0] > 220);
    let blue = generate("blue.mp4", Some(ffmpeg), false).expect("short MP4 over HTTP range");
    let rgb = image::load_from_memory(&blue)?.to_rgb8();
    assert!(rgb.get_pixel(10, 10)[2] > 220);
    assert_eq!(generate("blue.mp4", None, false), Some(blue));
    println!("signed loopback BMP and 250ms MP4 thumbnails verified");
    Ok(())
}

#[test]
fn large_directory_batches_are_bounded_ordered_and_not_replayed() -> Result<()> {
    let root = tempfile::tempdir()?;
    let prefs = crate::prefs::Service::open(root.path())?;
    let mut svc = Service::new(root.path());
    svc.dir_gen = 7;
    let folder = "相册".repeat(100);
    for i in 0..10_001 {
        let name = format!("照片-{i:05}.jpg");
        svc.entries.push_back(dj_studio::samba::SambaEntry {
            path: format!("{folder}/{name}"),
            name,
            size: 65536,
            mtime_ms: 123,
            ext: "jpg".into(),
            is_dir: false,
        });
    }
    assert!(svc.handle(Op::NextEntries { dir_gen: 6 }, &prefs).is_err());
    let mut offset = 0;
    let mut batches = 0;
    loop {
        let view = svc.handle(Op::NextEntries { dir_gen: 7 }, &prefs)?;
        batches += 1;
        assert!(!view.entries.is_empty() && view.entries.len() <= 4096);
        assert!(serde_json::to_vec(&view)?.len() < 4 << 20);
        for e in &view.entries {
            assert_eq!(e.name, format!("照片-{offset:05}.jpg"));
            offset += 1;
        }
        let ack = svc.handle(Op::CancelThumbnails { dir_gen: 7 }, &prefs)?;
        assert!(ack.entries.is_empty());
        assert_eq!(ack.more_entries, view.more_entries);
        if !view.more_entries {
            break;
        }
    }
    assert!(batches > 2);
    assert_eq!(offset, 10_001);
    assert_eq!(svc.media.len(), offset);
    assert_eq!(svc.entries.capacity(), 0);
    Ok(())
}

#[test]
fn preview_respects_decode_dimensions_and_preserves_aspect() -> Result<()> {
    let mut raw = Vec::new();
    PngEncoder::new(&mut raw).write_image(
        &vec![0; 16385 * 3],
        16385,
        1,
        image::ExtendedColorType::Rgb8,
    )?;
    assert!(thumb::decode_scaled(&raw, 1920, 1920).is_none());
    let img = thumb::decode_scaled(&make_sample_png(), 16, 8).unwrap();
    assert_eq!((img.width(), img.height()), (8, 8));
    Ok(())
}
