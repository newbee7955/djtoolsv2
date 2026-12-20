//! Access files by pinned handle. Checks on a pathname alone do not suffice:
//! a parent junction can change between canonicalization and opening a child.
use super::nonce;
use anyhow::{ensure, Context, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

// The private workspace index can use a normal atomic replacement. Only a
// user document whose identity we still hold needs POSIX rename semantics.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Rename {
    Create,
    Replace,
    ReplacePinned,
}

#[cfg(windows)]
mod platform {
    use super::*;
    use std::{
        mem::{offset_of, size_of},
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::*;

    pub fn open(
        path: &Path,
        directory: bool,
        mutation: bool,
        new: bool,
        replace: bool,
    ) -> Result<File> {
        let mut access = if directory {
            FILE_READ_ATTRIBUTES
        } else {
            FILE_GENERIC_READ
        };
        if mutation {
            access |= DELETE;
        }
        if new {
            access |= FILE_GENERIC_WRITE;
        }
        let handle = OpenOptions::new()
            .read(true)
            .write(new)
            .create_new(new)
            .access_mode(access)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            // Pin directories and moved files. A replacement target must share DELETE.
            .share_mode(FILE_SHARE_READ | if replace { FILE_SHARE_DELETE } else { 0 })
            .open(path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: The handle is live and info is a writable, correctly sized struct.
        if unsafe { GetFileInformationByHandle(handle.as_raw_handle(), &mut info) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "拒绝重解析点或链接"
        );
        ensure!(
            (info.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY != 0) == directory,
            "文件类型已改变"
        );
        ensure!(directory || info.nNumberOfLinks == 1, "拒绝多重硬链接");
        ensure!(
            !mutation || directory || info.dwFileAttributes & FILE_ATTRIBUTE_READONLY == 0,
            "文件属性为只读"
        );
        Ok(handle)
    }

    pub fn matches_observed(old: &File, current: &File) -> Result<bool> {
        fn id(f: &File) -> Result<(u32, u32, u32)> {
            let mut info = BY_HANDLE_FILE_INFORMATION::default();
            // SAFETY: the handle is open and the result structure lives through this call.
            if unsafe { GetFileInformationByHandle(f.as_raw_handle(), &mut info) } == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            ensure!(info.nNumberOfLinks == 1, "保存冲突，文件已有硬链接");
            Ok((
                info.dwVolumeSerialNumber,
                info.nFileIndexHigh,
                info.nFileIndexLow,
            ))
        }
        Ok(id(old)? == id(current)?)
    }
    pub fn rename(f: &File, _from: &Path, to: &Path, mode: Rename) -> Result<()> {
        // NTFS POSIX rename keeps the original handle valid during replacement
        // even when it is locked against other writers and deleters.
        const REPLACE_POSIX: u32 = 0x1 | 0x2;
        let name = to.as_os_str().encode_wide().collect::<Vec<_>>();
        let n = name.len() * 2;
        let len = size_of::<FILE_RENAME_INFO>() + n;
        let mut buf = vec![0usize; len.div_ceil(size_of::<usize>())];
        let ptr = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
        // SAFETY: usize alignment covers FILE_RENAME_INFO. The allocation includes
        // the variable-length UTF-16 name. Windows copies this buffer synchronously.
        let ok = unsafe {
            (*ptr).Anonymous.Flags = match mode {
                Rename::Create => 0,
                Rename::Replace => 1,
                Rename::ReplacePinned => REPLACE_POSIX,
            };
            (*ptr).FileNameLength = n as u32;
            std::ptr::copy_nonoverlapping(
                name.as_ptr().cast::<u8>(),
                ptr.cast::<u8>().add(offset_of!(FILE_RENAME_INFO, FileName)),
                n,
            );
            SetFileInformationByHandle(
                f.as_raw_handle(),
                if mode == Rename::ReplacePinned {
                    FileRenameInfoEx
                } else {
                    FileRenameInfo
                },
                ptr.cast(),
                len as u32,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
    pub fn remove(f: &File, _path: &Path) -> Result<()> {
        let disposition = FILE_DISPOSITION_INFO { DeleteFile: true };
        // SAFETY: live handle and immutable buffer passed for this synchronous call.
        if unsafe {
            SetFileInformationByHandle(
                f.as_raw_handle(),
                FileDispositionInfo,
                (&raw const disposition).cast(),
                size_of::<FILE_DISPOSITION_INFO>() as u32,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
}

#[cfg(not(windows))]
mod platform {
    use super::*;
    use std::os::unix::fs::MetadataExt;
    pub fn open(
        path: &Path,
        directory: bool,
        _mutation: bool,
        new: bool,
        _replace: bool,
    ) -> Result<File> {
        if !new {
            ensure!(!fs::symlink_metadata(path)?.is_symlink(), "拒绝链接");
        }
        let f = OpenOptions::new()
            .read(true)
            .write(new)
            .create_new(new)
            .open(path)?;
        let m = f.metadata()?;
        ensure!(
            if directory {
                m.is_dir()
            } else {
                m.is_file() && m.nlink() == 1
            },
            "拒绝链接和特殊文件"
        );
        Ok(f)
    }
    pub fn matches_observed(old: &File, current: &File) -> Result<bool> {
        let a = old.metadata()?;
        let b = current.metadata()?;
        Ok(a.nlink() == 1 && b.nlink() == 1 && a.dev() == b.dev() && a.ino() == b.ino())
    }
    pub fn rename(_f: &File, from: &Path, to: &Path, mode: Rename) -> Result<()> {
        ensure!(mode != Rename::Create || !to.try_exists()?, "目标已存在");
        fs::rename(from, to)?;
        Ok(())
    }
    pub fn remove(_f: &File, path: &Path) -> Result<()> {
        fs::remove_file(path)?;
        Ok(())
    }
}

pub struct Pin(Vec<File>, PathBuf);
impl Pin {
    pub fn new(dir: &Path, create: bool) -> Result<Self> {
        ensure!(dir.is_absolute(), "目录必须是绝对路径");
        let mut part = PathBuf::new();
        let mut locks = Vec::new();
        for item in dir.components() {
            part.push(item);
            match item {
                Component::Normal(_) => {
                    if create {
                        match fs::create_dir(&part) {
                            Ok(()) => (),
                            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => (),
                            Err(e) => return Err(e.into()),
                        }
                    }
                    locks.push(
                        platform::open(&part, true, false, false, false)
                            .context("目录不可用或包含链接")?,
                    );
                }
                Component::Prefix(_) | Component::RootDir => (),
                _ => anyhow::bail!("非法目录"),
            }
        }
        Ok(Self(locks, dir.to_path_buf()))
    }
    // During enumeration this guard already owns the entire directory chain.
    // Only the immediate child is opened afresh. Reads and mutations still
    // acquire their own handles after the directory listing is returned.
    pub(super) fn check_entry(&self, item: &fs::DirEntry, directory: bool) -> Result<()> {
        let path = item.path();
        ensure!(
            path.parent() == Some(self.1.as_path()),
            "文件不属于当前目录"
        );
        platform::open(&path, directory, false, false, false)?;
        Ok(())
    }
    fn parent(path: &Path) -> Result<Self> {
        Self::new(path.parent().context("缺少父目录")?, false)
    }
    pub fn identity(&self) -> Result<String> {
        let meta = self.0.last().context("不能选择卷根目录")?.metadata()?;
        Ok(format!(
            "{:?}",
            meta.created().unwrap_or(std::time::UNIX_EPOCH)
        ))
    }
}

pub struct Locked {
    file: File,
    path: PathBuf,
    _pin: Pin,
}
impl Locked {
    pub fn replaceable(path: &Path) -> Result<Self> {
        let pin = Pin::parent(path)?;
        let file = platform::open(path, false, true, false, true)?;
        Ok(Self {
            file,
            path: path.to_owned(),
            _pin: pin,
        })
    }
    pub fn open(path: &Path, directory: bool, mutation: bool) -> Result<Self> {
        let pin = Pin::parent(path)?;
        let file = platform::open(path, directory, mutation, false, false)?;
        Ok(Self {
            file,
            path: path.to_owned(),
            _pin: pin,
        })
    }
    pub(super) fn remove(self) -> Result<()> {
        platform::remove(&self.file, &self.path)
    }
    pub fn bytes(&self, max: usize) -> Result<Vec<u8>> {
        let mut data = Vec::new();
        ensure!(
            self.file.metadata()?.len() <= max as u64,
            "文件超出大小限制"
        );
        (&self.file).take((max + 1) as u64).read_to_end(&mut data)?;
        ensure!(data.len() <= max, "文件超出大小限制");
        Ok(data)
    }
    pub fn read_only(&self) -> Result<bool> {
        Ok(self.file.metadata()?.permissions().readonly())
    }
    pub fn replace(&self, bytes: &[u8]) -> Result<()> {
        install(&self.path, bytes, true, Some(self))
    }
    pub fn relocate(&self, to: &Path) -> Result<()> {
        let _pin = Pin::parent(to)?;
        platform::rename(&self.file, &self.path, to, Rename::Create)
            .context("移动失败，请检查目标是否已存在或被占用")
    }
}
pub fn read(path: &Path, max: usize) -> Result<Vec<u8>> {
    Locked::open(path, false, false)?.bytes(max)
}

pub fn atomic(path: &Path, bytes: &[u8], replace: bool) -> Result<()> {
    install(path, bytes, replace, None)
}
// A Windows rename can be denied briefly while another process is reading the
// target. Keep the staged file open and recheck the original on every attempt.
// Never retry a failed open, an identity mismatch, or a write.
fn commit_file(
    path: &Path,
    observed: Option<&Locked>,
    mut rename: impl FnMut() -> Result<()>,
) -> Result<()> {
    #[cfg(windows)]
    let mut delays = [8, 24, 64, 160, 320].into_iter();
    loop {
        let _guard = if let Some(old) = observed {
            let current = platform::open(path, false, true, false, true)?;
            ensure!(
                platform::matches_observed(&old.file, &current)?,
                "保存冲突，原文件已被替换"
            );
            Some(current)
        } else {
            None
        };
        let result = rename();
        #[cfg(windows)]
        if let Err(e) = &result {
            let code = e
                .downcast_ref::<std::io::Error>()
                .and_then(|e| e.raw_os_error());
            use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
            if matches!(
                code.map(|v| v as u32),
                Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
            ) {
                if let Some(ms) = delays.next() {
                    drop(_guard);
                    std::thread::sleep(std::time::Duration::from_millis(ms));
                    continue;
                }
            }
        }
        return result;
    }
}

fn install(path: &Path, bytes: &[u8], replace: bool, observed: Option<&Locked>) -> Result<()> {
    let _pin = Pin::parent(path)?;
    let temp = path.with_file_name(format!(".dj2-{}.tmp", nonce()));
    let mut f = platform::open(&temp, false, true, true, false)?;
    let result = (|| -> Result<()> {
        f.write_all(bytes)?;
        f.sync_all()?;
        let mode = match (replace, observed) {
            (false, _) => Rename::Create,
            (true, None) => Rename::Replace,
            (true, Some(_)) => Rename::ReplacePinned,
        };
        commit_file(path, observed, || platform::rename(&f, &temp, path, mode))
    })();
    if result.is_err() {
        let _ = platform::remove(&f, &temp);
    }
    result.context("写入失败，请检查目录权限、目标重名或文件占用")
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;
    #[test]
    fn replacing_draft_index_does_not_override_exclusive_locks() -> Result<()> {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir()?;
        let index = dir.path().join("index.json");
        atomic(&index, b"first", true)?;
        let reader = OpenOptions::new().read(true).share_mode(1).open(&index)?;
        assert!(atomic(&index, b"next", true).is_err());
        drop(reader);
        assert_eq!(fs::read(&index)?, b"first");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        atomic(&index, b"next", true)?;
        assert_eq!(fs::read(&index)?, b"next");
        Ok(())
    }
    #[test]
    fn transient_rename_rechecks_file_identity_and_stops_on_conflict() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("doc.md");
        fs::write(&file, "first")?;
        let observed = Locked::replaceable(&file)?;
        let mut calls = 0;
        commit_file(&file, Some(&observed), || {
            calls += 1;
            if calls == 1 {
                return Err(std::io::Error::from_raw_os_error(5).into());
            }
            Ok(())
        })?;
        assert_eq!(calls, 2);
        let mut attempts = 0;
        let conflict = commit_file(&file, Some(&observed), || {
            attempts += 1;
            fs::rename(&file, dir.path().join("first.md"))?;
            fs::write(&file, "another")?;
            Err(std::io::Error::from_raw_os_error(32).into())
        })
        .unwrap_err();
        assert!(conflict.to_string().contains("保存冲突"));
        assert_eq!(attempts, 1);
        assert_eq!(fs::read_to_string(&file)?, "another");
        Ok(())
    }
    #[test]
    fn rename_has_a_limit_and_does_not_retry_other_errors() {
        for (code, expected) in [(5, 6), (32, 6), (80, 1)] {
            let mut calls = 0;
            let result = commit_file(Path::new("unused"), None, || {
                calls += 1;
                Err(std::io::Error::from_raw_os_error(code).into())
            });
            assert!(result.is_err());
            assert_eq!(calls, expected);
        }
    }
    #[test]
    fn replacement_rejects_a_different_file_at_the_same_path() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("one.md");
        fs::write(&file, "old")?;
        let observed = Locked::replaceable(&file)?;
        fs::rename(&file, dir.path().join("old.md"))?;
        fs::write(&file, "new")?;

        assert!(observed.replace(b"edit").is_err());
        assert_eq!(fs::read_to_string(&file)?, "new");
        Ok(())
    }
}

#[cfg(test)]
mod pinned_scan {
    use super::*;
    #[test]
    fn checks_only_direct_entries_of_the_held_directory() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let folder = temp.path().join("folder");
        let other = temp.path().join("other");
        fs::create_dir(&folder)?;
        fs::create_dir(&other)?;
        fs::write(folder.join("file.txt"), b"file")?;
        fs::write(other.join("file.txt"), b"other")?;
        let pin = Pin::new(&folder, false)?;
        let child = fs::read_dir(&folder)?.next().unwrap()?;
        let outside = fs::read_dir(&other)?.next().unwrap()?;
        pin.check_entry(&child, false)?;
        assert!(pin.check_entry(&outside, false).is_err());
        assert!(pin.check_entry(&child, true).is_err());
        fs::hard_link(child.path(), other.join("alias.txt"))?;
        assert!(pin.check_entry(&child, false).is_err());
        Ok(())
    }
}
