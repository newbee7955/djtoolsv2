use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{DynamicImage, ImageDecoder, ImageReader};
use std::io::Cursor;

pub(super) fn copy_link(text: &str) -> Result<()> {
    use windows_sys::Win32::{
        Foundation::GlobalFree,
        System::{
            DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData},
            Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE},
        },
        UI::WindowsAndMessaging::{FindWindowW, GetWindowThreadProcessId},
    };
    let name = format!(
        "Doujiao2.Native.{}.{}",
        crate::bridge::profile()?,
        crate::ID
    );
    let class: Vec<_> = name.encode_utf16().chain([0]).collect();
    let data: Vec<_> = text.encode_utf16().chain([0]).collect();
    unsafe {
        let owner = FindWindowW(class.as_ptr(), std::ptr::null());
        let mut pid = 0;
        ensure!(
            !owner.is_null()
                && GetWindowThreadProcessId(owner, &mut pid) != 0
                && pid == std::process::id(),
            "未找到当前控制器窗口"
        );
        let mem = GlobalAlloc(GMEM_MOVEABLE, data.len() * 2);
        ensure!(!mem.is_null(), "无法分配剪贴板内存");
        let ptr = GlobalLock(mem).cast::<u16>();
        if ptr.is_null() {
            GlobalFree(mem);
            bail!("无法锁定剪贴板内存");
        }
        std::ptr::copy_nonoverlapping(data.as_ptr(), ptr, data.len());
        GlobalUnlock(mem);
        if OpenClipboard(owner) == 0 {
            GlobalFree(mem);
            bail!("剪贴板忙，请重试");
        }
        let ok = EmptyClipboard() != 0 && !SetClipboardData(13, mem).is_null();
        CloseClipboard();
        if !ok {
            GlobalFree(mem);
            bail!("复制失败，请重试");
        }
    }
    Ok(())
}

fn extension(i: &Item) -> String {
    i.key
        .rsplit_once('.')
        .map(|(_, s)| s.to_ascii_lowercase())
        .unwrap_or_default()
}
fn picture(s: &str) -> bool {
    matches!(s, "png" | "jpg" | "jpeg" | "gif" | "bmp" | "webp")
}
fn read(client: &S3, b: &str, item: &Item, limit: u64) -> Result<(String, Vec<u8>)> {
    ensure!(item.size <= limit, "超过在线预览限制，请下载查看");
    let mut r = client.request("GET", b, &item.key, &[], &[], &[])?;
    let mime = r
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let mut data = Vec::new();
    r.body_mut()
        .as_reader()
        .take(item.size + 1)
        .read_to_end(&mut data)?;
    ensure!(data.len() as u64 == item.size, "对象已改变，请刷新后重试");
    Ok((mime, data))
}
fn decode(data: &[u8], pixels: u64) -> Result<DynamicImage> {
    let mut decoder = ImageReader::new(Cursor::new(data))
        .with_guessed_format()?
        .into_decoder()?;
    let (w, h) = decoder.dimensions();
    ensure!(
        u64::from(w) * u64::from(h) <= pixels && decoder.total_bytes() <= 128 * 1024 * 1024,
        "图片尺寸超限，请下载原图"
    );
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(image)
}
fn encode(image: DynamicImage, side: u32) -> Result<String> {
    let image = if image.width().max(image.height()) > side {
        image.thumbnail(side, side)
    } else {
        image
    };
    let mut bytes = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 88)
        .encode_image(&image.into_rgb8())?;
    Ok(STANDARD.encode(bytes))
}
pub(super) fn thumbnail(client: &S3, b: &str, item: &Item) -> Result<String> {
    ensure!(picture(&extension(item)), "非图片");
    let (_, data) = read(client, b, item, 4 * 1024 * 1024)?;
    encode(decode(&data, 16_000_000)?, 112)
}
pub(super) fn preview(
    io: &transfer::Transfer,
    b: &str,
    item: &Item,
) -> Result<(Preview, Option<tempfile::NamedTempFile>)> {
    let ext = extension(item);
    let mut p = Preview {
        key: item.key.clone(),
        rate: 100,
        ..Default::default()
    };
    if matches!(
        ext.as_str(),
        "mp4"
            | "mov"
            | "mp3"
            | "avi"
            | "wav"
            | "wmv"
            | "wma"
            | "m4a"
            | "mkv"
            | "webm"
            | "ogg"
            | "flac"
            | "m4v"
    ) {
        ensure!(
            item.size <= 512 * 1024 * 1024,
            "媒体超过 512 MiB，请下载播放"
        );
        let mut tmp = tempfile::Builder::new()
            .prefix("")
            .rand_bytes(8)
            .suffix(&format!(".{ext}"))
            .tempfile()?;
        p.mime = io.download(b, item, tmp.as_file_mut(), false)?;
        tmp.as_file().sync_all()?;
        return Ok((p, Some(tmp)));
    }
    if picture(&ext) {
        let (mime, data) = read(&io.client, b, item, 24 * 1024 * 1024)?;
        let img = decode(&data, 32_000_000)?;
        p.width = img.width();
        p.height = img.height();
        p.mime = mime;
        p.image = encode(img, 1440)?;
    } else {
        let (mime, data) = read(&io.client, b, item, 512 * 1024)?;
        let text =
            String::from_utf8(data).map_err(|_| anyhow!("不支持该格式，请下载原文件查看"))?;
        ensure!(!text.contains('\0'), "不支持该二进制格式，请下载查看");
        p.mime = mime;
        p.text = Some(text);
    }
    Ok((p, None))
}
pub(super) fn rotate(p: &mut Preview) -> Result<()> {
    ensure!(!p.image.is_empty(), "请先打开图片");
    p.image = encode(
        decode(&STANDARD.decode(&p.image)?, 3_000_000)?.rotate90(),
        1440,
    )?;
    std::mem::swap(&mut p.width, &mut p.height);
    Ok(())
}

