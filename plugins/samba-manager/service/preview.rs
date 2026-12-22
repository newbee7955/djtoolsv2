//! One decoder and one replaceable pending request per Samba controller.
//! A slow share must not block actions on the main SMB session.
use super::player;
use crate::progress::Pipe;
use anyhow::{ensure, Context, Result};
use dj_smb2::{SmbClient, SmbConfig};
use dj_studio::{samba::Event, Server};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc::{sync_channel, SyncSender, TrySendError},
    Arc, Mutex,
};
use std::time::{Duration, Instant};

struct Job {
    pipe: Pipe,
    cfg: SmbConfig,
    path: String,
    id: u64,
    dir_gen: u64,
}

pub(super) struct Previews {
    current: Arc<AtomicU64>,
    pending: Arc<Mutex<Option<Job>>>,
    wake: SyncSender<()>,
}

impl Previews {
    pub fn new() -> Result<Self> {
        let (wake, work) = sync_channel(1);
        let queue = Self {
            current: Arc::default(),
            pending: Arc::default(),
            wake,
        };
        let current = queue.current.clone();
        let pending = queue.pending.clone();
        std::thread::Builder::new()
            .name("dj-smb-preview".into())
            .spawn(move || {
                while work.recv().is_ok() {
                    let Some(job) = pending.lock().ok().and_then(|mut q| q.take()) else {
                        continue;
                    };
                    job.run(&current);
                }
            })
            .context("无法启动图片预览任务")?;
        Ok(queue)
    }
    pub fn start(
        &self,
        pipe: Pipe,
        cfg: SmbConfig,
        path: String,
        dir_gen: u64,
        id: u64,
    ) -> Result<()> {
        ensure!(id != 0, "图片请求无效");
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| anyhow::anyhow!("预览任务不可用"))?;
        self.current.store(id, Ordering::Release);
        *pending = Some(Job {
            pipe,
            cfg,
            path,
            dir_gen,
            id,
        });
        match self.wake.try_send(()) {
            Ok(_) | Err(TrySendError::Full(_)) => Ok(()),
            Err(_) => anyhow::bail!("预览任务已停止"),
        }
    }
    pub fn cancel(&self, id: Option<u64>) {
        if let Ok(mut q) = self.pending.lock() {
            if id.is_none_or(|i| i == self.current.load(Ordering::Acquire)) {
                self.current.store(0, Ordering::Release);
                *q = None;
            }
        }
    }
}
impl Drop for Previews {
    fn drop(&mut self) {
        self.cancel(None);
    }
}
impl Job {
    fn run(self, current: &AtomicU64) {
        let id = self.id;
        let dir_gen = self.dir_gen;
        let live = || current.load(Ordering::Acquire) == id;
        let send = |event| {
            if live() {
                if let Ok(mut pipe) = self.pipe.lock() {
                    if live() {
                        let _ = dj_studio::write(&mut *pipe, &Server::SambaEvent(Box::new(event)));
                    }
                }
            }
        };
        if !live() {
            return;
        }
        let result = (|| {
            let mut client = SmbClient::connect(&self.cfg)
                .map_err(|e| anyhow::anyhow!("{}", e.user_message()))?;
            let mut last = Instant::now();
            player::preview_image(&mut client, &self.path, |read, total| {
                if !live() {
                    return false;
                }
                if read == total || last.elapsed() >= Duration::from_millis(130) {
                    send(Event::ImageProgress {
                        id,
                        dir_gen,
                        percent: (read * 100 / total.max(1)) as u8,
                    });
                    last = Instant::now();
                }
                true
            })
        })()
        .map_err(|e| e.to_string());
        if live() {
            send(Event::ImageReady {
                id,
                dir_gen,
                result,
            });
        }
    }
}
