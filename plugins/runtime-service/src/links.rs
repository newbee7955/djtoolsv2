// Typed links never put notes, selected files or credentials on the command line.
use super::*;
use dj_native::{profile_dir, public_key, Store};
use serde::{Deserialize, Serialize};
use std::{env, fs};
#[derive(Serialize, Deserialize)]
pub enum Link {
    Ask,
    Section(String),
    Ai(usize),
    Document {
        root: Option<String>,
        writable: bool,
        op: Box<dj_studio::Op>,
    },
    ClipboardPng(String),
    Proposal {
        title: String,
        text: String,
    },
}
pub fn host() -> Result<PathBuf> {
    let path = PathBuf::from(env::var_os("DOUJIAO_HOST").context("请由豆角插件中心启动")?);
    ensure!(
        path.is_absolute()
            && path
                .file_name()
                .is_some_and(|s| s.eq_ignore_ascii_case("dj-core.exe")),
        "未知宿主"
    );
    Ok(path)
}
pub fn profile() -> Result<String> {
    Ok(env::var("DOUJIAO_PROFILE")?)
}
fn base() -> Result<PathBuf> {
    profile_dir(&profile()?)
}
fn store() -> Result<Store> {
    Ok(Store::new(base()?, public_key()?))
}
pub fn enabled(id: &str) -> bool {
    std::env::var_os("DOUJIAO_CHECK").is_none()
        && store()
            .and_then(|s| s.list())
            .is_ok_and(|v| v.get(id).is_some_and(|row| row.enabled))
}
pub fn apps() -> Vec<dj_native::App> {
    let mut a = store()
        .and_then(|s| s.list())
        .unwrap_or_default()
        .into_values()
        .filter(|s| s.enabled)
        .map(|s| s.current)
        .collect::<Vec<_>>();
    a.sort_by_key(|v| v.order);
    a
}
fn invoke(id: Option<&str>, args: &[&str]) -> Result<()> {
    let mut cmd = Command::new(host()?);
    cmd.arg("--profile").arg(profile()?);
    if let Some(id) = id {
        ensure!(enabled(id), "请先在插件中心安装并启用 {id}");
        cmd.arg("--open").arg(id);
    } else {
        cmd.arg("--center");
    }
    cmd.args(args).spawn()?;
    Ok(())
}
pub fn open(id: Option<&str>) -> Result<()> {
    invoke(id, &[])
}
fn inbox(id: &str) -> Result<PathBuf> {
    ensure!(dj_native::valid_id(id));
    Ok(base()?.join("links").join(id))
}
pub fn route(id: &str, link: Link) -> Result<()> {
    ensure!(enabled(id), "请先在插件中心安装并启用 {id}");
    let folder = inbox(id)?;
    fs::create_dir_all(&folder)?;
    let name = folder.join(format!(
        "{}-{:016x}.link",
        dj_catalog::now(),
        rand::random::<u64>()
    ));
    vault::save(&name, &link)?;
    invoke(Some(id), &["--receive"]).inspect_err(|_| {
        let _ = fs::remove_file(name);
    })
}
pub fn receive() -> Result<Option<Link>> {
    let dir = inbox(ID)?;
    if !dir.exists() {
        return Ok(None);
    }
    let mut list = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "link"))
        .collect::<Vec<_>>();
    list.sort();
    for p in list {
        let stamp = p
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .split('-')
            .next()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);
        let fresh = dj_catalog::now().saturating_sub(stamp) < 120;
        let value = if fresh {
            vault::load::<Option<Link>>(&p)
        } else {
            Ok(None)
        };
        if fs::remove_file(&p).is_ok() && fresh {
            return value;
        }
    }
    Ok(None)
}
/// The signed manifest pins the app and every packaged worker. Keep the
/// sandbox's own activation/rollback history specific to this exact build.
/// User documents and credentials always remain in the profile.
pub fn worker_cache(root: &Path) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let path = env::current_exe()?
        .parent()
        .context("缺少插件目录")?
        .join("index.sig");
    if cfg!(test) && !path.is_file() {
        return Ok(root.to_path_buf());
    }
    let pinned = fs::read(&path)?;
    ensure!(pinned.len() <= 66000, "插件签名清单异常");
    let digest = hex::encode(Sha256::digest(pinned));
    Ok(root.join("worker-cache").join(ID).join(digest))
}
