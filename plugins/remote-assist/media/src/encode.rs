use super::*;

pub struct Encoder {
    transform: Transform,
    events: IMFMediaEventGenerator,
    control: ICodecAPI,
    convert: Convert,
    duplicate: Option<IDXGIOutputDuplication>,
    source: ID3D11Texture2D,
    gpu: Gpu,
    output: (u32, u32),
    time: i64,
    duration: i64,
    need: bool,
    have: bool,
    captured: bool,
    pending: u32,
    last: Instant,
    _platform: Platform,
}

impl Encoder {
    pub fn desktop(
        codec: Codec,
        display: (u32, i32, i32, u32, u32),
        output: (u32, u32),
        fps: u8,
        bps: u32,
    ) -> Result<Self> {
        let platform = Platform::start()?;
        let (id, x, y, w, h) = display;
        let (gpu, dup) = Gpu::duplicate(id, x, y, w, h)?;
        Self::open(platform, gpu, Some(dup), codec, (w, h), output, fps, bps)
    }

    // In-memory BGRA input for the isolated loopback tests. Never opens a display.
    pub fn from_bgra(
        codec: Codec,
        output: (u32, u32),
        fps: u8,
        bps: u32,
        pixels: &[u8],
    ) -> Result<Self> {
        let platform = Platform::start()?;
        let gpu = Gpu::open(None)?;
        let mut encoder = Self::open(platform, gpu, None, codec, output, output, fps, bps)?;
        encoder.upload(pixels)?;
        Ok(encoder)
    }
    pub fn patch(&mut self, x: u32, y: u32, w: u32, h: u32, pixels: &[u8]) -> Result<()> {
        ensure!(
            self.duplicate.is_none()
                && w > 0
                && h > 0
                && x.checked_add(w).is_some_and(|n| n <= self.output.0)
                && y.checked_add(h).is_some_and(|n| n <= self.output.1)
                && pixels.len() == (w * h * 4) as usize
        );
        let rect = D3D11_BOX {
            left: x,
            right: x + w,
            top: y,
            bottom: y + h,
            front: 0,
            back: 1,
        };
        unsafe {
            self.gpu.ctx.UpdateSubresource(
                &self.source,
                0,
                Some(&rect),
                pixels.as_ptr().cast(),
                w * 4,
                0,
            );
        }
        Ok(())
    }
    pub fn upload(&mut self, pixels: &[u8]) -> Result<()> {
        ensure!(
            self.duplicate.is_none()
                && pixels.len() == self.output.0 as usize * self.output.1 as usize * 4,
            "invalid BGRA source"
        );
        unsafe {
            self.gpu.ctx.UpdateSubresource(
                &self.source,
                0,
                None,
                pixels.as_ptr().cast(),
                self.output.0 * 4,
                0,
            );
        }
        self.captured = true;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn open(
        platform: Platform,
        gpu: Gpu,
        duplicate: Option<IDXGIOutputDuplication>,
        codec: Codec,
        input: (u32, u32),
        output: (u32, u32),
        fps: u8,
        bps: u32,
    ) -> Result<Self> {
        ensure!(
            valid_size(output.0, output.1) && (5..=60).contains(&fps),
            "invalid dimensions or frame rate"
        );
        let source = gpu.texture(input, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
        let convert = Convert::new(&gpu, input, output, fps)?;
        let mut failure = anyhow::anyhow!("no hardware encoder");
        for active in enumerate(codec, true)? {
            let setup = || -> Result<_> {
                unsafe {
                    let t =
                        Transform::open(active, &gpu, true).context("activate hardware encoder")?;
                    let events = t.mft.cast::<IMFMediaEventGenerator>()?;
                    let control = t.mft.cast::<ICodecAPI>()?;
                    let _ = control.SetValue(&CODECAPI_AVLowLatencyMode, &true.into());
                    let _ = control.SetValue(
                        &CODECAPI_AVScenarioInfo,
                        &VARIANT::from(eAVScenarioInfo_DisplayRemoting.0 as u32),
                    );
                    let _ = control
                        .SetValue(&CODECAPI_AVEncCommonRateControlMode, &VARIANT::from(0u32));
                    let _ = control
                        .SetValue(&CODECAPI_AVEncMPVDefaultBPictureCount, &VARIANT::from(0u32));
                    let _ = control.SetValue(
                        &CODECAPI_AVEncMPVGOPSize,
                        &VARIANT::from(u32::from(fps) * 2),
                    );
                    let ty = video(codec.format(), output, fps)?;
                    ty.SetUINT32(&MF_MT_AVG_BITRATE, bps)?;
                    let profile = match codec {
                        Codec::Avc => eAVEncH264VProfile_Main.0,
                        Codec::Hevc => eAVEncH265VProfile_Main_420_8.0,
                    };
                    ty.SetUINT32(&MF_MT_MPEG2_PROFILE, profile as u32)?;
                    t.mft
                        .SetOutputType(0, &ty, 0)
                        .context("set compressed format")?;
                    t.mft
                        .SetInputType(0, &video(MFVideoFormat_NV12, output, fps)?, 0)
                        .context("set NV12")?;
                    t.start()?;
                    Ok((t, events, control))
                }
            };
            match setup() {
                Ok((transform, events, control)) => {
                    return Ok(Self {
                        transform,
                        events,
                        control,
                        convert,
                        duplicate,
                        source,
                        gpu,
                        output,
                        time: 0,
                        duration: 10_000_000 / i64::from(fps),
                        need: false,
                        have: false,
                        captured: false,
                        pending: 0,
                        last: Instant::now(),
                        _platform: platform,
                    })
                }
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }

    pub fn bitrate(&self, bps: u32) -> Result<()> {
        unsafe {
            self.control
                .SetValue(&CODECAPI_AVEncCommonMeanBitRate, &bps.into())?;
        }
        Ok(())
    }

    fn capture(&mut self, force: bool) -> Result<bool> {
        let Some(dup) = &self.duplicate else {
            return Ok(true);
        };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        unsafe {
            match dup.AcquireNextFrame(0, &mut info, &mut resource) {
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(force && self.captured),
                r => r?,
            }
            let copy = || -> Result<()> {
                if info.LastPresentTime != 0 || !self.captured {
                    let tex = resource
                        .context("empty DXGI output")?
                        .cast::<ID3D11Texture2D>()?;
                    self.gpu.ctx.CopyResource(&self.source, &tex);
                }
                Ok(())
            };
            let result = copy();
            dup.ReleaseFrame()?;
            result?;
        }
        let changed = info.LastPresentTime != 0 || !self.captured;
        self.captured = true;
        Ok(changed || force)
    }
    fn events(&mut self) -> Result<()> {
        unsafe {
            for _ in 0..16 {
                let event = match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    r => r?,
                };
                event.GetStatus()?.ok()?;
                let kind = MF_EVENT_TYPE(event.GetType()? as i32);
                if kind == METransformNeedInput {
                    self.need = true;
                }
                if kind == METransformHaveOutput {
                    self.have = true;
                    break;
                }
                if self.need {
                    break;
                }
            }
        }
        Ok(())
    }
    fn submit(&mut self, force: bool) -> Result<()> {
        // Each input remains owned by the asynchronous encoder until it releases the sample.
        let texture = self.gpu.texture(self.output, DXGI_FORMAT_NV12, false)?;
        self.convert.blit(&self.gpu, &self.source, 0, &texture)?;
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &texture, 0, false)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.time)?;
            sample.SetSampleDuration(self.duration)?;
            if force {
                let _ = self
                    .control
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
            self.transform
                .mft
                .ProcessInput(0, &sample, 0)
                .context("hardware input")?;
        }
        self.last = Instant::now();
        self.need = false;
        self.pending += 1;
        self.time += self.duration;
        Ok(())
    }
    pub fn encode(&mut self, key: bool) -> Result<Option<Vec<u8>>> {
        let first = self.time == 0;
        let force = first || key || self.last.elapsed() >= Duration::from_secs(2);
        let start = Instant::now();
        let mut submitted = false;
        loop {
            self.events()?;
            if self.need && !submitted && self.pending < 4 {
                if self.capture(force)? {
                    self.submit(force)?;
                } else if self.pending == 0 {
                    return Ok(None);
                }
                // Drain queued output without re-encoding an unchanged desktop.
                submitted = true;
            }
            if self.have {
                self.have = false;
                if let Some(sample) = self.transform.output()? {
                    self.pending = self.pending.saturating_sub(1);
                    unsafe {
                        let b = sample.ConvertToContiguousBuffer()?;
                        let n = b.GetCurrentLength()? as usize;
                        ensure!((1..=MAX_FRAME).contains(&n), "oversized encoded frame");
                        let mut ptr = null_mut();
                        b.Lock(&mut ptr, None, None)?;
                        let bytes = std::slice::from_raw_parts(ptr, n).to_vec();
                        b.Unlock()?;
                        return Ok(Some(bytes));
                    }
                }
            }
            if start.elapsed()
                > if first {
                    Duration::from_millis(500)
                } else {
                    Duration::from_millis(16)
                }
            {
                ensure!(
                    self.time > 0
                        && self.pending < 4
                        && self.last.elapsed() < Duration::from_millis(700),
                    "hardware encoder stalled"
                );
                return Ok(None);
            }
            std::thread::sleep(Duration::from_micros(400));
        }
    }
}
