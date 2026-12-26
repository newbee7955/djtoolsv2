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
            self.video.is_none() || self.view.mobile
        };
        if capped {
            fps.min(30)
        } else {
            fps
        }
    }
    pub(super) fn fallback(&mut self, notify: bool) -> Result<()> {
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
        self.view.message = "硬件视频不可用，已切换为 JPEG，最高 30 帧".into();
        self.send(Command::DisableVideo(self.view.session.clone()))?;
        if self.view.sharing {
            self.camera = None;
            ensure!(self.alive() && self.visible.is_some(), "共享提示不可见");
            self.camera = Some(screen::Camera::start(
                screen::find(&self.view.display)?,
                None,
                self.extended,
                PathBuf::new(),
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
    pub received: Option<Instant>,
    pub offered: Vec<&'static str>,
}
impl Default for Rate {
    fn default() -> Self {
        Self {
            force: true,
            percent: 100,
            last: Instant::now() - Duration::from_secs(2),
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
            self.percent = (self.percent * 3 / 4).max(25);
            self.last = Instant::now();
        } else if loss < 3 && self.last.elapsed() >= Duration::from_secs(2) {
            self.percent = (self.percent + 8).min(100);
            self.last = Instant::now();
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
        assert_eq!(rate.bps(2, 60, Some(Codec::Avc)), 2_000_000);
        rate.last -= Duration::from_secs(3);
        rate.feedback(false, 0);
        assert!(rate.bps(2, 60, Some(Codec::Avc)) > 2_000_000);
    }
}
