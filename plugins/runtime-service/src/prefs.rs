//! Profile-scoped native settings. Only the core ever handles decrypted proxy credentials.
use anyhow::{ensure, Context, Result};
use dj_studio::prefs::{
    host_version, AlbumModelView, Folder, HostEdition, HostInstallKind, HostUpdateView, Mode, Op,
    Report, View,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

mod host_update;
mod media;
mod network;
mod package;
pub(crate) mod platform;
#[cfg(test)]
mod tests;
mod transfer;

const FILE: &str = dj_profile::PREFERENCES;
const LAST_HOST_UPDATE: &str = "host-update-check.dat";
#[cfg(test)]
#[test]
fn selected_backup_groups_preserve_unselected_settings() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut service = Service::consumer(root.path(), false, false, false)?;
    let mut old = service.export()?;
    old["workspace"] = "invalid/path".into();
    old["password"] = "synthetic".into();
    old["auto_check"] = true.into();
    let directories = Service::select_backup(old.clone(), [false, true, false])?.unwrap();
    assert!(directories.get("password").is_none() && directories.get("auto_check").is_none());
    assert_eq!(service.validate_import(&directories)?.len(), 1);
    assert_eq!(service.import(directories.clone())?.len(), 1);
    assert!(service.settings.workspace.is_none());
    assert!(Service::select_backup(directories, [true, false, true])?.is_none());
    let updates = Service::select_backup(old.clone(), [false, false, true])?.unwrap();
    assert!(updates.get("password").is_none() && updates.get("workspace").is_none());
    assert!(service.import(updates)?.is_empty());
    assert!(service.settings.auto_check && service.settings.password.is_empty());
    let proxy = Service::select_backup(old, [true, false, false])?.unwrap();
    assert_eq!(proxy["password"], "synthetic");
    assert!(proxy.get("package").is_none() && proxy.get("downloads").is_none());
    let legacy: dj_studio::Parts = serde_json::from_value(serde_json::json!({"prefs":false}))?;
    assert_eq!(legacy.preference_groups(), [false; 3]);
    Ok(())
}
#[derive(Default, Serialize, Deserialize)]
struct HostUpdateStatus {
    version: String,
    result: Report,
}

fn effective_auto_host_update(cfg: &Settings, edition: dj_native::host_release::Edition) -> bool {
    cfg.auto_host_update
        .unwrap_or(matches!(edition, dj_native::host_release::Edition::Online))
}

#[cfg(feature = "settings")]
pub(super) fn check_host_on_start(
    root: &Path,
    host: &Path,
    manager_pid: u32,
    class: &[u16],
) -> Result<()> {
    let key = dj_native::public_key()?;
    let base = host.parent().context("缺少宿主目录")?;
    let shape = dj_native::host_release::detect_shape(base, &key)?;
    if matches!(shape.edition, dj_native::host_release::Edition::Standalone) {
        return Ok(());
    }
    if let Ok(Some(rel)) = dj_native::host_release::current(root, &key) {
        if !host_update::is_newer(&rel.version) {
            let _ = host_update::sweep_stale_artifacts(root, &[]);
        }
    }
    let cfg: Settings = crate::vault::load(&root.join(FILE))?;
    if !effective_auto_host_update(&cfg, shape.edition) {
        let cached_available = dj_native::host_release::current(root, &key)
            .ok()
            .flatten()
            .is_some_and(|rel| {
                rel.artifact_for(shape).is_some() && host_update::is_newer(&rel.version)
            });
        host_update::notify_host(manager_pid, class, cached_available);
        return Ok(());
    }
    let origin = host_update::source_origin()?;
    let allow_http = origin.scheme() == "http";
    let proxy = cfg.proxy()?;
    match host_update::fetch_manifest_from(root, &origin, proxy.as_deref(), allow_http, &key) {
        Ok(rel) => {
            let available =
                rel.artifact_for(shape).is_some() && host_update::is_newer(&rel.version);
            let msg = if available {
                format!("启动检查 · 发现新版本 v{}", rel.version)
            } else {
                format!("启动检查 · 当前已是最新版本（v{}）", host_version())
            };
            let _ = crate::vault::save(
                &root.join(LAST_HOST_UPDATE),
                &HostUpdateStatus {
                    version: rel.version,
                    result: report(Ok(msg)),
                },
            );
            host_update::notify_host(manager_pid, class, available);
            Ok(())
        }
        Err(e) => {
            let _ = crate::vault::save(
                &root.join(LAST_HOST_UPDATE),
                &HostUpdateStatus {
                    version: String::new(),
                    result: report(Err(anyhow::anyhow!("启动检查失败 · {e}"))),
                },
            );
            Err(e)
        }
    }
}
const DOUYIN_AUTH_FILE: &str = dj_profile::AUTH;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct DouyinAuthRecord {
    cookie: String,
    updated_at: i64,
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    mode: Mode,
    address: String,
    user: String,
    password: String,
    workspace: Option<String>,
    downloads: Option<String>,
    media_path: String,
    media_hash: String,
    package: String,
    auto_check: bool,
    #[serde(default, skip_serializing)]
    auto_feed: bool,
    #[serde(default, skip_serializing)]
    feed: String,
    #[serde(default)]
    auto_host_update: Option<bool>,
}

