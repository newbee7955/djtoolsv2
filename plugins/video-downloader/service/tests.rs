use super::{
    http::build_douyin_cookie_header,
    queue::{JobSource, JobSpec, Queue},
    Service,
};
use anyhow::Result;
use dj_studio::downloader::{AuthState, Op, Platform, TaskStatus};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

fn spawn_loopback_media_server(payload: Vec<u8>) -> (u16, Arc<AtomicBool>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let handle = thread::spawn(move || {
        while !stop_flag.load(Ordering::Acquire) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let data = payload.clone();
                    thread::spawn(move || {
                        let mut buf = [0u8; 2048];
                        let n = stream.read(&mut buf).unwrap_or(0);
                        let req = String::from_utf8_lossy(&buf[..n]);
                        let first_line = req.lines().next().unwrap_or("");
                        if first_line.contains("/fail.mp4") {
                            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        } else if first_line.contains("/slow.mp4") {
                            let body_len = 256 * 1024;
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {body_len}\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            for _ in 0..32 {
                                if stream.write_all(&[0x33u8; 8192]).is_err() {
                                    break;
                                }
                                thread::sleep(Duration::from_millis(30));
                            }
                        } else {
                            let hdr = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                data.len()
                            );
                            let _ = stream.write_all(hdr.as_bytes());
                            let _ = stream.write_all(&data);
                        }
                    });
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });
    (port, stop, handle)
}

#[test]
fn douyin_auth_dpapi_and_cookie_header_isolation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().join("profile");
    std::fs::create_dir_all(&root)?;
    let prefs = crate::prefs::Service::open(&root)?;
    let mut svc = Service::new(&root);

    let v = svc.handle(
        Op::SaveDouyinAuth {
            cookie: "sessionid=secret_token_999; ttwid=abc".into(),
        },
        &prefs,
    )?;
    assert_eq!(v.auth.state, AuthState::Unknown);
    assert_eq!(v.auth.checked_at, 0);
    svc.auth = super::checked_auth(Some(&serde_json::json!({"status_code":2483})));
    assert_eq!(
        svc.handle(Op::Refresh, &prefs)?.auth.state,
        AuthState::Expired
    );
    assert_eq!(
        super::checked_auth(Some(&serde_json::json!({}))).state,
        AuthState::Unknown
    );
    assert_eq!(super::checked_auth(None).state, AuthState::Unknown);
    assert_eq!(
        super::checked_auth(Some(
            &serde_json::json!({"status_code":0,"user_list":[{"sec_uid":"fixture"}]})
        ))
        .state,
        AuthState::Authorized
    );
    assert!(!serde_json::to_string(&v)?.contains("secret_token_999"));
    let disk = std::fs::read(root.join("douyin-auth.dat"))?;
    assert!(!String::from_utf8_lossy(&disk).contains("secret_token_999"));

    let hdr = build_douyin_cookie_header(Some("new_ttwid"), "sessionid=abc");
    assert_eq!(hdr, "ttwid=new_ttwid; sessionid=abc");

    let cleared = svc.handle(Op::ClearDouyinAuth, &prefs)?;
    assert_eq!(cleared.auth.state, AuthState::Unauthorized);
    svc.shutdown();
    Ok(())
}

#[test]
fn publish_without_hard_links_discards_interrupted_and_short_copies() -> Result<()> {
    use super::queue::publish_copy;
    struct Interrupted;
    impl Read for Interrupted {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("copy interrupted"))
        }
    }
    let dir = tempfile::tempdir()?;
    let dest = dir.path().join("sample.mp4");
    let cancel = AtomicBool::new(false);
    let mut src = b"abc".as_slice().chain(Interrupted);
    assert!(publish_copy(&mut src, &dest, 6, &cancel).is_err());
    assert!(!dest.exists(), "interrupted copy left a partial video");
    assert!(publish_copy(&mut b"abc".as_slice(), &dest, 6, &cancel).is_err());
    assert!(publish_copy(&mut b"abc".as_slice(), &dest, 2, &cancel).is_err());
    assert!(publish_copy(&mut b"abc".as_slice(), &dest, 3, &AtomicBool::new(true)).is_err());
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 0);
    publish_copy(&mut b"abcdef".as_slice(), &dest, 6, &cancel)?;
    assert_eq!(std::fs::read(&dest)?, b"abcdef");
    assert!(publish_copy(&mut b"other".as_slice(), &dest, 5, &cancel).is_err());
    assert_eq!(std::fs::read(&dest)?, b"abcdef");
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[test]
fn publish_without_hard_links_does_not_replace_racing_target() -> Result<()> {
    use super::queue::publish_copy;
    struct Rival<'a>(&'a std::path::Path);
    impl Read for Rival<'_> {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            std::fs::File::create_new(self.0)?.write_all(b"rival")?;
            Ok(0)
        }
    }
    let dir = tempfile::tempdir()?;
    let dest = dir.path().join("sample.mp4");
    let mut src = b"media".as_slice().chain(Rival(&dest));
    assert!(publish_copy(&mut src, &dest, 5, &AtomicBool::new(false)).is_err());
    assert_eq!(std::fs::read(&dest)?, b"rival");
    assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
    Ok(())
}

