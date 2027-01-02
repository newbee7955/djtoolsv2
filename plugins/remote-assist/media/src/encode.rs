use super::*;

pub struct Encoder {
    transform: Transform,
    events: IMFMediaEventGenerator,
    control: ICodecAPI,
    convert: Convert,
    codec: Codec,
    display: Option<(u32, i32, i32, u32, u32)>,
    duplicate: Option<IDXGIOutputDuplication>,
    source: ID3D11Texture2D,
    gpu: Gpu,
    output: (u32, u32),
    time: i64,
    duration: i64,
    need: u32,
    have: u32,
    captured: bool,
    pending: u32,
    last: Instant,
    waiting_since: Option<Instant>,
    access_lost_since: Option<Instant>,
    headers: Option<Vec<u8>>,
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
        Self::open(
            platform,
            gpu,
            Some(display),
            Some(dup),
            codec,
            (w, h),
            output,
            fps,
            bps,
            false,
        )
    }

    pub fn desktop_baseline(
        codec: Codec,
        display: (u32, i32, i32, u32, u32),
        output: (u32, u32),
        fps: u8,
        bps: u32,
    ) -> Result<Self> {
        let platform = Platform::start()?;
        let (id, x, y, w, h) = display;
        let (gpu, dup) = Gpu::duplicate(id, x, y, w, h)?;
        Self::open(
            platform,
            gpu,
            Some(display),
            Some(dup),
            codec,
            (w, h),
            output,
            fps,
            bps,
            true,
        )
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
        let mut encoder =
            Self::open(platform, gpu, None, None, codec, output, output, fps, bps, false)?;
        encoder.upload(pixels)?;
        Ok(encoder)
    }
    pub fn patch(&mut self, x: u32, y: u32, w: u32, h: u32, pixels: &[u8]) -> Result<()> {
        ensure!(
            self.display.is_none()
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
            self.display.is_none()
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
        display: Option<(u32, i32, i32, u32, u32)>,
        duplicate: Option<IDXGIOutputDuplication>,
        codec: Codec,
        input: (u32, u32),
        output: (u32, u32),
        fps: u8,
        bps: u32,
        baseline: bool,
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
                        &VARIANT::from(u32::from(fps) * 10),
                    );
                    let _ = control.SetValue(
                        &CODECAPI_AVEncCommonBufferSize,
                        &VARIANT::from((bps / 16).clamp(64 * 1024, 1024 * 1024)),
                    );
                    let ty = video(codec.format(), output, fps)?;
                    ty.SetUINT32(&MF_MT_AVG_BITRATE, bps)?;
                    let set_output = if codec == Codec::Avc && baseline {
                        ty.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
                        t.mft.SetOutputType(0, &ty, 0).or_else(|_| {
                            ty.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Main.0 as u32)?;
                            t.mft.SetOutputType(0, &ty, 0)
                        })
                    } else {
                        let profile = match codec {
                            Codec::Avc => eAVEncH264VProfile_Main.0,
                            Codec::Hevc => eAVEncH265VProfile_Main_420_8.0,
                        };
                        ty.SetUINT32(&MF_MT_MPEG2_PROFILE, profile as u32)?;
                        t.mft.SetOutputType(0, &ty, 0)
                    };
                    set_output.context("set compressed format")?;
                    let _ = control.SetValue(&CODECAPI_AVEncCommonMeanBitRate, &VARIANT::from(bps));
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
                        codec,
                        display,
                        duplicate,
                        source,
                        gpu,
                        output,
                        time: 0,
                        duration: 10_000_000 / i64::from(fps),
                        need: 0,
                        have: 0,
                        captured: false,
                        pending: 0,
                        last: Instant::now(),
                        waiting_since: None,
                        access_lost_since: None,
                        headers: None,
                        _platform: platform,
                    });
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

    fn recover_duplication(&mut self) -> Result<bool> {
        let Some((id, x, y, w, h)) = self.display else {
            return Ok(false);
        };
        let since = *self.access_lost_since.get_or_insert_with(Instant::now);
        match self.gpu.duplicate_on(id, x, y, w, h) {
            Ok(dup) => {
                self.duplicate = Some(dup);
                self.access_lost_since = None;
                Ok(true)
            }
            Err(e) => {
                if since.elapsed() >= Duration::from_secs(8) {
                    return Err(e).context("DXGI capture recovery timed out");
                }
                Ok(false)
            }
        }
    }

    fn capture(&mut self, force_capture: bool) -> Result<bool> {
        if self.display.is_none() {
            return Ok(true);
        }
        if self.duplicate.is_none() && !self.recover_duplication()? {
            return Ok(false);
        }
        let Some(dup) = self.duplicate.take() else {
            return Ok(false);
        };
        let timeout_ms = if self.captured { 0 } else { 16 };
        let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
        let mut resource = None;
        let acquired = unsafe { dup.AcquireNextFrame(timeout_ms, &mut info, &mut resource) };
        match acquired {
            Ok(()) => {
                let copy = || -> Result<()> {
                    if info.LastPresentTime != 0 || !self.captured {
                        let tex = resource
                            .context("empty DXGI output")?
                            .cast::<ID3D11Texture2D>()?;
                        unsafe {
                            self.gpu.ctx.CopyResource(&self.source, &tex);
                        }
                    }
                    Ok(())
                };
                let result = copy();
                let released = unsafe { dup.ReleaseFrame() };
                if let Err(e) = released {
                    if e.code() == DXGI_ERROR_ACCESS_LOST
                        || e.code() == DXGI_ERROR_SESSION_DISCONNECTED
                    {
                        drop(dup);
                        let _ = self.recover_duplication()?;
                        return Ok(false);
                    }
                    self.duplicate = Some(dup);
                    return Err(e.into());
                }
                self.duplicate = Some(dup);
                self.access_lost_since = None;
                result?;
                let changed = info.LastPresentTime != 0 || !self.captured;
                self.captured = true;
                Ok(changed || force_capture)
            }
            Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => {
                self.duplicate = Some(dup);
                Ok(force_capture && self.captured)
            }
            Err(e)
                if e.code() == DXGI_ERROR_ACCESS_LOST
                    || e.code() == DXGI_ERROR_SESSION_DISCONNECTED =>
            {
                drop(dup);
                let _ = self.recover_duplication()?;
                Ok(false)
            }
            Err(e) => {
                self.duplicate = Some(dup);
                Err(e.into())
            }
        }
    }
    fn events(&mut self) -> Result<()> {
        unsafe {
            for _ in 0..32 {
                let event = match self.events.GetEvent(MF_EVENT_FLAG_NO_WAIT) {
                    Err(e) if e.code() == MF_E_NO_EVENTS_AVAILABLE => break,
                    r => r?,
                };
                event.GetStatus()?.ok()?;
                let kind = MF_EVENT_TYPE(event.GetType()? as i32);
                if kind == METransformNeedInput {
                    self.need = self.need.saturating_add(1);
                } else if kind == METransformHaveOutput {
                    self.have = self.have.saturating_add(1);
                }
            }
        }
        Ok(())
    }
    fn submit(&mut self, force_keyframe: bool) -> Result<()> {
        // Each input remains owned by the asynchronous encoder until it releases the sample.
        let texture = self.gpu.texture(self.output, DXGI_FORMAT_NV12, false)?;
        self.convert.blit(&self.gpu, &self.source, 0, &texture)?;
        unsafe {
            let buffer = MFCreateDXGISurfaceBuffer(&ID3D11Texture2D::IID, &texture, 0, false)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&buffer)?;
            sample.SetSampleTime(self.time)?;
            sample.SetSampleDuration(self.duration)?;
            if force_keyframe {
                let _ = self
                    .control
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32));
            }
            self.transform
                .mft
                .ProcessInput(0, &sample, 0)
                .context("hardware input")?;
        }
        let now = Instant::now();
        self.last = now;
        if self.waiting_since.is_none() {
            self.waiting_since = Some(now);
        }
        self.need = self.need.saturating_sub(1);
        self.pending += 1;
        self.time += self.duration;
        Ok(())
    }
    pub fn encode(&mut self, key: bool) -> Result<Option<Vec<u8>>> {
        let first = self.time == 0;
        let force_capture = first || key || self.last.elapsed() >= Duration::from_secs(2);
        let force_keyframe = first || key;
        let start = Instant::now();
        let mut submitted = false;
        let mut spins = 0u32;
        loop {
            self.events()?;
            if self.need > 0 && self.pending < 4 {
                if !submitted {
                    if self.capture(force_capture)? {
                        self.submit(force_keyframe)?;
                        submitted = true;
                    } else if self.pending == 0 {
                        return Ok(None);
                    } else if self.captured && self.last.elapsed() >= Duration::from_millis(80) {
                        // Feed the unchanged surface to flush encoders holding a frame internally.
                        self.submit(false)?;
                        submitted = true;
                    }
                } else if first
                    && self.pending < 2
                    && self.captured
                    && start.elapsed() >= Duration::from_millis(20)
                {
                    self.submit(false)?;
                }
            }
            if self.have > 0 {
                self.have = self.have.saturating_sub(1);
                if let Some(sample) = self.transform.output()? {
                    self.pending = self.pending.saturating_sub(1);
                    self.waiting_since = (self.pending > 0).then(Instant::now);
                    unsafe {
                        let b = sample.ConvertToContiguousBuffer()?;
                        let n = b.GetCurrentLength()? as usize;
                        ensure!((1..=MAX_FRAME).contains(&n), "oversized encoded frame");
                        let mut ptr = null_mut();
                        b.Lock(&mut ptr, None, None)?;
                        let mut bytes = std::slice::from_raw_parts(ptr, n).to_vec();
                        b.Unlock()?;
                        if let Some(headers) = nal::parameter_sets(self.codec, &bytes) {
                            self.headers = Some(headers);
                        }
                        if !nal::has_picture(self.codec, &bytes) {
                            continue;
                        }
                        if nal::keyframe(self.codec, &bytes)
                            && !nal::recovery_frame(self.codec, &bytes)
                        {
                            if let Some(headers) = &self.headers {
                                bytes = nal::attach_headers(self.codec, headers, &bytes);
                            }
                        }
                        return Ok(Some(bytes));
                    }
                }
            }
            let wait_limit = if first {
                Duration::from_millis(500)
            } else {
                Duration::from_millis(16)
            };
            if start.elapsed() > wait_limit {
                if !self.captured {
                    return Ok(None);
                }
                let stalled = self.time > 0
                    && (self.pending >= 4 && self.last.elapsed() >= Duration::from_millis(1500)
                        || self
                            .waiting_since
                            .is_some_and(|t| t.elapsed() >= Duration::from_secs(3)));
                ensure!(!stalled, "hardware encoder stalled");
                return Ok(None);
            }
            if start.elapsed() < Duration::from_micros(500) && spins < 8 {
                spins += 1;
                std::thread::yield_now();
            } else {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }
}