// MCI owns its own native video window. Pass only a generated temporary file
// with a whitelisted suffix. Never hand a signed URL to a shell or decoder.
#[link(name = "winmm")]
extern "system" {
    fn mciSendStringW(command: *const u16, response: *mut u16, cap: u32, window: isize) -> u32;
}
fn mci(command: &str) -> Result<String> {
    let cmd: Vec<_> = command.encode_utf16().chain([0]).collect();
    let mut buf = [0u16; 256];
    let result = unsafe { mciSendStringW(cmd.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, 0) };
    ensure!(
        result == 0,
        "系统解码器不支持该媒体或操作（{result}），可下载后播放"
    );
    Ok(String::from_utf16_lossy(
        &buf[..buf.iter().position(|v| *v == 0).unwrap_or(buf.len())],
    ))
}
pub(super) struct Player {
    _file: tempfile::NamedTempFile,
}
impl Player {
    pub fn open(file: tempfile::NamedTempFile, p: &mut Preview) -> Result<Self> {
        let driver = if file.path().extension().is_some_and(|ext| ext == "wav") {
            "waveaudio"
        } else {
            "mpegvideo"
        };
        mci(&format!(
            "open \"{}\" type {driver} alias djstorage",
            file.path().display()
        ))?;
        let player = Self { _file: file };
        mci("set djstorage time format milliseconds")?;
        p.duration_ms = mci("status djstorage length")?.parse()?;
        p.media = true;
        Ok(player)
    }
    pub fn status(&self, p: &mut Preview) {
        p.position_ms = mci("status djstorage position")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        p.playing = mci("status djstorage mode")
            .as_deref()
            .is_ok_and(|s| s == "playing");
    }
    pub fn control(&self, op: Op, p: &mut Preview) -> Result<()> {
        match op {
            Op::Play(rate) => {
                ensure!((50..=200).contains(&rate), "倍速超出范围");
                if p.rate != rate {
                    mci(&format!("set djstorage speed {}", rate * 10))?;
                    p.rate = rate;
                }
                if p.position_ms >= p.duration_ms {
                    mci("seek djstorage to start")?;
                }
                mci("play djstorage")?;
            }
            Op::Pause => {
                mci("pause djstorage")?;
            }
            Op::Seek(ms) => {
                mci(&format!("seek djstorage to {}", ms.min(p.duration_ms)))?;
                if p.playing {
                    mci("play djstorage")?;
                }
            }
            _ => bail!("媒体指令无效"),
        }
        self.status(p);
        Ok(())
    }
}
impl Drop for Player {
    fn drop(&mut self) {
        let _ = mci("close djstorage");
    }
}