#[test]
fn concurrent_loopback_downloads_error_isolation_and_cancel() -> Result<()> {
    let payload = vec![0xABu8; 64 * 1024];
    let (port, stop, srv) = spawn_loopback_media_server(payload.clone());
    let dir = tempfile::tempdir()?;
    let dl_dir = dir.path().join("downloads");
    let queue = Queue::new();

    queue.enqueue(JobSpec {
        task_id: "ok-1".into(),
        platform: Platform::Bilibili,
        title: "成功样例".into(),
        author: "UP".into(),
        quality: "720P".into(),
        filename: "sample.mp4".into(),
        download_dir: dl_dir.clone(),
        proxy: None,
        douyin_cookie: None,
        ffmpeg: None,
        allow_loopback_http: true,
        source: JobSource::Bilibili {
            bvid: "BV1".into(),
            cid: 1,
            qn: 64,
            direct_urls: vec![format!("http://127.0.0.1:{port}/ok.mp4")],
            audio_urls: vec![],
        },
    })?;
    queue.enqueue(JobSpec {
        task_id: "ok-2".into(),
        platform: Platform::Douyin,
        title: "同名样例".into(),
        author: "作者".into(),
        quality: "原画".into(),
        filename: "sample.mp4".into(),
        download_dir: dl_dir.clone(),
        proxy: None,
        douyin_cookie: None,
        ffmpeg: None,
        allow_loopback_http: true,
        source: JobSource::Douyin {
            aweme_id: "1".into(),
            url: format!("http://127.0.0.1:{port}/ok2.mp4"),
        },
    })?;
    queue.enqueue(JobSpec {
        task_id: "fail-1".into(),
        platform: Platform::Bilibili,
        title: "失败样例".into(),
        author: "UP".into(),
        quality: "720P".into(),
        filename: "fail.mp4".into(),
        download_dir: dl_dir.clone(),
        proxy: None,
        douyin_cookie: None,
        ffmpeg: None,
        allow_loopback_http: true,
        source: JobSource::Bilibili {
            bvid: "BV2".into(),
            cid: 2,
            qn: 64,
            direct_urls: vec![format!("http://127.0.0.1:{port}/fail.mp4")],
            audio_urls: vec![],
        },
    })?;
    queue.enqueue(JobSpec {
        task_id: "cancel-1".into(),
        platform: Platform::Bilibili,
        title: "取消样例".into(),
        author: "UP".into(),
        quality: "720P".into(),
        filename: "slow.mp4".into(),
        download_dir: dl_dir.clone(),
        proxy: None,
        douyin_cookie: None,
        ffmpeg: None,
        allow_loopback_http: true,
        source: JobSource::Bilibili {
            bvid: "BV3".into(),
            cid: 3,
            qn: 64,
            direct_urls: vec![format!("http://127.0.0.1:{port}/slow.mp4")],
            audio_urls: vec![],
        },
    })?;

    thread::sleep(Duration::from_millis(80));
    queue.cancel("cancel-1")?;

    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let list = queue.list();
        let done = list.iter().all(|t| {
            matches!(
                t.status,
                TaskStatus::Completed | TaskStatus::Failed | TaskStatus::Cancelled
            )
        });
        if done {
            let ok1 = list.iter().find(|t| t.task_id == "ok-1").unwrap();
            let ok2 = list.iter().find(|t| t.task_id == "ok-2").unwrap();
            let fail1 = list.iter().find(|t| t.task_id == "fail-1").unwrap();
            let cancel1 = list.iter().find(|t| t.task_id == "cancel-1").unwrap();
            assert_eq!(ok1.status, TaskStatus::Completed);
            assert_eq!(ok2.status, TaskStatus::Completed);
            assert_ne!(ok1.filename, ok2.filename);
            assert_eq!(std::fs::read(&ok1.save_path)?, payload);
            assert_eq!(std::fs::read(&ok2.save_path)?, payload);
            assert_eq!(fail1.status, TaskStatus::Failed);
            assert!(fail1.error.as_deref().unwrap_or("").contains("404"));
            assert_eq!(cancel1.status, TaskStatus::Cancelled);
            break;
        }
        assert!(Instant::now() < deadline, "download test timed out");
        thread::sleep(Duration::from_millis(30));
    }

    // Dual-stream without FFmpeg must fail cleanly with actionable message.
    queue.enqueue(JobSpec {
        task_id: "no-ff".into(),
        platform: Platform::Bilibili,
        title: "缺FFmpeg".into(),
        author: "UP".into(),
        quality: "1080P".into(),
        filename: "dash.mp4".into(),
        download_dir: dl_dir.clone(),
        proxy: None,
        douyin_cookie: None,
        ffmpeg: None,
        allow_loopback_http: true,
        source: JobSource::Bilibili {
            bvid: "BV4".into(),
            cid: 4,
            qn: 80,
            direct_urls: vec![format!("http://127.0.0.1:{port}/v.mp4")],
            audio_urls: vec![format!("http://127.0.0.1:{port}/a.mp4")],
        },
    })?;
    let deadline2 = Instant::now() + Duration::from_secs(5);
    loop {
        let list = queue.list();
        let no_ff = list.iter().find(|t| t.task_id == "no-ff").unwrap();
        if no_ff.status == TaskStatus::Failed {
            assert!(no_ff.error.as_deref().unwrap_or("").contains("FFmpeg"));
            break;
        }
        assert!(Instant::now() < deadline2);
        thread::sleep(Duration::from_millis(20));
    }

    queue.shutdown();
    stop.store(true, Ordering::Release);
    let _ = srv.join();
    Ok(())
}
