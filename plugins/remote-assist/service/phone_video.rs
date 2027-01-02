//! The mobile client subscribes to a standard RTP video track. Encode the
//! approved display directly from the DIB on its existing capture worker.
use super::*;
use std::io::{Read, Write};
use std::os::windows::process::CommandExt;
use std::process::{Child, ChildStdin, Stdio};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Codec {
    H264(String),
    Vp8,
}
impl Codec {
    pub(super) fn select(sdp: &str) -> Result<Self> {
        let mut vp8 = false;
        let mut video = false;
        let mut payloads = Vec::new();
        for line in sdp.lines() {
            if line.starts_with("m=") {
                video = line.starts_with("m=video ");
                payloads = if video {
                    line.split_whitespace().skip(3).collect()
                } else {
                    vec![]
                };
            }
            if !video {
                continue;
            }
            let Some((pt, name)) = line
                .strip_prefix("a=rtpmap:")
                .and_then(|s| s.split_once(' '))
            else {
                continue;
            };
            if !payloads.contains(&pt) {
                continue;
            }
            if name.eq_ignore_ascii_case("VP8/90000") {
                vp8 = true;
            }
            if !name.eq_ignore_ascii_case("H264/90000") {
                continue;
            }
            let prefix = format!("a=fmtp:{pt} ");
            let Some(params) = sdp.lines().find_map(|l| l.strip_prefix(&prefix)) else {
                continue;
            };
            let mut baseline = false;
            let mut mode = false;
            let mut fmtp = "42e01f";
            for option in params.split(';').map(str::trim) {
                if let Some(s) = option.strip_prefix("profile-level-id=") {
                    baseline = s.len() == 6
                        && s.starts_with("42")
                        && s.bytes().all(|b| b.is_ascii_hexdigit());
                    if s.starts_with("4200") {
                        fmtp = "42001f"
                    }
                }
                mode |= option == "packetization-mode=1";
            }
            if baseline && mode {
                return Ok(Self::H264(fmtp.into()));
            }
        }
        ensure!(vp8, "对方没有提供可用的 H.264 或 VP8 视频轨");
        Ok(Self::Vp8)
    }
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::H264(_) => "H.264",
            Self::Vp8 => "VP8",
        }
    }
}

pub(super) enum Encoder {
    H264(h264::Encoder),
    Vp8(Vp8),
}
impl Encoder {
    pub fn open(codec: &Codec, w: u32, h: u32, fps: u8, bps: u32, root: &Path) -> Result<Self> {
        match codec {
            Codec::H264(_) => Ok(Self::H264(
                h264::Encoder::new(w, h, fps, bps)
                    .context("无法启动系统 H.264 编码器，请检查 Windows 媒体组件")?,
            )),
            Codec::Vp8 => {
                let prefs = crate::prefs::Service::consumer(root, false, true, false)?;
                let (file, _) = prefs
                    .verified_ffmpeg()
                    .context("此手机仅提供 VP8，请先在应用设置中配置并校验 FFmpeg")?;
                let kbps = (bps / 1000).clamp(400, 4000);
                Ok(Self::Vp8(Vp8::start(&file, w, h, fps, kbps)?))
            }
        }
    }
    pub fn set_bitrate(&mut self, bps: u32) {
        if let Self::H264(enc) = self {
            enc.set_bitrate(bps);
        }
    }
    pub fn encode(&mut self, bgr: &[u8], keyframe: bool) -> Result<Option<Vec<u8>>> {
        match self {
            Self::H264(enc) => enc.encode(bgr, keyframe),
            Self::Vp8(enc) => enc.encode(bgr).map(Some),
        }
    }
}
// A phone with no AVC decoder can still use its built-in VP8 decoder. Keep a
// single bounded process during the shared session, with no desktop access,
// network input, temporary files, or unverified executable lookup.
pub(super) struct Vp8 {
    process: Child,
    input: ChildStdin,
    frames: mpsc::Receiver<Vec<u8>>,
}
impl Vp8 {
    fn start(file: &Path, w: u32, h: u32, fps: u8, kbps: u32) -> Result<Self> {
        let bitrate = format!("{kbps}k");
        let mut process = std::process::Command::new(file)
            .creation_flags(CREATE_NO_WINDOW)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "bgr24",
                "-s",
                &format!("{w}x{h}"),
                "-framerate",
                &fps.to_string(),
                "-i",
                "pipe:0",
                "-an",
                "-filter_threads",
                "2",
                "-pix_fmt",
                "yuv420p",
                "-c:v",
                "libvpx",
                "-threads",
                "3",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-lag-in-frames",
                "0",
                "-auto-alt-ref",
                "0",
                "-g",
                &fps.to_string(),
                "-b:v",
                &bitrate,
                "-f",
                "ivf",
                "-flush_packets",
                "1",
                "pipe:1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (tx, frames) = mpsc::sync_channel(1);
        let input = process.stdin.take().context("无法打开 VP8 输入")?;
        let mut output = process.stdout.take().context("无法打开 VP8 输出")?;
        let instance = Self {
            process,
            input,
            frames,
        };
        std::thread::Builder::new()
            .name("support-vp8".into())
            .spawn(move || {
                let mut file = [0u8; 32];
                if output.read_exact(&mut file).is_err()
                    || &file[..4] != b"DKIF"
                    || &file[8..12] != b"VP80"
                {
                    return;
                }
                let mut header = [0u8; 12];
                while output.read_exact(&mut header).is_ok() {
                    let n = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
                    if !(1..=4 * 1024 * 1024).contains(&n) {
                        return;
                    }
                    let mut frame = vec![0u8; n];
                    if output.read_exact(&mut frame).is_err() || tx.send(frame).is_err() {
                        return;
                    }
                }
            })?;
        Ok(instance)
    }
    fn encode(&mut self, bgr: &[u8]) -> Result<Vec<u8>> {
        self.input
            .write_all(bgr)
            .context("无法向 VP8 编码器提交画面")?;
        self.frames
            .recv_timeout(Duration::from_secs(3))
            .context("VP8 编码器未返回画面，请检查 FFmpeg 的 libvpx 支持")
    }
}
impl Drop for Vp8 {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selects_only_a_negotiated_video_payload() {
        let offer="m=video 9 UDP/TLS/RTP/SAVPF 96 123\r\na=rtpmap:96 VP8/90000\r\na=rtpmap:123 H264/90000\r\na=fmtp:123 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e01f\r\n";
        assert!(matches!(Codec::select(offer).unwrap(), Codec::H264(_)));
        assert_eq!(
            Codec::select(&offer.replace("mode=1", "mode=0")).unwrap(),
            Codec::Vp8
        );
        assert!(Codec::select(&offer.replace("96 123", "98")).is_err());
    }
    #[test]
    #[ignore = "requires a local FFmpeg with libvpx"]
    fn fallback_vp8() -> Result<()> {
        let mut encoder = Vp8::start(
            Path::new(&std::env::var("DJ_ASSIST_TEST_FFMPEG")?),
            320,
            180,
            15,
            3000,
        )?;
        let first = encoder.encode(&vec![64; 320 * 180 * 3])?;
        assert_eq!(&first[3..6], &[0x9d, 1, 0x2a]);
        let second = encoder.encode(&vec![128; 320 * 180 * 3])?;
        assert!(second.len() > 3);
        Ok(())
    }
}
