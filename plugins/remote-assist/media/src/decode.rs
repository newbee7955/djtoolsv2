use super::*;

pub struct Decoder {
    transform: Transform,
    convert: Convert,
    bgra: ID3D11Texture2D,
    bgra_view: ID3D11VideoProcessorOutputView,
    staging: ID3D11Texture2D,
    gpu: Gpu,
    size: (u32, u32),
    time: i64,
    buffered: u32,
    _platform: Platform,
}
impl Decoder {
    pub fn new(codec: Codec, size: (u32, u32)) -> Result<Self> {
        let (w, h) = size;
        ensure!(valid_size(w, h), "invalid decoder size");
        let platform = Platform::start()?;
        let gpu = Gpu::open(None)?;
        ensure!(gpu.can_decode(codec), "unsupported D3D11 decoder profile");
        let mut failure = anyhow::anyhow!("no DXVA decoder");
        for active in enumerate(codec, false)? {
            let setup = || -> Result<_> {
                unsafe {
                    let t = Transform::open(active, &gpu, false)?;
                    if let Ok(control) = t.mft.cast::<ICodecAPI>() {
                        let _ = control.SetValue(&CODECAPI_AVLowLatencyMode, &true.into());
                    }
                    let ty = video(codec.format(), size, 60)?;
                    t.mft.SetInputType(0, &ty, 0).context("decoder input")?;
                    nv12(&t, size)?;
                    t.start()?;
                    Ok(t)
                }
            };
            match setup() {
                Ok(transform) => {
                    let convert = Convert::new(&gpu, size, size, 60)?;
                    let bgra = gpu.texture(size, DXGI_FORMAT_B8G8R8A8_UNORM, false)?;
                    let bgra_view = convert.output_view(&gpu, &bgra)?;
                    let staging = gpu.texture(size, DXGI_FORMAT_B8G8R8A8_UNORM, true)?;
                    return Ok(Self {
                        transform,
                        convert,
                        bgra,
                        bgra_view,
                        staging,
                        gpu,
                        size,
                        time: 0,
                        buffered: 0,
                        _platform: platform,
                    });
                }
                Err(e) => failure = e,
            }
        }
        Err(failure)
    }

    pub fn decode(&mut self, bytes: &[u8], key: bool) -> Result<Option<DecodedFrame<'_>>> {
        ensure!(!bytes.is_empty() && bytes.len() <= MAX_FRAME);
        unsafe {
            let b = MFCreateMemoryBuffer(bytes.len() as u32)?;
            let mut ptr = null_mut();
            b.Lock(&mut ptr, None, None)?;
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
            b.Unlock()?;
            b.SetCurrentLength(bytes.len() as u32)?;
            let sample = MFCreateSample()?;
            sample.AddBuffer(&b)?;
            sample.SetSampleTime(self.time)?;
            sample.SetSampleDuration(166667)?;
            if key {
                sample.SetUINT32(&MFSampleExtension_CleanPoint, 1)?;
            }
            self.time += 166667;
            self.transform
                .mft
                .ProcessInput(0, &sample, 0)
                .context("decode frame")?;
            self.buffered += 1;
            let mut latest = None;
            for _ in 0..12 {
                match self.transform.output() {
                    Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => {
                        nv12(&self.transform, self.size)?
                    }
                    Ok(None) => break,
                    Ok(Some(out)) => {
                        self.buffered = self.buffered.saturating_sub(1);
                        latest = Some(out);
                    }
                    Err(e) => return Err(e.into()),
                }
            }
            ensure!(self.buffered < 10, "decoder not producing frames");
            let Some(out) = latest else { return Ok(None) };
            // Requiring an IMFDXGIBuffer avoids silently reporting a CPU path as hardware.
            let b: IMFDXGIBuffer = out
                .GetBufferByIndex(0)?
                .cast()
                .context("no D3D11 decoder surface")?;
            let mut ptr = null_mut();
            b.GetResource(&ID3D11Texture2D::IID, &mut ptr)?;
            let tex = ID3D11Texture2D::from_raw(ptr);
            let sub = b.GetSubresourceIndex()?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            let (w, h) = self.size;
            ensure!(
                desc.Format == DXGI_FORMAT_NV12
                    && desc.Width >= w
                    && desc.Height >= h
                    && desc.Width <= w + 256
                    && desc.Height <= h + 256
                    && sub < desc.ArraySize,
                "unexpected decoder texture"
            );
            self.convert
                .blit_to_view(&self.gpu, &tex, sub, &self.bgra_view)?;
            self.gpu.ctx.CopyResource(&self.staging, &self.bgra);
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            self.gpu
                .ctx
                .Map(&self.staging, 0, D3D11_MAP_READ, 0, Some(&mut map))?;
            let frame = DecodedFrame { decoder: self, map };
            ensure!(
                !frame.map.pData.is_null() && frame.map.RowPitch >= w * 4,
                "invalid video pitch"
            );
            Ok(Some(frame))
        }
    }
}

// Keep the staging resource mapped just long enough to copy rows directly
// to the caller's surface. Never expose the padding or a slice across unmap.
pub struct DecodedFrame<'a> {
    decoder: &'a mut Decoder,
    map: D3D11_MAPPED_SUBRESOURCE,
}
impl DecodedFrame<'_> {
    pub fn copy_to(&self, pixels: &mut [u8]) {
        let (w, h) = self.decoder.size;
        let row = w as usize * 4;
        let pitch = self.map.RowPitch as usize;
        assert_eq!(pixels.len(), row * h as usize);
        unsafe {
            let src = self.map.pData.cast::<u8>();
            if pitch == row {
                std::ptr::copy_nonoverlapping(src, pixels.as_mut_ptr(), pixels.len());
            } else {
                for (i, dst) in pixels.chunks_exact_mut(row).enumerate() {
                    std::ptr::copy_nonoverlapping(src.add(i * pitch), dst.as_mut_ptr(), row);
                }
            }
        }
    }
}
impl Drop for DecodedFrame<'_> {
    fn drop(&mut self) {
        unsafe { self.decoder.gpu.ctx.Unmap(&self.decoder.staging, 0) }
    }
}
fn nv12(t: &Transform, (w, h): (u32, u32)) -> Result<()> {
    unsafe {
        for n in 0..32 {
            let ty = t.mft.GetOutputAvailableType(0, n)?;
            if ty.GetGUID(&MF_MT_SUBTYPE)? == MFVideoFormat_NV12 {
                let size = ty.GetUINT64(&MF_MT_FRAME_SIZE)?;
                let (width, height) = ((size >> 32) as u32, size as u32);
                ensure!(
                    (w..=w + 256).contains(&width) && (h..=h + 256).contains(&height),
                    "decoder size changed"
                );
                t.mft
                    .SetOutputType(0, &ty, 0)
                    .context("set decoder NV12 output")?;
                return Ok(());
            }
        }
    }
    bail!("no NV12 output")
}
