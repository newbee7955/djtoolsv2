use super::*;

pub(super) struct Gpu {
    pub device: ID3D11Device,
    pub ctx: ID3D11DeviceContext,
    video: ID3D11VideoDevice,
    proc_ctx: ID3D11VideoContext,
}

impl Gpu {
    pub fn open(adapter: Option<&IDXGIAdapter>) -> Result<Self> {
        unsafe {
            let (mut device, mut ctx) = (None, None);
            D3D11CreateDevice(
                adapter,
                if adapter.is_some() {
                    D3D_DRIVER_TYPE_UNKNOWN
                } else {
                    D3D_DRIVER_TYPE_HARDWARE
                },
                HMODULE::default(),
                D3D11_CREATE_DEVICE_VIDEO_SUPPORT | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut ctx),
            )?;
            let device = device.context("D3D11 device")?;
            let ctx = ctx.context("D3D11 context")?;
            let _ = ctx
                .cast::<ID3D11Multithread>()?
                .SetMultithreadProtected(true);
            Ok(Self {
                video: device.cast()?,
                proc_ctx: ctx.cast()?,
                device,
                ctx,
            })
        }
    }
    pub fn texture(
        &self,
        (w, h): (u32, u32),
        format: DXGI_FORMAT,
        read: bool,
    ) -> Result<ID3D11Texture2D> {
        let d = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: if read {
                D3D11_USAGE_STAGING
            } else {
                D3D11_USAGE_DEFAULT
            },
            BindFlags: if read {
                0
            } else {
                D3D11_BIND_RENDER_TARGET.0 as u32
            },
            CPUAccessFlags: if read {
                D3D11_CPU_ACCESS_READ.0 as u32
            } else {
                0
            },
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe {
            self.device.CreateTexture2D(&d, None, Some(&mut tex))?;
        }
        tex.context("allocate GPU surface")
    }
    pub fn can_decode(&self, codec: Codec) -> bool {
        let profile = match codec {
            Codec::Avc => D3D11_DECODER_PROFILE_H264_VLD_NOFGT,
            Codec::Hevc => D3D11_DECODER_PROFILE_HEVC_VLD_MAIN,
        };
        unsafe {
            self.video
                .CheckVideoDecoderFormat(&profile, DXGI_FORMAT_NV12)
                .is_ok_and(|v| v.as_bool())
        }
    }
    pub fn duplicate_on(
        &self,
        id: u32,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> Result<IDXGIOutputDuplication> {
        unsafe {
            let adapter = self.device.cast::<IDXGIDevice>()?.GetAdapter()?;
            for o in 0..32 {
                let Ok(output) = adapter.EnumOutputs(o) else {
                    break;
                };
                let d = output.GetDesc()?;
                let r = d.DesktopCoordinates;
                let name = String::from_utf16_lossy(&d.DeviceName);
                if !d.AttachedToDesktop.as_bool()
                    || !name
                        .trim_end_matches('\0')
                        .ends_with(&format!("DISPLAY{id}"))
                    || (r.left, r.top, r.right - r.left, r.bottom - r.top)
                        != (x, y, w as i32, h as i32)
                {
                    continue;
                }
                ensure!(
                    d.Rotation == DXGI_MODE_ROTATION_IDENTITY,
                    "rotated output requires GDI"
                );
                let dup = output
                    .cast::<IDXGIOutput1>()?
                    .DuplicateOutput(&self.device)?;
                return Ok(dup);
            }
        }
        bail!("selected display not found")
    }
    // Match both the physical display and its approved desktop rectangle. Never select the
    // first DXGI output merely because a requested monitor is no longer attached.
    pub fn duplicate(
        id: u32,
        x: i32,
        y: i32,
        w: u32,
        h: u32,
    ) -> Result<(Self, IDXGIOutputDuplication)> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            for a in 0..16 {
                let Ok(adapter) = factory.EnumAdapters1(a) else {
                    break;
                };
                for o in 0..32 {
                    let Ok(output) = adapter.EnumOutputs(o) else {
                        break;
                    };
                    let d = output.GetDesc()?;
                    let r = d.DesktopCoordinates;
                    let name = String::from_utf16_lossy(&d.DeviceName);
                    if !d.AttachedToDesktop.as_bool()
                        || !name
                            .trim_end_matches('\0')
                            .ends_with(&format!("DISPLAY{id}"))
                        || (r.left, r.top, r.right - r.left, r.bottom - r.top)
                            != (x, y, w as i32, h as i32)
                    {
                        continue;
                    }
                    ensure!(
                        d.Rotation == DXGI_MODE_ROTATION_IDENTITY,
                        "rotated output requires GDI"
                    );
                    let gpu = Self::open(Some(&adapter.cast()?))?;
                    let dup = output
                        .cast::<IDXGIOutput1>()?
                        .DuplicateOutput(&gpu.device)?;
                    return Ok((gpu, dup));
                }
            }
        }
        bail!("selected display not found")
    }
}

