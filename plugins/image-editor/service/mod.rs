mod draw;
#[path = "../../runtime-service/src/image_copy.rs"]
mod image_copy;
#[cfg(test)]
mod tests;
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::picture::*;
use image::{imageops, DynamicImage, ImageDecoder, ImageFormat, ImageReader, Rgba, RgbaImage};
use std::{
    collections::VecDeque,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::Arc,
};
#[derive(Clone)]
struct Frame {
    base: Arc<RgbaImage>,
    pixels: Arc<RgbaImage>,
    next: u32,
}
impl Frame {
    fn new(img: RgbaImage) -> Self {
        let base = Arc::new(img);
        Self {
            pixels: base.clone(),
            base,
            next: 1,
        }
    }
    fn transform(&mut self, f: impl Fn(&RgbaImage) -> RgbaImage) {
        let same = Arc::ptr_eq(&self.base, &self.pixels);
        self.base = Arc::new(f(&self.base));
        self.pixels = if same {
            self.base.clone()
        } else {
            Arc::new(f(&self.pixels))
        };
    }
}
pub(crate) struct Service {
    dir: PathBuf,
    frame: Option<Frame>,
    undo: VecDeque<Frame>,
    redo: Vec<Frame>,
    gallery: Vec<String>,
    offset: usize,
}
fn decode(bytes: &[u8]) -> Result<RgbaImage> {
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()
        .context("无法识别图片格式")?;
    let (w, h) = decoder.dimensions();
    ensure!(
        w > 0
            && h > 0
            && w.max(h) <= 16384
            && w as u64 * h as u64 <= 16_777_216
            && decoder.total_bytes() <= 128 << 20,
        "图片过大，最大 1677 万像素，单边不超过 16384"
    );
    let orientation = decoder.orientation()?;
    let mut img = DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    Ok(img.into_rgba8())
}
fn read(path: &Path) -> Result<RgbaImage> {
    use std::io::Read;
    ensure!(path.is_absolute() && path.is_file(), "请选择本地图片文件");
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take((64 << 20) + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= 64 << 20, "图片文件超过 64 MiB");
    decode(&bytes)
}
fn png(img: &RgbaImage) -> Result<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}
fn preview(img: &RgbaImage, side: u32) -> Result<String> {
    let max = img.width().max(img.height());
    if max <= side {
        return Ok(STANDARD.encode(png(img)?));
    }
    let reduced = imageops::resize(
        img,
        (img.width() * side / max).max(1),
        (img.height() * side / max).max(1),
        imageops::FilterType::Triangle,
    );
    Ok(STANDARD.encode(png(&reduced)?))
}
fn write(img: &RgbaImage, path: &Path) -> Result<()> {
    ensure!(path.is_absolute(), "请使用绝对路径");
    let mut file = tempfile::NamedTempFile::new_in(path.parent().context("请选择保存目录")?)?;
    match ImageFormat::from_path(path)? {
        ImageFormat::Png => img.write_to(&mut file, ImageFormat::Png)?,
        ImageFormat::Jpeg => {
            let mut white = RgbaImage::from_pixel(img.width(), img.height(), Rgba([255; 4]));
            imageops::overlay(&mut white, img, 0, 0);
            DynamicImage::ImageRgba8(white)
                .to_rgb8()
                .write_to(&mut file, ImageFormat::Jpeg)?;
        }
        _ => bail!("仅支持保存 PNG 或 JPG"),
    }
    file.persist_noclobber(path)
        .context("保存失败，请选择不存在的文件名")?;
    Ok(())
}
impl Service {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        let dir = root.join("image-editor").join("gallery");
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            frame: None,
            undo: Default::default(),
            redo: vec![],
            gallery: vec![],
            offset: 0,
        })
    }
    fn pixels(&self) -> Result<&RgbaImage> {
        Ok(&self.frame.as_ref().context("请先打开图片")?.pixels)
    }
    fn replace(&mut self, img: Option<RgbaImage>) {
        self.frame = img.map(Frame::new);
        self.undo.clear();
        self.redo.clear();
    }
    fn edit(&mut self, op: Op) -> Result<()> {
        let mut f = self.frame.clone().context("请先打开图片")?;
        match op {
            Op::Rotate => f.transform(|i| imageops::rotate90(i)),
            Op::Flip => f.transform(|i| imageops::flip_horizontal(i)),
            Op::Crop((a, b), (c, d)) => {
                let (x, y) = (a.min(c), b.min(d));
                let (r, t) = (a.max(c), b.max(d));
                ensure!(
                    x >= 0
                        && y >= 0
                        && x < r
                        && y < t
                        && r <= f.base.width() as i32
                        && t <= f.base.height() as i32,
                    "裁剪范围无效"
                );
                f.transform(|i| {
                    imageops::crop_imm(i, x as _, y as _, (r - x) as _, (t - y) as _).to_image()
                })
            }
            Op::Draw(mark) => {
                draw::apply(Arc::make_mut(&mut f.pixels), &mark, f.next)?;
                if mark.tool == Tool::Number {
                    f.next += 1
                }
            }
            Op::ResetNumber => f.next = 1,
            Op::ClearMarks => {
                f.pixels = f.base.clone();
                f.next = 1
            }
            _ => bail!("无效操作"),
        }
        self.redo.clear();
        self.undo.push_back(self.frame.replace(f).unwrap());
        let mut bytes = 0;
        let mut keep = 0;
        for i in self.undo.iter().rev() {
            bytes += i.base.len() + i.pixels.len();
            if keep >= 40 || bytes > 256 << 20 {
                break;
            }
            keep += 1
        }
        self.undo.drain(..self.undo.len() - keep);
        Ok(())
    }
    fn listed(&self, name: &str) -> Result<PathBuf> {
        ensure!(self.gallery.iter().any(|n| n == name), "请刷新图库");
        let path = self.dir.join(name);
        ensure!(path.symlink_metadata()?.is_file(), "不是图库文件");
        Ok(path)
    }
    fn gallery(&mut self, offset: usize) -> Result<()> {
        let mut names = vec![];
        for file in fs::read_dir(&self.dir)? {
            let file = file?;
            let name = file.file_name().to_string_lossy().into_owned();
            if name
                .strip_prefix("DJ-")
                .and_then(|s| s.strip_suffix(".png"))
                .is_some_and(|s| s.len() >= 13 && s.bytes().all(|b| b.is_ascii_digit()))
                && file.file_type()?.is_file()
            {
                names.push(name)
            }
        }
        names.sort_unstable_by(|a, b| b.cmp(a));
        self.offset = offset.min(names.len().saturating_sub(1) / 10 * 10);
        self.gallery = names;
        Ok(())
    }
    pub(crate) fn handle(&mut self, op: Op) -> Result<View> {
        let mut v = View::default();
        v.fit = matches!(
            op,
            Op::Blank
                | Op::Open(_)
                | Op::Paste(_)
                | Op::Screen
                | Op::Reopen(_)
                | Op::Rotate
                | Op::Crop(..)
                | Op::Close
        );
        let render = !matches!(
            op,
            Op::Copy
                | Op::Save
                | Op::Export(_)
                | Op::Gallery(_)
                | Op::Locate(_)
                | Op::Delete(_)
                | Op::DeleteAll
                | Op::ResetNumber
        );
        let mut gallery = false;
        match op {
            Op::Refresh => (),
            Op::Blank => self.replace(Some(RgbaImage::from_pixel(1920, 1080, Rgba([255; 4])))),
            Op::Open(p) => self.replace(Some(read(Path::new(&p))?)),
            Op::Paste(b) => self.replace(Some(decode(&STANDARD.decode(b)?)?)),
            Op::Screen => {
                let bytes = crate::ai_tools::ocr::capture_primary_screen_png()?;
                self.replace(Some(decode(&bytes)?));
                v.message = if image_copy::original(&bytes).is_ok() {
                    "截图已复制"
                } else {
                    "截图已载入，复制失败"
                }
                .into()
            }
            Op::Close => self.replace(None),
            Op::Undo => {
                if let Some(f) = self.undo.pop_back() {
                    self.redo.push(self.frame.replace(f).unwrap())
                }
            }
            Op::Redo => {
                if let Some(f) = self.redo.pop() {
                    self.undo.push_back(self.frame.replace(f).unwrap())
                }
            }
            Op::Copy => {
                image_copy::original(&png(self.pixels()?)?)?;
                v.message = "已复制合成图片".into()
            }
            Op::Save => {
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)?
                    .as_millis();
                let name = format!("DJ-{stamp}.png");
                write(self.pixels()?, &self.dir.join(&name))?;
                v.message = format!("已保存至图库 · {name}");
            }
            Op::Export(p) => {
                write(self.pixels()?, Path::new(&p))?;
                v.message = format!("已保存 · {p}")
            }
            Op::Gallery(offset) => {
                // A scroll pass uses a stable list of names. Reopening or deleting refreshes it.
                if offset == 0 || self.gallery.is_empty() {
                    self.gallery(0)?;
                } else {
                    self.offset = offset.min(self.gallery.len().saturating_sub(1) / 10 * 10);
                }
                gallery = true
            }
            Op::Reopen(name) => self.replace(Some(read(&self.listed(&name)?)?)),
            Op::Locate(name) => {
                std::process::Command::new("explorer.exe")
                    .arg("/select,")
                    .arg(self.listed(&name)?)
                    .spawn()?;
            }
            Op::Delete(name) => {
                fs::remove_file(self.listed(&name)?)?;
                self.gallery(0)?;
                gallery = true
            }
            Op::DeleteAll => {
                // Only remove the editor exports listed when the user opened the gallery.
                for name in &self.gallery {
                    fs::remove_file(self.dir.join(name))?
                }
                self.gallery(0)?;
                gallery = true
            }
            other => self.edit(other)?,
        }
        if let Some(f) = &self.frame {
            (v.width, v.height) = f.pixels.dimensions();
            v.next = f.next;
            if render {
                v.preview = Some(preview(&f.pixels, 1440)?)
            }
        }
        if gallery {
            for name in self.gallery.iter().skip(self.offset).take(10) {
                let thumb = self
                    .listed(name)
                    .and_then(|p| read(&p))
                    .and_then(|i| preview(&i, 112))
                    .unwrap_or_default();
                v.items.push((name.clone(), thumb));
            }
        }
        v.offset = self.offset;
        v.total = self.gallery.len();
        v.undo = !self.undo.is_empty();
        v.redo = !self.redo.is_empty();
        Ok(v)
    }
}
