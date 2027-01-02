//! Android 0.13 controller contract, with neither a desktop capture nor input injection.
//! UI/signature tests use tests/perf/assist282.py against the real package.
use super::*;
use ring::hmac;
use tokio::sync::mpsc as channel;
use webrtc::{
    api::{
        interceptor_registry::register_default_interceptors, media_engine::MediaEngine, APIBuilder,
    },
    data_channel::data_channel_init::RTCDataChannelInit,
    interceptor::registry::Registry,
    peer_connection::sdp::session_description::RTCSessionDescription,
    rtp::{codecs::h264::H264Packet, packetizer::Depacketizer},
    rtp_transceiver::{
        rtp_codec::RTPCodecType, rtp_transceiver_direction::RTCRtpTransceiverDirection,
        RTCRtpTransceiverInit,
    },
};

const PEER: &str = "123456789";
const SID: &str = "s_198b30e9-6a34-450c-ab17-16fb8a300779";

struct Rig {
    s: Service,
    events: wire::Sink,
    commands: channel::Receiver<Command>,
    _dir: tempfile::TempDir,
}
impl Rig {
    fn new() -> Result<Self> {
        let dir = tempfile::tempdir()?;
        let mut s = Service::new(dir.path())?;
        let (events, rx) = channel::channel(128);
        let events = wire::Sink::local(events);
        let (tx, commands) = channel::channel(128);
        s.link = Some(wire::Link { tx, rx });
        s.view.online = true;
        Ok(Self {
            s,
            events,
            commands,
            _dir: dir,
        })
    }
    fn signal(&mut self, kind: &str, mut data: Value) -> Result<View> {
        if data.get("sessionId").is_none() {
            data["sessionId"] = json!(SID)
        }
        self.events.try_send(Event::Signal {
            kind: kind.into(),
            peer: PEER.into(),
            key: "fixture-key".into(),
            data,
        })?;
        self.s.handle(Op::Refresh)
    }
    fn request(&self, paired: bool) -> Value {
        let nonce = "6dcfd617019f48138f35ff8cde5091ca";
        let mut data = json!({"sessionId":SID,"fromDisplayName":"豆角 Android","permission":"control","nonce":nonce,"timestamp":now_ms()});
        if paired {
            let key = hmac::Key::new(hmac::HMAC_SHA256, self.s.view.pairing.as_bytes());
            let body = json!(["pair-v2", PEER, self.s.cfg.id(), SID, nonce]).to_string();
            data["pairingProof"] = json!(hex::encode(hmac::sign(&key, body.as_bytes()).as_ref()));
        }
        data
    }
    fn response(&mut self) -> Value {
        let Ok(Command::Signal("session-response", peer, data)) = self.commands.try_recv() else {
            panic!("expected session response")
        };
        assert_eq!(peer, PEER);
        assert!(data.get("transport").is_none());
        data
    }
    fn view_only(&mut self) -> Result<()> {
        self.s.action(Op::AllowView {
            session: SID.into(),
            display: "synthetic-display".into(),
        })?;
        assert!(!self.s.view.control && self.s.camera.is_none() && self.s.held.is_none());
        self.signal("offer", json!({}))?;
        assert!(
            self.commands.try_recv().is_err(),
            "must await a visible share indicator"
        );
        self.s.handle(Op::Visible(SID.into()))?;
        let response = self.response();
        assert_eq!(response["accepted"], true);
        assert_eq!(response["permission"], "view");
        assert!(self.s.camera.is_none() && self.s.held.is_none());
        Ok(())
    }
}

#[test]
fn android_manual_visit_is_never_control_and_expires() -> Result<()> {
    let mut r = Rig::new()?;
    let data = r.request(false);
    let v = r.signal("session-request", data.clone())?;
    assert_eq!(v.phase, "consent");
    assert!(v.mobile && !v.paired && !v.control);
    assert_eq!(v.remaining, 45);
    assert_eq!(v.requester, "豆角 Android");
    assert!(r
        .s
        .action(Op::Respond {
            session: "another-session".into(),
            accept: true,
            display: "synthetic-display".into()
        })
        .is_err());
    r.signal("session-request", data.clone())?;
    assert!(r.commands.try_recv().is_err());
    let mut busy = data.clone();
    busy["sessionId"] = json!("another-session");
    r.signal("session-request", busy)?;
    assert_eq!(r.response()["reason"], "peer-busy");
    assert_eq!(r.s.view.session, SID);
    r.s.since = Instant::now() - Duration::from_secs(46);
    let v = r.s.handle(Op::Respond {
        session: SID.into(),
        accept: true,
        display: "synthetic-display".into(),
    })?;
    assert!(v.session.is_empty() && v.message.contains("超时"));
    assert!(r.s.camera.is_none() && r.s.held.is_none());
    while r.commands.try_recv().is_ok() {}
    assert!(r.signal("session-request", data)?.session.is_empty());
    assert_eq!(r.response()["accepted"], false);
    Ok(())
}

