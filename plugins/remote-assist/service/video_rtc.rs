//! One signed, negotiated desktop video track. SCTP remains available for
//! cursor, input, files and the JPEG fallback. Never drop arbitrary P-frames.
use super::*;
use dj_assist_video::{inspect, keyframe, packetize, recovery_frame, Assembler, Decoder};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Weak,
};
use webrtc::{
    api::{
        interceptor_registry::register_default_interceptors,
        media_engine::{MediaEngine, MIME_TYPE_H264, MIME_TYPE_HEVC},
        APIBuilder, API,
    },
    interceptor::registry::Registry,
    peer_connection::RTCPeerConnection,
    rtcp::{
        payload_feedbacks::{
            full_intra_request::FullIntraRequest, picture_loss_indication::PictureLossIndication,
        },
        receiver_report::ReceiverReport,
    },
    rtp::{header::Header, packet::Packet},
    rtp_transceiver::{
        rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
        rtp_transceiver_direction::RTCRtpTransceiverDirection,
        RTCPFeedback, RTCRtpTransceiverInit,
    },
    track::{
        track_local::{track_local_static_rtp::TrackLocalStaticRTP, TrackLocalWriter},
        track_remote::TrackRemote,
    },
};
pub(super) fn api(codec: Codec) -> Result<(API, RTCRtpCodecCapability)> {
    let mut engine = MediaEngine::default();
    let caps = RTCRtpCodecCapability {
        mime_type: if codec == Codec::Avc {
            MIME_TYPE_H264
        } else {
            MIME_TYPE_HEVC
        }
        .into(),
        clock_rate: 90000,
        sdp_fmtp_line: if codec == Codec::Avc {
            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=4d0034"
        } else {
            "profile-id=1;tier-flag=0;level-id=153"
        }
        .into(),
        rtcp_feedback: vec![RTCPFeedback {
            typ: "nack".into(),
            parameter: "pli".into(),
        }],
        ..Default::default()
    };
    engine.register_codec(
        RTCRtpCodecParameters {
            capability: caps.clone(),
            payload_type: if codec == Codec::Avc { 102 } else { 104 },
            ..Default::default()
        },
        RTPCodecType::Video,
    )?;
    let registry = register_default_interceptors(Registry::new(), &mut engine)?;
    Ok((
        APIBuilder::new()
            .with_media_engine(engine)
            .with_interceptor_registry(registry)
            .build(),
        caps,
    ))
}

