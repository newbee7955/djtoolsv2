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
    track: Option<Arc<TrackLocalStaticRTP>>,
    task: Option<tokio::task::JoinHandle<()>>,
    active: Arc<AtomicBool>,
    sid: String,
    out: wire::Sink,
    codec: Codec,
    seq: u16,
    clock: u32,
    start: Instant,
}
impl Drop for Media {
    fn drop(&mut self) {
        self.active.store(false, Ordering::Release);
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
            track: None,
            task: None,
            active: Arc::new(AtomicBool::new(true)),
            sid: sid.to_owned(),
            out: out.clone(),
            codec,
            seq: rand::random(),
            clock: rand::random(),
            start: Instant::now(),
        };
        let id = sid.to_owned();
        if send {
            let track = Arc::new(TrackLocalStaticRTP::new(
                caps,
                "desktop".into(),
                "doujiao".into(),
            ));
            let sender = pc.add_track(track.clone()).await?;
            m.track = Some(track);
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
        self.track.is_some()
    }
    pub async fn write(&mut self, bytes: Vec<u8>) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        if !matches!(
            tokio::time::timeout(Duration::from_millis(120), self.send_frame(bytes)).await,
            Ok(Ok(()))
        ) {
            self.active.store(false, Ordering::Release);
            let _ = self.out.try_send(Event::Unavailable(self.sid.clone()));
        }
    }
    async fn send_frame(&mut self, bytes: Vec<u8>) -> Result<()> {
        let track = self.track.as_ref().context("video sender")?;
        let packets = packetize(self.codec, &bytes)?;
        let count = packets.len();
        let timestamp = self
            .clock
            .wrapping_add((self.start.elapsed().as_micros() * 90 / 1000) as u32);
        for (i, part) in packets.into_iter().enumerate() {
            let header = Header {
                version: 2,
                sequence_number: self.seq,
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
            self.seq = self.seq.wrapping_add(1);
        }
        Ok(())
    }
}

async fn receive(
    pc: Weak<RTCPeerConnection>,
    track: Arc<TrackRemote>,
    sid: String,
    out: wire::Sink,
    codec: Codec,
    active: Arc<AtomicBool>,
) {
    let (tx, rx) = mpsc::sync_channel(3);
    let id = sid.clone();
    let live = active.clone();
    let sink = out.clone();
    if std::thread::Builder::new()
        .name("desktop-decode".into())
        .spawn(move || {
            if let Err(e) = decode_worker(codec, rx, &id, &sink, &live) {
                #[cfg(test)]
                eprintln!("decode: {e:#}");
                let _ = e;
                let _ = sink.try_send(Event::Unavailable(id));
            }
        })
        .is_err()
    {
        let _ = out.try_send(Event::Unavailable(sid));
        return;
    }
    let mut assembler = Assembler::new(codec);
    let mut wait = true;
    let mut last = Instant::now() - Duration::from_secs(1);
    while active.load(Ordering::Acquire) {
        let packet = match tokio::time::timeout(Duration::from_millis(500), track.read_rtp()).await
        {
            Err(_) => continue,
            Ok(Err(_)) => break,
            Ok(Ok((p, _))) => p,
        };
        let h = packet.header;
        match assembler.push(h.sequence_number, h.timestamp, h.marker, &packet.payload) {
            Ok(None) => continue,
            Ok(Some(frame)) if !wait || recovery_frame(codec, &frame) => {
                if tx.try_send(frame).is_ok() {
                    wait = false;
                    continue;
                }
            }
            _ => {}
        }
        wait = true;
        if last.elapsed() > Duration::from_millis(200) {
            last = Instant::now();
            let Some(pc) = pc.upgrade() else { break };
            let _ = pc
                .write_rtcp(&[Box::new(PictureLossIndication {
                    sender_ssrc: 0,
                    media_ssrc: track.ssrc(),
                })])
                .await;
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
        if let Some(dims) = inspect(codec, &frame)? {
            if dims != size {
                ensure!(key, "size change without IDR");
                let decoder = Decoder::new(codec, dims)?;
                let token = format!("{:032x}", rand::random::<u128>());
                let pixels =
                    surface::Surface::create(&token, dims.0, dims.1).context("display buffer")?;
                state = Some((decoder, pixels, token));
                size = dims;
            }
        }
        let (decoder, pixels, token) = state.as_mut().context("missing first SPS")?;
        if let Some(bgra) = decoder.decode(&frame, key)? {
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
