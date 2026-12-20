use super::*;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, Write},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
    time::SystemTime,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT,
};
// Keep this single read out of the shared renderer's windows-sys feature union.
// Changing that union rebuilds the GPUI DLL and invalidates older signed views.
#[link(name = "advapi32")]
extern "system" {
    fn RegGetValueW(
        key: isize,
        subkey: *const u16,
        name: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut std::ffi::c_void,
        bytes: *mut u32,
    ) -> u32;
}
const HKEY_CURRENT_USER: isize = 0x80000001u32 as i32 as isize;
const RRF_RT_REG_DWORD: u32 = 0x10;

const ACTIVE: &str = "theme.json";
const PREVIEW: &str = "theme.preview";
const LEGACY: &str = "theme-legacy.json";
const MAX_THEME: u64 = 16 * 1024;
const MAX_LIBRARY: u64 = 256 * 1024;

pub(super) fn system_dark() -> bool {
    let mut value = 1_u32;
    let mut size = 4;
    // Both wide strings are static. The DWORD is local to this synchronous read.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"),
            windows_sys::w!("AppsUseLightTheme"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            std::ptr::addr_of_mut!(value).cast(),
            &mut size,
        ) == 0
            && value == 0
    }
}

fn read(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::Error::other("请选择普通主题文件"));
    }
    let mut data = Vec::new();
    file.take(limit + 1).read_to_end(&mut data)?;
    if data.len() as u64 > limit {
        return Err(io::Error::other("主题文件过大"));
    }
    Ok(data)
}

fn decode<T: serde::de::DeserializeOwned>(data: &[u8]) -> Result<T, String> {
    serde_json::from_slice(data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data))
        .map_err(|e| format!("主题格式有误（第 {} 行，第 {} 列）", e.line(), e.column()))
}

fn write(path: &Path, value: impl Serialize, replace: bool) -> Result<(), String> {
    let parent = path.parent().ok_or("缺少主题目录")?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
    serde_json::to_writer_pretty(&mut file, &value).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    if replace {
        file.persist(path)
    } else {
        file.persist_noclobber(path)
    }
    .map(|_| ())
    .map_err(|e| {
        if e.error.kind() == io::ErrorKind::AlreadyExists {
            "文件已存在，请使用新文件名".into()
        } else {
            format!("无法写入主题文件，原文件已保留。{}", e.error)
        }
    })
}

