//! Keep HTTP, proxy preferences and ZIP decoding out of the Win32 host.
use super::*;
use dj_native::catalog::{self, Catalog, Offer};
use std::io::{Read, Seek};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) const VERSION: &str = include_str!("../../release-version.txt");

impl Host {
    pub(super) fn is_online(&self) -> bool {
        self.base.join("plugins.json").is_file() || self.base.join("plugins.sig").is_file()
    }

    pub(super) fn offers(&self) -> Result<Option<Catalog>> {
        catalog::current(&profile_dir(&self.profile)?, &self.base, &public_key()?)
    }

    pub(super) fn check_seed(&self) -> Result<()> {
        let key = public_key()?;
        // The mode is authenticated by the host release and the seed by the plugin publisher.
        let _index = dj_native::release_file(&self.base, "plugins.json", &key)?;
        let _sig = dj_native::release_file(&self.base, "plugins.sig", &key)?;
        let _services = dj_native::release_file(&self.base, "dj-services.exe", &key)?;
        let _host = dj_native::release_file(&self.base, "dj-core.exe", &key)?;
        let seed = catalog::seed(&self.base, &key)?.context("没有随包插件目录")?;
        let system = seed.find(dj_native::SETTINGS)?;
        system.compatible(VERSION.trim())?;
        self.runtime(&system.app)?;
        Ok(())
    }

    pub(super) fn fetch(
        &self,
        offer: Option<&Offer>,
        stop: &AtomicBool,
    ) -> Result<Option<tempfile::TempDir>> {
        let root = profile_dir(&self.profile)?;
        let dir = catalog::directory(&root);
        std::fs::create_dir_all(&dir)?;
        let service = dj_native::release_file(&self.base, "dj-services.exe", &public_key()?)?;
        let mut cmd = Command::new(self.base.join("dj-services.exe"));
        cmd.arg("--plugin-fetch")
            .current_dir(&self.base)
            .env("DOUJIAO_PROFILE", &self.profile);
        let stage = if let Some(o) = offer {
            o.compatible(VERSION.trim())?;
            self.runtime(&o.app)?;
            let stage = tempfile::Builder::new().prefix("stage-").tempdir_in(&dir)?;
            cmd.arg(&o.app.id).arg(&o.sha256).arg(stage.path());
            Some(stage)
        } else {
            None
        };
        let mut log = tempfile::tempfile_in(&dir)?;
        let mut child = cmd
            .stderr(log.try_clone()?)
            .spawn()
            .context("无法启动下载服务")?;
        drop(service);
        let since = std::time::Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                if !status.success() {
                    log.rewind()?;
                    let mut text = String::new();
                    let _ = log.take(2048).read_to_string(&mut text);
                    bail!(
                        "{}",
                        if text.trim().is_empty() {
                            "插件下载失败，请重试"
                        } else {
                            text.trim()
                        }
                    );
                }
                break;
            }
            if stop.load(Ordering::Acquire) || since.elapsed().as_secs() > 660 {
                let _ = child.kill();
                let _ = child.wait();
                bail!("下载已中断，可继续下载");
            }
            std::thread::sleep(Duration::from_millis(75));
        }
        if let (Some(s), Some(o)) = (&stage, offer) {
            ensure!(
                self.store.inspect(&s.path().join("package.djn"))? == o.app,
                "插件清单与发布目录不一致"
            );
        }
        Ok(stage)
    }

    pub(super) fn sync_plugins(&self) -> Result<()> {
        self.fetch(None, &AtomicBool::new(false))?;
        Ok(())
    }
    pub(super) fn install_online(&self, id: &str) -> Result<()> {
        let index = self.offers()?.context("请先同步插件目录")?;
        let offer = index.find(id)?;
        if let Some(slot) = self.store.list()?.get(id) {
            ensure!(
                semver::Version::parse(&slot.current.version)?
                    < semver::Version::parse(&offer.app.version)?,
                "已安装相同或更新版本"
            );
        }
        let temp = self
            .fetch(Some(offer), &AtomicBool::new(false))?
            .context("插件下载未完成")?;
        self.install(&temp.path().join("package.djn"), Some(&offer.app))
    }
}