pub struct Service {
    root: PathBuf,
    settings: Settings,
    status: View,
}

fn report(result: Result<String>) -> Report {
    Report {
        ok: result.is_ok(),
        message: result.unwrap_or_else(|e| e.to_string()),
        checked_at: dj_catalog::now() as i64,
    }
}

fn custom_dir(root: &Path, path: &str) -> Result<PathBuf> {
    let dir = Path::new(path);
    ensure!(path.len() <= 4096, "所选路径过长");
    dj_workspace::external(dir, root)?;
    crate::studio::safe_source(&dir.join("folder-check"))?;
    platform::pin_dir(dir).context("文件夹无法访问，或包含链接、映射盘")?;
    Ok(dir.to_owned())
}

fn local_input(root: &Path, path: &str) -> Result<std::fs::File> {
    ensure!(path.len() <= 4096, "所选路径过长");
    let file = crate::session::local_file(path)?;
    let normalized = |p: &Path| p.to_string_lossy().replace('/', "\\").to_lowercase();
    ensure!(
        !normalized(file).starts_with(&format!("{}\\", normalized(root))),
        "不能从当前配置目录选择文件"
    );
    crate::session::pinned_local(file, true)?
        .pop()
        .context("未找到本地文件")
}

impl Service {
    // Consumer paths deliberately skip update checks, system integration,
    // model scans and unrelated credentials.
    pub fn consumer(root: &Path, paths: bool, media: bool, network: bool) -> Result<Self> {
        let mut settings = Settings::default();
        if paths {
            let p = dj_profile::paths(root)?;
            settings.workspace = p.workspace;
            settings.downloads = p.downloads;
        }
        if media {
            let p = dj_profile::media(root)?;
            settings.downloads = p.downloads;
            settings.media_path = p.media_path;
            settings.media_hash = p.media_hash;
        }
        if network {
            let p = dj_profile::network(root)?;
            settings.mode = p.mode;
            settings.address = p.address;
            settings.user = p.user;
            settings.password = p.password;
            settings.validate_network()?;
        }
        Ok(Self {
            root: root.into(),
            settings,
            status: View::default(),
        })
    }
    pub fn consumer_view(&self) -> View {
        View {
            workspace: self.settings.workspace.clone().unwrap_or_default(),
            downloads: self.settings.downloads.clone().unwrap_or_default(),
            default_downloads: self.downloads_dir().display().to_string(),
            media_path: self.settings.media_path.clone(),
            ..Default::default()
        }
    }
    pub fn open(root: &Path) -> Result<Self> {
        let settings: Settings = crate::vault::load(&root.join(FILE))?;
        settings.validate_network()?;
        let mut service = Self {
            root: root.to_path_buf(),
            settings,
            status: View {
                auto_start: platform::startup(root).ok(),
                ..Default::default()
            },
        };
        if service.settings.auto_check && !service.settings.package.is_empty() {
            service.check_update();
        }
        if service.settings.workspace.is_some() && service.workspace().is_none() {
            service.status.notice =
                "默认工作目录不可用，已回到本机文档。请在设置中重新选择。".into();
        }
        Ok(service)
    }

    pub fn proxy(&self) -> Result<Option<String>> {
        self.settings.proxy()
    }

    pub fn workspace(&self) -> Option<PathBuf> {
        custom_dir(&self.root, self.settings.workspace.as_deref()?).ok()
    }

    pub fn downloads_dir(&self) -> PathBuf {
        self.settings
            .downloads
            .as_deref()
            .and_then(|path| custom_dir(&self.root, path).ok())
            .unwrap_or_else(|| self.root.join("downloads"))
    }

    pub fn open_downloads_dir(&self) -> Result<()> {
        let dir = self.downloads_dir();
        if self.settings.downloads.is_none() {
            std::fs::create_dir_all(&dir)?;
        }
        platform::show(&dir)
    }