pub(super) struct Media {
    sender_tx: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    send_task: Option<tokio::task::JoinHandle<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
    active: Arc<AtomicBool>,
    sid: String,
    out: wire::Sink,
}
impl Drop for Media {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
        self.sender_tx = None;
        if let Some(t) = self.send_task.take() {
            t.abort()
        }
        if let Some(t) = self.task.take() {
            t.abort()
        }
    }
}
impl Media {
    pub async fn open(
        pc: &Arc<RTCPeerConnection>,
        sid: &str,
        out: wire::Sink,
        codec: Codec,
        caps: RTCRtpCodecCapability,
        send: bool,
    ) -> Result<Self> {
        let mut m = Self {
            sender_tx: None,
            send_task: None,
            task: None,
            active: Arc::new(AtomicBool::new(true)),
            sid: sid.to_owned(),
            out: out.clone(),
        };
        let id = sid.to_owned();
        if send {
            let track = Arc::new(TrackLocalStaticRTP::new(
                caps,
                "desktop".into(),
                "doujiao".into(),
            ));
            let sender = pc.add_track(track.clone()).await?;
            let (tx, mut rx) = tokio::sync::mpsc::channel::<Vec<u8>>(2);
            let active = m.active.clone();
            let sink = out.clone();
            let send_id = id.clone();
            let mut seq: u16 = rand::random();
            let clock: u32 = rand::random();
            let start = Instant::now();
            m.sender_tx = Some(tx);
            m.send_task = Some(tokio::spawn(async move {
                let mut timeouts = 0u8;
                while let Some(bytes) = rx.recv().await {
                    if !active.load(Ordering::Acquire) {
                        break;
                    }
                    let result = tokio::time::timeout(
                        Duration::from_millis(1500),
                        send_frame(&track, codec, &bytes, &mut seq, clock, start),
                    )
                    .await;
                    match result {
                        Ok(Ok(())) => timeouts = 0,
                        Err(_) if timeouts < 2 => {
                            timeouts += 1;
                            let _ = sink.try_send(Event::Feedback(send_id.clone(), true, 255));
                        }
                        _ => {
                            active.store(false, Ordering::Release);
                            let _ = sink.try_send(Event::Unavailable(
                                send_id.clone(),
                                if result.is_err() {
                                    "视频发送超时"
                                } else {
                                    "视频发送失败"
                                }
                                .into(),
                            ));
                            break;
                        }
                    }
                }
            }));
            m.task = Some(tokio::spawn(async move {
                while let Ok((packets, _)) = sender.read_rtcp().await {
                    for p in packets {
                        let key = p.as_any().is::<PictureLossIndication>()
                            || p.as_any().is::<FullIntraRequest>();
                        let loss = p
                            .as_any()
                            .downcast_ref::<ReceiverReport>()
                            .and_then(|r| r.reports.iter().map(|r| r.fraction_lost).max());
                        if key {
                            if out
                                .send(Event::Feedback(id.clone(), true, 0))
                                .await
                                .is_err()
                            {
                                return;
                            }
                        } else if let Some(loss) = loss {
                            let _ = out.try_send(Event::Feedback(id.clone(), false, loss));
                        }
                    }
                }
            }));
        } else {
            pc.add_transceiver_from_kind(
                RTPCodecType::Video,
                Some(RTCRtpTransceiverInit {
                    direction: RTCRtpTransceiverDirection::Recvonly,
                    send_encodings: vec![],
                }),
            )
            .await?;
            let weak = Arc::downgrade(pc);
            let active = m.active.clone();
            let started = AtomicBool::new(false);
            pc.on_track(Box::new(move |track, _, _| {
                if track.kind() == RTPCodecType::Video && !started.swap(true, Ordering::AcqRel) {
                    tokio::spawn(receive(
                        weak.clone(),
                        track,
                        id.clone(),
                        out.clone(),
                        codec,
                        active.clone(),
                    ));
                }
                Box::pin(async {})
            }));
        }
        Ok(m)
    }
    pub fn sender(&self) -> bool {
        self.sender_tx.is_some()
    }
    pub async fn write(&mut self, bytes: Vec<u8>) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let Some(tx) = &self.sender_tx else {
            return;
        };
        match tx.try_send(bytes) {
            Ok(()) => {}
            Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                // Backpressure from the RTP sender task: lower bitrate and wait for a keyframe
                // without stalling the control/input/ping loop.
                let _ = self
                    .out
                    .try_send(Event::Feedback(self.sid.clone(), true, 255));
            }
            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                self.active.store(false, Ordering::Release);
                let _ = self.out.try_send(Event::Unavailable(
                    self.sid.clone(),
                    "视频发送已停止".into(),
                ));
            }
        }
    }
}

