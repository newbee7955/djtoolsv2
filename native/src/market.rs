//! Plugin center download queue. HTTP never runs on the window thread. Only
//! verified packages enter the same serialized install job used for local files.
use super::*;
use dj_native::catalog::{self, Offer};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicBool, Ordering};

struct Transfer {
    offer: Option<Offer>,
    stop: Arc<AtomicBool>,
    result: mpsc::Receiver<Result<Option<tempfile::TempDir>>>,
    last: (Instant, u64),
    speed: f64,
}
#[derive(Default)]
pub(super) struct Market {
    pub enabled: bool,
    pub picked: BTreeSet<String>,
    pub queue: VecDeque<Offer>,
    active: Option<Transfer>,
    pub paused: bool,
    pub percent: u8,
    pub failed: Vec<(Offer, String)>,
    cleanup: Vec<Offer>,
    sync_error: Option<String>,
    pub installing: Option<Offer>,
    pub quitting: bool,
}
impl Market {
    pub(super) fn new(enabled: bool) -> Self {
        let mut market = Self::default();
        market.enabled = enabled;
        market
    }
    pub fn busy(&self) -> bool {
        self.active.is_some() || self.installing.is_some()
    }
    pub fn pending(&self, id: &str) -> bool {
        self.is_failed(id)
            || self.queue.iter().any(|o| o.app.id == id)
            || self.installing.as_ref().is_some_and(|o| o.app.id == id)
    }
    pub fn queued(&self) -> usize {
        self.queue.len() + self.failed.len()
    }
    pub fn is_failed(&self, id: &str) -> bool {
        self.failed.iter().any(|(offer, _)| offer.app.id == id)
    }
    pub fn retry(&mut self, only: Option<&str>) {
        for (offer, reason) in std::mem::take(&mut self.failed) {
            if only.is_none_or(|id| offer.app.id == id) {
                self.queue.push_back(offer);
            } else {
                self.failed.push((offer, reason));
            }
        }
    }
    pub fn syncing(&self) -> bool {
        self.active.as_ref().is_some_and(|x| x.offer.is_none())
    }
    pub fn selected(&self, id: &str) -> bool {
        self.picked.contains(id)
    }
    fn stop(&self) {
        if let Some(a) = &self.active {
            a.stop.store(true, Ordering::Release);
        }
    }
}
impl Drop for Market {
    fn drop(&mut self) {
        self.stop();
    }
}
impl Manager {
    fn clean_cancelled(&mut self) {
        let dir = catalog::directory(&self.root);
        if let Ok(_guard) = catalog::transfer_lock(&dir) {
            for offer in self.market.cleanup.drain(..) {
                let _ = std::fs::remove_file(dir.join(format!("{}.part", offer.sha256)));
            }
        }
    }
    pub(super) fn retry_downloads(&mut self, only: Option<&str>) {
        self.market.retry(only);
        self.note = if self.market.paused {
            "已加入重试队列，点击继续恢复下载"
        } else {
            "已加入重试队列，将尝试从上次中断处继续"
        }
        .into();
        self.layout(false);
    }
    pub(super) fn show_queue(&mut self) {
        let mut rows = Vec::new();
        let retry = !self.market.failed.is_empty();
        if retry {
            rows.push(format!(
                "{} 项未完成，可在插件列表中单独重新下载。",
                self.market.failed.len()
            ));
            for (offer, reason) in &self.market.failed {
                rows.push(format!("{} · {}", offer.app.title, reason));
            }
        }
        if let Some(o) = &self.market.installing {
            rows.push(format!("安装中 · {}", o.app.title));
        }
        for (i, o) in self.market.queue.iter().enumerate() {
            let status = if self.market.paused {
                "已暂停".into()
            } else if i == 0 && self.market.active.is_some() {
                format!("下载 {}%", self.market.percent)
            } else {
                "等待中".into()
            };
            rows.push(format!(
                "{status} · {}  {}  {:.1} MiB",
                o.app.title,
                o.app.version,
                o.size as f64 / 1048576.
            ));
        }
        if !self.market.queue.is_empty() {
            rows.push("临时网络错误将自动重试 2 次，失败后继续下一项。".into());
        } else if let Some(reason) = &self.market.sync_error {
            rows.push(reason.clone());
        }
        if rows.is_empty() {
            rows.push(
                if self.market.syncing() {
                    "正在同步插件目录…"
                } else {
                    "暂无下载任务"
                }
                .into(),
            );
        }
        if unsafe {
            paint::prompt_action(
                self.w,
                "下载管理",
                &rows.join("\n\n"),
                retry.then_some("重试失败项"),
            )
        } {
            self.retry_downloads(None);
        }
    }
    pub(super) fn merge_offers(
        &mut self,
        rows: &mut std::collections::BTreeMap<String, Row>,
    ) -> Result<()> {
        if !self.market.enabled {
            return Ok(());
        }
        if let Some(cat) = self.host.offers()? {
            for offer in cat.plugins {
                let a = &offer.app;
                let r = rows.entry(a.id.clone()).or_insert_with(|| Row {
                    app: a.clone(),
                    installed: false,
                    enabled: false,
                    previous: None,
                    available: None,
                    remote: None,
                });
                let candidate = semver::Version::parse(&a.version)?;
                if r.installed && candidate <= semver::Version::parse(&r.app.version)? {
                    continue;
                }
                if let Some((local, _)) = &r.available {
                    if candidate <= semver::Version::parse(&local.version)? {
                        continue;
                    }
                }
                if !r.installed {
                    r.app = a.clone();
                }
                r.remote = Some(offer);
            }
        }
        self.market
            .picked
            .retain(|id| rows.get(id).is_some_and(|r| r.remote.is_some()));
        Ok(())
    }
    fn transfer(&mut self, offer: Option<Offer>) {
        let (tx, result) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let host = self.host.clone();
        let task = offer.clone();
        std::thread::spawn(move || {
            let _ = tx.send(host.fetch(task.as_ref(), &flag));
        });
        self.note = offer
            .as_ref()
            .map(|o| format!("正在连接 · {}", o.app.title))
            .unwrap_or_else(|| "正在同步插件目录…".into());
        self.market.active = Some(Transfer {
            offer,
            stop,
            result,
            last: (Instant::now(), 0),
            speed: 0.,
        });
        self.layout(false);
    }
    pub(super) fn sync_market(&mut self) -> Result<()> {
        ensure!(
            !self.market.busy() && self.market.queued() == 0 && self.job.is_none(),
            "请先完成或取消当前任务"
        );
        self.market.enabled = true;
        self.market.sync_error = None;
        self.market.picked.clear();
        self.transfer(None);
        Ok(())
    }
    pub(super) fn choose_offer(&mut self, row: &Row) {
        if row.remote.is_none() || self.market.pending(&row.app.id) {
            return;
        }
        if !self.market.picked.remove(&row.app.id) {
            self.market.picked.insert(row.app.id.clone());
        }
        self.layout(false);
    }
    pub(super) fn add_offers(&mut self, offers: Vec<Offer>) -> Result<()> {
        let mut list = Vec::new();
        for o in &offers {
            ensure!(!self.market.pending(&o.app.id), "该插件已在队列中");
            o.compatible(distribution::VERSION.trim())?;
            list.push(format!(
                "{}   {}   {:.1} MiB",
                o.app.title,
                o.app.version,
                o.size as f64 / 1048576.
            ));
        }
        let size = offers.iter().map(|o| o.size).sum::<u64>() as f64 / 1048576.;
        let prompt = format!(
            "安装或升级 {} 个插件，共 {:.1} MiB？\n\n{}\n\n原生插件以当前用户权限运行。更新会关闭对应窗口，请先保存。",
            list.len(), size, list.join("\n")
        );
        if list.is_empty() || !ask(self.w, &prompt) {
            return Ok(());
        }
        for o in offers {
            self.market.picked.remove(&o.app.id);
            self.market.queue.push_back(o);
        }
        self.layout(false);
        Ok(())
    }
    pub(super) fn control_download(&mut self, cmd: usize) -> Result<()> {
        match cmd {
            SYNC => return self.sync_market(),
            BATCH => {
                let items = self
                    .rows
                    .iter()
                    .filter(|r| self.market.selected(&r.app.id))
                    .filter_map(|r| r.remote.clone())
                    .collect();
                return self.add_offers(items);
            }
            PAUSE if self.market.queue.is_empty() && !self.market.failed.is_empty() => {
                self.retry_downloads(None);
                return Ok(());
            }
            PAUSE
                if self.market.installing.is_none()
                    && !self.market.queue.is_empty()
                    && !self.market.syncing() =>
            {
                if self.market.paused {
                    self.market.paused = false;
                    self.market.sync_error = None;
                    self.note = "正在恢复下载…".into();
                } else {
                    self.market.paused = true;
                    self.market.stop();
                    self.note = "下载已暂停，继续时将尝试断点续传".into();
                }
            }
            STOP_DOWNLOAD => {
                self.market.stop();
                self.market.cleanup.extend(self.market.queue.drain(..));
                self.market
                    .cleanup
                    .extend(self.market.failed.drain(..).map(|(offer, _)| offer));
                if self.market.active.is_none() {
                    self.clean_cancelled();
                }
                self.market.percent = 0;
                self.market.paused = false;
                self.market.sync_error = None;
                self.note = if self.market.installing.is_some() {
                    "当前插件正在安装，已取消其余任务"
                } else {
                    "下载已取消"
                }
                .into();
            }
            _ => {}
        }
        self.layout(false);
        Ok(())
    }
    pub(super) fn step_market(&mut self) -> Result<()> {
        if self.job.is_some() {
            return Ok(());
        }
        let Some(mut task) = self.market.active.take() else {
            if self.market.quitting {
                self.market.quitting = false;
                return self.perform(QUIT);
            }
            if !self.market.paused {
                if let Some(o) = self.market.queue.front().cloned() {
                    self.transfer(Some(o));
                }
            }
            return Ok(());
        };
        let result = match task.result.try_recv() {
            Ok(v) => v,
            Err(mpsc::TryRecvError::Disconnected) => Err(anyhow::anyhow!("下载进程意外结束")),
            Err(mpsc::TryRecvError::Empty) => {
                if let Some(o) = task
                    .offer
                    .as_ref()
                    .filter(|_| !task.stop.load(Ordering::Acquire))
                {
                    let path = catalog::directory(&self.root).join(format!("{}.part", o.sha256));
                    let bytes = path.metadata().map(|m| m.len()).unwrap_or(0).min(o.size);
                    self.market.percent = (bytes * 100 / o.size) as u8;
                    let elapsed = task.last.0.elapsed().as_secs_f64();
                    if elapsed >= 0.75 {
                        if task.last.1 > 0 {
                            task.speed =
                                bytes.saturating_sub(task.last.1) as f64 / elapsed / 1048576.;
                        }
                        task.last = (Instant::now(), bytes);
                    }
                    let status = if bytes == o.size { "校验" } else { "下载" };
                    let note = format!(
                        "{status} · {}   {}%   {:.1}/{:.1} MiB   {:.1} MiB/s",
                        o.app.title,
                        self.market.percent,
                        bytes as f64 / 1048576.,
                        o.size as f64 / 1048576.,
                        task.speed
                    );
                    if self.note != note {
                        self.note = note;
                        self.layout(false);
                    }
                }
                self.market.active = Some(task);
                return Ok(());
            }
        };
        if task.stop.load(Ordering::Acquire) {
            self.clean_cancelled();
            self.layout(false);
            return Ok(());
        }
        match (task.offer, result) {
            (None, reply) => {
                self.refresh()?;
                if let Err(e) = reply {
                    self.note = format!("目录同步失败，保留本地目录 · {e}");
                    self.market.sync_error = Some(self.note.clone());
                } else {
                    self.note = "目录已是最新，选择插件即可安装".into();
                }
                if self.host.is_online() && !self.market.pending(dj_native::SETTINGS) {
                    if let Some(o) = self
                        .rows
                        .iter()
                        .find(|r| r.app.id == dj_native::SETTINGS && !r.installed)
                        .and_then(|r| r.remote.clone())
                    {
                        self.market.queue.push_front(o);
                    }
                }
            }
            (Some(o), Ok(Some(temp))) => {
                self.market.queue.pop_front();
                self.market.percent = 0;
                let app = o.app.clone();
                self.market.installing = Some(o);
                let target = app.id.clone();
                self.job(Some(target), move |h| {
                    h.install(&temp.path().join("package.djn"), Some(&app))
                        .map(|_| false)
                })?;
                self.note = "正在验证插件并安装，请稍候…".into();
            }
            (Some(o), Err(e)) => {
                self.market.queue.pop_front();
                self.market.percent = 0;
                self.note = format!("{} · {e}", o.app.title);
                self.market.failed.push((o, e.to_string()));
            }
            _ => bail!("插件下载未完成"),
        }
        self.layout(false);
        Ok(())
    }
}
