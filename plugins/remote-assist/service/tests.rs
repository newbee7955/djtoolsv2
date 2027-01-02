//! Loopback using the production WebSocket client, signature validation and
//! consent state machine. The accepted view-only connection uses a
//! test-only synthetic image source, never the desktop.
use super::*;
use futures_util::{SinkExt, StreamExt};
use tokio_tungstenite::{accept_async, tungstenite::Message};

#[test]
fn no_authority_before_consent_or_after_timeout() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    assert!(!s.view.online && s.link.is_none() && s.camera.is_none() && !s.path.exists());
    assert!(s.action(Op::SendClipboard).is_err());
    assert!(s.action(Op::Chat("denied".into())).is_err());
    s.view.session = "test-session-1".into();
    s.view.sharing = true;
    s.view.control = true;
    s.view.phase = "consent".into();
    s.action(Op::Visible("test-session-1".into()))?;
    assert!(s.visible.is_none());
    s.view.phase = "connecting".into();
    s.since = Instant::now() - Duration::from_secs(9);
    let v = s.handle(Op::Refresh)?;
    assert_eq!(v.phase, "idle");
    assert!(s.camera.is_none() && s.held.is_none() && !v.control && v.session.is_empty());
    assert!(v.message.contains("共享提示"));
    s.view.phase = "connected".into();
    s.view.session = "view-only-11".into();
    assert!(s
        .action(Op::Events {
            session: "view-only-11".into(),
            stream_id: 0,
            events: vec![Input::Release]
        })
        .is_err());
    let chat = serde_json::to_vec(&Control::Chat("blocked".into()))?;
    s.receive_control(&chat)?;
    assert!(s.view.chat.is_empty());
    s.view.control = true;
    assert!(s
        .action(Op::Events {
            session: "other-session".into(),
            stream_id: 0,
            events: vec![Input::Release]
        })
        .is_err());
    for _ in 0..110 {
        s.receive_control(&chat)?
    }
    assert_eq!(s.view.chat.len(), 100);
    s.stop("done");
    assert!(
        s.view.chat.is_empty() && !s.view.files && !s.view.text && !s.view.paths && !s.view.images
    );
    Ok(())
}

#[test]
fn endpoint_privacy_and_jpeg_boundaries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    s.cfg.url = account::normalize("http://example.org?token=demo-secret")?;
    s.describe();
    assert_eq!(s.view.address, "wss://example.org/v1/signal");
    assert_eq!(s.cfg.origin(), "https://example.org");
    assert!(!serde_json::to_string(&s.view)?.contains("demo-secret"));
    assert!(account::normalize("https://user:pass@example.org").is_err());
    let mut jpeg = vec![];
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode(
        &[10; 12],
        2,
        2,
        image::ExtendedColorType::Rgb8,
    )?;
    s.receive_frame(jpeg.clone())?;
    assert_eq!(s.handle(Op::Refresh)?.frame, Some(STANDARD.encode(jpeg)));
    assert!(s.handle(Op::Refresh)?.frame.is_none());
    assert!(s.receive_frame(vec![0; 200]).is_err());
    Ok(())
}

fn wait_for(s: &mut Service, condition: impl Fn(&View) -> bool) -> Result<()> {
    let start = Instant::now();
    loop {
        let v = s.handle(Op::Refresh)?;
        if condition(&v) {
            return Ok(());
        }
        ensure!(
            start.elapsed() < Duration::from_secs(6),
            "state {} {} {}",
            v.status,
            v.phase,
            v.message
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn signed_hub() -> Result<(String, std::thread::JoinHandle<Result<()>>)> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let listener = runtime.block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))?;
    let address = format!("ws://{}/v1/signal", listener.local_addr()?);
    let hub = std::thread::spawn(move || {
        runtime.block_on(async move{
        let mut parties=vec![];
        for _ in 0..2{
            let (socket,_)=listener.accept().await?;
            let mut ws=accept_async(socket).await?;
            let challenge="c".repeat(64);
            let m=json!({"v":1,"type":"challenge","from":"server","timestamp":now_ms(),"payload":{"challenge":challenge}});
            ws.send(Message::Text(m.to_string().into())).await?;
            let r=ws.next().await.context("missing registration")??;
            let data:Value=serde_json::from_str(r.to_text()?)?;
            let from=field(&data,"from")?;
            let key=field(&data["payload"],"publicKey")?;
            let signed=json!(["doujiao-register-v2",from,data["timestamp"],challenge]);
            account::verify(&key,&field(&data,"sig")?,&signed.to_string())?;
            ensure!(account::code(&key)?==account::clean(&from),"wrong device");
            let m=json!({"v":1,"type":"registered","from":"server","to":from,"timestamp":now_ms(),"payload":{"deviceCode":from}});
            ws.send(Message::Text(m.to_string().into())).await?;
            parties.push((ws,key));
        }
        let (mut b,kb)=parties.pop().unwrap();
        let (mut a,ka)=parties.pop().unwrap();
        loop{
            let (message,key,to)=tokio::select!{
                x=a.next()=>(x,&ka,&mut b),x=b.next()=>(x,&kb,&mut a)
            };
            let Some(Ok(Message::Text(text)))=message else{break};
            let mut data:Value=serde_json::from_str(&text)?;
            data["publicKey"]=json!(key);
            if to.send(Message::Text(data.to_string().into())).await.is_err(){break}
        }
        Ok::<_,anyhow::Error>(())
    })
    });
    Ok((address, hub))
}

