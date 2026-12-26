use super::*;
#[derive(Serialize, Deserialize)]
pub(super) enum Control {
    Chat(String),
    Input(Vec<Input>),
    Quality(u8, u8, bool),
    Fallback,
    Cursor(String, u16, u16),
    Notice(String),
    Ping(u64),
    Pong(u64),
}
pub(super) struct Meter {
    start: Instant,
    last: Instant,
    ping: Instant,
    delay: Option<u128>,
    bytes: u64,
    frames: u32,
    cost: u128,
}
impl Meter {
    pub fn new() -> Self {
        let t = Instant::now();
        Self {
            start: t,
            last: t,
            ping: t,
            delay: None,
            bytes: 0,
            frames: 0,
            cost: 0,
        }
    }
    pub fn count(&mut self, n: usize) {
        self.bytes += n as u64;
        self.frames += 1
    }
}
impl Service {
    pub(super) fn control(&self, cmd: Control) -> Result<()> {
        let bytes = serde_json::to_vec(&cmd)?;
        ensure!(bytes.len() <= 16 * 1024, "消息过长");
        self.send(Command::Data(
            self.view.session.clone(),
            wire::CONTROL,
            bytes,
        ))
    }
    pub(super) fn chat(&mut self, who: &str, text: &str) {
        let messages = &mut self.view.chat;
        if messages.len() >= 100 {
            messages.remove(0);
        }
        messages.push(format!("{who} · {text}"));
    }
    pub(super) fn receive_frame(&mut self, bytes: Vec<u8>) -> Result<()> {
        ensure!(
            bytes.len() <= rtc::LIMIT && bytes.starts_with(&[0xff, 0xd8]),
            "无效画面"
        );
        let (w, h) =
            image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Jpeg)
                .into_dimensions()?;
        ensure!(
            (1..=3840).contains(&w) && (1..=3840).contains(&h) && w * h <= 3840 * 2160,
            "超出画面上限"
        );
        self.view.width = w;
        self.view.height = h;
        self.view.frame = Some(STANDARD.encode(bytes));
        Ok(())
    }
    pub(super) fn receive_control(&mut self, data: &[u8]) -> Result<()> {
        ensure!(data.len() <= 16 * 1024, "消息过长");
        match serde_json::from_slice::<Control>(data)? {
            Control::Chat(text) if self.active_control() && text.len() <= 4096 => {
                self.chat("伙伴", &text)
            }
            Control::Input(events)
                if self.view.sharing && self.active_control() && self.visible.is_some() =>
            {
                let a = screen::find(&self.view.display)?;
                if let Some(h) = self.held.as_mut() {
                    if let Err(e) = h.apply(a, events) {
                        h.release();
                        self.view.message = e.to_string();
                        let _ = self.control(Control::Notice(e.to_string()));
                    }
                }
            }
            Control::Notice(s) if !self.view.sharing && s.len() <= 256 => {
                self.view.message = format!("伙伴端 · {s}")
            }
            Control::Cursor(s, x, y) if !self.view.sharing && s.len() < 64 => {
                self.view.cursor = s;
                self.view.pointer = (x, y)
            }
            Control::Quality(fps, q, fast) if !self.view.mobile && rates(fps, q) => {
                self.stream_quality(fps, q, fast);
            }
            Control::Fallback if !self.view.mobile => self.fallback(false)?,
            Control::Ping(t) => self.control(Control::Pong(t))?,
            Control::Pong(t)
                if self.meter.ping.duration_since(self.meter.start).as_micros() == t as u128 =>
            {
                self.meter.delay = Some(self.meter.ping.elapsed().as_millis())
            }
            _ => {}
        }
        Ok(())
    }
    pub(super) fn video_expired(&self) -> bool {
        !self.view.sharing
            && self.video.is_some()
            && self.adaptation.received.unwrap_or(self.since).elapsed() > Duration::from_secs(6)
    }
    pub(super) fn tick(&mut self) -> Result<()> {
        if self.video_expired() {
            self.fallback(true)?;
        }
        let sid = self.view.session.clone();
        let tx = &self.link.as_ref().context("协助已断开")?.tx;
        if self.active_control() {
            self.transfers.poll(&mut self.view, |lane, bytes| {
                tx.capacity() > 16 && tx.try_send(Command::Data(sid.clone(), lane, bytes)).is_ok()
            })?;
        }
        if let Some(camera) = &mut self.camera {
            let bps = self
                .adaptation
                .bps(self.view.quality, self.view.fps, self.video);
            if let Some(h) = self.held.as_mut() {
                h.local();
            }
            let frame = match camera.result.try_recv() {
                Ok((generation, _)) if generation != camera.generation => None,
                Ok((_, Err(e))) if self.video.is_some() => {
                    #[cfg(test)]
                    eprintln!("encoder: {e:#}");
                    let _ = e;
                    // Some hardware profiles permit UHD only at 30 Hz.
                    if self.view.fps > 30 && self.view.quality == 4 {
                        self.stream_quality(30, 4, self.view.fast);
                        self.view.message = "当前设备以 4K 30 帧重试".into();
                        return self.control(Control::Quality(30, 4, self.view.fast));
                    }
                    return self.fallback(true);
                }
                Ok((_, f)) => Some(f?),
                Err(mpsc::TryRecvError::Empty) => None,
                Err(_) => bail!("屏幕采集已停止"),
            };
            // The low-latency preset lets only one frame wait behind a
            // blocked transport. A slower link can never accumulate a video backlog.
            let reserve = if self.view.fast { 127 } else { 124 };
            if tx.capacity() >= reserve {
                if camera.request(
                    self.view.quality,
                    self.view.fps,
                    self.mobile.keyframe || (self.video.is_some() && self.adaptation.force),
                    self.video,
                    bps,
                ) {
                    self.adaptation.force = false;
                    self.mobile.keyframe = false;
                }
            }
            if let Some(f) = frame {
                self.meter.cost = f.cost;
                if let Some(bytes) = f.bytes {
                    let n = bytes.len();
                    if tx.capacity() >= reserve
                        && tx
                            .try_send(Command::Data(self.view.session.clone(), wire::VIDEO, bytes))
                            .is_ok()
                    {
                        self.meter.count(n);
                        if let Some(c) = self.video {
                            self.view.media =
                                format!("{} · 硬件编码 · {:.1} Mbps", c.name(), bps as f32 / 1e6);
                        }
                    } else if self.video.is_some() {
                        self.adaptation.force = true;
                        self.adaptation.feedback(true, 255);
                    }
                }
                if !self.view.mobile && f.cursor != camera.last_cursor {
                    camera.last_cursor = f.cursor.clone();
                    self.control(Control::Cursor(f.cursor.0, f.cursor.1, f.cursor.2))?;
                }
            }
        }
        if self.meter.last.elapsed() >= Duration::from_secs(1) {
            let m = &mut self.meter;
            let seconds = m.last.elapsed().as_secs_f64();
            let delay = m
                .delay
                .map_or_else(|| "测量中".into(), |n| format!("{n} ms"));
            let cost = if self.view.sharing {
                format!(" · 采集编码 {} ms", m.cost)
            } else {
                String::new()
            };
            let timing = if self.view.mobile {
                String::new()
            } else {
                format!(" · 往返 {delay}")
            };
            self.view.stats = format!(
                "更新 {:.1} fps · {:.0} KiB/s{timing}{cost}",
                m.frames as f64 / seconds,
                m.bytes as f64 / seconds / 1024.
            );
            m.last = Instant::now();
            m.bytes = 0;
            m.frames = 0;
            m.ping = m.last;
            let stamp = m.ping.duration_since(m.start).as_micros() as u64;
            if !self.view.mobile {
                self.control(Control::Ping(stamp))?;
            }
        }
        Ok(())
    }
}