async fn send_frame(
    track: &Arc<TrackLocalStaticRTP>,
    codec: Codec,
    bytes: &[u8],
    seq: &mut u16,
    clock: u32,
    start: Instant,
) -> Result<()> {
    let packets = packetize(codec, bytes)?;
    let count = packets.len();
    let timestamp = clock.wrapping_add((start.elapsed().as_micros() * 90 / 1000) as u32);
    let pace_burst = if count > 16 { (count / 10).max(12) } else { 0 };
    for (i, part) in packets.into_iter().enumerate() {
        let header = Header {
            version: 2,
            sequence_number: *seq,
            timestamp,
            marker: i + 1 == count,
            ..Default::default()
        };
        track
            .write_rtp(&Packet {
                header,
                payload: part.into(),
            })
            .await?;
        *seq = seq.wrapping_add(1);
        if pace_burst > 0 && (i + 1) % pace_burst == 0 && i + 1 < count {
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }
    Ok(())
}

async fn send_pli(pc: &Weak<RTCPeerConnection>, ssrc: u32) -> bool {
    let Some(pc) = pc.upgrade() else {
        return false;
    };
    let _ = pc
        .write_rtcp(&[Box::new(PictureLossIndication {
            sender_ssrc: 0,
            media_ssrc: ssrc,
        })])
        .await;
    true
}

async fn receive(
    pc: Weak<RTCPeerConnection>,
    track: Arc<TrackRemote>,
    sid: String,
    out: wire::Sink,
    codec: Codec,
    active: Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::sync_channel(2);
    let id = sid.clone();
    let live = active.clone();
    let sink = out.clone();
    if std::thread::Builder::new()
        .name("desktop-decode".into())
        .spawn(move || {
            if let Err(e) = decode_worker(codec, rx, &id, &sink, &live) {
                #[cfg(test)]
                eprintln!("decode: {e:#}");
                let _ = sink.try_send(Event::Unavailable(id, e.to_string()));
            }
        })
        .is_err()
    {
        let _ = out.try_send(Event::Unavailable(sid, "无法启动解码线程".into()));
        return;
    }
    let mut assembler = Assembler::new(codec);
    let mut wait = true;
    let mut last_pli = Instant::now() - Duration::from_secs(1);
    let mut last_recovery = Instant::now();
    while active.load(Ordering::Acquire) {
        let packet = match tokio::time::timeout(Duration::from_millis(30), track.read_rtp()).await {
            Err(_) => {
                let expired = assembler.expire(Duration::from_millis(120));
                if expired {
                    wait = true;
                }
                if wait && last_recovery.elapsed() > Duration::from_millis(500)
                    || expired && last_pli.elapsed() > Duration::from_millis(200)
                {
                    if last_pli.elapsed() > Duration::from_millis(200) {
                        last_pli = Instant::now();
                        if !send_pli(&pc, track.ssrc()).await {
                            break;
                        }
                    }
                }
                continue;
            }
            Ok(Err(_)) => break,
            Ok(Ok((p, _))) => p,
        };
        let h = packet.header;
        let mut need_pli = false;
        let first = assembler.push(h.sequence_number, h.timestamp, h.marker, &packet.payload);
        let mut next = first;
        loop {
            match next {
                Ok(None) => break,
                Ok(Some(frame)) => {
                    if !wait || recovery_frame(codec, &frame) {
                        if tx.try_send(frame).is_ok() {
                            wait = false;
                            last_recovery = Instant::now();
                        } else {
                            wait = true;
                            need_pli = true;
                            break;
                        }
                    } else {
                        need_pli = true;
                    }
                }
                Err(_) => {
                    wait = true;
                    need_pli = true;
                    break;
                }
            }
            next = assembler.drain_ready();
        }
        if assembler.expire(Duration::from_millis(120)) {
            wait = true;
            need_pli = true;
        }
        if (need_pli || wait && last_recovery.elapsed() > Duration::from_millis(500))
            && last_pli.elapsed() > Duration::from_millis(200)
        {
            last_pli = Instant::now();
            if !send_pli(&pc, track.ssrc()).await {
                break;
            }
        }
    }
}

fn decode_worker(
    codec: Codec,
    rx: mpsc::Receiver<Vec<u8>>,
    id: &str,
    out: &wire::Sink,
    active: &AtomicBool,
) -> Result<()> {
    let mut state = None;
    let mut size = (0, 0);
    while let Ok(frame) = rx.recv() {
        if !active.load(Ordering::Acquire) {
            break;
        }
        let key = keyframe(codec, &frame);
        if let Some(dims) = inspect(codec, &frame).context("画面格式校验失败")? {
            if dims != size {
                ensure!(key, "画面格式校验失败");
                let decoder = Decoder::new(codec, dims).context("解码器初始化失败")?;
                let token = format!("{:032x}", rand::random::<u128>());
                let pixels =
                    surface::Surface::create(&token, dims.0, dims.1).context("画面缓存分配失败")?;
                state = Some((decoder, pixels, token));
                size = dims;
            }
        }
        let (decoder, pixels, token) = state.as_mut().context("缺少视频参数集")?;
        if let Some(bgra) = decoder.decode(&frame, key).context("解码输出异常")? {
            if active.load(Ordering::Acquire) && pixels.publish(|dest| bgra.copy_to(dest)) {
                let _ = out.try_send(Event::Picture(
                    id.to_owned(),
                    token.clone(),
                    size.0,
                    size.1,
                    frame.len(),
                ));
            }
        }
    }
    Ok(())
}