    pub(crate) fn configured_ffmpeg(&self) -> Result<(PathBuf, String)> {
        let summary = media::check(&self.root, &self.settings)?;
        Ok((PathBuf::from(&self.settings.media_path), summary))
    }
    pub fn verified_ffmpeg(&self) -> Option<(PathBuf, String)> {
        if !self.settings.media_path.is_empty() {
            // A changed configured binary must never be retried through PATH.
            return self.configured_ffmpeg().ok();
        }
        media::detect(&self.root)
            .ok()
            .map(|(path, hash)| (PathBuf::from(path), media::summary(&hash)))
    }

    pub fn valid_lan(&self, lan: &dj_studio::prefs::LanPreferences) -> bool {
        lan.save_directory
            .as_ref()
            .is_none_or(|dir| custom_dir(&self.root, dir).is_ok())
    }
    pub fn view(&self) -> View {
        let cfg = &self.settings;
        let workspace = cfg
            .workspace
            .clone()
            .unwrap_or_else(|| self.root.join("documents").display().to_string());
        let (douyin_auth_ok, douyin_auth_hint) = self.douyin_auth_status();
        let album_models = dj_album_models::status(&self.root)
            .into_iter()
            .map(|g| AlbumModelView {
                id: g.id,
                name: g.name,
                description: g.description,
                total_bytes: g.total_bytes,
                downloaded_bytes: g.downloaded_bytes,
                ready: g.ready,
                partial: g.partial,
                error: g.error,
            })
            .collect();
        let shape = host_update::current_shape();
        let edition = match shape.edition {
            dj_native::host_release::Edition::Online => HostEdition::Online,
            dj_native::host_release::Edition::Offline => HostEdition::Offline,
            dj_native::host_release::Edition::Standalone => HostEdition::Standalone,
        };
        let install_kind = match shape.install {
            dj_native::host_release::InstallKind::Setup => HostInstallKind::Setup,
            dj_native::host_release::InstallKind::Portable => HostInstallKind::Portable,
        };
        let auto_host_update = effective_auto_host_update(cfg, shape.edition);
        let host_base = crate::bridge::host()
            .ok()
            .and_then(|p| p.parent().map(Path::to_owned));
        let host_update = dj_native::public_key()
            .ok()
            .and_then(|key| {
                dj_native::host_release::current(&self.root, &key)
                    .ok()
                    .flatten()
            })
            .and_then(|rel| {
                if !host_update::is_newer(&rel.version) {
                    return None;
                }
                let artifact = rel.artifact_for(shape)?;
                let (partial_bytes, ready, cached_path) =
                    host_update::cached_state(&self.root, artifact);
                let abi_changed =
                    host_update::runtime_abi_changed(&self.root, host_base.as_deref(), &rel);
                Some(HostUpdateView {
                    version: rel.version.clone(),
                    tag: rel.tag.clone(),
                    notes: rel.notes.clone(),
                    file: artifact.file.clone(),
                    size: artifact.size,
                    sha256: artifact.sha256.clone(),
                    partial_bytes,
                    runtime_abi_changed: abi_changed,
                    ready,
                    cached_path,
                })
            });
        let host_update_report = self.status.host_update_report.clone().or_else(|| {
            let recent =
                crate::vault::load::<HostUpdateStatus>(&self.root.join(LAST_HOST_UPDATE)).ok()?;
            (dj_catalog::now().saturating_sub(recent.result.checked_at as u64) < 86400)
                .then_some(recent.result)
        });
        View {
            lan: dj_profile::lan(&self.root).unwrap_or_default(),
            edition,
            install_kind,
            auto_host_update,
            host_update,
            host_update_report,
            auto_feed: false,
            online: None,
            mode: cfg.mode,
            address: cfg.address.clone(),
            authenticated: !cfg.user.is_empty(),
            workspace,
            custom_workspace: cfg.workspace.is_some(),
            // Do not pass a removed folder or a newly swapped junction to a native dialog.
            downloads: cfg
                .downloads
                .as_deref()
                .filter(|path| custom_dir(&self.root, path).is_ok())
                .unwrap_or_default()
                .to_owned(),
            default_downloads: self.downloads_dir().display().to_string(),
            douyin_auth_ok,
            douyin_auth_hint,
            album_models,
            windows_ocr_ready: crate::ai_tools::ocr::available(),
            media_path: cfg.media_path.clone(),
            media_hash: cfg.media_hash.clone(),
            package: cfg.package.clone(),
            feed: String::new(),
            auto_check: cfg.auto_check,
            ..self.status.clone()
        }
    }