pub fn import(path: &Path) -> Result<Theme, String> {
    let theme: Theme = decode(&read(path, MAX_THEME).map_err(|e| e.to_string())?)?;
    theme.validate()?;
    Ok(theme)
}
pub fn export(path: &Path, theme: &Theme) -> Result<(), String> {
    theme.validate()?;
    if !path
        .extension()
        .is_some_and(|s| s.eq_ignore_ascii_case("json"))
    {
        return Err("请使用 .json 扩展名".into());
    }
    write(path, theme, false)
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Library {
    pub active: Theme,
    pub saved: Vec<(String, Theme)>,
}
impl Library {
    fn validate(&self) -> Result<(), String> {
        if self.saved.len() > 64 {
            return Err("最多可收藏 64 款主题".into());
        }
        self.active.validate()?;
        for (i, (name, theme)) in self.saved.iter().enumerate() {
            if name.trim().is_empty()
                || name.chars().count() > 24
                || name.chars().any(char::is_control)
            {
                return Err("主题名称需为 1–24 个字符".into());
            }
            if self.saved[..i].iter().any(|(other, _)| other == name) {
                return Err("已有同名主题，请更换名称".into());
            }
            theme.validate()?;
        }
        Ok(())
    }
    pub fn read(root: &Path) -> Result<Self, String> {
        match read(&root.join(ACTIVE), MAX_LIBRARY) {
            Ok(data) => {
                let library: Self = decode(&data)?;
                library.validate()?;
                Ok(library)
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self {
                active: import(&root.join(LEGACY)).unwrap_or_default(),
                ..Self::default()
            }),
            Err(e) => Err(e.to_string()),
        }
    }
}
pub fn save(root: &Path, library: &Library) -> Result<(), String> {
    library.validate()?;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let path = root.join(ACTIVE);
    // Preserve an unrecognized or damaged library on explicit recovery.
    if Library::read(root).is_err() {
        let backup = root.join("theme-recovery.json");
        let original = read(&path, MAX_LIBRARY).map_err(|_| "请先移出无效的 theme.json 后重试")?;
        let mut copy = tempfile::NamedTempFile::new_in(root).map_err(|e| e.to_string())?;
        copy.write_all(&original).map_err(|e| e.to_string())?;
        copy.as_file().sync_all().map_err(|e| e.to_string())?;
        copy.persist_noclobber(backup)
            .map_err(|_| "无法备份原主题库，请先移出 theme.json 后重试")?;
    }
    write(&path, library, true)
}

/// Sole legacy writer is the service which can already decrypt general.dat.
/// A saved v1 library always has priority over older controllers.
pub fn set_legacy(root: &Path, base: Base) -> Result<(), String> {
    let path = root.join(LEGACY);
    let theme = Theme {
        base,
        ..Theme::default()
    };
    if import(&path).unwrap_or_default() == theme {
        return Ok(());
    }
    write(&path, theme, true)
}

/// Only the settings window owns this handle. Windows removes the temporary
/// draft on the last close, including process termination. Readers share delete.
pub struct Preview(File);
impl Preview {
    pub fn begin(root: &Path, theme: &Theme) -> Result<Self, String> {
        theme.validate()?;
        fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
            .open(root.join(PREVIEW))
            .map_err(|e| format!("无法开始预览。{e}"))?;
        let mut preview = Self(file);
        preview.update(theme)?;
        Ok(preview)
    }
    pub fn update(&mut self, theme: &Theme) -> Result<(), String> {
        theme.validate()?;
        let bytes = serde_json::to_vec(theme).map_err(|e| e.to_string())?;
        let f = &mut self.0;
        f.rewind()
            .and_then(|_| f.write_all(&bytes))
            .and_then(|_| f.set_len(bytes.len() as u64))
            .map_err(|e| format!("无法刷新预览。{e}"))
    }
}

#[derive(Default, PartialEq, Eq)]
struct Stamp(Option<(SystemTime, u64)>);
fn stamp(path: &Path) -> Stamp {
    Stamp(
        path.symlink_metadata()
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len()))),
    )
}

#[derive(Default)]
pub struct Watcher {
    root: PathBuf,
    active: Stamp,
    legacy: Stamp,
    saved: Theme,
    draft: Option<(Vec<u8>, Theme)>,
    last: Option<(Theme, bool, Tokens)>,
}
impl Watcher {
    /// Idle polls inspect file metadata and, in System mode, one registry DWORD.
    /// Preview writes keep a handle open, so their timestamps may be stale on
    /// Windows. Compare the bounded bytes while an edit session exists.
    pub fn poll(&mut self, root: &Path) -> Option<Tokens> {
        if self.root != root {
            *self = Self {
                root: root.into(),
                ..Self::default()
            };
        }
        let active = stamp(&root.join(ACTIVE));
        let legacy = if active.0.is_none() {
            stamp(&root.join(LEGACY))
        } else {
            Stamp::default()
        };
        if self.last.is_none() || self.active != active || self.legacy != legacy {
            self.saved = Library::read(root).unwrap_or_default().active;
            self.active = active;
            self.legacy = legacy;
        }
        let path = root.join(PREVIEW);
        if path.exists() {
            if let Ok(bytes) = read(&path, MAX_THEME) {
                if self.draft.as_ref().is_none_or(|(prior, _)| *prior != bytes) {
                    if let Ok(theme) = decode::<Theme>(&bytes) {
                        if theme.validate().is_ok() {
                            self.draft = Some((bytes, theme));
                        }
                    }
                }
            }
        } else {
            self.draft = None;
        }
        let theme = self.draft.as_ref().map_or(self.saved, |(_, t)| *t);
        let dark = theme.base == Base::System && system_dark();
        if self.last.is_some_and(|(t, d, _)| t == theme && d == dark) {
            return None;
        }
        let tokens = theme.resolve(dark);
        let prior = self.last.replace((theme, dark, tokens));
        (!prior.is_some_and(|(_, _, t)| t == tokens)).then_some(tokens)
    }
}
pub fn load(root: &Path) -> Tokens {
    Watcher::default().poll(root).unwrap_or_default()
}
