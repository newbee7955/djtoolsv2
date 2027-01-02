//! Outbound signaling. Only server challenges, authenticated registered
//! identities and signed, fresh peer messages enter the session machine.
use super::*;
use account::{clean, code, field, pretty, verify, Config};
use futures_util::{SinkExt, StreamExt};
use std::collections::VecDeque;
use tokio::sync::mpsc as channel;
use tokio_tungstenite::{
    connect_async_with_config,
    tungstenite::{protocol::WebSocketConfig, Message},
};

pub(super) const CONTROL: u8 = 0;
pub(super) const VIDEO: u8 = 1;
pub(super) const FILE: u8 = 2;
pub(super) const CLIP: u8 = 3;

#[derive(Clone)]
pub(super) struct Sink {
    tx: channel::Sender<Event>,
    wake: Wake,
}
impl Sink {
    pub(super) fn new(tx: channel::Sender<Event>, wake: Wake) -> Self {
        Self { tx, wake }
    }
    #[cfg(test)]
    pub(super) fn local(tx: channel::Sender<Event>) -> Self {
        Self::new(tx, Arc::new(|| {}))
    }
    pub(super) async fn send(
        &self,
        event: Event,
    ) -> std::result::Result<(), channel::error::SendError<Event>> {
        let result = self.tx.send(event).await;
        if result.is_ok() {
            (self.wake)();
        }
        result
    }
    pub(super) fn try_send(
        &self,
        event: Event,
    ) -> std::result::Result<(), channel::error::TrySendError<Event>> {
        let result = self.tx.try_send(event);
        if result.is_ok() {
            (self.wake)();
        }
        result
    }
}
#[derive(Debug)]
pub(super) enum Event {
    Registered(bool),
    Closed(String),
    Error(String),
    Revoked(String, String),
    Signal {
        kind: String,
        peer: String,
        key: String,
        data: Value,
    },
    Ready(String, String),
    Picture(String, String, u32, u32, usize),
    Feedback(String, bool, u8),
    Unavailable(String, String),
    Mobile(String, u32, mobile::Notice),
    Lost(String),
    Data(String, u8, Vec<u8>),
}
pub(super) enum Command {
    Signal(&'static str, String, Value),
    Start {
        peer: String,
        sid: String,
        offer: Option<String>,
        video: Option<Codec>,
        relay: bool,
    },
    Answer(String, String),
    Mobile(mobile_rtc::Offer),
    Candidate(
        String,
        u32,
        webrtc::ice_transport::ice_candidate::RTCIceCandidateInit,
    ),
    Data(String, u8, Vec<u8>),
    DisableVideo(String),
    Close(String),
}
pub(super) struct Link {
    pub tx: channel::Sender<Command>,
    pub rx: channel::Receiver<Event>,
}
impl Link {
    pub fn start(cfg: Config, wake: Wake) -> Result<Self> {
        let (tx, input) = channel::channel(128);
        let (out_tx, rx) = channel::channel(192);
        let out = Sink::new(out_tx, wake);
        std::thread::Builder::new()
            .name("support-transport".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .context("无法启动连接线程")
                    .and_then(|rt| rt.block_on(run(cfg, input, out.clone())));
                let _ = out.try_send(Event::Closed(
                    result.err().map(|e| e.to_string()).unwrap_or_default(),
                ));
            })?;
        Ok(Self { tx, rx })
    }
}
fn prepare(cfg: &Config, kind: &str, to: &str, body: Value) -> Value {
    let now = now_ms();
    let from = pretty(&cfg.id());
    let to = pretty(to);
    let signed = json!(["doujiao-peer-v2", 1, kind, from, to, now, body]);
    json!({"v":1,"from":from,"to":to,"timestamp":now,"type":kind,"payload":body,"sig":cfg.sign(&signed.to_string())})
}
fn register(cfg: &Config, c: &str) -> Result<Value> {
    ensure!(
        c.len() == 64 && c.bytes().all(|b| b.is_ascii_hexdigit()),
        "信令挑战无效"
    );
    let now = now_ms();
    let from = pretty(&cfg.id());
    let sig = cfg.sign(&json!(["doujiao-register-v2", from, now, c]).to_string());
    Ok(
        json!({"v":1,"from":from,"type":"register","timestamp":now,"sig":sig,
        "payload":{"challenge":c,"publicKey":cfg.public(),"displayName":"豆角 Windows"}}),
    )
}
#[derive(Deserialize)]
struct Incoming<'a> {
    v: u8,
    from: String,
    to: Option<String>,
    timestamp: u64,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "publicKey", default)]
    public: String,
    #[serde(default)]
    sig: String,
    #[serde(borrow)]
    payload: Option<&'a serde_json::value::RawValue>,
}
fn incoming(msg: &Incoming<'_>, me: &str, seen: &mut VecDeque<String>) -> Result<Event> {
    let peer = clean(&msg.from);
    let to = msg.to.as_deref().context("缺少目标")?;
    ensure!(
        msg.v == 1
            && clean(to) == me
            && peer != me
            && now_ms().abs_diff(msg.timestamp) <= 60000
            && msg.public.len() == 60
            && msg.sig.len() == 88
            && code(&msg.public)? == peer
            && !seen.contains(&msg.sig),
        "忽略未通过验证的协助请求"
    );
    let raw = msg.payload.context("无效信令")?;
    let signed = serde_json::to_string(&(
        "doujiao-peer-v2",
        1,
        &msg.kind,
        &msg.from,
        to,
        msg.timestamp,
        raw,
    ))?;
    verify(&msg.public, &msg.sig, &signed)?;
    if seen.len() >= 1024 {
        seen.pop_front();
    }
    seen.push_back(msg.sig.clone());
    Ok(Event::Signal {
        kind: msg.kind.clone(),
        peer,
        key: msg.public.clone(),
        data: serde_json::from_str(raw.get())?,
    })
}
async fn run(cfg: Config, mut cmds: channel::Receiver<Command>, out: Sink) -> Result<()> {
    use tokio::time::{interval, timeout};
    let opts = WebSocketConfig::default()
        .max_message_size(Some(128 * 1024))
        .max_frame_size(Some(128 * 1024));
    let (mut ws, _) = timeout(
        Duration::from_secs(10),
        connect_async_with_config(&cfg.url, Some(opts), true),
    )
    .await
    .context("信令连接超时")?
    .map_err(|_| anyhow::anyhow!("信令连接失败，请核对安全地址、证书和网络"))?;
    let mut heart = interval(Duration::from_secs(5));
    let mut last = Instant::now();
    let mut last_ping = last;
    let mut challenged = false;
    let mut ready = false;
    let mut turn = Value::Null;
    let mut seen = VecDeque::new();
    let mut link: Option<rtc::Peer> = None;
    let mut phone: Option<mobile_rtc::Peer> = None;
    let me = cfg.id();
    loop {
        let mut send = None;
        tokio::select! {
            msg=ws.next()=>{
                match msg.context("信令服务已断开")?.map_err(|_|anyhow::anyhow!("信令连接中断"))?{
                    Message::Close(_)=>break,
                    Message::Text(text)=>{
                        let Ok(m)=serde_json::from_str::<Incoming>(&text) else{continue};
                        if m.v!=1{continue}
                        if m.from=="server"{
                            if m.to.as_deref().is_some_and(|to|!to.is_empty() && clean(to)!=me){continue}
                            let data:Value=m.payload.and_then(|p|serde_json::from_str(p.get()).ok()).unwrap_or_default();
                            match m.kind.as_str(){
                                "challenge" if !challenged=>{
                                    send=Some(register(&cfg,&field(&data,"challenge")?)?);
                                    challenged=true;
                                }
                                "registered" if challenged && clean(&field(&data,"deviceCode")?)==me=>{
                                    turn=data["turn"].clone();ready=true;last=Instant::now();
                                    out.send(Event::Registered(!turn.is_null())).await?;
                                }
                                "pong" if ready=>last=Instant::now(),
                                "account-lease-revoked" if ready=>{out.send(Event::Revoked(field(&data,"leaseId")?,field(&data,"sessionId")?)).await?;}
                                "error"=>{out.send(Event::Error(match data["code"].as_str(){
                                    Some("PEER_OFFLINE"|"TARGET_OFFLINE"|"DEVICE_NOT_FOUND")=>"伙伴当前不在线",
                                    _=>"信令服务拒绝请求，请检查设备码和在线状态",
                                }.into())).await?;}
                                _=>{}
                            }
                        }else if ready{
                            if let Ok(ev)=incoming(&m,&me,&mut seen){out.send(ev).await?;}
                        }
                    }
                    _=>{}
                }
            }
            _=heart.tick()=>{
                ensure!(last.elapsed()<Duration::from_secs(if ready{48}else{15}),"信令握手或心跳超时");
                if ready && last_ping.elapsed()>Duration::from_secs(14){
                    last_ping=Instant::now();
                    let refresh=turn["username"].as_str().and_then(|s|s.split(':').next()?.parse::<u64>().ok())
                        .is_some_and(|t|t<now_ms()/1000+60);
                    send=Some(json!({"v":1,"type":if refresh{"turn-refresh"}else{"ping"},"from":pretty(&me),"timestamp":now_ms()}));
                }
            }
            _=tokio::time::sleep(Duration::from_millis(8)),if link.as_ref().is_some_and(rtc::Peer::pending_video)=>{
                if let Some(p)=link.as_mut(){
                    if p.flush_video().await.is_err(){out.send(Event::Lost(p.sid.clone())).await?;}
                }
            }
            cmd=cmds.recv()=>match cmd{
                None=>break,
                Some(Command::Signal(kind,to,payload)) if ready=>send=Some(prepare(&cfg,kind,&to,payload)),
                Some(Command::Mobile(spec)) if ready=>{
                    let restarted = if spec.restart {
                        if let Some(p)=phone.as_mut().filter(|p|p.sid==spec.sid && spec.generation>p.generation){
                            match p.restart(&spec).await {
                                Ok(sdp)=>{
                                    send=Some(prepare(&cfg,"answer",&spec.peer,json!({"sessionId":spec.sid,
                                        "sdp":{"type":"answer","sdp":sdp},"iceGeneration":spec.generation})));
                                }
                                Err(_)=>{out.send(Event::Mobile(spec.sid.clone(),spec.generation,mobile::Notice::Failed(
                                    "安卓视频重连失败，请重新申请协助".into()))).await?;}
                            }
                            true
                        } else { false }
                    } else { false };
                    if !restarted {
                        if let Some(p)=phone.take(){p.close().await}
                        if let Some(p)=link.take(){p.close().await}
                        match mobile_rtc::Peer::open(&spec,&turn,out.clone()).await{
                            Ok((peer,sdp))=>{
                                phone=Some(peer);
                                send=Some(prepare(&cfg,"answer",&spec.peer,json!({"sessionId":spec.sid,
                                    "sdp":{"type":"answer","sdp":sdp},"iceGeneration":spec.generation})));
                            }
                            Err(_)=>{out.send(Event::Mobile(spec.sid,spec.generation,mobile::Notice::Failed(
                                "安卓视频协商失败，请检查编码格式与网络后重试".into()))).await?;}
                        }
                    }
                }
                Some(Command::Candidate(sid,generation,ice))=>{
                    if let Some(p)=phone.as_ref().filter(|p|p.sid==sid&&p.generation==generation){
                        p.candidate(ice).await;
                    }
                }
                Some(Command::Start{peer,sid,offer,relay,video}) if ready=>{
                    if let Some(p)=phone.take(){p.close().await}
                    if let Some(p)=link.take(){p.close().await}
                    let kind=if offer.is_some(){"answer"}else{"offer"};
                    match timeout(Duration::from_secs(12),rtc::Peer::open(&sid,&turn,relay,offer,out.clone(),video)).await{
                        Ok(Ok((transport,sdp)))=>{
                            link=Some(transport);
                            send=Some(prepare(&cfg,kind,&peer,json!({"sessionId":sid,"sdp":sdp,"transport":"dj2-channel-1"})));
                        }
                        _=>{out.send(Event::Lost(sid)).await?;}
                    }
                }
                Some(Command::Answer(sid,sdp))=>{
                    if let Some(p)=link.as_ref().filter(|p|p.sid==sid){
                        if p.answer(sdp).await.is_err(){out.send(Event::Lost(sid)).await?;}
                    }
                }
                Some(Command::DisableVideo(sid))=>{
                    if let Some(p)=link.as_mut().filter(|p|p.sid==sid){p.disable_video();}
                }
                Some(Command::Close(sid))=>{
                    if link.as_ref().is_some_and(|p|p.sid==sid){
                        if let Some(p)=link.take(){p.close().await}
                    }
                    if phone.as_ref().is_some_and(|p|p.sid==sid){
                        if let Some(p)=phone.take(){p.close().await}
                    }
                }
                Some(Command::Data(sid,lane,data))=>{
                    if let Some(p)=phone.as_mut().filter(|p|p.sid==sid) {
                        if !matches!(timeout(Duration::from_secs(2),p.send(lane,data)).await,Ok(Ok(()))) {
                            out.send(Event::Mobile(sid,p.generation,mobile::Notice::Failed("视频通道发送失败".into()))).await?;
                        }
                    }else if let Some(p)=link.as_mut().filter(|p|p.sid==sid){
                        if p.send(lane,data).await.is_err(){out.send(Event::Lost(sid)).await?;}
                    }
                }
                _=>{}
            }
        }
        if let Some(v) = send {
            timeout(
                Duration::from_secs(5),
                ws.send(Message::Text(v.to_string().into())),
            )
            .await
            .context("信令发送超时")?
            .map_err(|_| anyhow::anyhow!("信令服务已断开"))?;
        }
    }
    if let Some(p) = phone {
        p.close().await
    }
    if let Some(p) = link {
        p.close().await
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bound_peer_and_replay() -> Result<()> {
        let a = Config::default();
        let b = Config::default();
        let mut v = prepare(
            &a,
            "session-response",
            &b.id(),
            json!({"sessionId":"synthetic","accepted":true}),
        );
        v["publicKey"] = json!(a.public());
        let s = v.to_string();
        let msg: Incoming = serde_json::from_str(&s)?;
        let mut recent = VecDeque::new();
        assert!(incoming(&msg, &a.id(), &mut recent).is_err());
        assert!(incoming(&msg, &b.id(), &mut recent).is_ok());
        assert!(incoming(&msg, &b.id(), &mut recent).is_err());
        assert!(register(&a, "").is_err());
        Ok(())
    }
}
