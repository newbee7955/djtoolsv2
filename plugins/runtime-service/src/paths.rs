use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_catalog::Catalog;
use dj_contract::*;
use dj_supervisor::{Kill, Worker};
use ed25519_dalek::VerifyingKey;
use std::{
    fs,
    io::Write,
    path::{Component, Path, PathBuf, Prefix},
    sync::{Arc, Mutex},
    time::Instant,
};

/// Hold every parent without FILE_SHARE_DELETE and reject links, mount points and network drives.
/// Returns the opened file as the final handle on reads. There is no path reopen after validation.
pub(crate) fn pinned_local(path: &Path, existing: bool) -> Result<Vec<fs::File>> {
    use std::os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    };
    use windows_sys::Win32::{
        Storage::FileSystem::*,
        System::WindowsProgramming::{DRIVE_FIXED, DRIVE_RAMDISK, DRIVE_REMOVABLE},
    };
    let parent = path.parent().context("缺少目录")?;
    let mut chain = parent.ancestors().collect::<Vec<_>>();
    chain.reverse();
    let root: Vec<u16> = chain[0].as_os_str().encode_wide().chain([0]).collect();
    ensure!(
        matches!(
            unsafe { GetDriveTypeW(root.as_ptr()) },
            DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_RAMDISK
        ),
        "仅支持本地磁盘"
    );
    if existing {
        chain.push(path)
    }
    let mut handles = vec![];
    for part in chain {
        let mut options = fs::File::options();
        if part == path {
            options.read(true);
        } else {
            options.access_mode(FILE_READ_ATTRIBUTES);
        }
        let handle = options
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
            .open(part)
            .context("无法访问所选文件或其父目录")?;
        let m = handle.metadata()?;
        ensure!(
            m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
                && (if part == path {
                    m.is_file()
                } else {
                    m.is_dir()
                }),
            "不支持链接或特殊文件"
        );
        handles.push(handle)
    }
    let mut buf = vec![0u16; 32768];
    let n = unsafe {
        GetFinalPathNameByHandleW(
            handles.last().unwrap().as_raw_handle(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            0,
        )
    } as usize;
    ensure!(
        (7..buf.len()).contains(&n)
            && buf[..4] == [92, 92, 63, 92]
            && (buf[4] as u8).eq_ignore_ascii_case(&(root[0] as u8))
            && buf[5..7] == [58, 92],
        "所选路径已发生变化"
    );
    Ok(handles)
}
pub(crate) fn local_file(path: &str) -> Result<&Path> {
    let p = Path::new(path);
    crate::studio::safe_source(p)?;
    let mut parts = p.components();
    ensure!(
        matches!(parts.next(),Some(Component::Prefix(a)) if matches!(a.kind(),Prefix::Disk(_)))
            && parts.next() == Some(Component::RootDir)
            && p.file_name().is_some(),
        "仅支持本机文件"
    );
    for c in parts {
        let Component::Normal(n) = c else {
            bail!("路径无效")
        };
        let n = n.to_string_lossy();
        let stem = n
            .split('.')
            .next()
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        ensure!(
            !n.contains([':', '\0', '~'])
                && !n.ends_with(['.', ' '])
                && !matches!(
                    stem.as_str(),
                    "con" | "nul" | "aux" | "prn" | "conin$" | "conout$"
                )
                && !(stem.len() == 4
                    && (stem.starts_with("com") || stem.starts_with("lpt"))
                    && stem.as_bytes()[3].is_ascii_digit()),
            "文件名无效"
        );
    }
    Ok(p)
}
pub type Interrupt = Arc<Mutex<Option<Kill>>>;