pub(super) struct Convert {
    config: ID3D11VideoProcessorEnumerator,
    processor: ID3D11VideoProcessor,
}
impl Convert {
    pub fn new(gpu: &Gpu, input: (u32, u32), out: (u32, u32), fps: u8) -> Result<Self> {
        let rate = DXGI_RATIONAL {
            Numerator: fps as u32,
            Denominator: 1,
        };
        let d = D3D11_VIDEO_PROCESSOR_CONTENT_DESC {
            InputFrameFormat: D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE,
            InputFrameRate: rate,
            InputWidth: input.0,
            InputHeight: input.1,
            OutputFrameRate: rate,
            OutputWidth: out.0,
            OutputHeight: out.1,
            Usage: D3D11_VIDEO_USAGE_PLAYBACK_NORMAL,
        };
        unsafe {
            let config = gpu.video.CreateVideoProcessorEnumerator(&d)?;
            let processor = gpu.video.CreateVideoProcessor(&config, 0)?;
            let rect = |size: (u32, u32)| RECT {
                left: 0,
                top: 0,
                right: size.0 as i32,
                bottom: size.1 as i32,
            };
            gpu.proc_ctx
                .VideoProcessorSetStreamSourceRect(&processor, 0, true, Some(&rect(input)));
            gpu.proc_ctx
                .VideoProcessorSetStreamDestRect(&processor, 0, true, Some(&rect(out)));
            gpu.proc_ctx
                .VideoProcessorSetStreamAutoProcessingMode(&processor, 0, false);
            Ok(Self { config, processor })
        }
    }
    pub fn output_view(
        &self,
        gpu: &Gpu,
        out: &ID3D11Texture2D,
    ) -> Result<ID3D11VideoProcessorOutputView> {
        let dst = D3D11_VIDEO_PROCESSOR_OUTPUT_VIEW_DESC {
            ViewDimension: D3D11_VPOV_DIMENSION_TEXTURE2D,
            ..Default::default()
        };
        let mut target = None;
        unsafe {
            gpu.video
                .CreateVideoProcessorOutputView(out, &self.config, &dst, Some(&mut target))?;
        }
        target.context("processor output")
    }
    pub fn blit(
        &self,
        gpu: &Gpu,
        source: &ID3D11Texture2D,
        slice: u32,
        out: &ID3D11Texture2D,
    ) -> Result<()> {
        let target = self.output_view(gpu, out)?;
        self.blit_to_view(gpu, source, slice, &target)
    }
    pub fn blit_to_view(
        &self,
        gpu: &Gpu,
        source: &ID3D11Texture2D,
        slice: u32,
        target: &ID3D11VideoProcessorOutputView,
    ) -> Result<()> {
        unsafe {
            let inp = D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC {
                FourCC: 0,
                ViewDimension: D3D11_VPIV_DIMENSION_TEXTURE2D,
                Anonymous: D3D11_VIDEO_PROCESSOR_INPUT_VIEW_DESC_0 {
                    Texture2D: D3D11_TEX2D_VPIV {
                        MipSlice: 0,
                        ArraySlice: slice,
                    },
                },
            };
            let mut src = None;
            gpu.video
                .CreateVideoProcessorInputView(source, &self.config, &inp, Some(&mut src))?;
            let mut stream = D3D11_VIDEO_PROCESSOR_STREAM {
                Enable: true.into(),
                pInputSurface: ManuallyDrop::new(src),
                ..Default::default()
            };
            let result = gpu.proc_ctx.VideoProcessorBlt(
                &self.processor,
                target,
                0,
                std::slice::from_ref(&stream),
            );
            ManuallyDrop::drop(&mut stream.pInputSurface);
            result?;
            Ok(())
        }
    }
}
