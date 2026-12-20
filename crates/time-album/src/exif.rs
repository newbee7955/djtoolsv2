//! Pure-Rust EXIF, GPS, Orientation (1..8) and basic MP4 metadata extractor.
use chrono::{NaiveDateTime, TimeZone, Utc};
use image::DynamicImage;

#[derive(Clone, Debug, Default)]
pub struct PhotoExif {
    pub taken_at: Option<i64>,
    pub width: u32,
    pub height: u32,
    pub orientation: u16,
    pub make: String,
    pub model: String,
    pub lens: String,
    pub f_number: String,
    pub exposure: String,
    pub iso: String,
    pub focal_length: String,
    pub lat: Option<f64>,
    pub lng: Option<f64>,
    pub duration_secs: Option<f64>,
}

pub fn apply_orientation(img: DynamicImage, orientation: u16) -> DynamicImage {
    match orientation {
        2 => img.fliph(),
        3 => img.rotate180(),
        4 => img.flipv(),
        5 => img.rotate90().fliph(),
        6 => img.rotate90(),
        7 => img.rotate270().fliph(),
        8 => img.rotate270(),
        _ => img,
    }
}

pub fn is_image_ext(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".png")
        || lower.ends_with(".webp")
        || lower.ends_with(".bmp")
        || lower.ends_with(".gif")
        || lower.ends_with(".tif")
        || lower.ends_with(".tiff")
}

pub fn is_video_ext(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".mp4")
        || lower.ends_with(".mov")
        || lower.ends_with(".mkv")
        || lower.ends_with(".avi")
        || lower.ends_with(".webm")
}

pub fn extract_from_bytes(bytes: &[u8], file_name: &str) -> PhotoExif {
    let mut info = PhotoExif {
        orientation: 1,
        ..Default::default()
    };
    if is_video_ext(file_name) {
        parse_mp4_mvhd(bytes, &mut info);
        return info;
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        parse_jpeg(bytes, &mut info);
    } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        && bytes.len() >= 24
        && &bytes[12..16] == b"IHDR"
    {
        info.width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        info.height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    } else if let Some(dims) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
    {
        info.width = dims.0;
        info.height = dims.1;
    }
    info
}

fn parse_jpeg(bytes: &[u8], info: &mut PhotoExif) {
    let mut pos = 2usize;
    while pos + 4 <= bytes.len() {
        if bytes[pos] != 0xFF {
            pos += 1;
            continue;
        }
        let marker = bytes[pos + 1];
        if marker == 0xFF {
            pos += 1;
            continue;
        }
        if marker == 0xD9 || marker == 0xDA {
            break;
        }
        let len = u16::from_be_bytes([bytes[pos + 2], bytes[pos + 3]]) as usize;
        if len < 2 || pos + 2 + len > bytes.len() {
            break;
        }
        let payload = &bytes[pos + 4..pos + 2 + len];
        if marker == 0xE1 && payload.starts_with(b"Exif\0\0") {
            parse_tiff(&payload[6..], info);
        } else if matches!(marker, 0xC0 | 0xC1 | 0xC2 | 0xC3) && payload.len() >= 5 {
            info.height = u16::from_be_bytes([payload[1], payload[2]]) as u32;
            info.width = u16::from_be_bytes([payload[3], payload[4]]) as u32;
        }
        pos += 2 + len;
    }
}

#[derive(Copy, Clone)]
enum Endian {
    Little,
    Big,
}

impl Endian {
    fn u16(self, b: &[u8]) -> u16 {
        match self {
            Self::Little => u16::from_le_bytes([b[0], b[1]]),
            Self::Big => u16::from_be_bytes([b[0], b[1]]),
        }
    }
    fn u32(self, b: &[u8]) -> u32 {
        match self {
            Self::Little => u32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Self::Big => u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        }
    }
}

