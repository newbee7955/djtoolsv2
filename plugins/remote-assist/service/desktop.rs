//! Negotiation is scoped to the signed request and acceptance. No device
//! discovery before the user connects, no screen access before approval.
use super::*;
pub(super) fn capabilities(mode: VideoMode, encode: bool) -> Vec<&'static str> {
    if mode == VideoMode::Jpeg {
        return vec![];
    }
    // The caller may already be an STA. Never change its COM apartment.
    std::thread::Builder::new()
        .name("desktop-capabilities".into())
        .spawn(move || {
            let mut list = Vec::new();
            if mode == VideoMode::H265 && dj_assist_video::available(Codec::Hevc, encode) {
                list.push("hevc")
            }
            if dj_assist_video::available(Codec::Avc, encode) {
                list.push("avc")
            }
            list
        })
        .ok()
        .and_then(|t| t.join().ok())
        .unwrap_or_default()
}
pub(super) fn choose(offer: &Value, local: &[&str]) -> Option<Codec> {
    let options = offer.as_array()?;
    if options.len() > 2 {
        return None;
    }
    options.iter().filter_map(Value::as_str).find_map(|s| {
        if !local.contains(&s) {
            return None;
        }
        match s {
            "avc" => Some(Codec::Avc),
            "hevc" => Some(Codec::Hevc),
            _ => None,
        }
    })
}
pub(super) fn id(codec: Codec) -> &'static str {
    if codec == Codec::Hevc {
        "hevc"
    } else {
        "avc"
    }
}
impl Service {
    pub(super) fn stream_quality(&mut self, fps: u8, quality: u8, fast: bool) {
        let fps = self.session_fps(fps);
        let quality = self.session_quality(quality);
        if self.video.is_some() && (fps, quality) != (self.view.fps, self.view.quality) {
            if let Some(camera) = &mut self.camera {
                camera.generation = camera.generation.wrapping_add(1);
                camera.last = Instant::now();
            }
            self.adaptation.force = true;
        }
        self.view.fps = fps;
        self.view.quality = quality;
        self.view.fast = fast;
    }
    pub(super) fn session_fps(&self, fps: u8) -> u8 {
        let capped = if self.view.session.is_empty() {
            self.cfg.codec == VideoMode::Jpeg
        } else {
            self.video.is_none() && !(self.view.mobile && self.mobile.hardware)
        };
        if capped {
            fps.min(30)
        } else {
            fps
        }
    }
    pub(super) fn fallback(&mut self, notify: bool) -> Result<()> {
        self.fallback_with(notify, "")
    }
    pub(super) fn fallback_with(&mut self, notify: bool, reason: &str) -> Result<()> {
        if self.video.take().is_none() {
            return Ok(());
        }
        // Revoke the old picture immediately, even if the first JPEG has
        // the same dimensions or the viewer has a decode job outstanding.
        self.view.stream_id = self.view.stream_id.wrapping_add(1);
        self.view.frame = None;
        self.view.width = 0;
        self.view.height = 0;
        self.view.cursor.clear();
        self.view.pointer = (0, 0);
        if let Some(held) = &mut self.held {
            held.release();
        }
        if !self.view.sharing && self.active_control() {
            self.control(Control::Input(vec![Input::Release]))?;
        }
        self.view.fps = self.view.fps.min(30);
        self.view.media = "JPEG · 兼容模式".into();
        let detail = reason.trim();
        self.view.message = if detail.is_empty() {
            "硬件视频不可用，已切换为 JPEG，最高 30 帧".into()
        } else {
            format!("硬件视频不可用（{detail}），已切换为 JPEG，最高 30 帧")
        };
        self.send(Command::DisableVideo(self.view.session.clone()))?;
        if self.view.sharing {
            self.camera = None;
            ensure!(self.alive() && self.visible.is_some(), "共享提示不可见");
            self.camera = Some(screen::Camera::start(
                screen::find(&self.view.display)?,
                None,
                self.extended,
                PathBuf::new(),
                self.wake.clone(),
            )?);
        }
        if notify {
            self.control(Control::Fallback)?;
        }
        Ok(())
    }
}

