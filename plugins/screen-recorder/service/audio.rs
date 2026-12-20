//! The recording worker owns one COM apartment. Write packets incrementally, keeping
//! silence (including gaps from an idle render endpoint) on the original timeline.
use super::*;
use std::io::{Seek, SeekFrom};
use windows::{
    core::{PCWSTR, PWSTR},
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::*,
        System::Com::{
            StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
            *,
        },
    },
};

struct Apartment;
// Frames use the same clock across silent periods and disconnected render packets.
// The first packet may arrive well after capture started on an idle output device.
fn packet_frame(
    origin: &mut Option<u64>,
    elapsed: Duration,
    stamp: Option<u64>,
    frames: u32,
    rate: u64,
    cursor: u64,
) -> u64 {
    let now = (elapsed.as_nanos() / 100) as u64;
    let first = now.saturating_sub(frames as u64 * 10_000_000 / rate);
    let time = stamp
        .filter(|s| *s > 0)
        .map(|s| {
            let base = *origin.get_or_insert_with(|| s.saturating_sub(first));
            s.saturating_sub(base)
        })
        .filter(|t| t.abs_diff(first) < 3_000_000)
        .unwrap_or(first);
    let target = time.saturating_mul(rate) / 10_000_000;
    if target.abs_diff(cursor) > rate / 250 {
        target
    } else {
        cursor
    }
}
impl Apartment {
    fn enter() -> Result<Self> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        }
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
fn enumerator() -> Result<IMMDeviceEnumerator> {
    Ok(unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)? })
}
unsafe fn take_string(p: PWSTR) -> Result<String> {
    let result = p.to_string();
    CoTaskMemFree(Some(p.0.cast()));
    Ok(result?)
}
pub fn devices() -> Result<Vec<(String, String)>> {
    let _com = Apartment::enter()?;
    let e = enumerator()?;
    let mut out = vec![];
    unsafe {
        let items = e.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
        for i in 0..items.GetCount()?.min(64) {
            let d = items.Item(i)?;
            let id = take_string(d.GetId()?)?;
            let name = (|| -> Result<String> {
                let store = d.OpenPropertyStore(STGM_READ)?;
                let mut value = store.GetValue(&PKEY_Device_FriendlyName)?;
                let p = PropVariantToStringAlloc(&value);
                let _ = PropVariantClear(&mut value);
                take_string(p?)
            })()
            .unwrap_or_else(|_| format!("麦克风 {}", i + 1));
            out.push((id, name));
        }
    }
    Ok(out)
}