    fn douyin_auth_status(&self) -> (bool, String) {
        let rec: DouyinAuthRecord =
            crate::vault::load(&self.root.join(DOUYIN_AUTH_FILE)).unwrap_or_default();
        if rec.cookie.trim().is_empty() {
            (false, "未配置抖音账号 Cookie".into())
        } else if let Ok((_, has_session)) =
            dj_studio::downloader::validate_cookie_header(&rec.cookie)
        {
            if has_session {
                (true, "已保存抖音登录 Cookie（DPAPI 本机保护）".into())
            } else {
                (
                    false,
                    "Cookie 缺少会话标识，请重新登录并粘贴完整 Cookie".into(),
                )
            }
        } else {
            (false, "Cookie 格式异常，请重新保存".into())
        }
    }

    /// Only used inside the parent service's authenticated, password-encrypted backup.
    pub fn export(&self) -> Result<Value> {
        Ok(serde_json::to_value(&self.settings)?)
    }

    /// Limit both export and restore to whole groups. Legacy files contain all
    /// three groups; deprecated feed fields are accepted and ignored.
    pub fn select_backup(json: Value, selected: [bool; 3]) -> Result<Option<Value>> {
        const GROUPS: [&[&str]; 3] = [
            &["mode", "address", "user", "password"],
            &["workspace", "downloads", "media_path", "media_hash"],
            &["package", "auto_check", "auto_host_update"],
        ];
        const LEGACY_IGNORED: [&str; 2] = ["auto_feed", "feed"];
        let map = json.as_object().context("应用设置备份格式无效")?;
        ensure!(
            map.keys().all(|k| {
                GROUPS.iter().any(|g| g.contains(&k.as_str()))
                    || LEGACY_IGNORED.contains(&k.as_str())
            }),
            "未知的设置字段"
        );
        let mut result = serde_json::Map::new();
        for (fields, enabled) in GROUPS.into_iter().zip(selected) {
            if !enabled || !fields.iter().any(|key| map.contains_key(*key)) {
                continue;
            }
            for &key in fields {
                let value = match map.get(key) {
                    Some(v) => v.clone(),
                    None if key == "auto_host_update" => Value::Null,
                    None => anyhow::bail!("应用设置备份缺少字段 {key}"),
                };
                result.insert(key.to_owned(), value);
            }
        }
        Ok((!result.is_empty()).then_some(Value::Object(result)))
    }

    fn decoded(&self, json: &Value, strict_paths: bool) -> Result<(Settings, Vec<String>)> {
        let mut merged = self.export()?;
        merged
            .as_object_mut()
            .unwrap()
            .extend(json.as_object().context("应用设置备份格式无效")?.clone());
        let mut cfg: Settings =
            serde_json::from_value(merged).map_err(|_| anyhow::anyhow!("应用设置备份格式无效"))?;
        cfg.validate_network()?;
        // Legacy custom feed fields are ignored on restore and never persisted.
        cfg.auto_feed = false;
        cfg.feed.clear();
        // A backup must never escalate auto_host_update to Some(true) without existing consent.
        cfg.auto_host_update = match (self.settings.auto_host_update, cfg.auto_host_update) {
            (Some(false), _) => Some(false),
            (existing, Some(true)) | (existing, None) => existing,
            (_, Some(false)) => Some(false),
        };
        let mut skipped = Vec::new();
        if strict_paths {
            for dir in [&cfg.workspace, &cfg.downloads].into_iter().flatten() {
                custom_dir(&self.root, dir).context("备份中的工作目录或导出目录在本机不可用")?;
            }
            if !cfg.media_path.is_empty() {
                media::check(&self.root, &cfg).context("备份中的 FFmpeg 不可用或已被替换")?;
            } else {
                ensure!(cfg.media_hash.is_empty(), "FFmpeg 配置缺少路径");
            }
            if !cfg.package.is_empty() {
                package::check(&self.root, &cfg.package).context("备份中的离线包不可用")?;
            }
        } else if json.get("workspace").is_some() {
            if let Some(dir) = &cfg.workspace {
                if custom_dir(&self.root, dir).is_err() {
                    skipped.push(format!("工作目录({dir})"));
                    cfg.workspace = self.settings.workspace.clone();
                }
            }
            if let Some(dir) = &cfg.downloads {
                if custom_dir(&self.root, dir).is_err() {
                    skipped.push(format!("下载目录({dir})"));
                    cfg.downloads = self.settings.downloads.clone();
                }
            }
            if !cfg.media_path.is_empty() {
                if media::check(&self.root, &cfg).is_err() {
                    skipped.push(format!("FFmpeg({})", cfg.media_path));
                    cfg.media_path = self.settings.media_path.clone();
                    cfg.media_hash = self.settings.media_hash.clone();
                }
            } else {
                cfg.media_hash.clear();
            }
        }
        if !strict_paths && json.get("package").is_some() {
            if !cfg.package.is_empty() && package::check(&self.root, &cfg.package).is_err() {
                skipped.push(format!("离线包({})", cfg.package));
                cfg.package = self.settings.package.clone();
                cfg.auto_check = self.settings.auto_check;
            }
        }
        Ok((cfg, skipped))
    }