pub(super) struct Rate {
    pub force: bool,
    percent: u32,
    last: Instant,
    rtt_last: Instant,
    min_rtt: Option<u128>,
    pub received: Option<Instant>,
    pub offered: Vec<&'static str>,
}
impl Default for Rate {
    fn default() -> Self {
        let old = Instant::now() - Duration::from_secs(2);
        Self {
            force: true,
            percent: 100,
            last: old,
            rtt_last: old,
            min_rtt: None,
            received: None,
            offered: vec![],
        }
    }
}
impl Rate {
    pub fn feedback(&mut self, key: bool, loss: u8) {
        // PLI/FIR is independent of bitrate throttling. The capture queue
        // consumes this flag only when it accepts a request.
        self.force |= key;
        if self.last.elapsed() < Duration::from_millis(500) {
            return;
        }
        if key || loss >= 12 {
            self.percent = (self.percent * 3 / 4).max(15);
            self.last = Instant::now();
        } else if loss < 3 && self.last.elapsed() >= Duration::from_secs(2) {
            self.percent = (self.percent + 8).min(100);
            self.last = Instant::now();
        }
    }
    pub fn observe_rtt(&mut self, rtt_ms: u128) {
        let base = match self.min_rtt {
            Some(prev) => prev.min(rtt_ms),
            None => rtt_ms,
        };
        self.min_rtt = Some(base);
        if rtt_ms > base.saturating_add(120) && rtt_ms > 180 {
            if self.rtt_last.elapsed() >= Duration::from_secs(1) {
                self.percent = (self.percent * 4 / 5).max(15);
                self.rtt_last = Instant::now();
            }
        } else if self.percent < 100
            && rtt_ms <= base.saturating_add(40)
            && self.last.elapsed() >= Duration::from_secs(2)
            && self.rtt_last.elapsed() >= Duration::from_secs(2)
        {
            self.percent = (self.percent + 6).min(100);
            self.rtt_last = Instant::now();
        }
    }
    pub fn bps(&self, tier: u8, fps: u8, codec: Option<Codec>) -> u32 {
        let kbps = match tier {
            0 => 2200,
            1 => 4000,
            3 => 14000,
            4 => 28000,
            _ => 8000,
        };
        let scale = if codec == Some(Codec::Hevc) { 80 } else { 100 };
        (kbps * (60 + u32::from(fps) * 2 / 3) / 100 * scale / 100 * self.percent / 100).max(500)
            * 1000
    }
    pub fn bps_for(&self, size: (u32, u32), fps: u8, codec: Option<Codec>, relayed: bool) -> u32 {
        let pixels = size.0.saturating_mul(size.1);
        let kbps = if relayed {
            if pixels <= 960 * 540 {
                1500
            } else if pixels <= 1280 * 720 {
                2200
            } else if pixels <= 1920 * 1080 {
                3200
            } else if pixels <= 2560 * 1440 {
                5000
            } else {
                7000
            }
        } else if pixels <= 960 * 540 {
            2200
        } else if pixels <= 1280 * 720 {
            4000
        } else if pixels <= 1920 * 1080 {
            8000
        } else if pixels <= 2560 * 1440 {
            14000
        } else {
            28000
        };
        let scale = if codec == Some(Codec::Hevc) { 80 } else { 100 };
        (kbps * (60 + u32::from(fps) * 2 / 3) / 100 * scale / 100 * self.percent / 100).max(400)
            * 1000
    }
    pub fn jpeg_quality(&self, tier: u8, relayed: bool, rtt_ms: Option<u128>) -> u8 {
        let base = match tier {
            0 => 46,
            1 => 66,
            _ => 82,
        };
        let rtt = rtt_ms.unwrap_or(0);
        let cap = if rtt > 320 {
            34
        } else if rtt > 180 {
            46
        } else if relayed {
            if rtt > 110 {
                50
            } else {
                60
            }
        } else {
            base
        };
        base.min(cap)
    }
    pub fn jpeg_fps(&self, fps: u8, relayed: bool, rtt_ms: Option<u128>) -> u8 {
        let fps = fps.clamp(5, 30);
        let rtt = rtt_ms.unwrap_or(0);
        let cap = if rtt > 320 {
            10
        } else if rtt > 180 {
            15
        } else if relayed {
            if rtt > 110 {
                15
            } else {
                20
            }
        } else {
            30
        };
        fps.min(cap)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keyframe_requests_after_report_do_not_wait_for_rate_adjustment() {
        let mut rate = Rate::default();
        rate.force = false;
        rate.feedback(false, 0);
        rate.feedback(true, 0);
        rate.feedback(true, 0);
        assert!(rate.force);
        assert_eq!(rate.percent, 100);
    }

    #[test]
    fn negotiated_video_and_adaptation() {
        assert_eq!(choose(&Value::Null, &["avc"]), None);
        assert_eq!(choose(&json!(["hevc", "avc"]), &["avc"]), Some(Codec::Avc));
        assert_eq!(
            choose(&json!(["hevc", "avc"]), &["hevc", "avc"]),
            Some(Codec::Hevc)
        );
        assert_eq!(choose(&json!(["avc"]), &[]), None);
        let mut rate = Rate::default();
        rate.force = false;
        assert_eq!(rate.bps(2, 60, Some(Codec::Avc)), 8_000_000);
        rate.feedback(true, 0);
        assert!(rate.force);
        assert_eq!(rate.bps(2, 60, Some(Codec::Avc)), 6_000_000);
        for _ in 0..9 {
            rate.last -= Duration::from_secs(2);
            rate.feedback(false, 255);
        }
        assert_eq!(rate.bps(2, 60, Some(Codec::Avc)), 1_200_000);
        rate.last -= Duration::from_secs(3);
        rate.feedback(false, 0);
        assert!(rate.bps(2, 60, Some(Codec::Avc)) > 1_200_000);
    }

    #[test]
    fn bps_for_uses_actual_size_and_relay_cap() {
        let rate = Rate::default();
        // Selecting 4K tier on a 1080p screen must still budget for 1080p.
        assert_eq!(
            rate.bps_for((1920, 1080), 30, Some(Codec::Avc), false),
            6_400_000
        );
        assert_eq!(
            rate.bps_for((1920, 1080), 30, Some(Codec::Avc), true),
            2_560_000
        );
        assert!(
            rate.bps_for((3840, 2160), 60, Some(Codec::Avc), true)
                < rate.bps_for((3840, 2160), 60, Some(Codec::Avc), false)
        );
        assert_eq!(
            rate.bps_for((1920, 1080), 30, Some(Codec::Hevc), true),
            2_048_000
        );
    }

    #[test]
    fn rtt_congestion_backs_off_and_recovers() {
        let mut rate = Rate::default();
        rate.observe_rtt(50);
        assert_eq!(rate.percent, 100);
        // Elevated queueing delay cuts bitrate after the 1s cooldown.
        rate.observe_rtt(300);
        assert_eq!(rate.percent, 80);
        // Immediate repeat inside 1s does not double-drop.
        rate.observe_rtt(350);
        assert_eq!(rate.percent, 80);
        // After returning near min_rtt and cooling down, rate recovers gently.
        rate.last -= Duration::from_secs(3);
        rate.rtt_last -= Duration::from_secs(3);
        rate.observe_rtt(60);
        assert_eq!(rate.percent, 86);
    }

    #[test]
    fn jpeg_throttles_on_relay_and_high_rtt() {
        let rate = Rate::default();
        assert_eq!(rate.jpeg_quality(2, false, Some(20)), 82);
        assert_eq!(rate.jpeg_fps(30, false, Some(20)), 30);
        assert_eq!(rate.jpeg_quality(2, true, Some(60)), 60);
        assert_eq!(rate.jpeg_fps(30, true, Some(60)), 20);
        assert_eq!(rate.jpeg_quality(2, true, Some(220)), 46);
        assert_eq!(rate.jpeg_fps(30, true, Some(220)), 15);
        assert_eq!(rate.jpeg_quality(2, true, Some(540)), 34);
        assert_eq!(rate.jpeg_fps(30, true, Some(540)), 10);
        assert_eq!(rate.jpeg_quality(0, true, Some(60)), 46);
        assert_eq!(rate.jpeg_fps(10, true, Some(540)), 10);
    }

    #[test]
    fn fallback_with_includes_reason_and_releases_video() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut s = Service::new(dir.path())?;
        let (tx, _outgoing) = tokio::sync::mpsc::channel(16);
        let (_sink, rx) = tokio::sync::mpsc::channel(1);
        s.link = Some(wire::Link { tx, rx });
        s.view.session = "fallback-reason".into();
        s.view.phase = "connected".into();
        s.video = Some(Codec::Avc);
        s.fallback_with(false, "编码超时")?;
        assert!(s.video.is_none());
        assert_eq!(s.view.media, "JPEG · 兼容模式");
        assert!(s.view.message.contains("编码超时"));
        Ok(())
    }
}
