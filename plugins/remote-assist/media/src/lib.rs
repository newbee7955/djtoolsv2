//! Windows desktop media. All COM objects live on a dedicated MTA worker.
use anyhow::{bail, ensure, Context, Result};
use std::{
    mem::ManuallyDrop,
    ptr::null_mut,
    time::{Duration, Instant},
};
use windows::{
    core::{Interface, GUID},
    Win32::{
        Foundation::{HMODULE, RECT},
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            Dxgi::{Common::*, *},
        },
        Media::MediaFoundation::*,
        System::{Com::*, Variant::VARIANT},
    },
};
mod decode;
mod encode;
mod gpu;
mod nal;
pub use decode::{DecodedFrame, Decoder};
pub use encode::Encoder;
pub use nal::{
    attach_headers, has_picture, inspect, keyframe, nals, parameter_sets, recovery_frame,
};
mod packet;
use gpu::{Convert, Gpu};
pub use packet::{packetize, Assembler};
#[cfg(test)]
mod tests;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Codec {
    Avc,
    Hevc,
}
impl Codec {
    fn format(self) -> GUID {
        match self {
            Self::Avc => MFVideoFormat_H264,
            Self::Hevc => MFVideoFormat_HEVC,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Avc => "H.264",
            Self::Hevc => "H.265",
        }
    }
}
pub const MAX_FRAME: usize = 4 * 1024 * 1024;
pub fn valid_size(w: u32, h: u32) -> bool {
    (16..=3840).contains(&w) && (16..=3840).contains(&h) && (w | h) & 1 == 0 && w * h <= 3840 * 2160
}

struct Platform;
impl Platform {
    fn start() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_LITE) {
                CoUninitialize();
                return Err(e.into());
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

// MFTEnumEx gives the caller an allocated array *and* one ref per element.
fn enumerate(codec: Codec, encode: bool) -> Result<Vec<IMFActivate>> {
    let info = MFT_REGISTER_TYPE_INFO {
        guidMajorType: MFMediaType_Video,
        guidSubtype: codec.format(),
    };
    let mut array = null_mut();
    let mut n = 0;
    unsafe {
        if encode {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_ENCODER,
                MFT_ENUM_FLAG_HARDWARE | MFT_ENUM_FLAG_SORTANDFILTER,
                None,
                Some(&info),
                &mut array,
                &mut n,
            )?;
        } else {
            MFTEnumEx(
                MFT_CATEGORY_VIDEO_DECODER,
                MFT_ENUM_FLAG_SYNCMFT | MFT_ENUM_FLAG_LOCALMFT | MFT_ENUM_FLAG_SORTANDFILTER,
                Some(&info),
                None,
                &mut array,
                &mut n,
            )?;
        }
        let mut list = Vec::new();
        if !array.is_null() {
            for slot in std::slice::from_raw_parts_mut(array, n as usize) {
                list.extend(slot.take());
            }
            CoTaskMemFree(Some(array.cast()));
        }
        ensure!(
            !list.is_empty(),
            "{} {} MFT unavailable",
            codec.name(),
            if encode {
                "hardware encoder"
            } else {
                "decoder"
            }
        );
        Ok(list)
    }
}
struct Transform {
    mft: IMFTransform,
    active: IMFActivate,
    _manager: IMFDXGIDeviceManager,
}
impl Drop for Transform {
    fn drop(&mut self) {
        unsafe {
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0);
            let _ = self.mft.ProcessMessage(MFT_MESSAGE_NOTIFY_END_STREAMING, 0);
            let _ = self.active.ShutdownObject();
        }
    }
}
impl Transform {
    fn open(active: IMFActivate, gpu: &Gpu, encode: bool) -> Result<Self> {
        unsafe {
            let mft: IMFTransform = active.ActivateObject()?;
            let attrs = mft.GetAttributes()?;
            if encode {
                attrs.SetUINT32(&MF_TRANSFORM_ASYNC_UNLOCK, 1)?;
            }
            ensure!(
                attrs.GetUINT32(&MF_SA_D3D11_AWARE).unwrap_or(0) != 0,
                "MFT lacks D3D11 support"
            );
            let _ = attrs.SetUINT32(&MF_LOW_LATENCY, 1);
            let mut token = 0;
            let mut manager = None;
            MFCreateDXGIDeviceManager(&mut token, &mut manager)?;
            let manager = manager.context("DXGI manager")?;
            manager.ResetDevice(&gpu.device, token)?;
            mft.ProcessMessage(MFT_MESSAGE_SET_D3D_MANAGER, manager.as_raw() as usize)
                .context("attach D3D11 device")?;
            Ok(Self {
                mft,
                active,
                _manager: manager,
            })
        }
    }
    fn start(&self) -> Result<()> {
        unsafe {
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0)?;
            self.mft
                .ProcessMessage(MFT_MESSAGE_NOTIFY_START_OF_STREAM, 0)?;
        }
        Ok(())
    }
    fn output(&self) -> windows::core::Result<Option<IMFSample>> {
        unsafe {
            let info = self.mft.GetOutputStreamInfo(0)?;
            let mut slot = MFT_OUTPUT_DATA_BUFFER::default();
            if info.dwFlags & MFT_OUTPUT_STREAM_PROVIDES_SAMPLES.0 as u32 == 0 {
                let sample = MFCreateSample()?;
                sample.AddBuffer(&MFCreateMemoryBuffer(info.cbSize)?)?;
                slot.pSample = ManuallyDrop::new(Some(sample));
            }
            let result = self
                .mft
                .ProcessOutput(0, std::slice::from_mut(&mut slot), &mut 0);
            let sample = ManuallyDrop::take(&mut slot.pSample);
            ManuallyDrop::drop(&mut slot.pEvents);
            match result {
                Err(e) if e.code() == MF_E_TRANSFORM_NEED_MORE_INPUT => Ok(None),
                _ => {
                    result?;
                    Ok(sample)
                }
            }
        }
    }
}
fn video(format: GUID, (w, h): (u32, u32), fps: u8) -> Result<IMFMediaType> {
    unsafe {
        let ty = MFCreateMediaType()?;
        ty.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
        ty.SetGUID(&MF_MT_SUBTYPE, &format)?;
        ty.SetUINT64(&MF_MT_FRAME_SIZE, ((w as u64) << 32) | h as u64)?;
        ty.SetUINT64(&MF_MT_FRAME_RATE, ((fps as u64) << 32) | 1)?;
        ty.SetUINT64(&MF_MT_PIXEL_ASPECT_RATIO, (1 << 32) | 1)?;
        ty.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_Progressive.0 as u32)?;
        Ok(ty)
    }
}

/// Probe without opening a display. Activation, output type and real GPU
/// surfaces are checked again when the permitted session starts.
pub fn available(codec: Codec, encode: bool) -> bool {
    let check = || -> Result<bool> {
        let _platform = Platform::start()?;
        let _ = enumerate(codec, encode)?;
        Ok(encode || Gpu::open(None)?.can_decode(codec))
    };
    check().unwrap_or(false)
}
