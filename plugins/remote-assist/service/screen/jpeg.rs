//! Encode the top-down BGR DIB directly. Keep the negotiated SCTP frame cap
//! even on a noisy 4K desktop, without changing the remote pointer geometry.
use super::*;
use windows::{
    core::PWSTR,
    Win32::{
        Graphics::Imaging::*,
        System::{
            Com::{StructuredStorage::*, *},
            Variant::VARIANT,
        },
    },
};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

// The factory and COM apartment belong to the capture worker, never to the
// signal thread or the UI. Drop the factory before balancing CoInitializeEx.
struct Encoder {
    factory: IWICImagingFactory,
    _apartment: Apartment,
}
impl Encoder {
    fn open() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let apartment = Apartment;
            let factory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            Ok(Self {
                factory,
                _apartment: apartment,
            })
        }
    }
    fn frame(&self, pixels: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>> {
        // WIC owns the in-memory stream. WritePixels borrows pixels only for
        // this call. No desktop data is stored in a file.
        unsafe {
            let stream = CreateStreamOnHGlobal(Default::default(), true)?;
            let encoder = self
                .factory
                .CreateEncoder(&GUID_ContainerFormatJpeg, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let (mut frame, mut options) = (None, None);
            encoder.CreateNewFrame(&mut frame, &mut options)?;
            let frame = frame.context("无法创建 JPEG 帧")?;
            let options = options.context("缺少 JPEG 编码设置")?;
            let mut name: Vec<_> = "ImageQuality\0".encode_utf16().collect();
            let prop = PROPBAG2 {
                pstrName: PWSTR(name.as_mut_ptr()),
                ..Default::default()
            };
            options.Write(1, &prop, &VARIANT::from(quality as f32 / 100.))?;
            frame.Initialize(&options)?;
            frame.SetSize(width, height)?;
            let mut format = GUID_WICPixelFormat24bppBGR;
            frame.SetPixelFormat(&mut format)?;
            ensure!(
                format == GUID_WICPixelFormat24bppBGR,
                "编码器不支持 BGR 画面"
            );
            frame.WritePixels(height, width * 3, pixels)?;
            frame.Commit()?;
            encoder.Commit()?;
            let mut length = 0;
            stream.Seek(0, STREAM_SEEK_END, Some(&mut length))?;
            ensure!(length > 0 && length <= 32 << 20, "JPEG 编码长度无效");
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut data = vec![0; length as usize];
            let mut received = 0;
            stream
                .Read(data.as_mut_ptr().cast(), length as u32, Some(&mut received))
                .ok()?;
            ensure!(received as u64 == length, "共享画面不完整");
            Ok(data)
        }
    }
}

thread_local! {
    static ENCODER: Option<Encoder> = Encoder::open().ok();
}

pub(super) fn encode(pixels: &[u8], width: u32, height: u32, tier: u8) -> Result<Vec<u8>> {
    encode_with(pixels, width, height, tier, None)
}

pub(super) fn encode_with(
    pixels: &[u8],
    width: u32,
    height: u32,
    tier: u8,
    cap: Option<u8>,
) -> Result<Vec<u8>> {
    let base = match tier {
        0 => 46,
        1 => 66,
        _ => 84,
    };
    let quality = cap.map_or(base, |c| base.min(c.clamp(12, 95)));
    let candidates = [quality, quality.min(46), quality.min(32), 12, 1];
    ENCODER.with(|entry| {
        let mut rgb = None;
        let mut last = 0u8;
        for q in candidates {
            if q == last {
                continue;
            }
            last = q;
            let data = match entry
                .as_ref()
                .and_then(|enc| enc.frame(pixels, width, height, q).ok())
            {
                Some(jpeg) => jpeg,
                None => {
                    // Retain the original software path on machines without WIC.
                    let input = rgb.get_or_insert_with(|| {
                        let mut copy = pixels.to_vec();
                        for p in copy.chunks_exact_mut(3) {
                            p.swap(0, 2);
                        }
                        copy
                    });
                    let mut jpeg = Vec::new();
                    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, q).encode(
                        input,
                        width,
                        height,
                        image::ExtendedColorType::Rgb8,
                    )?;
                    jpeg
                }
            };
            if data.len() <= rtc::LIMIT {
                return Ok(data);
            }
        }
        bail!("画面数据过大，请降低分辨率")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_encoder_accepts_bgr_without_mutating_source() -> Result<()> {
        let bgr = [0, 0, 255].repeat(64 * 48);
        let jpeg = Encoder::open()?.frame(&bgr, 64, 48, 84)?;
        let red = image::load_from_memory(&jpeg)?
            .to_rgb8()
            .get_pixel(15, 30)
            .0;
        assert!(red[0] > 240 && red[1] < 10 && red[2] < 10);
        assert_eq!(&bgr[..3], &[0, 0, 255]);
        Ok(())
    }
}
