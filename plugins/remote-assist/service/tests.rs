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
            fps: 24,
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
        let v = b.handle(if b.view.sharing {
            Op::Visible(b.view.session.clone())
        } else {
            Op::Refresh
        })?;
        if v.phase == "connected" {
            assert!(b.held.is_none() && !v.control);
            let mode = (v.fps, v.quality);
            if last != Some(mode) {
                println!("accepted fps {} tier {}", v.fps, v.quality);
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