fn parse_tiff(tiff: &[u8], info: &mut PhotoExif) {
    if tiff.len() < 8 {
        return;
    }
    let endian = match &tiff[0..2] {
        b"II" => Endian::Little,
        b"MM" => Endian::Big,
        _ => return,
    };
    if endian.u16(&tiff[2..4]) != 42 {
        return;
    }
    let ifd0_off = endian.u32(&tiff[4..8]) as usize;
    let mut exif_off = None;
    let mut gps_off = None;
    parse_ifd(
        tiff,
        endian,
        ifd0_off,
        &mut |tag, typ, cnt, val_bytes| match tag {
            0x010F => {
                if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                    info.make = s;
                }
            }
            0x0110 => {
                if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                    info.model = s;
                }
            }
            0x0112 => {
                if cnt >= 1 {
                    info.orientation = endian.u16(&val_bytes[0..2]);
                }
            }
            0x0132 => {
                if info.taken_at.is_none() {
                    if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                        info.taken_at = parse_exif_date(&s);
                    }
                }
            }
            0x8769 => {
                exif_off = Some(endian.u32(val_bytes) as usize);
            }
            0x8825 => {
                gps_off = Some(endian.u32(val_bytes) as usize);
            }
            _ => {}
        },
    );

    if let Some(off) = exif_off {
        parse_ifd(
            tiff,
            endian,
            off,
            &mut |tag, typ, cnt, val_bytes| match tag {
                0x9003 | 0x9004 => {
                    if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                        if let Some(ts) = parse_exif_date(&s) {
                            info.taken_at = Some(ts);
                        }
                    }
                }
                0x829A => {
                    if let Some((n, d)) = read_rational(tiff, endian, typ, val_bytes) {
                        if n > 0 && d > 0 {
                            info.exposure = if n < d {
                                format!("1/{}s", ((d as f64 / n as f64).round() as u64).max(1))
                            } else {
                                format!("{:.1}s", n as f64 / d as f64)
                            };
                        }
                    }
                }
                0x829D => {
                    if let Some((n, d)) = read_rational(tiff, endian, typ, val_bytes) {
                        if d > 0 {
                            info.f_number = format!("f/{:.1}", n as f64 / d as f64);
                        }
                    }
                }
                0x8827 => {
                    if cnt >= 1 {
                        info.iso = format!("ISO {}", endian.u16(&val_bytes[0..2]));
                    }
                }
                0x920A => {
                    if let Some((n, d)) = read_rational(tiff, endian, typ, val_bytes) {
                        if d > 0 {
                            info.focal_length = format!("{:.0}mm", n as f64 / d as f64);
                        }
                    }
                }
                0xA434 => {
                    if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                        info.lens = s;
                    }
                }
                0xA002 => {
                    if info.width == 0 {
                        info.width = if typ == 3 {
                            endian.u16(&val_bytes[0..2]) as u32
                        } else {
                            endian.u32(val_bytes)
                        };
                    }
                }
                0xA003 => {
                    if info.height == 0 {
                        info.height = if typ == 3 {
                            endian.u16(&val_bytes[0..2]) as u32
                        } else {
                            endian.u32(val_bytes)
                        };
                    }
                }
                _ => {}
            },
        );
    }

    if let Some(off) = gps_off {
        let mut lat_ref = String::new();
        let mut lng_ref = String::new();
        let mut lat_dms = None;
        let mut lng_dms = None;
        parse_ifd(
            tiff,
            endian,
            off,
            &mut |tag, typ, cnt, val_bytes| match tag {
                1 => {
                    if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                        lat_ref = s;
                    }
                }
                2 => {
                    lat_dms = read_gps_dms(tiff, endian, typ, cnt, val_bytes);
                }
                3 => {
                    if let Some(s) = read_ascii(tiff, typ, cnt, val_bytes, endian) {
                        lng_ref = s;
                    }
                }
                4 => {
                    lng_dms = read_gps_dms(tiff, endian, typ, cnt, val_bytes);
                }
                _ => {}
            },
        );
        if let (Some(mut lat), Some(mut lng)) = (lat_dms, lng_dms) {
            if lat_ref.eq_ignore_ascii_case("S") {
                lat = -lat;
            }
            if lng_ref.eq_ignore_ascii_case("W") {
                lng = -lng;
            }
            if (-90.0..=90.0).contains(&lat)
                && (-180.0..=180.0).contains(&lng)
                && (lat != 0.0 || lng != 0.0)
            {
                info.lat = Some(lat);
                info.lng = Some(lng);
            }
        }
    }
}

fn parse_ifd(
    tiff: &[u8],
    endian: Endian,
    offset: usize,
    cb: &mut impl FnMut(u16, u16, u32, &[u8]),
) {
    if offset + 2 > tiff.len() {
        return;
    }
    let count = endian.u16(&tiff[offset..offset + 2]) as usize;
    for i in 0..count.min(256) {
        let base = offset + 2 + i * 12;
        if base + 12 > tiff.len() {
            break;
        }
        let tag = endian.u16(&tiff[base..base + 2]);
        let typ = endian.u16(&tiff[base + 2..base + 4]);
        let cnt = endian.u32(&tiff[base + 4..base + 8]);
        cb(tag, typ, cnt, &tiff[base + 8..base + 12]);
    }
}

