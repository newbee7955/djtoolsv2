use super::*;
use ring::hmac;
fn proof(code: &str, from: &str, to: &str, sid: &str, nonce: &str) -> (hmac::Key, String) {
    (
        hmac::Key::new(hmac::HMAC_SHA256, code.as_bytes()),
        json!(["pair-v2", from, to, sid, nonce]).to_string(),
    )
}
fn valid_id(s: &str) -> bool {
    (12..=128).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
impl Service {
    pub(super) fn session_quality(&mut self, quality: u8) -> u8 {
        if quality > 2 && !self.extended && !self.view.session.is_empty() {
            self.view.message =
                "伙伴端暂不支持超高清，本次最高 1080p。请双方更新远程协助插件。".into();
            2
        } else {
            quality
        }
    }
    fn phase(&mut self, name: &str) {
        self.view.phase = name.into();
        self.since = Instant::now()
    }
    pub(super) fn request(
        &mut self,
        peer: String,
        code: String,
        control: bool,
        grant: String,
        key: String,
    ) -> Result<()> {
        let peer = account::clean(&peer);
        ensure!(
            self.view.online && self.view.session.is_empty(),
            "请先上线并结束已有会话"
        );
        ensure!(
            peer.len() == 9 && peer.bytes().all(|b| b.is_ascii_digit()) && peer != self.cfg.id(),
            "请输入伙伴的九位设备号"
        );
        let code = code.trim();
        if !grant.is_empty() {
            ensure!(!self.cfg.paused, "免确认访问已暂停，请先恢复后再连接");
            ensure!(self.account.is_none(), "正在刷新设备列表，请稍后重试");
            ensure!(
                !self.cfg.token.is_empty()
                    && account::code(&key)? == peer
                    && self
                        .view
                        .devices
                        .iter()
                        .any(|d| d.key == key && d.grant == grant && (!control || d.can_control)),
                "请刷新设备列表并检查授权"
            );
            self.lease = Some(Lease::new(String::new(), grant));
            self.peer_key = key;
        } else {
            ensure!(
                code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
                "请输入伙伴的六位临时安全码"
            );
        }
        self.view.session = format!("s_{:032x}", rand::random::<u128>());
        self.view.peer = peer;
        self.view.control = control;
        self.view.sharing = false;
        self.view.message.clear();
        if self.lease.is_some() {
            self.phase("validating");
            self.view.message = "正在核验设备授权…".into()
        } else if let Err(e) = self.send_request(code) {
            self.stop("请求失败");
            return Err(e);
        }
        Ok(())
    }
    pub(super) fn send_request(&mut self, code: &str) -> Result<()> {
        let nonce = format!("{:032x}", rand::random::<u128>());
        let v = &self.view;
        let mut data = json!({"sessionId":v.session,"nonce":nonce,"timestamp":now_ms(),"permission":permission(v.control),
            "transport":VERSION,"desktopUhd":true,"fromDisplayName":"豆角 Windows"});
        self.adaptation.offered = desktop::capabilities(self.cfg.codec, false);
        if !self.adaptation.offered.is_empty() {
            data["desktopVideo"] = json!(self.adaptation.offered);
            data["desktopFps"] = json!(v.fps);
        }
        if let Some(lease) = &self.lease {
            data["accountLeaseId"] = json!(lease.id);
        } else {
            let (k, b) = proof(code, &self.cfg.id(), &v.peer, &v.session, &nonce);
            data["pairingProof"] = json!(hex::encode(hmac::sign(&k, b.as_bytes())));
        }
        self.send(Command::Signal("session-request", v.peer.clone(), data))?;
        self.phase("requesting");
        self.view.message = "等待伙伴确认…".into();
        Ok(())
    }
    fn incoming_request(
        &mut self,
        peer: String,
        key: String,
        sid: String,
        data: Value,
    ) -> Result<()> {
        ensure!(self.view.session.is_empty() && self.view.online, "已有会话");
        // Android 0.13 signs the same v2 envelope, but negotiates an RTP
        // video track. A declared but unknown transport is never downgraded.
        let mobile = data.get("transport").is_none();
        ensure!(
            mobile || data["transport"] == VERSION,
            "不支持该伙伴的传输版本"
        );
        self.recent
            .retain(|(_, at)| at.elapsed() < Duration::from_secs(120));
        ensure!(
            self.recent.len() < 512 && !self.recent.iter().any(|(id, _)| id == &sid),
            "会话编号已使用，请重新发起请求"
        );
        ensure!(
            matches!(data["permission"].as_str(), Some("view" | "control")),
            "无效权限"
        );
        let mut control = data["permission"] == "control";
        let mut paired = false;
        let nonce = field(&data, "nonce")?;
        ensure!(
            valid_id(&nonce)
                && data["timestamp"]
                    .as_u64()
                    .is_some_and(|t| now_ms().abs_diff(t) < 60000),
            "请求已过期"
        );
        if data.get("accountLeaseId").is_some() {
            let id = field(&data, "accountLeaseId")?;
            let grant = self.cfg.approvals.get(&key).context("未授权")?;
            ensure!(
                !self.cfg.paused
                    && self.account.is_none()
                    && (!control || grant.control)
                    && id.len() == 36,
                "可信访问不可用"
            );
            self.lease = Some(Lease::new(id, grant.grant.clone()));
            self.phase("validating");
            self.view.message = "核验访问授权…".into();
        } else {
            self.attempts
                .retain(|v| v.elapsed() < Duration::from_secs(60));
            ensure!(self.attempts.len() < 6, "请求过于频繁");
            self.attempts.push_back(Instant::now());
            if mobile && data.get("pairingProof").is_none() && data.get("safetyCode").is_none() {
                // The phone can explicitly request a manual, unpaired visit.
                // Even a request for control can only receive one-time view.
                control = false;
            } else {
                let (k, body) = proof(&self.view.pairing, &peer, &self.cfg.id(), &sid, &nonce);
                let sig = data["pairingProof"]
                    .as_str()
                    .filter(|s| s.len() == 64)
                    .and_then(|s| hex::decode(s).ok())
                    .context("配对码凭证无效")?;
                ensure!(
                    hmac::verify(&k, body.as_bytes(), &sig).is_ok(),
                    "一次性配对码不匹配，请核对后重新申请"
                );
                self.view.pairing = pairing();
                self.attempts.clear();
                paired = true;
            }
            self.phase("consent");
            self.view.message = "请核对伙伴身份、权限和共享屏幕".into();
        }
        self.recent.push_back((sid.clone(), Instant::now()));
        self.view.mobile = mobile;
        self.extended = !mobile && data["desktopUhd"] == true;
        if self.extended && self.cfg.codec != VideoMode::Jpeg {
            // Probe encoders only after approval. Keep only known, bounded values.
            self.adaptation.offered = ["hevc", "avc"]
                .into_iter()
                .filter(|name| {
                    data["desktopVideo"]
                        .as_array()
                        .is_some_and(|a| a.len() <= 2 && a.iter().any(|s| s == *name))
                })
                .collect();
            if let Some(fps) = data["desktopFps"]
                .as_u64()
                .and_then(|n| u8::try_from(n).ok())
                .filter(|n| rates(*n, 2))
            {
                self.view.fps = fps;
            }
        }
        if mobile {
            // The phone uses negotiated RTP profiles, never the desktop JPEG tiers.
            self.view.quality = self.cfg.quality.min(2);
        }
        self.view.paired = paired;
        self.view.requester = data["fromDisplayName"]
            .as_str()
            .unwrap_or_default()
            .chars()
            .filter(|c| {
                !c.is_control() && !matches!(c, '\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')
            })
            .take(36)
            .collect::<String>()
            .trim()
            .to_owned();
        self.displays();
        self.view.session = sid;
        self.view.peer = peer;
        self.peer_key = key;
        self.view.control = control;
        self.view.sharing = true;
        if self.lease.is_some() {
            (self.wake)();
        }
        Ok(())
    }
    pub(super) fn consent_wait(&self) -> Duration {
        Duration::from_secs(if self.view.mobile { 45 } else { 60 })
    }
    pub(super) fn approve(&mut self, display: String) -> Result<()> {
        screen::find(&display)?;
        self.view.display = display;
        self.phase("connecting");
        self.view.message = "等待共享提示栏显示…".into();
        Ok(())
    }
    pub(super) fn decline(&self) {
        self.reply_decline(
            &self.view.peer,
            &self.view.session,
            self.view.mobile,
            "request-denied",
        );
    }
    fn reply_decline(&self, peer: &str, sid: &str, mobile: bool, reason: &str) {
        let mut data = json!({"sessionId":sid,"accepted":false,"reason":reason});
        if !mobile {
            data["transport"] = json!(VERSION);
        }
        let _ = self.send(Command::Signal("session-response", peer.into(), data));
    }
    pub(super) fn heartbeat(&mut self, sid: &str) -> Result<()> {
        let v = &self.view;
        if sid.is_empty()
            || sid != v.session
            || !v.sharing
            || !matches!(v.phase.as_str(), "connecting" | "connected")
        {
            return Ok(());
        }
        if !self.alive() {
            self.stop("共享提示失去响应");
            return Ok(());
        }
        if self.visible.is_none() {
            screen::find(&v.display)?;
            let mut data =
                json!({"sessionId":sid,"accepted":true,"permission":permission(v.control)});
            if !v.mobile {
                data["transport"] = json!(VERSION);
                data["desktopUhd"] = json!(true);
                if !self.adaptation.offered.is_empty() {
                    let mode = if self.adaptation.offered.contains(&"hevc") {
                        VideoMode::H265
                    } else {
                        VideoMode::H264
                    };
                    self.video = desktop::choose(
                        &json!(self.adaptation.offered),
                        &desktop::capabilities(mode, true),
                    );
                    if let Some(codec) = self.video {
                        data["desktopVideo"] = json!([desktop::id(codec)])
                    }
                }
            }
            if let Some(l) = &self.lease {
                data["accountLeaseId"] = json!(l.id);
            }
            self.send(Command::Signal("session-response", v.peer.clone(), data))?;
            self.view.message = "正在建立点对点连接…".into();
        }
        self.visible = Some(Instant::now());
        Ok(())
    }
    pub(super) fn alive(&self) -> bool {
        self.visible.map_or_else(
            || self.since.elapsed() < Duration::from_secs(7),
            |t| t.elapsed() < Duration::from_secs(4),
        )
    }
    fn signal(&mut self, kind: &str, peer: String, key: String, data: Value) -> Result<()> {
        let Some(sid) = data["sessionId"]
            .as_str()
            .filter(|id| valid_id(id))
            .map(str::to_owned)
        else {
            return Ok(());
        };
        if kind == "session-request" {
            let mobile = data.get("transport").is_none();
            let trusted = data.get("accountLeaseId").is_some();
            if !self.view.session.is_empty() {
                if self.view.session == sid && self.peer_key == key && self.view.peer == peer {
                    // Trusted Android requests can be retransmitted during
                    // validation. Never cancel or replace a live prompt.
                    return Ok(());
                }
                self.reply_decline(&peer, &sid, mobile, "peer-busy");
                return Ok(());
            }
            if let Err(e) = self.incoming_request(peer.clone(), key, sid.clone(), data) {
                let reason = if trusted {
                    "trusted-unavailable"
                } else {
                    "invalid-request"
                };
                self.reply_decline(&peer, &sid, mobile, reason);
                self.view.message =
                    format!("来自 {} 的请求未通过检查 · {}", account::pretty(&peer), e);
            }
            return Ok(());
        }
        if self.view.session != sid
            || peer != self.view.peer
            || (!self.peer_key.is_empty() && self.peer_key != key)
        {
            return Ok(());
        }
        match kind {
            "disconnect" => self.stop("伙伴已结束协助"),
            "offer" | "ice-candidate"
                if self.view.mobile
                    && self.view.sharing
                    && self.visible.is_some()
                    && matches!(self.view.phase.as_str(), "connecting" | "connected") =>
            {
                self.mobile_signal(kind, &data)?;
            }
            "offer" | "answer" if self.view.mobile => {}
            "session-response" if self.view.phase == "requesting" && !self.view.sharing => {
                ensure!(
                    data["transport"] == VERSION,
                    "伙伴版本不兼容，请双方使用豆角 2.x"
                );
                if data["accepted"] != true {
                    bail!(match data["reason"].as_str() {
                        Some("peer-busy") => "伙伴正在协助其他设备，请稍后重试",
                        Some("trusted-unavailable") => "可信授权不可用，请重新核对设备授权",
                        Some("request-denied") => "伙伴已拒绝本次协助",
                        Some("invalid-request") => "请求未通过检查，请核对配对码和两端系统时间",
                        _ => "伙伴未接受请求，请核对配对码和在线状态",
                    });
                }
                ensure!(
                    data["permission"] == permission(self.view.control)
                        && data["accountLeaseId"].as_str()
                            == self.lease.as_ref().map(|l| l.id.as_str()),
                    "伙伴返回了不匹配的授权"
                );
                self.extended = data["desktopUhd"] == true;
                if self.extended {
                    self.video = desktop::choose(&data["desktopVideo"], &self.adaptation.offered);
                }
                self.peer_key = key;
                self.phase("connecting");
                self.view.message = "正在协商直连和中继路径…".into();
                self.send(Command::Start {
                    peer,
                    sid,
                    offer: None,
                    video: self.video,
                    relay: self.view.relay,
                })?;
            }
            "offer" | "answer" if self.view.phase == "connecting" && !self.answered => {
                ensure!(data["transport"] == VERSION, "不兼容的协助协议");
                let sdp = data["sdp"]
                    .as_str()
                    .filter(|s| s.len() < 65537)
                    .context("连接描述无效")?
                    .to_owned();
                if kind == "offer" && self.view.sharing && self.visible.is_some() {
                    self.send(Command::Start {
                        peer,
                        sid,
                        offer: Some(sdp),
                        video: self.video,
                        relay: self.view.relay,
                    })?;
                } else if kind == "answer" && !self.view.sharing {
                    self.send(Command::Answer(sid, sdp))?;
                } else {
                    return Ok(());
                }
                self.answered = true;
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn ready(&mut self, route: String) -> Result<()> {
        if self.view.sharing {
            ensure!(self.visible.is_some() && self.alive(), "共享提示未显示");
            let area = screen::find(&self.view.display)?;
            if self.view.mobile {
                self.mobile.area = Some(area);
            }
            self.display_checked = Instant::now();
            self.camera = Some(screen::Camera::start(
                area,
                self.mobile.codec.clone(),
                self.extended,
                self.path
                    .parent()
                    .and_then(|p| p.parent())
                    .context("缺少配置目录")?
                    .to_path_buf(),
                self.wake.clone(),
            )?);
            if self.view.control {
                self.held = Some(input::Held::start())
            }
        }
        self.timer = Some(timer::TimerGuard::acquire());
        self.view.route = route;
        self.view.fps = self.session_fps(self.view.fps);
        if !self.view.mobile {
            self.view.media = match self.video {
                Some(c) => format!("{} · 正在启动硬件视频", c.name()),
                None => "JPEG · 兼容模式".into(),
            };
        }
        self.view.message = "协助已连接".into();
        self.view.quality = self.session_quality(self.view.quality);
        self.meter = Meter::new();
        self.phase("connected");
        if !self.view.sharing {
            self.control(Control::Quality(
                self.view.fps,
                self.view.quality,
                self.view.fast,
            ))?
        }
        Ok(())
    }
    // A completed frame or remote input must not wait for the next GPUI redraw.
    // Keep the same permission, display, lease and heartbeat checks on every turn.
    pub(crate) fn pump_interval(&self) -> Option<Duration> {
        if self.view.phase != "connected" {
            return None;
        }
        if self.view.sharing {
            Some(Duration::from_millis(if self.view.fps > 30 {
                2
            } else if self.view.fast {
                4
            } else {
                8
            }))
        } else {
            Some(Duration::from_millis(80))
        }
    }
    pub(crate) fn pump_background(&mut self) {
        if let Err(e) = self.pump() {
            self.stop(&e.to_string());
        }
    }
    pub(crate) fn pump_and_push(&mut self) -> Option<View> {
        if self.view.session.is_empty() && !self.view.online && !self.view.connecting {
            return None;
        }
        let before_phase = self.view.phase.clone();
        self.pump_background();
        self.describe();
        let frame = self.view.frame.take();
        let has_frame = frame.is_some();
        let changed = self.pushed.as_ref() != Some(&self.view) || before_phase != self.view.phase;
        if !has_frame && !changed {
            return None;
        }
        self.pushed = Some(self.view.clone());
        let mut out = self.view.clone();
        out.frame = frame;
        Some(out)
    }
    pub(super) fn pump(&mut self) -> Result<()> {
        if let Err(e) = self.check_lease() {
            if self.view.sharing && self.view.phase == "validating" {
                self.reply_decline(
                    &self.view.peer,
                    &self.view.session,
                    self.view.mobile,
                    "trusted-unavailable",
                );
            }
            return Err(e);
        }
        if self.view.sharing && matches!(self.view.phase.as_str(), "connecting" | "connected") {
            ensure!(self.alive(), "共享提示已关闭或失去响应，已停止共享");
            if self.visible.is_some()
                && (self.view.phase != "connected"
                    || self.display_checked.elapsed() >= Duration::from_millis(150))
            {
                let area = screen::find(&self.view.display)?;
                if self.view.mobile {
                    self.mobile.area = Some(area);
                }
                self.display_checked = Instant::now();
            }
        }
        if matches!(
            self.view.phase.as_str(),
            "requesting" | "consent" | "connecting"
        ) {
            ensure!(
                self.since.elapsed()
                    < if self.view.phase == "connecting" {
                        Duration::from_secs(32)
                    } else {
                        self.consent_wait()
                    },
                "等待超时，已清理会话"
            );
        }
        let mut latest = None;
        for _ in 0..96 {
            let Some(link) = &mut self.link else {
                return Ok(());
            };
            let evt = match link.rx.try_recv() {
                Ok(e) => e,
                Err(tokio::sync::mpsc::error::TryRecvError::Empty) => break,
                Err(_) => {
                    self.offline("信令连接已断开");
                    return Ok(());
                }
            };
            match evt {
                Event::Registered(turn) => {
                    self.view.online = true;
                    self.view.connecting = false;
                    self.view.status = if turn {
                        "已上线 · 直连及中继可用"
                    } else {
                        "已上线 · 仅直连，服务器未提供中继"
                    }
                    .into();
                }
                Event::Closed(reason) => self.offline(if reason.is_empty() {
                    "信令已断开"
                } else {
                    &reason
                }),
                Event::Error(reason) => {
                    if self.view.connecting {
                        self.offline(&reason)
                    } else if self.view.phase == "requesting" {
                        self.stop(&reason)
                    } else {
                        self.view.message = reason
                    }
                }
                Event::Revoked(id, sid)
                    if sid == self.view.session
                        && self.lease.as_ref().is_some_and(|l| l.id == id) =>
                {
                    self.stop("伙伴授权已被撤销")
                }
                Event::Signal {
                    kind,
                    peer,
                    key,
                    data,
                } => self.signal(&kind, peer, key, data)?,
                Event::Mobile(sid, generation, event)
                    if self.view.session == sid
                        && self.view.mobile
                        && self.mobile.generation == Some(generation) =>
                {
                    self.mobile_event(event)?
                }
                Event::Ready(sid, route)
                    if self.view.phase == "connecting"
                        && self.view.session == sid
                        && self.answered =>
                {
                    self.ready(route)?
                }
                Event::Picture(sid, token, w, h, len)
                    if sid == self.view.session
                        && !self.view.sharing
                        && self.view.phase == "connected"
                        && self.video.is_some() =>
                {
                    self.meter.count(len);
                    self.adaptation.received = Some(Instant::now());
                    self.view.width = w;
                    self.view.height = h;
                    self.view.frame = Some(format!("@{token}"));
                    self.view.media = format!("{} · D3D11 硬解", self.video.unwrap().name());
                }
                Event::Feedback(sid, key, loss)
                    if self.view.sharing && sid == self.view.session && self.video.is_some() =>
                {
                    self.adaptation.feedback(key, loss);
                }
                Event::Unavailable(sid, reason)
                    if sid == self.view.session && self.view.phase == "connected" =>
                {
                    self.fallback_with(true, &reason)?;
                }
                Event::Lost(sid) if self.view.session == sid => {
                    self.stop("点对点连接失败或已中断，请检查网络及中继设置")
                }
                Event::Data(sid, lane, bytes)
                    if self.view.session == sid && self.view.phase == "connected" =>
                {
                    match lane {
                        wire::VIDEO if !self.view.sharing && self.video.is_none() => {
                            self.meter.count(bytes.len());
                            latest = Some((sid, bytes))
                        }
                        wire::CONTROL => self.receive_control(&bytes)?,
                        wire::FILE | wire::CLIP if self.active_control() => {
                            self.transfers.incoming(lane, &bytes, &mut self.view)?
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        self.view.remaining = if self.view.phase == "consent" {
            self.consent_wait()
                .as_secs()
                .saturating_sub(self.since.elapsed().as_secs()) as u32
        } else {
            0
        };
        if self.view.phase == "connected" {
            if let Some((_, bytes)) = latest.filter(|(sid, _)| *sid == self.view.session) {
                self.receive_frame(bytes)?;
            }
            self.tick()?;
        }
        Ok(())
    }
}