    pub fn validate_import(&self, json: &Value) -> Result<Vec<String>> {
        self.decoded(json, false).map(|(_, skipped)| skipped)
    }

    pub fn import(&mut self, json: Value) -> Result<Vec<String>> {
        let (next, skipped) = self.decoded(&json, false)?;
        self.save(next)?;
        self.status = View {
            auto_start: self.status.auto_start,
            ..Default::default()
        };
        Ok(skipped)
    }

    fn save(&mut self, next: Settings) -> Result<()> {
        next.validate_network()?;
        crate::vault::save(&self.root.join(FILE), &next)?;
        self.settings = next;
        self.status.diagnostics.clear();
        Ok(())
    }

    fn open_folder(&self, folder: Folder) -> Result<()> {
        let cfg = &self.settings;
        let dir = match folder {
            Folder::Workspace => match &cfg.workspace {
                Some(path) => custom_dir(&self.root, path)?,
                None => self.root.join("documents"),
            },
            Folder::Downloads => {
                if let Some(path) = cfg.downloads.as_deref() {
                    custom_dir(&self.root, path)?
                } else {
                    return self.open_downloads_dir();
                }
            }
            Folder::AlbumModels => {
                let dir = dj_album_models::models_dir(&self.root);
                std::fs::create_dir_all(&dir)?;
                dir
            }
            Folder::HostUpdates => {
                let dir = dj_native::host_release::directory(&self.root);
                std::fs::create_dir_all(&dir)?;
                dir
            }
            Folder::Media | Folder::Updates => {
                let file = if folder == Folder::Media {
                    &cfg.media_path
                } else {
                    &cfg.package
                };
                if folder != Folder::Media || !media::owned(&self.root, cfg) {
                    local_input(&self.root, file)?;
                }
                Path::new(file)
                    .parent()
                    .context("缺少文件父目录")?
                    .to_path_buf()
            }
        };
        platform::show(&dir)
    }

    fn check_update(&mut self) {
        let result = package::check(&self.root, &self.settings.package);
        if let Ok((true, message)) = &result {
            self.status.notice = message.clone();
        }
        self.status.update = Some(report(result.map(|(_, msg)| msg)));
    }

    fn diagnostics(&self) -> Vec<Report> {
        let mut checks = vec![
            report(platform::vault_probe(&self.root).context("本机加密存储读写失败")),
            report(platform::bundles()),
            report((|| {
                let _pin = platform::pin_dir(&self.root)?;
                for path in [&self.settings.workspace, &self.settings.downloads]
                    .into_iter()
                    .flatten()
                {
                    custom_dir(&self.root, path).context("自定义目录不可用或不满足隔离要求")?;
                }
                Ok("目录检查 · 当前配置和自定义目录均在本地，路径未经过链接".into())
            })()),
        ];
        if !self.settings.media_path.is_empty() {
            checks.push(report(media::check(&self.root, &self.settings)));
        }
        checks
    }

