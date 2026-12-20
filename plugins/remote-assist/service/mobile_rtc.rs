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
}
#[derive(Clone)]
struct Sink {
    tx: wire::Sink,
    sid: String,
    generation: u32,
}
impl Sink {
    fn event(&self, n: Notice) -> Event {
        Event::Mobile(self.sid.clone(), self.generation, n)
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
    pc: Arc<RTCPeerConnection>,
    track: Arc<TrackLocalStaticSample>,
    control: Arc<OnceCell<Arc<RTCDataChannel>>>,
    rtcp: tokio::task::JoinHandle<()>,
    last: Instant,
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
        let sink = Sink {
            tx,
            sid: offer.sid.clone(),
            generation: offer.generation,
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
        pc.on_peer_connection_state_change(Box::new(move |state| {
            let tx = closed.clone();
            Box::pin(async move {
                if matches!(
                    state,
                    PcState::Failed | PcState::Disconnected | PcState::Closed
                ) {
                    tx.post(Notice::Failed("视频连接已中断，请重新申请协助".into()))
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
        let rtcp = tokio::spawn(async move {
            use webrtc::rtcp::payload_feedbacks::{
                full_intra_request::FullIntraRequest,
                picture_loss_indication::PictureLossIndication,
            };
            while let Ok((packets, _)) = sender.read_rtcp().await {
                if packets.iter().any(|p| {
                    p.as_any().is::<PictureLossIndication>() || p.as_any().is::<FullIntraRequest>()
                }) {
                    sink.post(Notice::Keyframe);
                }
            }
        });
        Ok((
            Self {
                sid: offer.sid.clone(),
                generation: offer.generation,
                pc,
                track,
                control,
                rtcp,
                last: Instant::now(),
            },
            sdp,
        ))
    }
    pub async fn candidate(&self, c: RTCIceCandidateInit) {
        let _ = self.pc.add_ice_candidate(c).await;
    }
    pub async fn send(&mut self, lane: u8, data: Vec<u8>) -> Result<()> {
        if lane == wire::VIDEO {
            ensure!(data.len() <= 4 * 1024 * 1024, "单帧过大");
            let duration = self
                .last
                .elapsed()
                .clamp(Duration::from_millis(16), Duration::from_secs(2));
            self.last = Instant::now();
            self.track
                .write_sample(&Sample {
                    data: data.into(),
                    duration,
                    ..Default::default()
                })
                .await?;
        } else if lane == wire::CONTROL && data.len() <= 4096 {
            if let Some(ch) = self.control.get() {
                ch.send_text(String::from_utf8(data)?).await?;
            }
        }
        Ok(())
    }
    pub async fn close(self) {
        self.rtcp.abort();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.pc.close()).await;
    }
}