#[test]
fn malformed_mobile_proof_never_becomes_a_manual_visit() -> Result<()> {
    for (k, f) in [
        ("pairingProof", json!("ff".repeat(32))),
        ("pairingProof", Value::Null),
        ("safetyCode", json!("")),
        ("transport", json!("unknown")),
        ("timestamp", json!(0)),
    ] {
        let mut r = Rig::new()?;
        let mut data = r.request(false);
        data[k] = f;
        let view = r.signal("session-request", data)?;
        assert!(view.session.is_empty() && !view.message.is_empty());
        assert!(
            matches!(r.commands.try_recv(), Ok(Command::Signal("session-response",_,d)) if d["accepted"]==false)
        );
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn android_trickle_recvonly_rtp_and_profile() -> Result<()> {
    let mut r = Rig::new()?;
    let v = r.signal("session-request", r.request(true))?;
    assert!(v.mobile && v.paired && v.control && v.phase == "consent");
    r.view_only()?;
    let mut media = MediaEngine::default();
    media.register_default_codecs()?;
    let reg = register_default_interceptors(Registry::new(), &mut media)?;
    let phone = APIBuilder::new()
        .with_media_engine(media)
        .with_interceptor_registry(reg)
        .build()
        .new_peer_connection(Default::default())
        .await?;
    phone
        .add_transceiver_from_kind(
            RTPCodecType::Video,
            Some(RTCRtpTransceiverInit {
                direction: RTCRtpTransceiverDirection::Recvonly,
                send_encodings: vec![],
            }),
        )
        .await?;
    let input = phone.create_data_channel("doujiao-input", None).await?;
    let _pointer = phone
        .create_data_channel(
            "doujiao-pointer",
            Some(RTCDataChannelInit {
                ordered: Some(false),
                max_retransmits: Some(0),
                ..Default::default()
            }),
        )
        .await?;
    let (frame, mut frames) = channel::channel(8);
    phone.on_track(Box::new(move |track, _, _| {
        let tx = frame.clone();
        Box::pin(async move {
            let mut codec = H264Packet::default();
            let mut bytes = Vec::new();
            while let Ok((p, _)) = track.read_rtp().await {
                if let Ok(chunk) = codec.depacketize(&p.payload) {
                    bytes.extend_from_slice(&chunk)
                }
                if p.header.marker && tx.try_send(std::mem::take(&mut bytes)).is_err() {
                    break;
                }
            }
        })
    }));
    let (note, mut notes) = channel::channel(8);
    input.on_message(Box::new(move |msg| {
        let tx = note.clone();
        Box::pin(async move {
            if msg.is_string {
                let _ = tx.try_send(serde_json::from_slice::<Value>(&msg.data).unwrap());
            }
        })
    }));
    let offer = phone.create_offer(None).await?;
    let mut gather = phone.gathering_complete_promise().await;
    phone.set_local_description(offer).await?;
    tokio::time::timeout(Duration::from_secs(5), gather.recv()).await?;
    let full = phone.local_description().await.unwrap().sdp;
    let mut sdp = String::new();
    let mut candidates = 0;
    for line in full.lines() {
        if let Some(c) = line.strip_prefix("a=candidate:") {
            r.signal("ice-candidate",json!({"candidate":{"candidate":format!("candidate:{c}"),"sdpMid":"0","sdpMLineIndex":0},"iceGeneration":0}))?;
            candidates += 1;
        } else if line != "a=end-of-candidates" {
            sdp.push_str(line);
            sdp.push_str("\r\n");
        }
    }
    assert!(candidates > 0);
    let start = Instant::now();
    r.signal(
        "offer",
        json!({"sdp":{"type":"offer","sdp":sdp},"iceGeneration":0,"icePhase":"direct"}),
    )?;
    let Ok(Command::Mobile(spec)) = r.commands.try_recv() else {
        bail!("no mobile negotiation: {}", r.s.view.message)
    };
    assert!(matches!(spec.codec, phone_video::Codec::H264(_)));
    let (mut pc, answer) = mobile_rtc::Peer::open(&spec, &Value::Null, r.events.clone()).await?;
    assert!(answer.contains("H264/90000"));
    phone
        .set_remote_description(RTCSessionDescription::answer(answer)?)
        .await?;
    let mut displays = 0;
    let mut ack = false;
    let mut got_idr = false;
    let mut ice = 0;
    loop {
        let v = r.s.handle(Op::Visible(SID.into()))?;
        ensure!(!v.session.is_empty(), "session ended: {}", v.message);
        ensure!(
            start.elapsed() < Duration::from_secs(10),
            "timed out in {}: {}, displays={displays}, ack={ack}, idr={got_idr}, ice={ice}",
            v.phase,
            v.message
        );
        while let Ok(cmd) = r.commands.try_recv() {
            match cmd {
                Command::Signal("ice-candidate", _, data) if data["candidate"].is_object() => {
                    ice += 1;
                    assert!(data["candidate"]["sdpMLineIndex"].is_number());
                    phone
                        .add_ice_candidate(serde_json::from_value(data["candidate"].clone())?)
                        .await?;
                }
                Command::Candidate(_, 0, c) => pc.candidate(c).await,
                Command::Data(_, lane, bytes) => pc.send(lane, bytes).await?,
                _ => {}
            }
        }
        while let Ok(note) = notes.try_recv() {
            match note["action"].as_str() {
                Some("display") => {
                    assert_eq!(note["displayId"], u32::MAX.to_string());
                    assert_eq!(note["imeText"], false);
                    displays += 1;
                    input.send_text(json!({"kind":"control","action":"set-profile","requestId":42,"profileId":"540p","targetFps":60}).to_string()).await?;
                }
                Some("profile-result") => {
                    assert_eq!(note["requestId"], 42);
                    assert_eq!(note["profileId"], "540p");
                    assert_eq!(note["targetFps"], 30);
                    ack = true;
                }
                _ => {}
            }
        }
        while let Ok(frame) = frames.try_recv() {
            if frame
                .windows(4)
                .any(|b| b[..3] == [0, 0, 1] && (b[3] & 31) == 5)
            {
                eprintln!(
                    "Android-style RTP first IDR {} bytes at {:?}",
                    frame.len(),
                    start.elapsed()
                );
                got_idr = true;
            }
        }
        if got_idr && ack {
            break;
        }
        tokio::time::sleep(Duration::from_millis(8)).await;
    }
    assert_eq!(displays, 1);
    assert!(ice > 0 && r.s.camera.is_some() && r.s.held.is_none());
    assert!(r.s.action(Op::SendClipboard).is_err());
    r.s.visible = Some(Instant::now() - Duration::from_secs(5));
    let v = r.s.handle(Op::Refresh)?;
    assert!(v.session.is_empty() && r.s.camera.is_none());
    pc.close().await;
    phone.close().await?;
    Ok(())
}

#[test]
fn mobile_profile_respects_hardware_capability() -> Result<()> {
    let mut r = Rig::new()?;
    r.s.view.session = SID.into();
    r.s.view.mobile = true;
    r.s.view.sharing = true;
    r.s.view.phase = "connected".into();
    r.s.visible = Some(Instant::now());

    // Software fallback clamps native -> 1080p and 60 -> 30 fps.
    r.s.mobile.hardware = false;
    r.s.mobile_event(mobile::Notice::Message(
        false,
        serde_json::to_vec(&json!({
            "kind": "control",
            "action": "set-profile",
            "requestId": 1,
            "profileId": "native",
            "targetFps": 60
        }))?,
    ))?;
    assert_eq!(r.s.view.quality, 2);
    assert_eq!(r.s.view.fps, 30);
    assert_eq!(r.s.session_fps(60), 30);
    let Ok(Command::Data(_, wire::CONTROL, bytes)) = r.commands.try_recv() else {
        panic!("expected profile-result ack");
    };
    let ack: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(ack["profileId"], "1080p");
    assert_eq!(ack["targetFps"], 30);

    // Hardware path accepts native (quality 3) and 60 fps.
    r.s.mobile.hardware = true;
    r.s.mobile.profile_at = None;
    r.s.mobile_event(mobile::Notice::Message(
        false,
        serde_json::to_vec(&json!({
            "kind": "control",
            "action": "set-profile",
            "requestId": 2,
            "profileId": "native",
            "targetFps": 60
        }))?,
    ))?;
    assert_eq!(r.s.view.quality, 3);
    assert_eq!(r.s.view.fps, 60);
    assert_eq!(r.s.session_fps(60), 60);
    let Ok(Command::Data(_, wire::CONTROL, bytes)) = r.commands.try_recv() else {
        panic!("expected hardware profile-result ack");
    };
    let ack: Value = serde_json::from_slice(&bytes)?;
    assert_eq!(ack["profileId"], "native");
    assert_eq!(ack["targetFps"], 60);
    Ok(())
}

#[test]
fn mobile_accepts_mid_session_ice_restart_offer_when_connected() -> Result<()> {
    let mut r = Rig::new()?;
    let _ = r.signal("session-request", r.request(true))?;
    r.view_only()?;
    r.s.view.phase = "connected".into();
    r.s.mobile.generation = Some(0);
    let sdp = "v=0\r\nm=video 9 UDP/TLS/RTP/SAVPF 96 123\r\na=rtpmap:96 VP8/90000\r\na=rtpmap:123 H264/90000\r\na=fmtp:123 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n";
    r.signal(
        "offer",
        json!({"sdp":{"type":"offer","sdp":sdp},"iceGeneration":1,"icePhase":"ice-restart"}),
    )?;
    let Ok(Command::Mobile(spec)) = r.commands.try_recv() else {
        bail!("expected mobile restart offer: {}", r.s.view.message);
    };
    assert_eq!(spec.generation, 1);
    assert!(spec.restart);
    Ok(())
}

#[test]
fn mobile_size_includes_native_1440p_tier() {
    let area = screen::Area {
        x: 0,
        y: 0,
        w: 3840,
        h: 2160,
        ordinal: 1,
    };
    assert_eq!(screen::mobile_size(area, 0), (960, 540));
    assert_eq!(screen::mobile_size(area, 1), (1280, 720));
    assert_eq!(screen::mobile_size(area, 2), (1920, 1080));
    assert_eq!(screen::mobile_size(area, 3), (2560, 1440));
}