    pub fn handle(&mut self, op: Op) -> Result<View> {
        self.status.notice.clear();
        let mut next = self.settings.clone();
        match op {
            Op::Switch(_) | Op::Manual { .. } | Op::ClearProxy => {
                match op {
                    Op::Switch(mode) => next.mode = mode,
                    Op::Manual {
                        address,
                        user,
                        password,
                    } => next.manual(&address, user, password)?,
                    Op::ClearProxy => {
                        if next.mode == Mode::Manual {
                            next.mode = Mode::System;
                        }
                        next.address.clear();
                        next.user.clear();
                        next.password.clear();
                    }
                    _ => unreachable!(),
                }
                self.save(next)?;
                self.status.network = None;
                self.status.notice = "网络设置已保存，新请求将使用当前连接方式".into();
            }
            Op::TestNetwork => {
                self.status.network = Some(report(network::test(self.proxy()?.as_deref())));
            }
            Op::Workspace(path) => {
                if let Some(value) = &path {
                    custom_dir(&self.root, value)?;
                }
                next.workspace = path;
                self.save(next)?;
                self.status.notice =
                    "默认工作目录将在下次打开窗口时生效，原有文档保留在原位置".into();
            }
            Op::Downloads(path) => {
                if let Some(value) = &path {
                    custom_dir(&self.root, value)?;
                }
                next.downloads = path;
                self.save(next)?;
                self.status.notice = "导出目录已保存".into();
            }
            Op::LanDirectory(path) => {
                if let Some(ref p) = path {
                    custom_dir(&self.root, p)?;
                }
                let mut lan = dj_profile::lan(&self.root)?;
                lan.save_directory = path;
                dj_profile::set_lan(&self.root, &lan)?;
            }
            Op::LanPin(pin) => {
                let mut lan = dj_profile::lan(&self.root)?;
                lan.auto_pin_in_qr = pin;
                dj_profile::set_lan(&self.root, &lan)?;
            }
            Op::Open(folder) => self.open_folder(folder)?,
            Op::Media(_)
            | Op::DetectMedia
            | Op::ImportMedia(_)
            | Op::OfficialMedia
            | Op::DownloadMedia { .. } => {
                let (path, hash) = match op {
                    Op::OfficialMedia => {
                        transfer::official_component(&self.root, self.proxy()?.as_deref())?
                    }
                    Op::ImportMedia(path) => {
                        let expected = media::read(&self.root, &path)?;
                        media::store(&self.root, local_input(&self.root, &path)?, Some(&expected))?
                    }
                    Op::DownloadMedia { url, sha256 } => {
                        transfer::component(&self.root, &url, &sha256, self.proxy()?.as_deref())?
                    }
                    Op::Media(Some(path)) => {
                        let hash = media::read(&self.root, &path)?;
                        (path, hash)
                    }
                    Op::DetectMedia => media::detect(&self.root)?,
                    _ => (String::new(), String::new()),
                };
                let result = (!hash.is_empty()).then(|| report(Ok(media::summary(&hash))));
                next.media_path = path;
                next.media_hash = hash;
                self.save(next)?;
                self.status.media = result;
                self.status.notice = "FFmpeg 设置已保存".into();
            }
            Op::ProbeMedia { path, sha256 } => {
                ensure!(
                    path == self.settings.media_path && sha256 == self.settings.media_hash,
                    "组件已变化，请重新确认"
                );
                self.status.media = Some(report(media::probe(&self.root, &self.settings)));
            }
            Op::CheckMedia => {
                self.status.media = Some(report(media::check(&self.root, &self.settings)))
            }
            Op::Package(path) => {
                let result = path
                    .as_ref()
                    .map(|p| package::check(&self.root, p))
                    .transpose()?;
                next.package = path.unwrap_or_default();
                if next.package.is_empty() {
                    next.auto_check = false;
                }
                self.save(next)?;
                self.status.update = result.map(|(_, msg)| report(Ok(msg)));
                self.status.notice = "离线包设置已保存".into();
            }
            Op::CheckUpdate => self.check_update(),
            Op::InstallUpdate => {
                let installed = package::install(&self.root, &self.settings.package)?;
                self.status.notice = format!(
                    "新版本已暂存至 {}，正在请求安全退出并原位切换。若取消退出，当前版本将保持不变，可稍后重新发起切换。",
                    installed.display()
                );
            }
            Op::CheckHostUpdate => {
                self.status.host_update_report = None;
                let shape = host_update::current_shape();
                if matches!(shape.edition, dj_native::host_release::Edition::Standalone) {
                    self.status.host_update_report = Some(report(Err(anyhow::anyhow!(
                        "当前为开发独立运行模式，不检查官方在线更新"
                    ))));
                } else {
                    let outcome = (|| -> Result<String> {
                        let base = host_update::source_origin()?;
                        let allow_http = base.scheme() == "http";
                        let key = dj_native::public_key()?;
                        let rel = host_update::fetch_manifest_from(
                            &self.root,
                            &base,
                            self.proxy()?.as_deref(),
                            allow_http,
                            &key,
                        )?;
                        let available = rel.artifact_for(shape).is_some()
                            && host_update::is_newer(&rel.version);
                        let msg = if available {
                            format!("发现新版本 · v{}", rel.version)
                        } else {
                            format!("当前已是最新版本（v{}）", host_version())
                        };
                        let _ = crate::vault::save(
                            &self.root.join(LAST_HOST_UPDATE),
                            &HostUpdateStatus {
                                version: rel.version,
                                result: report(Ok(msg.clone())),
                            },
                        );
                        host_update::notify_host_from_controller(available);
                        Ok(msg)
                    })();
                    self.status.host_update_report = Some(report(outcome));
                }
            }
            Op::DownloadHostUpdate => {
                let shape = host_update::current_shape();
                ensure!(
                    !matches!(shape.edition, dj_native::host_release::Edition::Standalone),
                    "当前为开发独立运行模式，不支持在线下载更新"
                );
                let key = dj_native::public_key()?;
                let rel = dj_native::host_release::current(&self.root, &key)?
                    .context("尚未检测到更新清单，请先检查更新")?;
                ensure!(
                    host_update::is_newer(&rel.version),
                    "当前已是最新版本（v{}）",
                    host_version()
                );
                let artifact = rel
                    .artifact_for(shape)
                    .context("当前发行形态不支持自动在线更新")?;
                let base = host_update::source_origin()?;
                let allow_http = base.scheme() == "http";
                let path = host_update::download_artifact_from(
                    &self.root,
                    &base,
                    &rel,
                    artifact,
                    self.proxy()?.as_deref(),
                    allow_http,
                )?;
                self.status.notice =
                    format!("更新包 v{} 已下载并校验完成，可立即安装。", rel.version);
                self.status.host_update_report =
                    Some(report(Ok(format!("已就绪 · {}", path.display()))));
                host_update::notify_host_from_controller(true);
            }
            Op::ApplyHostUpdate => {
                let shape = host_update::current_shape();
                ensure!(
                    !matches!(shape.edition, dj_native::host_release::Edition::Standalone),
                    "当前为开发独立运行模式，不支持自动安装更新"
                );
                let key = dj_native::public_key()?;
                let rel = dj_native::host_release::current(&self.root, &key)?
                    .context("尚未检测到更新清单，请先检查更新")?;
                let artifact = rel
                    .artifact_for(shape)
                    .context("当前发行形态不支持自动在线更新")?;
                let host = crate::bridge::host()?;
                self.status.notice =
                    host_update::launch_apply(&self.root, &host, shape, &rel, artifact)?;
            }
            Op::DiscardHostUpdate => {
                host_update::discard(&self.root, dj_native::public_key().ok().as_ref())?;
                self.status.host_update_report = None;
                self.status.notice = "已清除本地更新下载缓存".into();
                let still_available = self.view().host_update.is_some();
                host_update::notify_host_from_controller(still_available);
            }
            Op::AutoHostUpdate(on) => {
                next.auto_host_update = Some(on);
                self.save(next)?;
                self.status.notice = if on {
                    "已开启启动时自动检查官方更新"
                } else {
                    "已关闭启动时自动检查官方更新"
                }
                .into();
            }
            Op::AutoCheck(on) => {
                next.auto_check = on;
                self.save(next)?;
                self.status.notice = "启动检查设置已保存".into();
            }
            Op::AutoStart(on) => {
                self.status.auto_start = Some(platform::set_startup(&self.root, on)?);
                self.status.notice = "已核对当前用户的开机启动项".into();
            }
            Op::Diagnose => {
                self.status.diagnostics = self.diagnostics();
                self.status.auto_start = platform::startup(&self.root).ok();
            }
            Op::DouyinOpenLogin => {
                platform::open_validated_url("https://www.douyin.com/")?;
                self.status.notice =
                    "已在系统浏览器打开抖音，登录后请复制 Cookie 粘贴到下方保存".into();
            }
            Op::DouyinSaveCookie(raw) => {
                let (clean, has_session) = dj_studio::downloader::validate_cookie_header(&raw)?;
                ensure!(
                    has_session,
                    "未检测到会话 Cookie（如 sessionid），请确认已登录并复制完整请求 Cookie"
                );
                let rec = DouyinAuthRecord {
                    cookie: clean,
                    updated_at: dj_catalog::now() as i64,
                };
                crate::vault::save(&self.root.join(DOUYIN_AUTH_FILE), &rec)?;
                self.status.notice = "抖音授权已保存，视频下载器与设置共用当前配置".into();
            }
            Op::DouyinClearAuth => {
                let p = self.root.join(DOUYIN_AUTH_FILE);
                if p.exists() {
                    std::fs::remove_file(&p)?;
                }
                self.status.notice = "已清除抖音登录 Cookie".into();
            }
            Op::AlbumModelDownload(id) => {
                let proxy = self.proxy()?;
                crate::progress::report_progress(format!("开始下载相册模型「{id}」…"), 0);
                let started = std::time::Instant::now();
                let mut last_report = started - std::time::Duration::from_secs(1);
                let mut initial_done: Option<u64> = None;
                let st = dj_album_models::download(
                    &self.root,
                    &id,
                    proxy.as_deref(),
                    crate::progress::check,
                    |done, total| {
                        let base = *initial_done.get_or_insert(done);
                        if last_report.elapsed().as_millis() < 200 && (total == 0 || done < total) {
                            return;
                        }
                        last_report = std::time::Instant::now();
                        if total > 0 && done >= total {
                            crate::progress::report_progress(
                                format!("正在校验相册模型「{id}」完整性…"),
                                99,
                            );
                            return;
                        }
                        let pct = if total > 0 {
                            ((done * 100) / total).min(98) as u8
                        } else {
                            0
                        };
                        let elapsed = started.elapsed().as_secs_f64().max(0.001);
                        let speed =
                            (done.saturating_sub(base) as f64 / (1024.0 * 1024.0)) / elapsed;
                        crate::progress::report_progress(
                            format!(
                                "正在下载相册模型「{id}」 {pct}%（{:.1} / {:.1} MiB · {speed:.2} MiB/s）",
                                done as f64 / (1024.0 * 1024.0),
                                total as f64 / (1024.0 * 1024.0),
                            ),
                            pct,
                        );
                    },
                )?;
                self.status.notice = format!("相册模型「{}」下载并校验完成", st.name);
            }
            Op::AlbumModelVerify(id) => {
                crate::progress::report(&format!("正在校验相册模型「{id}」SHA-256…"));
                let st = dj_album_models::verify_with(&self.root, &id, crate::progress::check)?;
                self.status.notice = if st.ready {
                    format!("相册模型「{}」SHA-256 校验通过", st.name)
                } else {
                    st.error
                };
            }
            Op::AlbumModelRemove(id) => {
                dj_album_models::remove(&self.root, &id)?;
                self.status.notice = "已删除所选相册模型文件（照片、人物与检索索引已保留）".into();
            }
            Op::AlbumModelImportZip(path) => {
                crate::progress::report("正在从压缩包导入并校验相册模型…");
                let file = Path::new(&path);
                let _pins = crate::session::pinned_local(file, true)?;
                let imported =
                    dj_album_models::import_zip_with(&self.root, file, crate::progress::check)?;
                self.status.notice = format!("已从压缩包导入并校验 {} 个模型文件", imported.len());
            }
            Op::AlbumModelImportDir(dir_path) => {
                crate::progress::report("正在从目录导入并校验相册模型…");
                let dir = Path::new(&dir_path);
                let _pins = platform::pin_dir(dir)?;
                let imported =
                    dj_album_models::import_dir_with(&self.root, dir, crate::progress::check)?;
                self.status.notice = format!("已从目录导入并校验 {} 个模型文件", imported.len());
            }
        }
        Ok(self.view())
    }
}

