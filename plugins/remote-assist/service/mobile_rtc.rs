//! The Android controller is always the offerer. It subscribes to one standard
//! video track and opens its own in-band SCTP channels. Never open a native
//! file/clipboard channel or pass a phone packet to the desktop RPC decoder.
use super::*;
use mobile::Notice;
use phone_video::Codec;
use tokio::sync::OnceCell;
use webrtc::{
    api::{
        interceptor_registry::register_default_interceptors,
        media_engine::{MediaEngine, MIME_TYPE_H264, MIME_TYPE_VP8},
        APIBuilder,
    },
    data_channel::RTCDataChannel,
    ice_transport::ice_candidate::RTCIceCandidateInit,
    interceptor::registry::Registry,
    media::Sample,
    peer_connection::{
        peer_connection_state::RTCPeerConnectionState as PcState,
        sdp::session_description::RTCSessionDescription, RTCPeerConnection,
    },
    rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType},
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
};

pub(super) struct Offer {
    pub peer: String,
    pub sid: String,
    pub generation: u32,
    pub relay: bool,
    pub control: bool,
    pub codec: Codec,
    pub display: String,
    pub sdp: String,
    pub restart: bool,
}
#[derive(Clone)]
struct Sink {
    tx: wire::Sink,
    sid: String,
    generation: Arc<std::sync::atomic::AtomicU32>,
}
impl Sink {
    fn event(&self, n: Notice) -> Event {
        Event::Mobile(
            self.sid.clone(),
            self.generation.load(std::sync::atomic::Ordering::Acquire),
            n,
        )
    }
    fn post(&self, n: Notice) {
        let _ = self.tx.try_send(self.event(n));
    }
    async fn send(&self, n: Notice) {
        let _ = self.tx.send(self.event(n)).await;
    }
}
pub(super) struct Peer {
    pub sid: String,
    pub generation: u32,
    generation_ref: Arc<std::sync::atomic::AtomicU32>,
    sink: Sink,
    pc: Arc<RTCPeerConnection>,
    video_tx: Option<tokio::sync::mpsc::Sender<Vec<u8>>>,
    send_task: tokio::task::JoinHandle<()>,
    disconnect_timer: Arc<std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>>,
    control: Arc<OnceCell<Arc<RTCDataChannel>>>,
    rtcp: tokio::task::JoinHandle<()>,
}
fn media(codec: &Codec) -> Result<(MediaEngine, RTCRtpCodecCapability)> {
    let (mime, fmtp, pt) = match codec {
        Codec::H264(profile) => (
            MIME_TYPE_H264,
            format!("level-asymmetry-allowed=1;packetization-mode=1;profile-level-id={profile}"),
            125,
        ),
        Codec::Vp8 => (MIME_TYPE_VP8, String::new(), 96),
    };
    let caps = RTCRtpCodecCapability {
        mime_type: mime.into(),
        clock_rate: 90000,
        sdp_fmtp_line: fmtp,
        ..Default::default()
    };
    let mut engine = MediaEngine::default();
    engine.register_codec(
        RTCRtpCodecParameters {
            capability: caps.clone(),
            payload_type: pt,
            ..Default::default()
        },
        RTPCodecType::Video,
    )?;
    Ok((engine, caps))
}
impl Peer {
    pub async fn open(offer: &Offer, turn: &Value, tx: wire::Sink) -> Result<(Self, String)> {
        let generation_ref = Arc::new(std::sync::atomic::AtomicU32::new(offer.generation));
        let sink = Sink {
            tx,
            sid: offer.sid.clone(),
            generation: generation_ref.clone(),
        };
        let (mut engine, caps) = media(&offer.codec)?;
        let registry = register_default_interceptors(Registry::new(), &mut engine)?;
        let pc = Arc::new(
            APIBuilder::new()
                .with_media_engine(engine)
                .with_interceptor_registry(registry)
                .build()
                .new_peer_connection(rtc::configuration(turn, offer.relay)?)
                .await?,
        );
        let track = Arc::new(TrackLocalStaticSample::new(
            caps,
            "screen".into(),
            "doujiao".into(),
        ));
        let sender = pc.add_track(track.clone()).await?;
        let control = Arc::new(OnceCell::new());
        let chan = control.clone();
        let screen = offer.display.clone();
        let can_control = offer.control;
        let tx = sink.clone();
        let weak = Arc::downgrade(&pc);
        let pointer_active = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let codec = offer.codec.name();
        pc.on_data_channel(Box::new(move |channel:Arc<RTCDataChannel>|{
            let (tx,screen,chan,weak,active)=(tx.clone(),screen.clone(),chan.clone(),weak.clone(),pointer_active.clone());
            Box::pin(async move{
                let pointer=match channel.label() {
                    "doujiao-input" if channel.ordered() && chan.set(channel.clone()).is_ok()=>false,
                    "doujiao-pointer" if !channel.ordered() && !active.swap(true,std::sync::atomic::Ordering::AcqRel)=>true,
                    _=> {let _=channel.close().await;return}
                };
                let inbox=tx.clone();
                channel.on_message(Box::new(move|msg|{
                    let tx=inbox.clone();
                    Box::pin(async move{
                        if msg.is_string && msg.data.len()<=4096 && (!pointer || can_control) {
                            let packet=Notice::Message(pointer,msg.data.to_vec());
                            if pointer {tx.post(packet)}else{tx.send(packet).await}
                        }
                    })
                }));
                if pointer { return; }
                let ended=tx.clone();
                channel.on_close(Box::new(move ||{
                    let tx=ended.clone();
                    Box::pin(async move {tx.post(Notice::Failed("伙伴已关闭控制通道".into()));})
                }));
                let handle=Arc::downgrade(&channel);
                channel.on_open(Box::new(move ||{
                    Box::pin(async move{
                        let (Some(ch),Some(pc))=(handle.upgrade(),weak.upgrade()) else{return};
                        let display=json!({"kind":"control","action":"display","displayId":screen,"imeText":can_control});
                        let pair=pc.sctp().transport().ice_transport().get_selected_candidate_pair().await;
                        let route=match pair {
                            Some(p) if p.to_string().contains("relay")=>"TURN 中继",
                            Some(_)=>"ICE 直连",None=>"视频连接",
                        };
                        if ch.send_text(display.to_string()).await.is_ok(){
                            tx.send(Notice::Open(format!("{route} · {codec}"))).await;
                        }else{
                            tx.post(Notice::Failed("发送共享屏幕信息失败".into()))
                        }
                    })
                }));
            })
        }));
        let ice = sink.clone();
        pc.on_ice_candidate(Box::new(move |candidate| {
            let tx = ice.clone();
            Box::pin(async move {
                let value = match candidate {
                    Some(c) => match c.to_json() {
                        Ok(json) => json!(json),
                        Err(_) => return,
                    },
                    None => Value::Null,
                };
                tx.send(Notice::Candidate(value)).await;
            })
        }));
        let closed = sink.clone();
        let weak_pc = Arc::downgrade(&pc);
        let disconnect_timer: Arc<std::sync::Mutex<Option<tokio::task::JoinHandle<()>>>> =
            Arc::new(std::sync::Mutex::new(None));
        let timer_ref = disconnect_timer.clone();
        let state_codec = offer.codec.name();
        pc.on_peer_connection_state_change(Box::new(move |state| {
            let tx = closed.clone();
            let weak_pc = weak_pc.clone();
            let timer_ref = timer_ref.clone();
            Box::pin(async move {
                match state {
                    PcState::Connected => {
                        if let Ok(mut slot) = timer_ref.lock() {
                            if let Some(handle) = slot.take() {
                                handle.abort();
                            }
                        }
                        if let Some(pc) = weak_pc.upgrade() {
                            let pair = pc
                                .sctp()
                                .transport()
                                .ice_transport()
                                .get_selected_candidate_pair()
                                .await;
                            let route = match pair {
                                Some(p) if p.to_string().contains("relay") => "TURN 中继",
                                Some(_) => "ICE 直连",
                                None => "视频连接",
                            };
                            tx.post(Notice::Route(format!("{route} · {state_codec}")));
                        }
                    }
                    PcState::Disconnected => {
                        if let Ok(mut slot) = timer_ref.lock() {
                            if slot.is_none() {
                                let fail_tx = tx.clone();
                                *slot = Some(tokio::spawn(async move {
                                    tokio::time::sleep(Duration::from_secs(5)).await;
                                    fail_tx.post(Notice::Failed(
                                        "视频连接已中断，请重新申请协助".into(),
                                    ));
                                }));
                            }
                        }
                    }
                    PcState::Failed | PcState::Closed => {
                        if let Ok(mut slot) = timer_ref.lock() {
                            if let Some(handle) = slot.take() {
                                handle.abort();
                            }
                        }
                        tx.post(Notice::Failed("视频连接已中断，请重新申请协助".into()));
                    }
                    _ => {}
                }
            })
        }));
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            pc.set_remote_description(RTCSessionDescription::offer(offer.sdp.clone())?)
                .await?;
            let answer = pc.create_answer(None).await?;
            ensure!(
                answer.sdp.len() <= 65536
                    && answer.sdp.contains("a=sendonly")
                    && answer.sdp.contains("m=application "),
                "对方未提供可接收的视频和协助通道"
            );
            pc.set_local_description(answer.clone()).await?;
            Ok::<_, anyhow::Error>(answer.sdp)
        })
        .await
        .context("视频握手超时")
        .and_then(|result| result);
        let sdp = match result {
            Ok(sdp) => sdp,
            Err(e) => {
                let _ = pc.close().await;
                return Err(e);
            }
        };
        let (video_tx, mut video_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(2);
        let send_sink = sink.clone();
        let send_track = track.clone();
        let send_task = tokio::spawn(async move {
            let mut last = Instant::now();
            let mut timeouts = 0u8;
            while let Some(data) = video_rx.recv().await {
                let duration = last
                    .elapsed()
                    .clamp(Duration::from_millis(8), Duration::from_secs(2));
                last = Instant::now();
                let res = tokio::time::timeout(
                    Duration::from_millis(1500),
                    send_track.write_sample(&Sample {
                        data: data.into(),
                        duration,
                        ..Default::default()
                    }),
                )
                .await;
                match res {
                    Ok(Ok(())) => timeouts = 0,
                    Err(_) if timeouts < 2 => {
                        timeouts += 1;
                        send_sink.post(Notice::Feedback(true, 255));
                    }
                    _ => {
                        send_sink.post(Notice::Failed("视频发送失败".into()));
                        break;
                    }
                }
            }
        });
        let rtcp_sink = sink.clone();
        let rtcp = tokio::spawn(async move {
            use webrtc::rtcp::{
                payload_feedbacks::{
                    full_intra_request::FullIntraRequest,
                    picture_loss_indication::PictureLossIndication,
                },
                receiver_report::ReceiverReport,
            };
            while let Ok((packets, _)) = sender.read_rtcp().await {
                for p in packets {
                    let key = p.as_any().is::<PictureLossIndication>()
                        || p.as_any().is::<FullIntraRequest>();
                    let loss = p
                        .as_any()
                        .downcast_ref::<ReceiverReport>()
                        .and_then(|r| r.reports.iter().map(|r| r.fraction_lost).max());
                    if key {
                        rtcp_sink.post(Notice::Feedback(true, 0));
                    } else if let Some(loss) = loss {
                        rtcp_sink.post(Notice::Feedback(false, loss));
                    }
                }
            }
        });
        Ok((
            Self {
                sid: offer.sid.clone(),
                generation: offer.generation,
                generation_ref,
                sink,
                pc,
                video_tx: Some(video_tx),
                send_task,
                disconnect_timer,
                control,
                rtcp,
            },
            sdp,
        ))
    }
    pub async fn restart(&mut self, offer: &Offer) -> Result<String> {
        self.generation = offer.generation;
        self.generation_ref
            .store(offer.generation, std::sync::atomic::Ordering::Release);
        let result = tokio::time::timeout(Duration::from_secs(8), async {
            self.pc
                .set_remote_description(RTCSessionDescription::offer(offer.sdp.clone())?)
                .await?;
            let answer = self.pc.create_answer(None).await?;
            ensure!(
                answer.sdp.len() <= 65536
                    && answer.sdp.contains("a=sendonly")
                    && answer.sdp.contains("m=application "),
                "对方未提供可接收的视频和协助通道"
            );
            self.pc.set_local_description(answer.clone()).await?;
            Ok::<_, anyhow::Error>(answer.sdp)
        })
        .await
        .context("视频重连超时")?;
        result
    }
    pub async fn candidate(&self, c: RTCIceCandidateInit) {
        let _ = self.pc.add_ice_candidate(c).await;
    }
    pub async fn send(&mut self, lane: u8, data: Vec<u8>) -> Result<()> {
        if lane == wire::VIDEO {
            ensure!(data.len() <= 4 * 1024 * 1024, "单帧过大");
            if let Some(tx) = &self.video_tx {
                match tx.try_send(data) {
                    Ok(()) => {}
                    Err(tokio::sync::mpsc::error::TrySendError::Full(_)) => {
                        // Drop old queued frame and ask encoder for a lower rate / fresh keyframe.
                        self.sink.post(Notice::Feedback(true, 255));
                    }
                    Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => {
                        bail!("视频发送已停止");
                    }
                }
            }
        } else if lane == wire::CONTROL && data.len() <= 4096 {
            if let Some(ch) = self.control.get() {
                ch.send_text(String::from_utf8(data)?).await?;
            }
        }
        Ok(())
    }
    pub async fn close(mut self) {
        self.video_tx = None;
        self.send_task.abort();
        self.rtcp.abort();
        if let Ok(mut slot) = self.disconnect_timer.lock() {
            if let Some(handle) = slot.take() {
                handle.abort();
            }
        }
        let _ = tokio::time::timeout(Duration::from_secs(2), self.pc.close()).await;
    }
}