#[test]
fn authenticated_loopback_reject_rotate_view_disconnect() -> Result<()> {
    let (address, hub) = signed_hub()?;
    let dir = tempfile::tempdir()?;
    let mut a = Service::new(&dir.path().join("a"))?;
    let mut b = Service::new(&dir.path().join("b"))?;
    for s in [&mut a, &mut b] {
        s.action(Op::Online {
            address: address.clone(),
            clear: false,
        })?;
        wait_for(s, |v| v.online)?;
    }
    a.action(Op::Codec(VideoMode::Jpeg))?;
    let original = b.view.pairing.clone();
    let request = Op::Request {
        peer: b.view.device.clone(),
        code: original.clone(),
        control: true,
        grant: String::new(),
        key: String::new(),
    };
    a.action(request.clone())?;
    wait_for(&mut b, |v| v.phase == "consent")?;
    assert!(b.camera.is_none() && b.held.is_none() && b.visible.is_none());
    assert_ne!(original, b.view.pairing);
    b.action(Op::Respond {
        session: b.view.session.clone(),
        accept: false,
        display: String::new(),
    })?;
    wait_for(&mut a, |v| v.phase == "idle")?;
    // Original proof cannot authorize a second session after a valid request.
    a.action(request)?;
    let start = Instant::now();
    while a.view.phase != "idle" {
        b.handle(Op::Refresh)?;
        a.handle(Op::Refresh)?;
        assert!(b.view.session.is_empty() && b.camera.is_none());
        ensure!(
            start.elapsed() < Duration::from_secs(5),
            "no decline received"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // A fresh code plus explicit consent still does not activate the peer
    // until the trusted window reports the visible end-sharing control.
    a.action(Op::Request {
        peer: b.view.device.clone(),
        code: b.view.pairing.clone(),
        control: false,
        grant: String::new(),
        key: String::new(),
    })?;
    wait_for(&mut b, |v| v.phase == "consent")?;
    let id = b.view.session.clone();
    b.action(Op::Respond {
        session: id.clone(),
        accept: true,
        display: "synthetic-display".into(),
    })?;
    b.handle(Op::Visible("unrelated".into()))?;
    assert!(b.camera.is_none() && b.visible.is_none());
    let start = Instant::now();
    loop {
        let bv = b.handle(Op::Visible(id.clone()))?;
        let av = a.handle(Op::Refresh)?;
        ensure!(
            start.elapsed() < Duration::from_secs(18)
                && !av.session.is_empty()
                && !bv.session.is_empty(),
            "view-only: {} {} / {} {}",
            av.phase,
            av.message,
            bv.phase,
            bv.message
        );
        if let Some(data) = av.frame {
            assert_eq!(av.session, bv.session);
            assert!(!av.control && !bv.control && bv.sharing && !av.sharing);
            assert!(b.held.is_none());
            assert_eq!((av.width, av.height), (16, 16));
            assert!(STANDARD.decode(data)?.starts_with(&[0xff, 0xd8]));
            assert!(a.action(Op::Chat("denied".into())).is_err());
            println!("synthetic visible to first frame {:?}", start.elapsed());
            break;
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    b.visible = Some(Instant::now() - Duration::from_secs(5));
    assert_eq!(b.handle(Op::Refresh)?.phase, "idle");
    wait_for(&mut a, |v| v.phase == "idle")?;
    assert!(b.camera.is_none() && b.held.is_none());
    a.action(Op::Offline)?;
    b.action(Op::Offline)?;
    hub.join().unwrap()?;
    Ok(())
}

#[test]
fn desktop_defaults_tiers_and_rollback() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    assert_eq!((s.view.quality, s.view.fps, s.view.fast), (2, 30, true));
    let old: Config = serde_json::from_str(r#"{"quality":1,"fps":15}"#)?;
    assert_eq!((old.preferred_quality(), old.fps), (2, 15));
    let low: Config = serde_json::from_str(r#"{"quality":0,"fps":10}"#)?;
    assert_eq!((low.preferred_quality(), low.fps), (0, 10));
    assert!(!rates(30, 5));
    for quality in [0, 1, 2, 3, 4] {
        s.action(Op::Quality {
            quality,
            fps: Some(24),
            fast: true,
            relay: false,
        })?;
        let reopened = Service::new(dir.path())?;
        assert_eq!(reopened.view.quality, quality);
        assert!(reopened.cfg.quality <= 2, "must still open in 2.10.1");
    }
    Ok(())
}

#[test]
fn desktop_active_share_does_not_wait_for_ui_refresh() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    assert!(s.pump_interval().is_none());
    s.view.phase = "connected".into();
    s.view.sharing = true;
    s.view.session = "view-only-11".into();
    s.view.display = "synthetic-display".into();
    s.visible = Some(Instant::now());
    assert!(s
        .pump_interval()
        .is_some_and(|ms| ms <= Duration::from_millis(10)));
    s.visible = Some(Instant::now() - Duration::from_secs(5));
    s.pump_background();
    assert!(s.pump_interval().is_none() && s.view.session.is_empty());
    Ok(())
}

#[test]
fn desktop_legacy_peer_does_not_receive_uhd() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    s.view.session = "test-session".into();
    s.view.sharing = true;
    s.view.phase = "connected".into();
    let bytes = serde_json::to_vec(&Control::Quality(30, 4, true))?;
    s.receive_control(&bytes)?;
    assert_eq!(s.view.quality, 2);
    s.extended = true;
    s.receive_control(&bytes)?;
    assert_eq!(s.view.quality, 4);
    s.stop("done");
    assert!(!s.extended);
    Ok(())
}

#[test]
fn desktop_extended_frame_limits() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    for (w, h) in [(3840, 2160), (2160, 3840), (3841, 2160), (3840, 2161)] {
        let mut jpeg = vec![];
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode(
            &vec![105; (w * h) as usize],
            w,
            h,
            image::ExtendedColorType::L8,
        )?;
        assert_eq!(s.receive_frame(jpeg).is_ok(), w * h <= 3840 * 2160);
    }
    Ok(())
}

// Only a loopback, view-only test peer can use this synthetic camera.
// The GUI runs the shipped signed plugin in a second, disposable profile.
#[test]
#[ignore = "started by tests/perf/assist_desktop.py"]
fn desktop_view_fixture() -> Result<()> {
    let root = PathBuf::from(std::env::var("DJ_ASSIST_FIXTURE")?);
    ensure!(
        root.is_dir()
            && root
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("dj-assist-"))
    );
    let (address, _hub) = signed_hub()?;
    let mut b = Service::new(&root)?;
    b.action(Op::Online {
        address: address.clone(),
        clear: false,
    })?;
    wait_for(&mut b, |v| v.online)?;
    let details =
        json!({"url":address,"peer":account::clean(&b.view.device),"code":b.view.pairing});
    std::fs::write(root.join("pending"), details.to_string())?;
    std::fs::rename(root.join("pending"), root.join("fixture.json"))?;
    let start = Instant::now();
    let mut seen = false;
    let mut last = None;
    let mut delayed = None;
    loop {
        ensure!(
            start.elapsed() < Duration::from_secs(135),
            "desktop test timed out"
        );
        if b.view.phase == "consent" {
            ensure!(b.view.paired && !b.view.control && !b.view.mobile);
            b.action(Op::Respond {
                session: b.view.session.clone(),
                accept: true,
                display: "synthetic-uhd".into(),
            })?;
        }
        // Keep the same permission checks and indicator heartbeat while the
        // isolated window test waits to observe an empty playback surface.
        if b.view.phase == "connected" && b.video.is_some() && root.join("fallback").exists() {
            b.fallback(true)?;
            delayed = b.camera.take();
        }
        if delayed.is_some() && root.join("resume").exists() {
            b.camera = delayed.take();
        }
        let v = b.handle(if b.view.sharing {
            Op::Visible(b.view.session.clone())
        } else {
            Op::Refresh
        })?;
        if v.phase == "connected" {
            assert!(b.held.is_none() && !v.control);
            let mode = (v.fps, v.quality, b.video);
            if last != Some(mode) {
                println!(
                    "accepted fps {} tier {} codec {:?}",
                    v.fps, v.quality, b.video
                );
                last = Some(mode);
            }
            seen = true;
            if root.join("finish").exists() {
                b.action(Op::Disconnect)?;
            }
        } else if seen && v.phase == "idle" {
            std::thread::sleep(Duration::from_millis(200));
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Ok(())
}

#[test]
fn desktop_surface_is_live_only_for_one_session() {
    let token = format!("{:032x}", rand::random::<u128>());
    assert!(surface::Surface::create(&token, 65536, 65536).is_none());
    let mut surface = surface::Surface::create(&token, 32, 16).unwrap();
    assert!(surface::Surface::create(&token, 32, 16).is_none());
    for gray in [120u8, 64, 127] {
        assert!(surface.publish(|bytes| bytes.fill(gray)));
        assert_eq!(surface::read(&token, 32, 16).unwrap(), vec![gray; 2048]);
    }
    assert!(surface::read("not-a-token", 32, 16).is_none());
    drop(surface);
    assert!(surface::read(&token, 32, 16).is_none());
}

#[test]
fn fallback_releases_control_and_rejects_stale_input() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    let (tx, mut outgoing) = tokio::sync::mpsc::channel(128);
    let (sink, rx) = tokio::sync::mpsc::channel(8);
    s.link = Some(wire::Link { tx, rx });
    let sid = "same-session".to_owned();
    s.view.session = sid.clone();
    s.view.phase = "connected".into();
    s.view.control = true;
    s.video = Some(Codec::Avc);
    s.view.frame = Some("@old".into());
    s.view.width = 16;
    s.view.height = 16;
    s.since -= Duration::from_secs(7);
    let events = |stream_id| Op::Events {
        session: sid.clone(),
        stream_id,
        events: vec![Input::Move(1, 2)],
    };
    // An input action can arrive before the refresh that observes the timeout.
    assert!(s.action(events(0)).is_err());
    s.tick()?;
    assert!(s.active_control() && s.view.session == sid && s.video.is_none());
    assert!(s.view.frame.is_none());
    assert_eq!((s.view.width, s.view.height), (0, 0));
    let mut released = false;
    while let Ok(cmd) = outgoing.try_recv() {
        if let Command::Data(_, wire::CONTROL, bytes) = cmd {
            if let Control::Input(inputs) = serde_json::from_slice(&bytes)? {
                assert!(matches!(inputs.as_slice(), [Input::Release]));
                released = true;
            }
        }
    }
    assert!(released);
    sink.try_send(Event::Picture(sid.clone(), "late".into(), 16, 16, 100))?;
    s.pump()?;
    assert!(s.view.frame.is_none());
    assert!(s.action(events(0)).is_err());
    assert!(s.action(events(1)).is_err());
    let mut jpeg = vec![];
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg).encode(
        &[120; 16 * 16],
        16,
        16,
        image::ExtendedColorType::L8,
    )?;
    s.receive_frame(jpeg)?;
    assert!(s.action(events(0)).is_err());
    s.action(events(1))?;
    Ok(())
}

#[test]
fn resolution_change_in_jpeg_preserves_high_rate_preference() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    s.action(Op::Quality {
        quality: 2,
        fps: Some(60),
        fast: true,
        relay: false,
    })?;
    s.action(Op::Codec(VideoMode::Jpeg))?;
    assert_eq!(s.view.fps, 30);
    s.action(Op::Quality {
        quality: 3,
        fps: None,
        fast: true,
        relay: false,
    })?;
    s.action(Op::Quality {
        quality: 3,
        fps: None,
        fast: false,
        relay: true,
    })?;
    let mut s = Service::new(dir.path())?;
    assert_eq!(s.view.fps, 30);
    s.action(Op::Codec(VideoMode::H264))?;
    assert_eq!((s.view.quality, s.view.fps), (3, 60));
    assert_eq!(Service::new(dir.path())?.view.fps, 60);
    s.action(Op::Codec(VideoMode::Jpeg))?;
    s.action(Op::Quality {
        quality: 3,
        fps: Some(30),
        fast: false,
        relay: true,
    })?;
    s.action(Op::Codec(VideoMode::H264))?;
    assert_eq!(Service::new(dir.path())?.view.fps, 30);
    Ok(())
}

