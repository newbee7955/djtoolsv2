use super::*;
use crate::{tray, vault};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::io::{Read, Write};
use zeroize::Zeroizing;

// Only the core ever holds decrypted backup data. The window gets a short
// summary and a one-use capability, invalidated by any unrelated operation.
#[derive(Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct Bundle {
    version: u32,
    general: Option<Options>,
    #[serde(default)]
    sources: Option<Value>,
    // Do not transport registration, storage paths or shortcuts to another profile.
    #[serde(default)]
    capture: Option<(bool, u32, bool)>,
    ai: Option<Value>,
    prefs: Option<Value>,
    #[serde(default)]
    samba: Option<Value>,
    #[serde(default)]
    object_storage: Option<Value>,
    #[serde(default)]
    lan: Option<dj_studio::prefs::LanPreferences>,
}
pub(super) struct Restore {
    nonce: u64,
    time: Instant,
    bundle: Bundle,
    mode: dj_studio::RestoreMode,
}
fn set_global_shortcut(key: dj_studio::Shortcut) -> Result<()> {
    #[cfg(all(feature = "settings", not(test)))]
    {
        return crate::services::shortcut(key);
    }
    #[cfg(any(not(feature = "settings"), test))]
    {
        tray::set_shortcut(key)
    }
}
impl Studio {
    pub(super) fn count(&self) -> Result<usize> {
        let key = self.ai.view().embedding_id();
        if key.is_empty() {
            return Ok(0);
        }
        #[cfg(feature = "knowledge")]
        return self.kb.vector_count(&key);
        #[cfg(feature = "settings")]
        if crate::bridge::enabled(KB) {
            return Ok(crate::bridge::rpc(KB, "config.count", &key)
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0));
        }
        #[allow(unreachable_code)]
        Ok(0)
    }
    pub(super) fn configuration(&self, notice: String) -> Result<Box<Configuration>> {
        Ok(Box::new(Configuration {
            options: self.options,
            ai: if cfg!(any(feature = "settings", feature = "knowledge")) {
                self.ai.view()
            } else if cfg!(feature = "album") {
                crate::ai::Service::public_view(&self.root).unwrap_or_default()
            } else {
                Default::default()
            },
            prefs: if cfg!(feature = "settings") {
                self.prefs.view()
            } else {
                self.prefs.consumer_view()
            },
            count: if cfg!(any(feature = "settings", feature = "knowledge")) {
                self.count()?
            } else {
                0
            },
            notice,
        }))
    }
    pub(super) fn change_options(&mut self, options: Options) -> Result<()> {
        // The knowledge UI owns only these three switches. Do not write a
        // stale theme, shortcut or home selection back from another window.
        #[cfg(feature = "knowledge")]
        let options = Options {
            semantic: options.semantic,
            model_first: options.model_first,
            private_first: options.private_first,
            ..dj_profile::options(&self.root)?
        };
        let changed = cfg!(feature = "settings") && options.shortcut != self.options.shortcut;
        if changed {
            set_global_shortcut(options.shortcut)?;
        }
        if let Err(e) = dj_profile::set_options(&self.root, &options) {
            if changed {
                let _ = set_global_shortcut(self.options.shortcut);
            }
            return Err(e);
        }
        self.options = options;
        Ok(())
    }
    pub(super) fn configure(&mut self, options: Options) -> Result<Update> {
        if (options.semantic && !self.options.semantic)
            || (options.model_first && !self.options.model_first)
        {
            ensure!(
                vault::load::<dj_studio::capture::Prefs>(&self.root.join("capture.dat"))?.ai,
                "请先在知识库设置中启用 AI"
            );
        }
        self.change_options(options)?;
        Ok(Update::Configuration(
            self.configuration("偏好已保存".into())?,
        ))
    }
    fn validate_profile_list(v: &Value, label: &str, required: &[&str]) -> Result<usize> {
        let arr = v
            .as_array()
            .with_context(|| format!("{label}备份格式无效"))?;
        ensure!(arr.len() <= 64, "{label}数量超过 64 条上限");
        for item in arr {
            let obj = item
                .as_object()
                .with_context(|| format!("{label}条目无效"))?;
            for key in required {
                let val = obj
                    .get(*key)
                    .and_then(|s| s.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                ensure!(!val.is_empty(), "{label}缺少必要字段：{key}");
            }
        }
        Ok(arr.len())
    }
    fn restore_profile_list(
        path: &Path,
        incoming: Value,
        mode: dj_studio::RestoreMode,
    ) -> Result<()> {
        let incoming = incoming.as_array().cloned().context("存储配置列表无效")?;
        let next = match mode {
            dj_studio::RestoreMode::Overwrite => incoming,
            dj_studio::RestoreMode::Merge => {
                let mut existing = vault::load::<Vec<Value>>(path).unwrap_or_default();
                for item in incoming {
                    let id = item.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    if let Some(slot) = existing.iter_mut().find(|cur| {
                        cur.get("id").and_then(|v| v.as_str()) == Some(id) && !id.is_empty()
                    }) {
                        *slot = item;
                    } else if existing.len() < 64 {
                        existing.push(item);
                    }
                }
                existing
            }
        };
        vault::save(path, &next)
    }
    fn bundle(&self, parts: Parts) -> Result<Bundle> {
        ensure!(
            parts.ai
                || parts.preference_groups().contains(&true)
                || parts.general
                || parts.samba
                || parts.object_storage
                || parts.lan,
            "请至少选择一项配置"
        );
        Ok(Bundle {
            version: 1,
            lan: parts.lan.then(|| dj_profile::lan(&self.root)).transpose()?,
            general: parts.general.then_some(self.options),
            sources: (parts.general && crate::bridge::enabled(KB))
                .then(|| self.export_sources())
                .transpose()?,
            capture: if parts.general {
                let p = vault::load::<dj_studio::capture::Prefs>(&self.root.join("capture.dat"))?;
                Some((p.archive, p.limit_mb, p.ai))
            } else {
                None
            },
            ai: parts.ai.then(|| self.ai.export()).transpose()?,
            prefs: if parts.preference_groups().contains(&true) {
                crate::prefs::Service::select_backup(
                    self.prefs.export()?,
                    parts.preference_groups(),
                )?
            } else {
                None
            },
            samba: if parts.samba {
                let list = vault::load::<Vec<Value>>(&self.root.join("samba-profiles.dat"))?;
                Some(Value::Array(list))
            } else {
                None
            },
            object_storage: if parts.object_storage {
                let list = vault::load::<Vec<Value>>(&self.root.join("album-s3-profiles.dat"))?;
                Some(Value::Array(list))
            } else {
                None
            },
        })
    }
    fn backup_path(path: &str) -> Result<&Path> {
        let file = session::local_file(path)?;
        ensure!(
            file.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("dj2backup")),
            "请选择 .dj2backup 格式的豆角 2.0 配置文件"
        );
        Ok(file)
    }
    pub(super) fn export_config(
        &self,
        path: &str,
        password: String,
        parts: Parts,
    ) -> Result<Update> {
        let password = Zeroizing::new(password);
        let path = Self::backup_path(path)?;
        let _pins = session::pinned_local(path, false)?;
        let bytes = Zeroizing::new(serde_json::to_vec(&self.bundle(parts)?)?);
        let data = vault::seal(&password, &bytes)?;
        let mut out = tempfile::NamedTempFile::new_in(path.parent().context("目录不存在")?)?;
        out.write_all(&data)?;
        out.as_file().sync_all()?;
        out.persist_noclobber(path)
            .context("无法保存，另选一个未使用的文件名")?;
        Ok(Update::Notice("已导出加密配置，请单独保管备份密码".into()))
    }
    pub(super) fn preview_config(
        &mut self,
        path: &str,
        password: String,
        parts: Parts,
        mode: dj_studio::RestoreMode,
    ) -> Result<Update> {
        let password = Zeroizing::new(password);
        let mut pins = session::pinned_local(Self::backup_path(path)?, true)?;
        let file = pins.pop().context("缺少备份文件")?;
        let mut data = Vec::new();
        file.take((vault::MAX_BYTES + 1) as u64)
            .read_to_end(&mut data)?;
        let bytes = Zeroizing::new(vault::open(&password, &data)?);
        let mut b: Bundle =
            serde_json::from_slice(&bytes).map_err(|_| anyhow::anyhow!("备份结构无效"))?;
        ensure!(b.version == 1, "无法识别的备份版本");
        if !parts.lan {
            b.lan = None;
        }
        if !parts.ai {
            b.ai = None
        }
        if !parts.general {
            b.sources = None;
            b.capture = None;
            b.general = None
        }
        if let Some(prefs) = b.prefs.take() {
            if parts.preference_groups().contains(&true) {
                b.prefs = crate::prefs::Service::select_backup(prefs, parts.preference_groups())?;
            }
        }
        if !parts.samba {
            b.samba = None
        }
        if !parts.object_storage {
            b.object_storage = None
        }
        let mut items = Vec::new();
        let mut skipped_notes = Vec::new();
        if let Some(ref mut lan) = b.lan {
            if !self.prefs.valid_lan(lan) {
                lan.save_directory = dj_profile::lan(&self.root)?.save_directory;
                skipped_notes.push("局域网接收目录在本机不可用，保留当前目录".to_owned());
            }
            items.push("局域网传输接收目录和二维码 PIN 偏好".into());
        }
        if let Some(ref v) = b.sources {
            self.validate_sources(v)?;
            items.push(
                if v.is_array() {
                    "来源配置（不含访问凭据）"
                } else {
                    "知识库空间、模板与来源配置（不含访问凭据，覆盖后须重新授权）"
                }
                .into(),
            );
        }
        if let Some((_, n, _)) = b.capture {
            ensure!((1..=1024).contains(&n), "收录上限无效");
            items.push("收录副本、大小和知识库 AI 偏好".into());
        }
        if let Some(o) = b.general {
            items.push(format!(
                "通用、知识库偏好与快捷键（{}）",
                o.shortcut.label()
            ))
        }
        if let Some(ref ai) = b.ai {
            self.ai.validate_import(ai)?;
            items.push("AI 服务、场景分配及密钥".into())
        }
        if let Some(ref p) = b.prefs {
            let skipped = self.prefs.validate_import(p)?;
            if !skipped.is_empty() {
                skipped_notes.push(format!(
                    "注：以下本机目录无效或不存在，已保留当前设置（{}）",
                    skipped.join("；")
                ));
            }
            for (key, label) in [
                ("mode", "代理地址、模式和凭据"),
                ("workspace", "工作目录、下载目录和 FFmpeg 组件"),
                ("package", "离线更新包、更新源和检查偏好"),
            ] {
                if p.get(key).is_some() {
                    items.push(label.into());
                }
            }
        }
        if let Some(ref s) = b.samba {
            let count = Self::validate_profile_list(s, "Samba 连接", &["id", "host", "share"])?;
            items.push(format!("Samba 文件服务器连接配置（{count} 条）"));
        }
        if let Some(ref o) = b.object_storage {
            let count = Self::validate_profile_list(o, "对象存储", &["id", "endpoint", "bucket"])?;
            items.push(format!("时光相册对象存储连接（{count} 条）"));
        }
        ensure!(!items.is_empty(), "备份中没有选中的配置项");
        let mode_label = match mode {
            dj_studio::RestoreMode::Overwrite => "覆盖模式（替换选中模块）",
            dj_studio::RestoreMode::Merge => "合并模式（按 ID 保留既有条目并补充/更新）",
        };
        let extra = if skipped_notes.is_empty() {
            String::new()
        } else {
            format!("\n\n{}", skipped_notes.join("\n"))
        };
        let nonce = rand::random();
        self.restore = Some(Restore {
            nonce,
            time: Instant::now(),
            bundle: b,
            mode,
        });
        Ok(Update::Restore{nonce,summary:format!("验证通过，即将按{mode_label}恢复以下设置\n\n{}{extra}\n\n仅恢复可信备份。之后的请求可能会使用新的模型和代理地址，自定义工作目录会在重新打开窗口后启用。文档和知识库内容不变。",items.join("\n"))})
    }
    fn apply_bundle(&mut self, b: Bundle, mode: dj_studio::RestoreMode) -> Result<()> {
        if let Some((archive, limit_mb, ai)) = b.capture {
            let mut p = vault::load::<dj_studio::capture::Prefs>(&self.root.join("capture.dat"))?;
            p.archive = archive;
            p.limit_mb = limit_mb;
            p.ai = ai;
            vault::save(&self.root.join("capture.dat"), &p)?;
        }
        if let Some(o) = b.general {
            self.change_options(o)?
        }
        if let Some(p) = b.prefs {
            let _ = self.prefs.import(p)?;
            self.ai.set_proxy(self.prefs.proxy()?);
        }
        if let Some(ai) = b.ai {
            self.ai.import_with_mode(ai, mode)?;
        }
        if let Some(lan) = b.lan {
            dj_profile::set_lan(&self.root, &lan)?;
        }
        if let Some(samba) = b.samba {
            Self::restore_profile_list(&self.root.join("samba-profiles.dat"), samba, mode)?;
        }
        if let Some(object_storage) = b.object_storage {
            Self::restore_profile_list(
                &self.root.join("album-s3-profiles.dat"),
                object_storage,
                mode,
            )?;
        }
        // Commit the transactional knowledge-base restore last. A compensating
        // import of a portable backup would discard local connector grants.
        if let Some(sources) = b.sources {
            self.import_sources_mode(sources, mode)?;
        }
        Ok(())
    }
    pub(super) fn restore_config(&mut self, nonce: u64) -> Result<Update> {
        let p = self.restore.take().context("请先预览备份")?;
        ensure!(
            p.nonce == nonce && p.time.elapsed().as_secs() <= 300,
            "备份预览已失效"
        );
        let mut previous = self.bundle(Parts {
            lan: p.bundle.lan.is_some(),
            ai: p.bundle.ai.is_some(),
            prefs: false,
            proxy: Some(
                p.bundle
                    .prefs
                    .as_ref()
                    .is_some_and(|v| v.get("mode").is_some()),
            ),
            directories: Some(
                p.bundle
                    .prefs
                    .as_ref()
                    .is_some_and(|v| v.get("workspace").is_some()),
            ),
            updates: Some(
                p.bundle
                    .prefs
                    .as_ref()
                    .is_some_and(|v| v.get("package").is_some()),
            ),
            general: p.bundle.general.is_some()
                || p.bundle.capture.is_some()
                || p.bundle.sources.is_some(),
            samba: p.bundle.samba.is_some(),
            object_storage: p.bundle.object_storage.is_some(),
        })?;
        if let Err(error) = self.apply_bundle(p.bundle, p.mode) {
            previous.sources = None;
            self.apply_bundle(previous, dj_studio::RestoreMode::Overwrite)
                .context("恢复未完成，配置回退失败，请检查保存目录及权限")?;
            return Err(error);
        }
        Ok(Update::Configuration(self.configuration(
            "配置恢复完成。重新打开窗口可使用新的工作目录".into(),
        )?))
    }
    pub(super) fn download_model(&mut self, id: &str) -> Result<Update> {
        ensure!(ai::LOCAL_MODELS.contains(&id), "不支持该本地模型");
        let entries = dj_embeddings::files(id)?;
        let total_all: u64 = entries.iter().map(|(_, _, len)| *len).sum();
        let mut done_all: u64 = 0;
        let tmp = tempfile::tempdir_in(&self.root)?;
        let proxy = self.prefs.proxy()?;
        let agent = crate::net::download_agent(proxy.as_deref(), 1800)?;
        let started = std::time::Instant::now();
        let mut last_report = started - std::time::Duration::from_secs(1);
        crate::progress::report_progress(format!("开始下载本地向量模型 {id}…"), 0);
        for (relative, _, len) in entries {
            let file = tmp.path().join(&relative);
            std::fs::create_dir_all(file.parent().context("缺少模型目录")?)?;
            let mirrors = dj_embeddings::mirror_urls(id, &relative)?;
            let mut installed = false;
            for (mirror_idx, candidate) in mirrors.iter().enumerate() {
                if file.exists() {
                    let _ = std::fs::remove_file(&file);
                }
                let mut url = url::Url::parse(candidate)?;
                let host = url.host_str().unwrap_or("镜像源").to_owned();
                let pct_now = if total_all > 0 {
                    ((done_all * 100) / total_all).min(98) as u8
                } else {
                    0
                };
                if mirror_idx == 0 {
                    crate::progress::report_progress(
                        format!("正在连接 {host} 下载 {id}（{relative}）…"),
                        pct_now,
                    );
                } else {
                    crate::progress::report_progress(
                        format!("正在切换镜像 {host} 重试 {relative}…"),
                        pct_now,
                    );
                }
                let mut redirected = true;
                for step in 0..=6 {
                    crate::progress::check()?;
                    ensure!(
                        url.scheme() == "https"
                            && url.username().is_empty()
                            && url.password().is_none()
                            && match url.host_str() {
                                Some(h) => [
                                    "huggingface.co",
                                    "hf.co",
                                    "hf-mirror.com",
                                    "modelscope.cn",
                                    "modelscope.com",
                                    "aliyuncs.com",
                                    "amazonaws.com",
                                    "cloudfront.net",
                                    "github.com",
                                    "githubusercontent.com"
                                ]
                                .iter()
                                .any(|v| h == *v || h.ends_with(&format!(".{v}"))),
                                None => false,
                            },
                        "模型来源地址不在受信任列表内，请使用本地导入"
                    );
                    let Ok(mut rsp) = agent.get(url.as_str()).call() else {
                        redirected = false;
                        break;
                    };
                    if rsp.status().is_redirection() {
                        ensure!(step < 6, "重定向次数过多");
                        let Some(location) =
                            rsp.headers().get("location").and_then(|v| v.to_str().ok())
                        else {
                            redirected = false;
                            break;
                        };
                        url = url.join(location)?;
                        continue;
                    }
                    if !rsp.status().is_success() {
                        redirected = false;
                        break;
                    }
                    let mut output = std::fs::File::create_new(&file)?;
                    let mut input = rsp.body_mut().as_reader().take(len + 1);
                    let mut bytes = 0;
                    let mut chunk = [0u8; 65536];
                    loop {
                        crate::progress::check()?;
                        let n = input.read(&mut chunk)?;
                        if n == 0 {
                            break;
                        }
                        output.write_all(&chunk[..n])?;
                        bytes += n as u64;
                        let cur = done_all + bytes;
                        if last_report.elapsed().as_millis() >= 200 || bytes == len {
                            last_report = std::time::Instant::now();
                            let pct = if total_all > 0 {
                                ((cur * 100) / total_all).min(98) as u8
                            } else {
                                0
                            };
                            let elapsed = started.elapsed().as_secs_f64().max(0.001);
                            let speed = (cur as f64 / (1024.0 * 1024.0)) / elapsed;
                            crate::progress::report_progress(
                                format!(
                                    "正在下载 {id}（{relative}）· {pct}%（{:.1} / {:.1} MiB · {speed:.2} MiB/s）",
                                    cur as f64 / (1024.0 * 1024.0),
                                    total_all as f64 / (1024.0 * 1024.0),
                                ),
                                pct,
                            );
                        }
                    }
                    if bytes == len {
                        installed = true;
                        done_all += len;
                    }
                    redirected = false;
                    break;
                }
                let _ = redirected;
                if installed {
                    break;
                }
            }
            ensure!(
                installed,
                "模型下载失败或文件长度不符，请检查网络、代理或手动导入"
            );
        }
        crate::progress::check()?;
        crate::progress::report_progress(format!("正在校验并导入本地向量模型 {id}…"), 99);
        dj_embeddings::import_model(&self.root, id, tmp.path())?;
        Ok(Update::Configuration(self.configuration(
            "已校验并导入本地模型，可重建向量索引".into(),
        )?))
    }
}

#[cfg(not(feature = "knowledge"))]
impl Studio {
    fn export_sources(&self) -> Result<Value> {
        Ok(serde_json::from_str(&crate::bridge::rpc(
            KB,
            "config.export",
            "",
        )?)?)
    }
    fn validate_sources(&self, v: &Value) -> Result<()> {
        crate::bridge::rpc(KB, "config.validate", &serde_json::to_string(v)?)?;
        Ok(())
    }
    fn import_sources_mode(&mut self, v: Value, mode: dj_studio::RestoreMode) -> Result<()> {
        crate::bridge::rpc(
            KB,
            "config.import-mode",
            &serde_json::to_string(&(v, mode))?,
        )?;
        Ok(())
    }
}