#[cfg(all(test, feature = "settings"))]
#[test]
fn review_cancelled_model_actions() -> Result<()> {
    use std::{
        os::windows::process::CommandExt,
        process::{Command, Stdio},
        sync::{
            atomic::{AtomicBool, Ordering},
            Arc, Mutex,
        },
    };
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    std::fs::create_dir_all(&root)?;
    let mut prefs = Service::open(&root)?;
    let dir = tmp.path().join("empty-dir");
    std::fs::create_dir_all(&dir)?;
    let archive = tmp.path().join("empty.zip");
    zip::ZipWriter::new(std::fs::File::create(&archive)?).finish()?;
    let mut reader = Command::new(
        std::path::PathBuf::from(std::env::var("SystemRoot")?).join("System32/more.com"),
    )
    .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::null())
    .spawn()?;
    let pipe = Arc::new(Mutex::new(reader.stdin.take().unwrap()));
    let stop = Arc::new(AtomicBool::new(false));
    let guard = crate::progress::Guard::start(&pipe, &stop, false);
    stop.store(true, Ordering::Release);
    assert!(crate::progress::check().is_err());
    let mut cancelled = 0;
    for (name, op) in [
        ("verify", Op::AlbumModelVerify("vision".into())),
        (
            "directory",
            Op::AlbumModelImportDir(dir.to_string_lossy().into_owned()),
        ),
        (
            "archive",
            Op::AlbumModelImportZip(archive.to_string_lossy().into_owned()),
        ),
    ] {
        let result = match prefs.handle(op) {
            Ok(view) => format!("ok: {}", view.notice),
            Err(e) => format!("err: {e}"),
        };
        println!("cancelled=true {name} -> {result}");
        if result.contains("操作已取消") {
            cancelled += 1;
        }
    }
    drop(guard);
    drop(pipe);
    reader.wait()?;
    assert_eq!(cancelled, 3);
    Ok(())
}
