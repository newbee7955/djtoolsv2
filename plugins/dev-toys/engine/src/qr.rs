use crate::{codec, generator::rgb, Output};
use qrcode::{bits::Bits, types::QrError, Color, EcLevel, QrCode, Version};

fn encode(input: &str, level: EcLevel) -> Result<QrCode, QrError> {
    if input.is_ascii() {
        return QrCode::with_error_correction_level(input, level);
    }
    // Make the character set explicit. Automatic segmentation can interpret
    // part of a UTF-8 sequence as Shift JIS when it tries Kanji mode.
    for version in 1..=40 {
        let mut bits = Bits::new(Version::Normal(version));
        bits.push_eci_designator(26)?;
        if bits.push_byte_data(input.as_bytes()).is_ok() && bits.push_terminator(level).is_ok() {
            return QrCode::with_bits(bits, level);
        }
    }
    Err(QrError::DataTooLong)
}

pub(crate) fn render(input: &str, options: &str) -> Output {
    if input.trim().is_empty() {
        return Err("请输入二维码内容".into());
    }
    if input.len() > 7089 {
        return Err("二维码内容过长，请缩短输入".into());
    }
    let mut fields = options.split_whitespace();
    let level = match fields.next().unwrap_or("M").to_ascii_uppercase().as_str() {
        "L" => EcLevel::L,
        "M" => EcLevel::M,
        "Q" => EcLevel::Q,
        "H" => EcLevel::H,
        _ => return Err("二维码纠错等级应为 L、M、Q 或 H".into()),
    };
    let width: usize = fields
        .next()
        .unwrap_or("240")
        .parse()
        .ok()
        .filter(|value| (160..=360).contains(value))
        .ok_or("二维码尺寸应为 160 到 360 之间的整数")?;
    let foreground =
        rgb(fields.next().unwrap_or("#000000")).map_err(|e| format!("二维码前景色错误，{e}"))?;
    let background =
        rgb(fields.next().unwrap_or("#ffffff")).map_err(|e| format!("二维码背景色错误，{e}"))?;
    if foreground == background {
        return Err("二维码前景色和背景色不能相同".into());
    }
    if fields.next().is_some() {
        return Err("二维码参数过多。依次输入纠错等级、尺寸、前景色和背景色".into());
    }
    let code = encode(input, level).map_err(|_| "二维码内容过长，请缩短内容或降低纠错等级")?;
    // Use whole pixels for each module, with at least a four-module quiet zone.
    let scale = width / (code.width() + 8);
    if scale == 0 {
        return Err("二维码尺寸过小，请增大尺寸或缩短内容".into());
    }
    let margin = (width - code.width() * scale) / 2;
    let mut pixels = vec![background; width * width];
    for y in 0..code.width() {
        for x in 0..code.width() {
            if code[(x, y)] == Color::Dark {
                for dy in 0..scale {
                    let start = (margin + y * scale + dy) * width + margin + x * scale;
                    pixels[start..start + scale].fill(foreground);
                }
            }
        }
    }
    let mut png_bytes = Vec::new();
    let mut encoder = png::Encoder::new(&mut png_bytes, width as u32, width as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|_| "二维码 PNG 头写入失败")?;
    writer
        .write_image_data(pixels.as_flattened())
        .map_err(|_| "二维码 PNG 图像编码失败")?;
    writer.finish().map_err(|_| "二维码 PNG 图像生成失败")?;
    Ok(format!(
        "data:image/png;base64,{}",
        codec::base64_encode(&png_bytes)
    ))
}
