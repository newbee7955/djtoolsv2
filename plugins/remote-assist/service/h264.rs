//! Thread-local, synchronous Windows software encoder. Input is tightly packed top-down BGR.
use super::*;
use std::mem::{ManuallyDrop, MaybeUninit};
use windows::{
    core::{Interface, GUID},
    Win32::{
        Media::MediaFoundation::*,
        System::{Com::*, Variant::VARIANT},
    },
};

struct Platform;
impl Platform {
    fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(err) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(err.into());
            }
        }
        Ok(Self)
    }
}
impl Drop for Platform {
    fn drop(&mut self) {
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub(super) struct Encoder {
    transform: IMFTransform,
    codec: ICodecAPI,
    output: IMFSample,
    width: usize,
    pixels: usize,
    time: i64,
    duration: i64,
    // Fields drop in declaration order. Release every COM object before shutdown.
    _platform: Platform,
}

impl Encoder {
    pub(super) fn new(w: u32, h: u32, fps: u8, bps: u32) -> Result<Self> {
        ensure!(
            w > 0 && h > 0 && w <= 4096 && h <= 4096 && (w | h) & 1 == 0 && fps > 0,
            "无效的视频尺寸或帧率"
        );
        let platform = Platform::start()?;
        let pixels = w * h;
        unsafe {
            let transform: IMFTransform =
                CoCreateInstance(&CMSH264EncoderMFT, None, CLSCTX_INPROC_SERVER)
                    .context("无法创建 Windows H.264 编码器")?;
            let codec: ICodecAPI = transform.cast()?;
            codec.SetValue(&CODECAPI_AVLowLatencyMode, &VARIANT::from(true))?;
            let video = |format: &GUID| -> Result<IMFMediaType> {
                let ty = MFCreateMediaType()?;
                ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                ty.SetGUID(&MF_MT_SUBTYPE, format)?;
                ty.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
                ty.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)?;
                ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
                ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
                Ok(ty)
            };
            // Microsoft H.264 MFT requires output negotiation before input.
            let compressed = video(&MFVideoFormat_H264)?;
            let bitrate = bps.clamp(256_000, 8_000_000);
            compressed.SetUINT32(&MF_MT_AVG_BITRATE, bitrate)?;
            compressed.SetUINT32(&MF_MT_MPEG2_PROFILE, eAVEncH264VProfile_Base.0 as u32)?;
            transform
                .SetOutputType(0, &compressed, 0)
                .context("无法设置 H.264 输出格式")?;
            transform
                .SetInputType(0, &video(&MFVideoFormat_NV12)?, 0)
                .context("无法设置 NV12 输入格式")?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            transform.ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
            let output = MFCreateSample()?;
            output.AddBuffer(&MFCreateMemoryBuffer(
                transform.GetOutputStreamInfo(0)?.cbSize,
            )?)?;
            Ok(Self {
                transform,
                codec,
                output,
                width: w as usize,
                pixels: pixels as usize,
                time: 0,
                duration: 10_000_000 / i64::from(fps),
                _platform: platform,
            })
        }
    }

    pub(super) fn set_bitrate(&self, bps: u32) {
        unsafe {
            let _ = self.codec.SetValue(
                &CODECAPI_AVEncCommonMeanBitRate,
                &VARIANT::from(bps.clamp(256_000, 8_000_000)),
            );
        }
    }

    pub(super) fn encode(&mut self, bgr: &[u8], keyframe: bool) -> Result<Option<Vec<u8>>> {
        ensure!(bgr.len() == self.pixels * 3, "BGR 画面长度错误");
        unsafe {
            let size = self.pixels * 3 / 2;
            let buffer = MFCreateMemoryBuffer(size as u32)?;
            let mut raw = std::ptr::null_mut();
            buffer.Lock(&mut raw, None, None)?;
            // The new buffer has exactly 'size' writable bytes and no initialized contents.
            nv12(
                bgr,
                self.width,
                std::slice::from_raw_parts_mut(raw.cast(), size),
            );
            buffer.Unlock()?;
            buffer.SetCurrentLength(size as u32)?;
            let input = MFCreateSample()?;
            input.AddBuffer(&buffer)?;
            input.SetSampleTime(self.time)?;
            input.SetSampleDuration(self.duration)?;
            if keyframe {
                self.codec
                    .SetValue(&CODECAPI_AVEncVideoForceKeyFrame, &VARIANT::from(1u32))?;
            }
            self.transform.ProcessInput(0, &input, 0)?;
            self.time += self.duration;

            self.output.GetBufferByIndex(0)?.SetCurrentLength(0)?;
            let mut slot = MFT_OUTPUT_DATA_BUFFER {
                pSample: ManuallyDrop::new(Some(self.output.clone())),
                ..Default::default()
            };
            let result = self
                .transform
                .ProcessOutput(0, std::slice::from_mut(&mut slot), &mut 0);
            // Both owning fields are ManuallyDrop, including when ProcessOutput fails.
            let sample = ManuallyDrop::take(&mut slot.pSample);
            ManuallyDrop::drop(&mut slot.pEvents);
            match result {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => return Ok(None),
                other => other?,
            }
            let data = sample
                .context("H.264 编码器未返回视频帧")?
                .ConvertToContiguousBuffer()?;
            let mut len = 0;
            data.Lock(&mut raw, None, Some(&mut len))?;
            let frame = std::slice::from_raw_parts(raw, len as usize).to_vec();
            data.Unlock()?;
            Ok((!frame.is_empty()).then_some(frame))
        }
    }
}

// BT.601 limited range, one interleaved UV pair per 2x2 block.
fn nv12(bgr: &[u8], width: usize, out: &mut [MaybeUninit<u8>]) {
    let (y, uv) = out.split_at_mut(bgr.len() / 3);
    for ((src, dst), chroma) in bgr
        .chunks_exact(width * 6)
        .zip(y.chunks_exact_mut(width * 2))
        .zip(uv.chunks_exact_mut(width))
    {
        for x in (0..width).step_by(2) {
            let (mut red, mut green, mut blue) = (0, 0, 0);
            for i in [x, x + 1, x + width, x + width + 1] {
                let (b, g, r) = (
                    src[i * 3] as i32,
                    src[i * 3 + 1] as i32,
                    src[i * 3 + 2] as i32,
                );
                dst[i].write((16 + ((66 * r + 129 * g + 25 * b + 128) >> 8)) as u8);
                red += r;
                green += g;
                blue += b;
            }
            chroma[x].write((128 + ((-38 * red - 74 * green + 112 * blue + 512) >> 10)) as u8);
            chroma[x + 1].write((128 + ((112 * red - 94 * green - 18 * blue + 512) >> 10)) as u8);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Encoder;

    #[test]
    fn static_frame_and_requested_refresh_are_annex_b() -> anyhow::Result<()> {
        let mut encoder = Encoder::new(160, 96, 15, 1_000_000)?;
        encoder.set_bitrate(600_000);
        let image = vec![80; 160 * 96 * 3];
        assert!(encoder.encode(&image[1..], false).is_err());
        for refresh in [true, false, false, true] {
            let frame = encoder.encode(&image, refresh)?.expect("immediate output");
            let types: Vec<_> = frame
                .windows(4)
                .filter(|w| w[..3] == [0, 0, 1])
                .map(|w| w[3] & 31)
                .collect();
            assert!(types.contains(&1) || types.contains(&5));
            if refresh {
                assert!(types.contains(&7) && types.contains(&8) && types.contains(&5));
            }
        }
        Ok(())
    }
}
