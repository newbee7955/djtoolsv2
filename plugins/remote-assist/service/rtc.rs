//! Four negotiated SCTP streams separate input, feedback, files and clipboard.
//! A slow viewer must not leave an unbounded queue of old frames.
use super::*;
use webrtc::{
    api::APIBuilder,
    data_channel::{data_channel_init::RTCDataChannelInit, RTCDataChannel},
    ice_transport::ice_server::RTCIceServer,
    peer_connection::{
        configuration::RTCConfiguration, peer_connection_state::RTCPeerConnectionState as State,
        policy::ice_transport_policy::RTCIceTransportPolicy as Policy,
        sdp::session_description::RTCSessionDescription, RTCPeerConnection,
    },
};
use wire::{Event, Sink, CONTROL, VIDEO};
pub(super) struct Peer {
    pub sid: String,
    pc: Arc<RTCPeerConnection>,
    lanes: Vec<Arc<RTCDataChannel>>,
    seq: u32,
    latest: Latest,
    media: Option<video_rtc::Media>,
}
const STEP: usize = 12 * 1024;
pub(super) const LIMIT: usize = 1536 * 1024;

// Keep the last change when the desktop becomes still during a short stall.
// The slot lives on the peer so neither a close nor a new session can reuse it.
#[derive(Default)]
struct Latest(Option<(Instant, Vec<u8>)>);
impl Latest {
    fn replace(&mut self, data: Vec<u8>) {
        if !data.is_empty() && data.len() <= LIMIT {
            self.0 = Some((Instant::now(), data));
        }
    }
    fn ready(&mut self, buffered: usize) -> Option<Vec<u8>> {
        if self.0.as_ref()?.0.elapsed() > Duration::from_millis(500) {
            self.0 = None;
        }
        if buffered > 96 * 1024 {
            return None;
        }
        self.0.take().map(|(_, data)| data)
    }
}
#[derive(Default)]
struct Parts {
    seq: u32,
    count: u16,
    next: u16,
    data: Vec<u8>,
}
impl Parts {
    fn accept(&mut self, chunk: &[u8]) -> Option<Vec<u8>> {
        if !(9..=STEP + 8).contains(&chunk.len()) {
            return None;
        }
        let seq = u32::from_be_bytes(chunk[..4].try_into().ok()?);
        let idx = u16::from_be_bytes(chunk[4..6].try_into().ok()?);
        let count = u16::from_be_bytes(chunk[6..8].try_into().ok()?);
        if count == 0 || count as usize > LIMIT / STEP || idx >= count {
            return None;
        }
        if idx == 0 {
            self.seq = seq;
            self.count = count;
            self.data.clear();
            self.next = 0;
        }
        if seq != self.seq || self.count != count || self.next != idx {
            return None;
        }
        self.data.extend_from_slice(&chunk[8..]);
        self.next += 1;
        (self.next == count).then(|| std::mem::take(&mut self.data))
    }
}
pub(super) fn configuration(turn: &Value, relay: bool) -> Result<RTCConfiguration> {
    let mut servers = Vec::new();
    if let Some(urls) = turn["urls"].as_array() {
        let urls: Vec<_> = urls
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| s.len() < 512 && (s.starts_with("turn:") || s.starts_with("turns:")))
            .take(12)
            .map(String::from)
            .collect();
        if !urls.is_empty() {
            servers.push(RTCIceServer {
                urls,
                username: account::field(turn, "username")?,
                credential: account::field(turn, "credential")?,
                ..Default::default()
            });
        }
    }
    ensure!(!relay || !servers.is_empty(), "当前服务没有分配中继");
    Ok(RTCConfiguration {
        ice_servers: servers,
        ice_transport_policy: if relay { Policy::Relay } else { Policy::All },
        ..Default::default()
    })
}
impl Peer {
    pub async fn open(
        sid: &str,
        turn: &Value,
        relay: bool,
        offer: Option<String>,
        out: Sink,
        video: Option<Codec>,
    ) -> Result<(Self, String)> {
        configure_tls();
        let (api, caps) = if let Some(codec) = video {
            let (a, c) = video_rtc::api(codec)?;
            (a, Some((codec, c)))
        } else {
            (APIBuilder::new().build(), None)
        };
        let pc = Arc::new(api.new_peer_connection(configuration(turn, relay)?).await?);
        let media = if let Some((codec, caps)) = caps {
            Some(video_rtc::Media::open(&pc, sid, out.clone(), codec, caps, offer.is_some()).await?)
        } else {
            None
        };
        let mut lanes = vec![];
        for (i, label) in ["commands", "screen", "files", "clipboard"]
            .iter()
            .enumerate()
        {
            let lane = i as u8;
            let channel = pc
                .create_data_channel(
                    label,
                    Some(RTCDataChannelInit {
                        ordered: Some(true),
                        negotiated: Some(lane as u16),
                        max_retransmits: (lane == VIDEO).then_some(0),
                        ..Default::default()
                    }),
                )
                .await?;
            let id = sid.to_owned();
            let sender = out.clone();
            let parts = Arc::new(std::sync::Mutex::new(Parts::default()));
            channel.on_message(Box::new(move |msg| {
                let tx = sender.clone();
                let sid = id.clone();
                let parts = parts.clone();
                Box::pin(async move {
                    if msg.data.len() > 16 * 1024 {
                        return;
                    }
                    if lane == VIDEO {
                        let data = parts.lock().ok().and_then(|mut p| p.accept(&msg.data));
                        if let Some(data) = data {
                            let _ = tx.try_send(Event::Data(sid, lane, data));
                        }
                    } else {
                        let _ = tx.send(Event::Data(sid, lane, msg.data.to_vec())).await;
                    }
                })
            }));
            if lane == CONTROL {
                let weak = Arc::downgrade(&pc);
                let tx = out.clone();
                let id = sid.to_string();
                channel.on_open(Box::new(move || {
                    Box::pin(async move {
                        let Some(pc) = weak.upgrade() else { return };
                        let pair = pc
                            .sctp()
                            .transport()
                            .ice_transport()
                            .get_selected_candidate_pair()
                            .await;
                        let route = match pair {
                            Some(p) if p.to_string().contains("relay") => "TURN 中继",
                            Some(_) => "ICE 直连",
                            None => "正在检测路径",
                        };
                        let _ = tx.send(Event::Ready(id, route.into())).await;
                    })
                }));
            }
            lanes.push(channel);
        }
        let id = sid.to_owned();
        pc.on_peer_connection_state_change(Box::new(move |state| {
            let id = id.clone();
            let tx = out.clone();
            Box::pin(async move {
                if matches!(state, State::Disconnected | State::Failed | State::Closed) {
                    let _ = tx.try_send(Event::Lost(id));
                }
            })
        }));
        let local = if let Some(sdp) = offer {
            pc.set_remote_description(RTCSessionDescription::offer(sdp)?)
                .await?;
            pc.create_answer(None).await?
        } else {
            pc.create_offer(None).await?
        };
        let mut gather = pc.gathering_complete_promise().await;
        pc.set_local_description(local).await?;
        let _ = tokio::time::timeout(Duration::from_secs(6), gather.recv()).await;
        let sdp = pc
            .local_description()
            .await
            .context("无法取得本机连接参数")?
            .sdp;
        ensure!(sdp.len() <= 65536, "连接参数过长");
        Ok((
            Self {
                pc,
                sid: sid.into(),
                lanes,
                seq: 0,
                latest: Latest::default(),
                media,
            },
            sdp,
        ))
    }
    pub async fn answer(&self, sdp: String) -> Result<()> {
        self.pc
            .set_remote_description(RTCSessionDescription::answer(sdp)?)
            .await?;
        Ok(())
    }
    pub fn disable_video(&mut self) {
        self.media = None;
    }
    pub async fn send(&mut self, lane: u8, data: Vec<u8>) -> Result<()> {
        if lane == VIDEO && !data.starts_with(&[0xff, 0xd8]) {
            if let Some(m) = self.media.as_mut().filter(|m| m.sender()) {
                m.write(data).await;
                return Ok(());
            }
            if data.starts_with(&[0, 0, 1]) || data.starts_with(&[0, 0, 0, 1]) {
                return Ok(());
            }
        }
        let target = self.lanes.get(lane as usize).context("无效数据流")?;
        if lane != VIDEO {
            ensure!(data.len() <= 16 * 1024, "消息过长");
            let start = Instant::now();
            while target.buffered_amount().await > 256 * 1024 {
                ensure!(start.elapsed() < Duration::from_secs(3), "发送超时");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            target.send(&data.into()).await?;
        } else {
            self.latest.replace(data);
            self.flush_video().await?;
        }
        Ok(())
    }
    pub fn pending_video(&self) -> bool {
        self.latest.0.is_some()
    }
    pub async fn flush_video(&mut self) -> Result<()> {
        let target = &self.lanes[VIDEO as usize];
        if let Some(data) = self.latest.ready(target.buffered_amount().await) {
            self.seq = self.seq.wrapping_add(1);
            let count = data.len().div_ceil(STEP) as u16;
            for (i, part) in data.chunks(STEP).enumerate() {
                let mut payload = Vec::with_capacity(part.len() + 8);
                payload.extend(self.seq.to_be_bytes());
                payload.extend((i as u16).to_be_bytes());
                payload.extend(count.to_be_bytes());
                payload.extend(part);
                target.send(&payload.into()).await?;
            }
        }
        Ok(())
    }
    pub async fn close(mut self) {
        self.disable_video();
        let _ = tokio::time::timeout(Duration::from_secs(2), self.pc.close()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn congestion_keeps_only_the_last_desktop_update() {
        let mut video = Latest::default();
        video.replace(vec![1]);
        video.replace(vec![2]);
        assert!(video.ready(128 * 1024).is_none());
        assert_eq!(video.ready(0), Some(vec![2]));
        assert!(video.ready(0).is_none());
        video.replace(vec![3]);
        video.0.as_mut().unwrap().0 -= Duration::from_secs(2);
        assert!(video.ready(0).is_none());
        assert!(video.0.is_none());
    }
    #[test]
    fn local_channel_roundtrip() -> Result<()> {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(async {
                tokio::time::timeout(Duration::from_secs(20), async {
                    let (t, mut r) = tokio::sync::mpsc::channel(24);
                    let start = Instant::now();
                    let (mut a, sdp) = Peer::open(
                        "a",
                        &Value::Null,
                        false,
                        None,
                        wire::Sink::local(t.clone()),
                        None,
                    )
                    .await?;
                    let (mut b, sdp) = Peer::open(
                        "b",
                        &Value::Null,
                        false,
                        Some(sdp),
                        wire::Sink::local(t),
                        None,
                    )
                    .await?;
                    a.answer(sdp).await?;
                    let mut opened = 0;
                    while opened != 2 {
                        if let Some(Event::Ready(_, route)) = r.recv().await {
                            assert_eq!(route, "ICE 直连");
                            opened += 1
                        }
                    }
                    let connect = start.elapsed();
                    let now = Instant::now();
                    b.send(CONTROL, b"test".to_vec()).await?;
                    a.send(VIDEO, vec![79; 42000]).await?;
                    a.send(wire::FILE, vec![3; 8192]).await?;
                    b.send(wire::CLIP, vec![9; 512]).await?;
                    let mut got = 0;
                    while got != 15 {
                        if let Some(Event::Data(id, lane, data)) = r.recv().await {
                            match lane {
                                CONTROL => {
                                    assert_eq!(id, "a");
                                    assert_eq!(data, b"test")
                                }
                                VIDEO => assert_eq!(data, vec![79; 42000]),
                                wire::FILE => assert_eq!(data, vec![3; 8192]),
                                wire::CLIP => assert_eq!(data, vec![9; 512]),
                                _ => panic!("unexpected lane"),
                            }
                            got |= 1 << lane;
                        }
                    }
                    println!(
                        "synthetic peer handshake {connect:?}, four streams {:?}",
                        now.elapsed()
                    );
                    a.close().await;
                    b.close().await;
                    Ok::<(), anyhow::Error>(())
                })
                .await?
            })
    }
}