fn read_ascii(tiff: &[u8], typ: u16, cnt: u32, val_bytes: &[u8], endian: Endian) -> Option<String> {
    if typ != 2 || cnt == 0 || cnt > 256 {
        return None;
    }
    let slice = if cnt <= 4 {
        &val_bytes[..cnt as usize]
    } else {
        let off = endian.u32(val_bytes) as usize;
        tiff.get(off..off.saturating_add(cnt as usize))?
    };
    let trimmed = slice.split(|&b| b == 0).next().unwrap_or(slice);
    let s = String::from_utf8_lossy(trimmed).trim().to_string();
    (!s.is_empty()).then_some(s)
}

fn read_rational(tiff: &[u8], endian: Endian, typ: u16, val_bytes: &[u8]) -> Option<(u32, u32)> {
    if typ != 5 && typ != 10 {
        return None;
    }
    let off = endian.u32(val_bytes) as usize;
    let slice = tiff.get(off..off.saturating_add(8))?;
    Some((endian.u32(&slice[0..4]), endian.u32(&slice[4..8])))
}

fn read_gps_dms(tiff: &[u8], endian: Endian, typ: u16, cnt: u32, val_bytes: &[u8]) -> Option<f64> {
    if typ != 5 || cnt < 3 {
        return None;
    }
    let off = endian.u32(val_bytes) as usize;
    let slice = tiff.get(off..off.saturating_add(24))?;
    let mut vals = [0.0f64; 3];
    for i in 0..3 {
        let n = endian.u32(&slice[i * 8..i * 8 + 4]) as f64;
        let d = endian.u32(&slice[i * 8 + 4..i * 8 + 8]) as f64;
        if d == 0.0 {
            return None;
        }
        vals[i] = n / d;
    }
    Some(vals[0] + vals[1] / 60.0 + vals[2] / 3600.0)
}

pub fn parse_exif_date(raw: &str) -> Option<i64> {
    let s = raw.trim();
    NaiveDateTime::parse_from_str(s, "%Y:%m:%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S"))
        .ok()
        .map(|dt| Utc.from_utc_datetime(&dt).timestamp())
}

fn parse_mp4_mvhd(bytes: &[u8], info: &mut PhotoExif) {
    // Scan first 1 MiB for `mvhd` box (version 0 or 1 creation time + timescale/duration).
    for idx in 0..bytes.len().saturating_sub(32).min(1024 * 1024) {
        if &bytes[idx..idx + 4] == b"mvhd" {
            let body = &bytes[idx + 4..];
            if body.is_empty() {
                break;
            }
            let version = body[0];
            let mac_epoch_offset: i64 = 2_082_844_800; // 1904-01-01 to 1970-01-01
            if version == 0 && body.len() >= 24 {
                let ctime = u32::from_be_bytes([body[4], body[5], body[6], body[7]]) as i64;
                let timescale = u32::from_be_bytes([body[12], body[13], body[14], body[15]]) as f64;
                let duration = u32::from_be_bytes([body[16], body[17], body[18], body[19]]) as f64;
                if ctime > mac_epoch_offset {
                    info.taken_at = Some(ctime - mac_epoch_offset);
                }
                if timescale > 0.0 && duration > 0.0 {
                    info.duration_secs = Some(duration / timescale);
                }
            } else if version == 1 && body.len() >= 36 {
                let ctime = u64::from_be_bytes([
                    body[4], body[5], body[6], body[7], body[8], body[9], body[10], body[11],
                ]) as i64;
                let timescale = u32::from_be_bytes([body[20], body[21], body[22], body[23]]) as f64;
                let duration = u64::from_be_bytes([
                    body[24], body[25], body[26], body[27], body[28], body[29], body[30], body[31],
                ]) as f64;
                if ctime > mac_epoch_offset {
                    info.taken_at = Some(ctime - mac_epoch_offset);
                }
                if timescale > 0.0 && duration > 0.0 {
                    info.duration_secs = Some(duration / timescale);
                }
            }
            break;
        }
    }
}