pub struct Track {
    pub path: PathBuf,
    pub rate: u32,
    pub channels: u16,
    pub format: &'static str,
}
pub struct Stream {
    client: IAudioClient,
    reader: IAudioCaptureClient,
    system: bool,
    track: Track,
    file: File,
    frame_size: u64,
    cursor: u64,
    origin: Option<u64>,
}
impl Stream {
    unsafe fn new(
        e: &IMMDeviceEnumerator,
        work: &Path,
        system: bool,
        device: Option<&str>,
    ) -> Result<Self> {
        let endpoint = if system {
            e.GetDefaultAudioEndpoint(eRender, eConsole)?
        } else if let Some(id) = device {
            let w = id.encode_utf16().chain([0]).collect::<Vec<_>>();
            e.GetDevice(PCWSTR(w.as_ptr()))?
        } else {
            e.GetDefaultAudioEndpoint(eCapture, eConsole)?
        };
        let client: IAudioClient = endpoint.Activate(CLSCTX_ALL, None)?;
        let fmt = client.GetMixFormat()?;
        ensure!(!fmt.is_null(), "音频设备未返回采样格式");
        let f = *fmt;
        let tag = if f.wFormatTag == 0xfffe && f.cbSize >= 22 {
            (*fmt.cast::<WAVEFORMATEXTENSIBLE>()).SubFormat.data1 as u16
        } else {
            f.wFormatTag
        };
        let flags = if system {
            AUDCLNT_STREAMFLAGS_LOOPBACK
        } else {
            0
        };
        let init = client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, 2_000_000, 0, fmt, None);
        CoTaskMemFree(Some(fmt.cast()));
        init?;
        let channels = f.nChannels;
        let rate = f.nSamplesPerSec;
        let frame_size = f.nBlockAlign as u64;
        let format = match (tag, f.wBitsPerSample) {
            (3, 32) => "f32le",
            (1, 16) => "s16le",
            (1, 24) => "s24le",
            (1, 32) => "s32le",
            _ => bail!("不支持该采样格式，请将设备设为 16 位或浮点 PCM"),
        };
        ensure!(
            (1..=8).contains(&channels)
                && (8000..=192000).contains(&rate)
                && frame_size == channels as u64 * f.wBitsPerSample as u64 / 8,
            "无效音频格式"
        );
        let reader = client.GetService::<IAudioCaptureClient>()?;
        let path = work.join(if system { "system.pcm" } else { "mic.pcm" });
        let file = File::create_new(&path)?;
        Ok(Self {
            client,
            reader,
            system,
            track: Track {
                path,
                rate,
                channels,
                format,
            },
            file,
            frame_size,
            cursor: 0,
            origin: None,
        })
    }
    unsafe fn poll(&mut self, elapsed: Duration, muted: bool) -> Result<()> {
        for _ in 0..64 {
            if self.reader.GetNextPacketSize()? == 0 {
                break;
            }
            let mut raw = std::ptr::null_mut();
            let (mut frames, mut flags, mut stamp) = (0, 0, 0);
            self.reader
                .GetBuffer(&mut raw, &mut frames, &mut flags, None, Some(&mut stamp))?;
            let result = (|| -> Result<()> {
                ensure!(frames <= self.track.rate, "设备返回异常音频块");
                let rate = self.track.rate as u64;
                let stamp =
                    (flags & AUDCLNT_BUFFERFLAGS_TIMESTAMP_ERROR.0 as u32 == 0).then_some(stamp);
                self.cursor =
                    packet_frame(&mut self.origin, elapsed, stamp, frames, rate, self.cursor);
                let silence = muted || flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0;
                if !silence && frames != 0 {
                    ensure!(!raw.is_null(), "音频设备未返回数据");
                    let samples =
                        std::slice::from_raw_parts(raw, frames as usize * self.frame_size as usize);
                    self.file
                        .seek(SeekFrom::Start(self.cursor * self.frame_size))?;
                    self.file.write_all(samples)?;
                }
                self.cursor += frames as u64;
                Ok(())
            })();
            self.reader.ReleaseBuffer(frames)?;
            result?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn audio_timeline_keeps_gaps_and_handles_clock_errors() {
    let mut origin = None;
    let at = |origin: &mut Option<u64>, ms, stamp, cursor| {
        packet_frame(origin, Duration::from_millis(ms), stamp, 480, 48000, cursor)
    };
    assert_eq!(at(&mut origin, 510, Some(25000000), 0), 24000);
    assert_eq!(at(&mut origin, 521, Some(25100000), 24480), 24480);
    assert_eq!(at(&mut origin, 1510, Some(35000000), 24960), 72000);
    assert_eq!(at(&mut origin, 1520, None, 72480), 72480);
    assert_eq!(at(&mut origin, 1530, Some(u64::MAX), 72960), 72960);
}

pub struct Session {
    pub tracks: Vec<Stream>,
    _com: Option<Apartment>,
}
impl Session {
    pub fn new(o: &Settings, work: &Path) -> Result<Self> {
        if !o.system && !o.mic {
            return Ok(Self {
                tracks: vec![],
                _com: None,
            });
        }
        let com = Apartment::enter()?;
        let e = enumerator().context("无法连接 Windows 音频服务")?;
        let mut tracks = vec![];
        unsafe {
            if o.system {
                tracks.push(
                    Stream::new(&e, work, true, None)
                        .context("无法录制系统声音，请检查默认播放设备或关闭系统声音")?,
                )
            }
            if o.mic {
                tracks.push(
                    Stream::new(&e, work, false, o.device.as_deref())
                        .context("无法打开麦克风，请检查设备和 Windows 麦克风隐私权限")?,
                )
            }
        }
        Ok(Self {
            tracks,
            _com: Some(com),
        })
    }
    pub fn start(&self) -> Result<()> {
        for t in &self.tracks {
            unsafe {
                t.client
                    .Start()
                    .context("启动音频录制失败，请检查授权和设备")?
            }
        }
        Ok(())
    }
    pub fn poll(&mut self, elapsed: Duration, system: bool, mic: bool) -> Result<()> {
        for t in &mut self.tracks {
            unsafe {
                t.poll(elapsed, if t.system { system } else { mic })
                    .context("音频录制失败，请检查设备连接和磁盘空间")?
            }
        }
        Ok(())
    }
    pub fn finish(self) -> Result<Vec<Track>> {
        self.tracks
            .into_iter()
            .map(|s| {
                unsafe {
                    s.client.Stop()?;
                }
                s.file.set_len(s.cursor.max(1024) * s.frame_size)?;
                Ok(s.track)
            })
            .collect()
    }
}
