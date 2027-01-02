//! Interop with the Android controller. The signed session, lease, indicator
//! and local-input gates remain owned by Service, independent of transport.
use super::*;
use phone_video::Codec;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit as Candidate;

#[derive(Debug)]
pub(super) enum Notice {
    Candidate(Value),
    Open(String),
    Route(String),
    Feedback(bool, u8),
    Failed(String),
    Message(bool, Vec<u8>),
    Keyframe,
}
#[derive(Default)]
pub(super) struct State {
    pub generation: Option<u32>,
    pub codec: Option<Codec>,
    pub hardware: bool,
    pub area: Option<screen::Area>,
    pub keyframe: bool,
    display: String,
    reliable_seq: u64,
    motion_seq: u64,
    candidates: Vec<(u32, Candidate)>,
    pub(super) profile_at: Option<Instant>,
}

impl Service {
    pub(super) fn mobile_signal(&mut self, kind: &str, data: &Value) -> Result<()> {
        let generation = match data.get("iceGeneration") {
            None => 0,
            Some(g) => match g.as_u64() {
                Some(n @ 0..=16) => n as u32,
                _ => return Ok(()),
            },
        };
        let active = self.mobile.generation;
        if active.is_some_and(|n| generation < n) {
            return Ok(());
        }
        let sid = self.view.session.clone();
        if kind == "ice-candidate" {
            let Some(raw) = data.get("candidate").filter(|v| v.is_object()) else {
                return Ok(());
            };
            let Ok(c) = serde_json::from_value::<Candidate>(raw.clone()) else {
                return Ok(());
            };
            if c.candidate.len() > 2048
                || !c.candidate.starts_with("candidate:")
                || c.candidate.chars().any(char::is_control)
                || c.sdp_mid.as_ref().is_some_and(|m| m.len() > 64)
                || c.sdp_mline_index.is_some_and(|i| i > 8)
            {
                return Ok(());
            }
            if active == Some(generation) {
                self.send(Command::Candidate(sid, generation, c))?
            } else if self.mobile.candidates.len() < 48 {
                self.mobile.candidates.push((generation, c));
            }
            return Ok(());
        }
        if active == Some(generation) {
            return Ok(());
        }
        ensure!(data["sdp"]["type"] == "offer", "视频握手格式不正确");
        let sdp = data["sdp"]["sdp"]
            .as_str()
            .filter(|s| s.starts_with("v=0") && s.len() <= 65536)
            .context("视频描述无效")?;
        let codec = Codec::select(sdp)?;
        let area = screen::find(&self.view.display)?;
        let display = area.ordinal.to_string();
        let restart = self.view.phase == "connected";
        if !restart {
            self.mobile.hardware = matches!(codec, Codec::H264(_))
                && area.ordinal != u32::MAX
                && desktop::capabilities(VideoMode::H264, true).contains(&"avc");
        }
        self.mobile.area = Some(area);
        self.send(Command::Mobile(mobile_rtc::Offer {
            peer: self.view.peer.clone(),
            sid: sid.clone(),
            generation,
            display: display.clone(),
            relay: self.view.relay,
            codec: codec.clone(),
            sdp: sdp.into(),
            control: self.view.control,
            restart,
        }))?;
        self.mobile.display = display;
        self.mobile.generation = Some(generation);
        self.mobile.codec = Some(codec);
        self.answered = true;
        for (g, c) in std::mem::take(&mut self.mobile.candidates) {
            if g == generation {
                self.send(Command::Candidate(sid.clone(), generation, c))?;
            } else if g > generation {
                self.mobile.candidates.push((g, c))
            }
        }
        self.view.message = if restart {
            "正在恢复视频连接…".into()
        } else if generation == 0 {
            "正在协商视频连接…".into()
        } else {
            "正在切换中继线路…".into()
        };
        Ok(())
    }
    pub(super) fn mobile_event(&mut self, event: Notice) -> Result<()> {
        if !self.view.sharing || self.visible.is_none() {
            return Ok(());
        }
        match event {
            Notice::Candidate(value) => {
                self.send(Command::Signal("ice-candidate",self.view.peer.clone(),json!({
                    "sessionId":self.view.session,"iceGeneration":self.mobile.generation,"candidate":value
                })))?;
            }
            Notice::Open(route) if self.view.phase == "connecting" && self.answered => {
                self.ready(route)?
            }
            Notice::Route(route) => {
                self.view.route = route;
            }
            Notice::Feedback(key, loss) => {
                self.adaptation.feedback(key, loss);
                if key {
                    self.mobile.keyframe = true;
                }
            }
            Notice::Failed(message) => bail!(message),
            Notice::Keyframe => self.mobile.keyframe = true,
            Notice::Message(pointer, bytes) if self.view.phase == "connected" && self.alive() => {
                let Ok(v) = serde_json::from_slice::<Value>(&bytes) else {
                    return Ok(());
                };
                if !pointer && v["kind"] == "control" {
                    match v["action"].as_str() {
                        Some("request-frame") if v["displayId"] == self.mobile.display => {
                            self.mobile.keyframe = true;
                            return Ok(());
                        }
                        Some("set-profile") => return self.mobile_profile(&v),
                        _ => {}
                    }
                }
                if self.view.control && self.held.is_some() {
                    if let Some(event) = self.mobile.input(pointer, &v) {
                        let area = match self.mobile.area {
                            Some(a) => a,
                            None => screen::find(&self.view.display)?,
                        };
                        if let Some(h) = self.held.as_mut() {
                            if let Err(e) = h.apply(area, vec![event]) {
                                h.release();
                                self.view.message = e.to_string()
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn mobile_profile(&mut self, v: &Value) -> Result<()> {
        let Some(id) = v["requestId"]
            .as_u64()
            .filter(|i| (1..=i32::MAX as u64).contains(i))
        else {
            return Ok(());
        };
        let (quality, profile) = match v["profileId"].as_str() {
            Some("540p") => (0, "540p"),
            Some("720p") => (1, "720p"),
            Some("native") if self.mobile.hardware => (3, "native"),
            Some("native" | "1080p") => (2, "1080p"),
            _ => return Ok(()),
        };
        let fps = match v["targetFps"].as_u64() {
            Some(15) => 15,
            Some(30) => 30,
            Some(60) if self.mobile.hardware => 60,
            Some(60) => 30,
            _ => return Ok(()),
        };
        // Rate limit encoder reconfiguration. This is session-local only.
        if self
            .mobile
            .profile_at
            .is_some_and(|t| t.elapsed() < Duration::from_millis(350))
        {
            return Ok(());
        }
        self.mobile.profile_at = Some(Instant::now());
        self.view.quality = quality;
        self.view.fps = fps;
        self.mobile.keyframe = true;
        let ack = json!({"kind":"control","action":"profile-result","requestId":id,"profileId":profile,"targetFps":fps,"status":"applied"});
        self.send(Command::Data(
            self.view.session.clone(),
            wire::CONTROL,
            serde_json::to_vec(&ack)?,
        ))
    }
}
impl State {
    fn input(&mut self, pointer: bool, v: &Value) -> Option<Input> {
        if self.display.is_empty() || v["displayId"] != self.display {
            return None;
        }
        let seq = v["seq"]
            .as_u64()
            .filter(|n| *n > 0 && *n <= i64::MAX as u64)?;
        let motion = v["type"] == "pointer-move";
        if pointer && !motion {
            return None;
        }
        if seq <= self.reliable_seq || motion && seq <= self.motion_seq {
            return None;
        }
        let axis = |k: &str| {
            v[k].as_f64()
                .filter(|n| (0.0..=1.0).contains(n))
                .map(|n| (n * 65535.0).round() as u16)
        };
        let event = if v["kind"] == "control" && v["action"] == "release-input" && !pointer {
            Input::Release
        } else {
            match v["type"].as_str()? {
                "pointer-move" => Input::Move(axis("x")?, axis("y")?),
                "pointer-button" => Input::Button(
                    axis("x")?,
                    axis("y")?,
                    match v["button"].as_str()? {
                        "left" => 0,
                        "middle" => 1,
                        "right" => 2,
                        _ => return None,
                    },
                    v["pressed"].as_bool()?,
                ),
                "wheel" => Input::Wheel(
                    axis("x")?,
                    axis("y")?,
                    (-v["deltaY"].as_f64()?).round().clamp(-960., 960.) as i16,
                ),
                "key" => Input::Key(dom_key(v["code"].as_str()?)?, v["pressed"].as_bool()?),
                "text" => {
                    let text = v["text"].as_str()?;
                    if text.is_empty()
                        || text.encode_utf16().count() > 256
                        || text
                            .chars()
                            .any(|c| c.is_control() && !matches!(c, '\n' | '\t' | '\r'))
                    {
                        return None;
                    }
                    Input::Text(text.into())
                }
                _ => return None,
            }
        };
        if motion {
            self.motion_seq = seq
        } else {
            self.reliable_seq = seq
        }
        Some(event)
    }
}
fn dom_key(code: &str) -> Option<String> {
    let s = match code {
        "ControlLeft" | "ControlRight" => "ctrl",
        "ShiftLeft" | "ShiftRight" => "shift",
        "AltLeft" | "AltRight" => "alt",
        "ArrowLeft" => "left",
        "ArrowRight" => "right",
        "ArrowUp" => "up",
        "ArrowDown" => "down",
        "NumpadEnter" => "enter",
        "Backquote" => "`",
        "Backslash" => "\\",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Comma" => ",",
        "Equal" => "=",
        "Minus" => "-",
        "Period" => ".",
        "Quote" => "'",
        "Semicolon" => ";",
        "Slash" => "/",
        "Escape" | "Enter" | "Delete" | "Insert" | "Tab" | "Backspace" | "Space" | "Home"
        | "End" | "PageUp" | "PageDown" | "CapsLock" => code,
        x if x.starts_with("Key") && x.len() == 4 && x.as_bytes()[3].is_ascii_uppercase() => {
            &x[3..]
        }
        x if x.starts_with("Digit") && x.len() == 6 && x.as_bytes()[5].is_ascii_digit() => &x[5..],
        x if x.starts_with('F') && x[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) => x,
        _ => return None,
    };
    Some(s.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn android_input_is_bound_to_one_display_and_two_sequence_spaces() {
        let mut state = State {
            display: "2".into(),
            ..State::default()
        };
        let mut movement = json!({"displayId":"2","type":"pointer-move","seq":3,"x":0.5,"y":1.0});
        assert!(matches!(
            state.input(true, &movement),
            Some(Input::Move(32768, 65535))
        ));
        assert!(state.input(true, &movement).is_none());
        // A delayed reliable key-up must never be suppressed by an unordered move.
        let key =
            json!({"displayId":"2","type":"key","seq":2,"code":"ControlLeft","pressed":false});
        assert!(state.input(true, &key).is_none());
        assert!(matches!(state.input(false,&key),Some(Input::Key(k,false)) if k=="ctrl"));
        assert!(state.input(false, &key).is_none());
        movement["seq"] = json!(20);
        movement["displayId"] = json!("3");
        assert!(state.input(true, &movement).is_none());
        movement["displayId"] = json!("2");
        movement["x"] = json!(1.1);
        assert!(state.input(true, &movement).is_none());
        let mut note = json!({"displayId":"2","type":"text","seq":4,"text":"中文 🌿"});
        assert!(matches!(state.input(false,&note),Some(Input::Text(t)) if t=="中文 🌿"));
        note["seq"] = json!(5);
        note["text"] = json!("🌿".repeat(129));
        assert!(state.input(false, &note).is_none());
        let reset = json!({"displayId":"2","seq":5,"kind":"control","action":"release-input"});
        assert!(matches!(state.input(false, &reset), Some(Input::Release)));
        movement["seq"] = json!(4);
        movement["x"] = json!(0.5);
        assert!(state.input(true, &movement).is_none());
    }
}