#[test]
fn desktop_high_rates_keep_a_legacy_config_and_cap_old_peers() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    for fps in [45, 60] {
        s.action(Op::Quality {
            quality: 3,
            fps: Some(fps),
            fast: true,
            relay: false,
        })?;
        let mut saved = Service::new(dir.path())?;
        assert_eq!(saved.view.fps, fps);
        assert_eq!(saved.cfg.fps, 30);
        saved.view.session = "older-version".into();
        saved.view.sharing = true;
        saved.view.phase = "connected".into();
        saved.extended = true;
        saved.receive_control(&serde_json::to_vec(&Control::Quality(fps, 3, true))?)?;
        assert_eq!(saved.view.fps, 30);
        saved.stop("finished");
        assert_eq!(saved.view.fps, fps);
    }
    for bad in [0, 29, 31, 46, 59, 61, 255] {
        assert!(!rates(bad, 2))
    }
    Ok(())
}

#[test]
#[ignore = "requires hardware AVC/HEVC MFTs; only synthetic BGRA, localhost and temporary profiles"]
fn desktop_rtp_hardware_loopback() -> Result<()> {
    for (mode, codec) in [
        (VideoMode::H264, Codec::Avc),
        (VideoMode::H265, Codec::Hevc),
    ] {
        let (address, hub) = signed_hub()?;
        let tmp = tempfile::tempdir()?;
        let mut a = Service::new(&tmp.path().join("viewer"))?;
        let mut b = Service::new(&tmp.path().join("sharing"))?;
        a.action(Op::Codec(mode))?;
        let quality = |fps, quality| Op::Quality {
            fps: Some(fps),
            quality,
            fast: true,
            relay: false,
        };
        a.action(quality(60, 2))?;
        for s in [&mut a, &mut b] {
            s.action(Op::Online {
                address: address.clone(),
                clear: false,
            })?;
            wait_for(s, |v| v.online)?;
        }
        a.action(Op::Request {
            peer: b.view.device.clone(),
            code: b.view.pairing.clone(),
            control: false,
            grant: String::new(),
            key: String::new(),
        })?;
        wait_for(&mut b, |v| v.phase == "consent")?;
        let sid = b.view.session.clone();
        b.action(Op::Respond {
            session: sid.clone(),
            accept: true,
            display: "synthetic-uhd".into(),
        })?;
        assert!(b.camera.is_none());
        let start = Instant::now();
        let mut first = None;
        let mut count = 0;
        let mut tokens = Vec::new();
        let mut phase = 0;
        loop {
            let bv = b.handle(Op::Visible(sid.clone()))?;
            let av = a.handle(Op::Refresh)?;
            ensure!(
                start.elapsed() < Duration::from_secs(32)
                    && !av.session.is_empty()
                    && !bv.session.is_empty(),
                "stage {phase} viewer {} {} {} / sender {} {} {}",
                av.phase,
                av.message,
                av.media,
                bv.phase,
                bv.message,
                bv.media
            );
            if let Some(data) = av.frame {
                if phase == 3 {
                    if !data.starts_with('@') {
                        assert_eq!((av.fps, bv.fps), (30, 30));
                        assert!(STANDARD.decode(data)?.starts_with(&[255, 216]));
                        println!("{mode:?} in-session JPEG fallback OK");
                        break;
                    }
                    continue;
                }
                assert_eq!(a.video, Some(codec), "{} {}", av.media, av.message);
                assert_eq!(b.video, Some(codec));
                let token = data.strip_prefix('@').context("missing GPU surface")?;
                let (w, h) = (av.width, av.height);
                let Some(frame) = surface::read(token, w, h) else {
                    continue;
                };
                let i = ((w * h / 2 + w / 2) * 4) as usize;
                let gray = match w {
                    1920 => 120,
                    2560 => 108,
                    3840 => 132,
                    _ => bail!("unexpected width"),
                };
                assert!(frame[i..i + 3].iter().all(|c| c.abs_diff(gray) < 6));
                if tokens.last().is_none_or(|s| s != token) {
                    tokens.push(token.to_owned());
                }
                match (phase, w) {
                    (0, 1920) => {
                        assert_eq!(bv.fps, 60);
                        let since = *first.get_or_insert_with(Instant::now);
                        count += 1;
                        if since.elapsed() > Duration::from_secs(6) && count > 12 {
                            println!(
                                "{mode:?} 1080p frames {count} in {:?} {} / {}",
                                since.elapsed(),
                                av.stats,
                                bv.stats
                            );
                            a.action(quality(45, 3))?;
                            phase = 1;
                        }
                    }
                    (1, 2560) => {
                        assert_eq!(bv.fps, 45);
                        a.action(quality(60, 4))?;
                        phase = 2;
                    }
                    (2, 3840) => {
                        assert_eq!(bv.fps, 60);
                        a.fallback(true)?;
                        phase = 3;
                    }
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(tokens.len() >= 3);
        a.action(Op::Offline)?;
        b.action(Op::Offline)?;
        hub.join().unwrap()?;
        wait_for(&mut a, |_| {
            tokens.iter().all(|t| surface::read(t, 16, 16).is_none())
        })?;
    }
    Ok(())
}

#[test]
fn trusted_grant_passwordless_loopback() -> Result<()> {
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    };
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[derive(Default)]
    struct HubState {
        devices: Vec<(String, String, String)>, // (token, publicKey, deviceCode)
        grants: Vec<Value>,
        leases: Vec<Value>,
        seq: u64,
        ended_leases: usize,
        saw_session_request_with_lease: bool,
    }

    let state = Arc::new(Mutex::new(HubState::default()));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?;
    let listener = runtime.block_on(tokio::net::TcpListener::bind(("127.0.0.1", 0)))?;
    let address = format!("ws://{}/v1/signal", listener.local_addr()?);
    let hub_state = state.clone();
    let http_state = state.clone();
    let (ws_tx, mut ws_rx) = tokio::sync::mpsc::unbounded_channel::<(
        tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>,
        String,
    )>();
    let _hub = std::thread::spawn(move || {
        runtime.block_on(async move {
            tokio::spawn(async move {
                let Some((mut a, ka)) = ws_rx.recv().await else {
                    return;
                };
                let Some((mut b, kb)) = ws_rx.recv().await else {
                    return;
                };
                let relay_state = hub_state;
                loop {
                    let (message, key, to) = tokio::select! {
                        x = a.next() => (x, &ka, &mut b),
                        x = b.next() => (x, &kb, &mut a),
                    };
                    let Some(Ok(Message::Text(text))) = message else {
                        break;
                    };
                    let Ok(mut data) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    if data["type"] == "session-request"
                        && data["payload"]["accountLeaseId"]
                            .as_str()
                            .is_some_and(|s| s.len() == 36)
                    {
                        relay_state.lock().unwrap().saw_session_request_with_lease = true;
                    }
                    data["publicKey"] = json!(key);
                    if to.send(Message::Text(data.to_string().into())).await.is_err() {
                        break;
                    }
                }
            });
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    break;
                };
                let state = http_state.clone();
                let ws_tx = ws_tx.clone();
                tokio::spawn(async move {
                    let mut peek = [0u8; 2048];
                    let n = match socket.peek(&mut peek).await {
                        Ok(n) if n > 0 => n,
                        _ => return,
                    };
                    let head = String::from_utf8_lossy(&peek[..n]).to_ascii_lowercase();
                    if head.contains("upgrade: websocket") {
                        let Ok(mut ws) = accept_async(socket).await else {
                            return;
                        };
                        let challenge = "c".repeat(64);
                        let m = json!({"v":1,"type":"challenge","from":"server","timestamp":now_ms(),"payload":{"challenge":challenge}});
                        if ws.send(Message::Text(m.to_string().into())).await.is_err() {
                            return;
                        }
                        let Some(Ok(r)) = ws.next().await else {
                            return;
                        };
                        let Ok(text) = r.to_text() else { return };
                        let Ok(data) = serde_json::from_str::<Value>(text) else {
                            return;
                        };
                        let (Ok(from), Ok(key)) = (field(&data, "from"), field(&data["payload"], "publicKey")) else {
                            return;
                        };
                        let m = json!({"v":1,"type":"registered","from":"server","to":from,"timestamp":now_ms(),"payload":{"deviceCode":from}});
                        if ws.send(Message::Text(m.to_string().into())).await.is_err() {
                            return;
                        }
                        let _ = ws_tx.send((ws, key));
                        return;
                    }
                    let mut buf = Vec::with_capacity(4096);
                    let mut tmp = [0u8; 2048];
                    let header_end = loop {
                        match socket.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => buf.extend_from_slice(&tmp[..read]),
                        }
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            break pos + 4;
                        }
                    };
                    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
                    let mut lines = header_text.split("\r\n");
                    let req_line = lines.next().unwrap_or("");
                    let mut parts = req_line.split_whitespace();
                    let method = parts.next().unwrap_or("");
                    let path = parts.next().unwrap_or("");
                    let mut content_len = 0usize;
                    let mut bearer = String::new();
                    for line in lines {
                        if let Some((k, v)) = line.split_once(':') {
                            let name = k.trim().to_ascii_lowercase();
                            let val = v.trim();
                            if name == "content-length" {
                                content_len = val.parse().unwrap_or(0);
                            } else if name == "authorization" {
                                bearer = val.strip_prefix("Bearer ").unwrap_or("").to_owned();
                            }
                        }
                    }
                    while buf.len() < header_end + content_len {
                        match socket.read(&mut tmp).await {
                            Ok(0) | Err(_) => return,
                            Ok(read) => buf.extend_from_slice(&tmp[..read]),
                        }
                    }
                    let body: Value = if content_len > 0 {
                        serde_json::from_slice(&buf[header_end..header_end + content_len])
                            .unwrap_or_default()
                    } else {
                        Value::Null
                    };
                    let reply = {
                        let mut st = state.lock().unwrap();
                        let me = st
                            .devices
                            .iter()
                            .find(|(tok, _, _)| tok == &bearer)
                            .map(|(_, k, _)| k.clone())
                            .unwrap_or_default();
                        match (method, path) {
                            ("GET", "/v1/account/me") => json!({"email": "test@example.com"}),
                            ("GET", "/v1/account/devices") => {
                                let rows: Vec<Value> = st
                                    .devices
                                    .iter()
                                    .map(|(_, k, c)| {
                                        json!({
                                            "publicKey": k,
                                            "deviceCode": c,
                                            "name": "Peer PC",
                                            "kind": "windows",
                                            "online": true,
                                        })
                                    })
                                    .collect();
                                json!({"devices": rows})
                            }
                            ("GET", "/v1/account/grants") => json!({"grants": st.grants}),
                            ("POST", "/v1/account/devices/challenge") => {
                                json!({"challenge": "a".repeat(64)})
                            }
                            ("POST", "/v1/account/devices/bind") => json!({"ok": true}),
                            ("POST", "/v1/account/grants") => {
                                st.seq += 1;
                                let gid = format!("grant-{}", st.seq);
                                st.grants.push(json!({
                                    "grantId": gid,
                                    "controllerKey": body["controllerKey"],
                                    "targetKey": me,
                                    "permission": body["permission"],
                                }));
                                json!({"grantId": gid})
                            }
                            ("POST", "/v1/account/leases") => {
                                st.seq += 1;
                                let lid = format!("{:08x}-0000-4000-8000-{:012x}", st.seq, st.seq);
                                let gid = body["grantId"].as_str().unwrap_or("");
                                let target = st
                                    .grants
                                    .iter()
                                    .find(|g| g["grantId"] == gid)
                                    .and_then(|g| g["targetKey"].as_str())
                                    .unwrap_or("")
                                    .to_owned();
                                let lease = json!({
                                    "leaseId": lid,
                                    "grantId": gid,
                                    "sessionId": body["sessionId"],
                                    "permission": body["permission"],
                                    "controllerKey": me,
                                    "targetKey": target,
                                    "expiresAt": now_ms() + 30_000,
                                });
                                st.leases.push(lease);
                                json!({"leaseId": lid, "expiresAt": now_ms() + 30_000})
                            }
                            ("POST", "/v1/account/leases/check") => {
                                let lid = body["leaseId"].as_str().unwrap_or("");
                                st.leases
                                    .iter()
                                    .find(|l| l["leaseId"] == lid)
                                    .cloned()
                                    .unwrap_or_else(|| json!({}))
                            }
                            ("POST", "/v1/account/leases/end") => {
                                st.ended_leases += 1;
                                json!({"ok": true})
                            }
                            _ => Value::Null,
                        }
                    };
                    let (status, payload) = if reply.is_null() {
                        ("404 Not Found", "{}".to_owned())
                    } else {
                        ("200 OK", reply.to_string())
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });
    });

    let dir = tempfile::tempdir()?;
    let mut a = Service::new(&dir.path().join("a"))?;
    let mut b = Service::new(&dir.path().join("b"))?;
    a.cfg.url = address.clone();
    b.cfg.url = address.clone();
    a.cfg.email = "test@example.com".into();
    a.cfg.token = "token-a".into();
    b.cfg.email = "test@example.com".into();
    b.cfg.token = "token-b".into();
    let wake_a = Arc::new(AtomicUsize::new(0));
    let wake_b = Arc::new(AtomicUsize::new(0));
    {
        let wa = wake_a.clone();
        a.attach_wake(Arc::new(move || {
            wa.fetch_add(1, Ordering::Relaxed);
        }));
        let wb = wake_b.clone();
        b.attach_wake(Arc::new(move || {
            wb.fetch_add(1, Ordering::Relaxed);
        }));
    }
    state.lock().unwrap().devices = vec![
        ("token-a".into(), a.cfg.public(), a.cfg.id()),
        ("token-b".into(), b.cfg.public(), b.cfg.id()),
    ];
    for s in [&mut a, &mut b] {
        s.action(Op::Online {
            address: address.clone(),
            clear: false,
        })?;
        wait_for(s, |v| v.online)?;
    }
    a.action(Op::Codec(VideoMode::Jpeg))?;

    b.action(Op::Trust {
        key: a.cfg.public(),
        control: false,
        display: "synthetic-display".into(),
    })?;
    wait_for(&mut b, |v| !v.account_busy)?;
    assert_eq!(b.view.account_message, "账号和设备状态已更新");

    a.action(Op::Account)?;
    wait_for(&mut a, |v| !v.account_busy)?;
    let target = a
        .view
        .devices
        .iter()
        .find(|d| d.key == b.cfg.public())
        .cloned()
        .context("missing trusted device")?;
    assert!(!target.grant.is_empty() && !target.can_control);

    a.action(Op::Pause(true))?;
    let paused_err = a
        .action(Op::Request {
            peer: target.code.clone(),
            code: String::new(),
            control: false,
            grant: target.grant.clone(),
            key: target.key.clone(),
        })
        .unwrap_err()
        .to_string();
    assert!(paused_err.contains("免确认访问已暂停"), "{paused_err}");
    a.action(Op::Pause(false))?;

    let wakes_a_before = wake_a.load(Ordering::Relaxed);
    let wakes_b_before = wake_b.load(Ordering::Relaxed);
    a.action(Op::Request {
        peer: target.code,
        code: String::new(),
        control: false,
        grant: target.grant,
        key: target.key,
    })?;
    assert_eq!(a.view.phase, "validating");

    let start = Instant::now();
    let mut b_saw_consent = false;
    let mut b_saw_validating = false;
    loop {
        let bv = if b.view.sharing && matches!(b.view.phase.as_str(), "connecting" | "connected") {
            b.handle(Op::Visible(b.view.session.clone()))?
        } else {
            b.handle(Op::Refresh)?
        };
        let av = a.handle(Op::Refresh)?;
        b_saw_consent |= bv.phase == "consent";
        b_saw_validating |= bv.phase == "validating";
        ensure!(
            start.elapsed() < Duration::from_secs(18),
            "passwordless timed out: a={} {} / b={} {}",
            av.phase,
            av.message,
            bv.phase,
            bv.message
        );
        if let Some(data) = av.frame {
            assert!(!b_saw_consent, "passwordless request must skip consent");
            assert!(b_saw_validating, "target must validate lease");
            assert!(STANDARD.decode(data)?.starts_with(&[0xff, 0xd8]));
            assert!(!av.control && !bv.control && bv.sharing && !av.sharing);
            assert!(
                wake_a.load(Ordering::Relaxed) > wakes_a_before,
                "controller lease thread must trigger wake"
            );
            assert!(
                wake_b.load(Ordering::Relaxed) > wakes_b_before,
                "target lease check must trigger wake"
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    a.action(Op::Disconnect)?;
    let end_wait = Instant::now();
    loop {
        let av = a.handle(Op::Refresh)?;
        let bv = b.handle(Op::Refresh)?;
        if av.phase == "idle" && bv.phase == "idle" && state.lock().unwrap().ended_leases > 0 {
            break;
        }
        ensure!(
            end_wait.elapsed() < Duration::from_secs(5),
            "disconnect cleanup timed out: a={} b={} ended={}",
            av.phase,
            bv.phase,
            state.lock().unwrap().ended_leases
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(state.lock().unwrap().saw_session_request_with_lease);
    a.action(Op::Offline)?;
    b.action(Op::Offline)?;
    Ok(())
}
