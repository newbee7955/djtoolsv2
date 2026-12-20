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

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
pub(crate) use crate::paths::{local_file, pinned_local, Interrupt};
struct Output {
    receipt: u64,
    action: String,
    value: String,
    at: Instant,
}
fn consume(out: &mut Option<Output>, receipt: u64, authorized: bool, png: bool) -> Result<String> {
    permitted(out, receipt, authorized, png)?;
    Ok(out.take().unwrap().value)
}
fn permitted(out: &Option<Output>, receipt: u64, authorized: bool, png: bool) -> Result<&str> {
    ensure!(authorized, "未授权此操作，请在插件管理中开启权限");
    let o = out.as_ref().context("结果不可用，请重新运行")?;
    ensure!(
        o.receipt == receipt && o.at.elapsed().as_secs() < 600 && (!png || o.action == "qr-code"),
        "无效或过期的操作，请重新运行"
    );
    Ok(&o.value)
}
fn checked_png(value: &str) -> Result<Vec<u8>> {
    let png = STANDARD.decode(
        value
            .strip_prefix("data:image/png;base64,")
            .context("二维码无效")?,
    )?;
    let mut decoder = png::Decoder::new(std::io::Cursor::new(&png));
    decoder.set_limits(png::Limits { bytes: 2 << 20 });
    let mut reader = decoder.read_info()?;
    let i = reader.info();
    ensure!(
        (160..=360).contains(&i.width)
            && i.width == i.height
            && i.color_type == png::ColorType::Rgb
            && i.bit_depth == png::BitDepth::Eight
            && i.animation_control.is_none(),
        "二维码格式或尺寸错误"
    );
    let mut pixels = vec![0; 360 * 360 * 3];
    let frame = reader.next_frame(&mut pixels)?;
    let mut clean = vec![];
    let mut encoder = png::Encoder::new(&mut clean, frame.width, frame.height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()?
        .write_image_data(&pixels[..frame.buffer_size()])?;
    Ok(clean)
}
pub fn actions(m: &Manifest) -> Vec<String> {
    m.commands
        .iter()
        .filter_map(|c| c.id.strip_prefix("dev-toys.").map(String::from))
        .collect()
}
pub fn health(m: &Manifest, img: &[u8]) -> Result<()> {
    let mut w = Worker::verified(img, &m.id, &m.version, rand::random(), &actions(m))?;
    let ok = w
        .run("format-json", r#"{"a":1}"#, "", None)?
        .map_err(anyhow::Error::msg)?;
    ensure!(
        serde_json::from_str::<serde_json::Value>(&ok)? == serde_json::json!({"a":1}),
        "健康检查失败"
    );
    w.close();
    Ok(())
}
pub struct Session {
    catalog: Catalog,
    profile: String,
    repo: PathBuf,
    key: VerifyingKey,
    worker: Option<Worker>,
    manifest: Option<Manifest>,
    output: Option<Output>,
    copy: bool,
    files: bool,
    interrupt: Interrupt,
}
impl Session {
    pub fn new(
        root: &Path,
        profile: &str,
        repo: &Path,
        key: VerifyingKey,
        interrupt: Interrupt,
    ) -> Result<Self> {
        ensure!(valid_profile(profile), "无效的配置名");
        Ok(Self {
            catalog: Catalog::open(&crate::bridge::worker_cache(root)?, &key)?,
            profile: profile.into(),
            repo: repo.to_owned(),
            key,
            worker: None,
            manifest: None,
            output: None,
            copy: false,
            files: false,
            interrupt,
        })
    }
    pub fn audit_version(&self) -> String {
        self.catalog
            .state()
            .ok()
            .and_then(|s| s.active)
            .filter(|v| v.len() < 64 && v.bytes().all(|b| b.is_ascii_digit() || b == b'.'))
            .unwrap_or_else(|| "-".into())
    }
    // An inactive view can discard the compute process. Keep the bounded
    // result, its receipt and grants. The next activation re-verifies the
    // installed package. Never turn a crash into an intentional suspension.
    pub(crate) fn suspend(&mut self) -> bool {
        if self.worker.as_ref().is_some_and(Worker::alive) {
            self.manifest = None;
            if let Some(worker) = self.worker.take() {
                worker.close();
            }
            return true;
        }
        false
    }
    pub(crate) fn close(&mut self) {
        self.output = None;
        self.manifest = None;
        if let Some(w) = self.worker.take() {
            w.close()
        }
    }
    fn revoke(&mut self) {
        self.close();
        self.files = false;
        self.copy = false;
    }
    fn status(&mut self, info: &str) -> Result<Reply> {
        if self.worker.as_ref().is_some_and(|w| !w.alive()) {
            self.close();
            self.catalog.record_crash()?;
        }
        let state = self.catalog.state()?;
        let offer = dj_catalog::candidate(&self.repo, &self.key, state.active.as_deref());
        let mut info = info.to_string();
        let installed = if state.active.is_some() {
            match self.catalog.verified() {
                Ok((m, _)) => Some(m),
                Err(_) => {
                    self.close();
                    info = "已安装文件损坏，卸载后可从本地重新安装".into();
                    Some(dj_catalog::developer_manifest("损坏", vec![]))
                }
            }
        } else {
            None
        };
        let (available, digest, added) = if let Some((v, _, digest, mut ops)) = offer {
            ops.retain(|p| {
                !installed
                    .as_ref()
                    .is_some_and(|m| m.permissions.contains(p))
            });
            (Some(v), digest, ops)
        } else {
            Default::default()
        };
        Ok(Reply::Status {
            status: Box::new(Status {
                profile: self.profile.clone(),
                installed,
                available,
                digest,
                added,
                previous: state.previous,
                enabled: state.enabled,
                active: self.worker.is_some(),
                quarantined: self.catalog.quarantined()?,
                allow_copy: self.copy,
                allow_files: self.files,
            }),
            info,
        })
    }
    fn start(&mut self) -> Result<()> {
        ensure!(self.catalog.state()?.enabled, "插件已禁用");
        ensure!(
            !self.catalog.quarantined()?,
            "连续异常已暂停，请禁用后重新启用"
        );
        if self.worker.as_ref().is_some_and(Worker::alive) {
            return Ok(());
        }
        let (m, img) = self.catalog.verified()?;
        let w = Worker::verified(&img, &m.id, &m.version, rand::random(), &actions(&m))
            .inspect_err(|_| {
                let _ = self.catalog.record_crash();
            })?;
        self.worker = Some(w);
        self.manifest = Some(m);
        Ok(())
    }
    fn allowed(&self, op: &str) -> bool {
        self.manifest.as_ref().is_some_and(|m| m.allows(op))
            && self.worker.as_ref().is_some_and(Worker::alive)
    }
    fn run(
        &mut self,
        action: String,
        input: String,
        extra: String,
        file: Option<String>,
    ) -> Result<Reply> {
        self.output = None;
        ensure!(
            input.len() + extra.len() <= INPUT_LIMIT,
            "输入不能超过 256 KiB"
        );
        ensure!(
            self.manifest.as_ref().is_some_and(|m| m.supports(&action)),
            "命令未授权，请重新打开插件"
        );
        // The v1 stream carries only bytes. Its canonical digest is lower-case.
        let uppercase = if file.is_some() && is_stream_hash(&action) {
            match extra.trim().to_ascii_lowercase().as_str() {
                "" | "lower" => false,
                "upper" => true,
                _ => {
                    return Ok(Reply::Error {
                        reason: "哈希大小写选项应为 lower 或 upper".into(),
                    })
                }
            }
        } else {
            false
        };
        let reader = if let Some(path) = file {
            ensure!(
                self.files && self.allowed("workspace.read"),
                "尚未允许读取本次选择的文件"
            );
            let limit = if is_stream_hash(&action) {
                1 << 30
            } else {
                ensure!(action == "base64-encode", "该工具不接受文件");
                INPUT_LIMIT as u64
            };
            let f = pinned_local(local_file(&path)?, true)?
                .pop()
                .context("无法打开选择的文件")?;
            let meta = f.metadata()?;
            ensure!(
                meta.is_file() && meta.len() <= limit,
                "文件类型不支持或超出大小限制"
            );
            Some(f)
        } else {
            None
        };
        let worker = self.worker.as_mut().context("请重新打开插件")?;
        *self.interrupt.lock().unwrap() = Some(worker.kill());
        let result = worker.run(&action, &input, &extra, reader);
        let canceled = self.interrupt.lock().unwrap().take().is_none();
        if canceled {
            self.close();
            return self.status("操作已取消，可重新打开工具");
        }
        let value = match result {
            Err(_) => {
                self.catalog.record_crash()?;
                self.close();
                return self.status("插件异常终止，宿主仍可用");
            }
            Ok(Err(reason)) => return Ok(Reply::Error { reason }),
            Ok(Ok(s)) if uppercase => s.to_ascii_uppercase(),
            Ok(Ok(s)) => s,
        };
        self.catalog.clear_crashes()?;
        let value = if action == "qr-code" {
            format!(
                "data:image/png;base64,{}",
                STANDARD.encode(checked_png(&value)?)
            )
        } else {
            value
        };
        let receipt = rand::random();
        self.output = Some(Output {
            receipt,
            action: action.clone(),
            value: value.clone(),
            at: Instant::now(),
        });
        Ok(Reply::Output {
            receipt,
            action,
            value,
        })
    }
    pub fn dispatch(&mut self, req: Request) -> Result<Reply> {
        let info = match req {
            Request::Status => "",
            Request::Install {
                version,
                digest,
                approve,
            } => {
                let (v, p, _, _) = dj_catalog::candidate(
                    &self.repo,
                    &self.key,
                    self.catalog.state()?.active.as_deref(),
                )
                .context("无有效的离线包，请检查签名或有效期")?;
                ensure!(v == version, "待安装版本已变化");
                self.catalog
                    .install_pinned(&p, Some(&digest), approve, health)?;
                self.revoke();
                "安装成功，文件和剪贴板默认关闭"
            }
            Request::Rollback => {
                self.catalog.rollback(health)?;
                self.revoke();
                "版本已恢复"
            }
            Request::Enable { on } => {
                if on {
                    let (m, img) = self.catalog.verified()?;
                    health(&m, &img)?;
                }
                self.catalog.enable(on)?;
                self.revoke();
                if on {
                    "已启用"
                } else {
                    "已禁用并撤销授权"
                }
            }
            Request::Permissions { copy, files } => {
                let (m, _) = self.catalog.verified()?;
                ensure!(
                    self.catalog.state()?.enabled
                        && (!copy || m.allows("clipboard.write"))
                        && (!files || m.allows("workspace.read") && m.allows("workspace.write")),
                    "权限未声明或插件未启用"
                );
                self.copy = copy;
                self.files = files;
                "本次窗口的授权已更新"
            }
            Request::Uninstall => {
                self.revoke();
                self.catalog.uninstall()?;
                "已卸载"
            }
            Request::Open => {
                self.start()?;
                "工具已就绪"
            }
            Request::Close => {
                self.close();
                "插件进程已回收"
            }
            Request::Stop => {
                if let Some(w) = self.worker.as_ref() {
                    w.kill().stop();
                }
                self.close();
                "已强制结束插件，可重新打开"
            }
            Request::Run {
                action,
                input,
                extra,
                file,
            } => return self.run(action, input, extra, file),
            Request::Copy { receipt } => {
                let allowed = self.copy && self.allowed("clipboard.write");
                let value = consume(&mut self.output, receipt, allowed, false)?;
                return Ok(Reply::Clipboard { value });
            }
            Request::Save { receipt, path } => {
                let path = local_file(&path)?;
                ensure!(
                    path.extension()
                        .is_some_and(|e| e.eq_ignore_ascii_case("png")),
                    "仅可另存为 PNG"
                );
                let allowed = self.files && self.allowed("workspace.write");
                let png = checked_png(permitted(&self.output, receipt, allowed, true)?)?;
                let _parents = pinned_local(path, false)?;
                let mut f = tempfile::NamedTempFile::new_in(path.parent().context("无效目录")?)?;
                f.write_all(&png)?;
                f.as_file().sync_all()?;
                f.persist_noclobber(path)
                    .context("请另选一个尚不存在的文件名")?;
                self.output.take();
                return Ok(Reply::Saved);
            }
            Request::Cancel => {
                return Ok(Reply::Notice {
                    info: "当前无运行中的任务".into(),
                })
            }
            Request::Exit => {
                self.revoke();
                return Ok(Reply::Closed);
            }
        };
        self.status(info)
    }
}

pub(crate) fn prepare(root: &Path, profile: &str, repo: &Path, key: VerifyingKey) -> Result<()> {
    let mut session = Session::new(root, profile, repo, key, Interrupt::default())?;
    if session.catalog.state()?.active.is_none() {
        let (version, _, digest, _) =
            dj_catalog::candidate(repo, &key, None).context("缺少已签名的计算模块")?;
        session.dispatch(Request::Install {
            version,
            digest,
            approve: true,
        })?;
    }
    Ok(())
}
