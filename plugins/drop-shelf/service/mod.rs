//! Temporary shelf. Only generated, private, per-item directories can be
//! removed. A reference to a user-owned path is never deleted or modified.
use crate::{paths::pinned_local, vault};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_studio::stash::{Item, Op, View};
use std::{
    fs,
    io::Write,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};
use zip::{write::SimpleFileOptions, ZipWriter};
const LIMIT: u64 = 8 * 1024 * 1024 * 1024;
const MAX_FILES: usize = 10000;
fn files(base: &Path) -> Result<(Vec<(PathBuf, bool)>, u64)> {
    let mut list = vec![(base.to_path_buf(), false)];
    let mut n = 0;
    let mut cursor = 0;
    while cursor < list.len() {
        let path = list[cursor].0.clone();
        let m = path.symlink_metadata()?;
        ensure!(
            m.file_attributes() & 0x400 == 0,
            "暂存不跟随符号链接或重解析点"
        );
        if m.is_dir() {
            let _pins = pinned_local(&path.join("guard"), false)?;
            list[cursor].1 = true;
            for child in fs::read_dir(&path)? {
                ensure!(
                    list.len() < MAX_FILES,
                    "一个目录最多包含 10000 个文件和子目录"
                );
                list.push((child?.path(), false));
            }
        } else {
            ensure!(m.is_file(), "不支持此类型的文件");
            n += m.len();
            ensure!(n <= LIMIT, "单项超过 8 GiB");
        }
        cursor += 1;
    }
    Ok((list, n))
}
fn title(path: &Path) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .context("路径缺少有效文件名")?;
    ensure!(
        !name.is_empty() && !name.contains(['\\', '/', ':']) && name != "." && name != "..",
        "无效文件名"
    );
    Ok(name.into())
}
fn write_file(src: &Path, output: &mut impl Write) -> Result<()> {
    let mut pins = pinned_local(src, true)?;
    let input = pins.last_mut().context("源文件不可用")?;
    let size = input.metadata()?.len();
    ensure!(size <= LIMIT, "源文件过大");
    ensure!(std::io::copy(input, output)? == size, "源文件发生变化");
    Ok(())
}
fn identity(path: &Path) -> Result<PathBuf> {
    ensure!(
        path.is_absolute()
            && !path.to_string_lossy().starts_with("\\\\")
            && !path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir)),
        "请选择本地绝对路径"
    );
    let _ = title(path)?;
    let _guard = pinned_local(&path.join("_"), false).or_else(|_| pinned_local(path, true))?;
    Ok(path.canonicalize()?)
}
pub(crate) struct Service {
    dir: PathBuf,
    items: View,
}
impl Service {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        let dir = root.join("drop-shelf");
        fs::create_dir_all(&dir)?;
        let _guard = pinned_local(&dir.join("guard"), false)?;
        let mut items =
            vault::load::<Option<View>>(&dir.join("shelf.dat"))?.unwrap_or_else(|| View {
                copy: true,
                delay: 5,
                ..Default::default()
            });
        if !items.hotkey.is_empty() && crate::tray::capture_keys(&items.hotkey, "").is_err() {
            items.notice = "唤起快捷键已被占用，请重新配置".into();
        }
        Ok(Self { dir, items })
    }
    fn bucket(&self, id: u64) -> PathBuf {
        self.dir.join(format!("{id:016x}"))
    }
    fn remove_owned(&self, id: u64) -> Result<()> {
        let dir = self.bucket(id);
        if !dir.try_exists()? {
            return Ok(());
        }
        let _pin = pinned_local(&dir, false)?;
        ensure!(
            dir.symlink_metadata()?.file_attributes() & 0x400 == 0,
            "拒绝删除链接"
        );
        fs::remove_dir_all(&dir)?;
        Ok(())
    }
    fn add(
        &mut self,
        path: &Path,
        copy: bool,
        content: Option<&[u8]>,
        kind: Option<&str>,
    ) -> Result<()> {
        ensure!(self.items.items.len() < 500, "最多暂存 500 项");
        let id = rand::random::<u64>();
        let name = title(path)?;
        let ext = path
            .extension()
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let mut kind = kind
            .unwrap_or(
                if matches!(
                    ext.as_str(),
                    "jpg" | "jpeg" | "png" | "bmp" | "webp" | "gif"
                ) {
                    "图片"
                } else {
                    "文件"
                },
            )
            .to_string();
        let bytes;
        let mut srcs = vec![];
        if let Some(data) = content {
            bytes = data.len() as u64
        } else {
            let real = identity(path)?;
            let private = self.dir.canonicalize()?;
            ensure!(
                !private.starts_with(&real),
                "不能将暂存目录或其父目录加入暂存"
            );
            ensure!(
                copy || !real.starts_with(&private),
                "请为暂存目录内的文件建立独立副本"
            );
            (srcs, bytes) = files(path)?;
            if srcs[0].1 {
                kind = "文件夹".into();
            }
        }
        let actual = if copy {
            let _pin = pinned_local(&self.dir.join("guard"), false)?;
            let tmp = tempfile::tempdir_in(&self.dir)?;
            if let Some(data) = content {
                fs::write(tmp.path().join(&name), data)?;
            } else {
                for (src, is_dir) in srcs {
                    let tail = src.strip_prefix(path.parent().context("目录错误")?)?;
                    let dest = tmp.path().join(tail);
                    if is_dir {
                        fs::create_dir(&dest)?;
                    } else {
                        let mut f = fs::File::create_new(&dest)?;
                        write_file(&src, &mut f)?;
                        f.sync_all()?;
                    }
                }
            }
            let out = self.bucket(id);
            fs::rename(tmp.path(), &out)?;
            out.join(&name)
        } else {
            path.to_path_buf()
        };
        self.items.items.insert(
            0,
            Item {
                id,
                title: name,
                path: actual.to_string_lossy().into_owned(),
                bytes,
                kind: kind.to_owned(),
                owned: copy,
                created: chrono::Utc::now().timestamp(),
            },
        );
        Ok(())
    }
    fn export(&self, target: &Path) -> Result<()> {
        ensure!(!self.items.items.is_empty(), "暂存岛为空");
        ensure!(
            target.is_absolute()
                && target
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("zip")),
            "请选择 ZIP 文件"
        );
        let _guard = pinned_local(target, false)?;
        let parent = target.parent().context("保存目录无效")?;
        let real = parent.canonicalize()?;
        ensure!(
            !real.starts_with(self.dir.canonicalize()?),
            "请选择暂存区以外的目录"
        );
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        let mut zip = ZipWriter::new(tmp.as_file_mut());
        let opts = SimpleFileOptions::default().large_file(true);
        let mut names = std::collections::HashSet::new();
        for item in &self.items.items {
            let path = Path::new(&item.path);
            ensure!(
                !real.starts_with(identity(path)?),
                "压缩包不能放在待打包的文件夹内"
            );
            let original = title(path)?;
            let mut name = original.clone();
            let mut n = 2;
            while !names.insert(name.to_lowercase()) {
                name = format!("{n}-{original}");
                n += 1;
            }
            for (src, dir) in files(path)?.0 {
                let relative = src.strip_prefix(path)?;
                let entry = Path::new(&name)
                    .join(relative)
                    .to_string_lossy()
                    .replace('\\', "/")
                    .trim_end_matches('/')
                    .to_owned();
                ensure!(
                    !entry.contains(':') && !entry.split('/').any(|v| v == ".."),
                    "无效压缩条目"
                );
                if dir {
                    zip.add_directory(format!("{entry}/"), opts)?;
                } else {
                    zip.start_file(entry, opts)?;
                    write_file(&src, &mut zip)?;
                }
            }
        }
        zip.finish()?.sync_all()?;
        tmp.persist_noclobber(target)
            .context("压缩包已存在或目标不可写")?;
        Ok(())
    }
    fn lookup(&self, id: u64) -> Result<&Item> {
        self.items
            .items
            .iter()
            .find(|e| e.id == id)
            .context("找不到暂存项")
    }
    fn apply(&mut self, op: Op) -> Result<()> {
        self.items.notice.clear();
        match op {
            Op::Refresh => {}
            Op::Add(paths, copy) => {
                ensure!(
                    !paths.is_empty() && paths.len() <= 500,
                    "请选择 1 至 500 个文件"
                );
                for p in paths {
                    self.add(Path::new(&p), copy, None, None)?;
                }
                self.items.notice = "已加入暂存岛".into();
            }
            Op::Duplicate(id) => {
                let it = self.lookup(id)?.clone();
                ensure!(!it.owned, "已经是独立副本");
                self.add(Path::new(&it.path), true, None, Some(&it.kind))?;
                self.items.items.retain(|i| i.id != id);
            }
            Op::Text(text) => {
                ensure!(
                    !text.trim().is_empty() && text.len() <= 2 << 20,
                    "仅支持 2 MiB 以内非空文字"
                );
                self.add(
                    Path::new(&format!(
                        "文字-{}.txt",
                        chrono::Local::now().format("%Y%m%d-%H%M%S")
                    )),
                    true,
                    Some(text.as_bytes()),
                    Some("文字"),
                )?;
            }
            Op::Png(data) => {
                let bytes = STANDARD.decode(data)?;
                ensure!(bytes.len() <= 7 << 20, "图片上限为 7 MiB");
                let mut reader =
                    image::ImageReader::new(std::io::Cursor::new(&bytes)).with_guessed_format()?;
                ensure!(
                    matches!(
                        reader.format(),
                        Some(
                            image::ImageFormat::Png
                                | image::ImageFormat::Bmp
                                | image::ImageFormat::Jpeg
                                | image::ImageFormat::WebP
                        )
                    ),
                    "请使用 PNG、BMP、JPEG 或 WebP 图片"
                );
                let mut limits = image::Limits::default();
                limits.max_alloc = Some(128 << 20);
                reader.limits(limits);
                let picture = reader.decode()?;
                ensure!(
                    u64::from(picture.width()) * u64::from(picture.height()) <= 32_000_000,
                    "图片尺寸过大"
                );
                let mut dest = std::io::Cursor::new(Vec::new());
                picture.write_to(&mut dest, image::ImageFormat::Png)?;
                let bytes = dest.into_inner();
                self.add(
                    Path::new(&format!(
                        "截图-{}.png",
                        chrono::Local::now().format("%Y%m%d-%H%M%S")
                    )),
                    true,
                    Some(&bytes),
                    Some("图片"),
                )?;
            }
            Op::Remove(id) => {
                self.items.items.retain(|i| i.id != id);
            }
            Op::Clear => self.items.items.clear(),
            Op::Preferences {
                hotkey,
                delay,
                copy,
            } => {
                ensure!(delay <= 120, "收起时间最长 120 秒");
                crate::tray::capture_keys(&hotkey, "")?;
                self.items.hotkey = hotkey;
                self.items.delay = delay;
                self.items.copy = copy;
                self.items.notice = "偏好已保存，快捷键在暂存岛运行时有效".into();
            }
            Op::Export(target) => {
                self.export(Path::new(&target))?;
                self.items.notice = "已导出 ZIP".into();
            }
            Op::Open(id) | Op::Locate(id) => {
                let p = &self.lookup(id)?.path;
                let _ = identity(Path::new(p))?;
                if matches!(op, Op::Locate(_)) {
                    let explorer = std::env::var_os("SystemRoot")
                        .map(PathBuf::from)
                        .context("不可用的系统目录")?
                        .join("explorer.exe");
                    std::process::Command::new(explorer)
                        .arg("/select,")
                        .arg(p)
                        .spawn()?;
                } else {
                    let ext = Path::new(p)
                        .extension()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_ascii_lowercase();
                    ensure!(
                        Path::new(p).is_dir()
                            || matches!(
                                ext.as_str(),
                                "txt"
                                    | "md"
                                    | "log"
                                    | "png"
                                    | "bmp"
                                    | "jpg"
                                    | "jpeg"
                                    | "webp"
                                    | "gif"
                                    | "pdf"
                                    | "mp3"
                                    | "mp4"
                                    | "mkv"
                                    | "wav"
                                    | "zip"
                                    | "docx"
                                    | "xlsx"
                                    | "pptx"
                            ),
                        "此类型请先定位，再自行打开"
                    );
                    let wide: Vec<_> = p.encode_utf16().chain([0]).collect();
                    unsafe {
                        use std::ptr::{null, null_mut};
                        ensure!(
                            windows_sys::Win32::UI::Shell::ShellExecuteW(
                                null_mut(),
                                windows_sys::core::w!("open"),
                                wide.as_ptr(),
                                null(),
                                null(),
                                1
                            ) as isize
                                > 32,
                            "当前系统未关联此文件类型"
                        );
                    }
                }
            }
        }
        self.items.bytes = self.items.items.iter().map(|i| i.bytes).sum();
        Ok(())
    }
    pub(crate) fn handle(&mut self, op: Op) -> Result<View> {
        if matches!(op, Op::Refresh) {
            return Ok(self.items.clone());
        }
        let previous = self.items.clone();
        let save = !matches!(op, Op::Export(_) | Op::Open(_) | Op::Locate(_));
        if let Err(e) = self.apply(op).and_then(|_| {
            if save {
                vault::save(&self.dir.join("shelf.dat"), &self.items)
            } else {
                Ok(())
            }
        }) {
            for x in self
                .items
                .items
                .iter()
                .filter(|x| x.owned && !previous.items.iter().any(|p| p.id == x.id))
            {
                let _ = self.remove_owned(x.id);
            }
            if self.items.hotkey != previous.hotkey {
                let _ = crate::tray::capture_keys(&previous.hotkey, "");
            }
            self.items = previous;
            return Err(e);
        }
        for old in previous
            .items
            .iter()
            .filter(|x| x.owned && !self.items.items.iter().any(|i| i.id == x.id))
        {
            if self.remove_owned(old.id).is_err() {
                self.items.notice = "有副本仍在使用，未从本地清除".into();
            }
        }
        Ok(self.items.clone())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bitmap_is_stored_as_png() -> Result<()> {
        let t = tempfile::tempdir()?;
        let mut s = Service::new(t.path())?;
        let mut bmp = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(3, 7).write_to(&mut bmp, image::ImageFormat::Bmp)?;
        let v = s.handle(Op::Png(STANDARD.encode(bmp.into_inner())))?;
        let data = fs::read(&v.items[0].path)?;
        assert_eq!(image::guess_format(&data)?, image::ImageFormat::Png);
        assert_eq!(image::image_dimensions(&v.items[0].path)?, (3, 7));
        assert!(s.handle(Op::Png(STANDARD.encode("bad"))).is_err());
        assert_eq!(s.items.items.len(), 1);
        Ok(())
    }
    #[test]
    fn mixed_items_roundtrip_and_export() -> Result<()> {
        let t = tempfile::tempdir()?;
        let r = t.path();
        let src = r.join("a.txt");
        fs::write(&src, "abc")?;
        let mut s = Service::new(r)?;
        let id = s
            .handle(Op::Add(vec![src.display().to_string()], false))?
            .items[0]
            .id;
        let snapshot = s.handle(Op::Duplicate(id))?.items[0].path.clone();
        fs::write(&src, "original")?;
        assert_eq!(fs::read_to_string(&snapshot)?, "abc");
        s.handle(Op::Text("hello".into()))?;
        let mut s = Service::new(r)?;
        let zip = r.join("sample.zip");
        s.handle(Op::Export(zip.display().to_string()))?;
        assert_eq!(zip::ZipArchive::new(fs::File::open(&zip)?)?.len(), 2);
        assert!(s.handle(Op::Export(zip.display().to_string())).is_err());
        s.handle(Op::Clear)?;
        assert!(src.exists() && !Path::new(&snapshot).exists());
        Ok(())
    }
    #[test]
    fn folder_and_batch_are_atomic() -> Result<()> {
        let t = tempfile::tempdir()?;
        let r = t.path();
        let p = r.join("本地");
        fs::create_dir(&p)?;
        fs::write(p.join("file.txt"), "test")?;
        let mut s = Service::new(r)?;
        assert!(s
            .handle(Op::Add(
                vec![p.display().to_string(), "missing".into()],
                true
            ))
            .is_err());
        assert!(s.items.items.is_empty());
        let v = s.handle(Op::Add(vec![p.display().to_string()], true))?;
        assert_eq!(v.bytes, 4);
        let dst = PathBuf::from(&v.items[0].path);
        s.handle(Op::Clear)?;
        assert!(p.exists() && !dst.exists());
        Ok(())
    }
}
