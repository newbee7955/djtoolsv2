//! The controller owns credentials and the transfer worker. Refresh is local only.
use anyhow::{anyhow, bail, ensure, Context, Result};
use dj_studio::storage::{Credentials, Item, Job, Op, Preview, Profile, View};
use s3::S3;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
};

mod media;
mod s3;
#[cfg(test)]
mod tests;
mod transfer;

#[derive(Clone, Serialize, Deserialize)]
struct Account {
    profile: Profile,
    auth: Credentials,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Book {
    accounts: Vec<Account>,
    active: u64,
    last_id: u64,
}
impl Book {
    fn account(&self, id: u64) -> Result<&Account> {
        self.accounts
            .iter()
            .find(|a| a.profile.id == id)
            .context("请先保存或选择连接")
    }
    fn draft(&self, mut profile: Profile, mut auth: Credentials) -> Result<Account> {
        for s in [
            &mut profile.name,
            &mut profile.endpoint,
            &mut profile.region,
            &mut profile.bucket,
            &mut profile.cdn,
            &mut auth.access,
            &mut auth.secret,
        ] {
            *s = s.trim().to_owned();
        }
        ensure!(
            profile.name.len() <= 120 && profile.provider.len() <= 64,
            "连接名称过长"
        );
        if profile.id != 0 {
            let original = self.account(profile.id)?;
            if auth.access.is_empty() && auth.secret.is_empty() {
                ensure!(
                    profile.endpoint == original.profile.endpoint
                        && profile.tls == original.profile.tls,
                    "修改端点或 TLS 后必须重新输入两项凭据"
                );
                auth = original.auth.clone();
            }
        }
        let account = Account { profile, auth };
        S3::new(account.clone())?;
        Ok(account)
    }
}

#[derive(Default)]
struct Work {
    // Earlier batches remain available for per-object authorization, without
    // copying every key and thumbnail into each progress or preview response.
    history: Arc<std::collections::HashMap<String, Item>>,
    view: View,
    token: String,
    media: Option<tempfile::NamedTempFile>,
}
struct Active {
    cancel: Arc<AtomicBool>,
    jobs: Arc<Mutex<Vec<Job>>>,
    worker: thread::JoinHandle<Work>,
}
pub struct Service {
    path: PathBuf,
    book: Book,
    work: Work,
    active: Option<Active>,
    player: Option<media::Player>,
    connection: Option<S3>,
}
impl Service {
    pub fn new(root: &Path) -> Result<Self> {
        let path = root.join("object-storage.dat");
        let book: Book = dj_profile::vault::load(&path)?;
        let mut this = Self {
            path,
            book,
            work: Work::default(),
            active: None,
            player: None,
            connection: None,
        };
        this.reset();
        Ok(this)
    }
    fn reset(&mut self) {
        self.player = None;
        self.connection = None;
        self.work = Work {
            view: View {
                profiles: self
                    .book
                    .accounts
                    .iter()
                    .map(|a| a.profile.clone())
                    .collect(),
                active: self.book.active,
                revision: self.work.view.revision + 1,
                ..Default::default()
            },
            ..Default::default()
        };
    }
    fn edit(&mut self, op: Op) -> Result<()> {
        let mut next = self.book.clone();
        let message = match op {
            Op::Save(p, c) => {
                let mut a = next.draft(p, c)?;
                ensure!(!a.profile.name.is_empty(), "请填写连接名称");
                if a.profile.id == 0 {
                    ensure!(next.accounts.len() < 64, "最多保存 64 个连接");
                    next.last_id = next.last_id.checked_add(1).context("连接编号超限")?;
                    a.profile.id = next.last_id;
                }
                next.active = a.profile.id;
                next.accounts.retain(|a| a.profile.id != next.active);
                next.accounts.push(a);
                "已加密保存，点击连接浏览"
            }
            Op::Remove(id) => {
                next.account(id)?;
                next.accounts.retain(|a| a.profile.id != id);
                if next.active == id {
                    next.active = next.accounts.first().map_or(0, |a| a.profile.id);
                }
                "已移除本机连接，云端数据未更改"
            }
            Op::Select(id) => {
                next.account(id)?;
                next.active = id;
                "已切换，点击连接浏览"
            }
            _ => bail!("连接操作无效"),
        };
        dj_profile::vault::save(&self.path, &next)?;
        self.book = next;
        self.reset();
        self.work.view.message = message.into();
        Ok(())
    }
    fn poll(&mut self) {
        if let Some(task) = self.active.as_ref() {
            if task.worker.is_finished() {
                let task = self.active.take().unwrap();
                match task.worker.join() {
                    Ok(work) => {
                        self.work = work;
                        if let Some(file) = self.work.media.take() {
                            if let Some(p) = self.work.view.preview.as_mut() {
                                match media::Player::open(file, p) {
                                    Ok(player) => self.player = Some(player),
                                    Err(e) => {
                                        self.work.view.error = true;
                                        self.work.view.message = e.to_string();
                                    }
                                }
                            }
                        }
                    }
                    Err(_) => {
                        self.work.view.error = true;
                        self.work.view.message = "后台任务意外停止，请刷新目录".into();
                    }
                }
                self.work.view.busy = false;
            } else if let Ok(jobs) = task.jobs.lock() {
                self.work.view.jobs = jobs.clone();
            }
        }
        if let (Some(player), Some(p)) = (&self.player, self.work.view.preview.as_mut()) {
            player.status(p);
        }
    }
    pub fn handle(&mut self, op: Op) -> Result<View> {
        let was_busy = self.active.is_some();
        self.poll();
        if matches!(op, Op::Poll) {
            let v = &self.work.view;
            if v.busy || (!was_busy && self.player.is_some()) {
                return Ok(View {
                    progress_only: true,
                    busy: v.busy,
                    jobs: v.jobs.clone(),
                    message: v.message.clone(),
                    error: v.error,
                    preview: v.preview.as_ref().filter(|p| p.media).cloned(),
                    ..Default::default()
                });
            }
            return Ok(v.clone());
        }
        if let Err(err) = self.run(op) {
            self.work.view.error = true;
            self.work.view.message = err.to_string();
        }
        Ok(self.work.view.clone())
    }
    fn run(&mut self, op: Op) -> Result<()> {
        if matches!(op, Op::Refresh) {
            return Ok(());
        }
        if let Some(task) = &self.active {
            if matches!(op, Op::Cancel) {
                task.cancel.store(true, Ordering::Release);
                self.work.view.message = "正在取消，等待当前请求结束…".into();
            }
            return Ok(());
        }
        self.work.view.error = false;
        match op {
            Op::Save(..) | Op::Remove(_) | Op::Select(_) => return self.edit(op),
            Op::Cancel => return Ok(()),
            Op::Clear => {
                self.work.view.jobs.clear();
                self.work.view.message.clear();
                return Ok(());
            }
            Op::ClosePreview => {
                self.player = None;
                self.work.view.preview = None;
                self.work.view.message.clear();
                return Ok(());
            }
            Op::Play(_) | Op::Pause | Op::Seek(_) => {
                let p = self.work.view.preview.as_mut().context("没有预览")?;
                self.player.as_ref().context("未打开媒体")?.control(op, p)?;
                self.work.view.message.clear();
                return Ok(());
            }
            Op::CopyLink(ref key, ttl) => {
                self.work.file(key)?;
                let client = S3::new(self.book.account(self.book.active)?.clone())?;
                let link = client.link(&self.work.view.bucket, key, ttl)?;
                media::copy_link(&link)?;
                self.work.view.message = match ttl {
                    Some(sec) => format!("已复制 · 链接有效 {sec} 秒，请仅向可信人员分享"),
                    None => "已复制直链 · 访问取决于公开权限和 CDN 配置".into(),
                };
                return Ok(());
            }
            _ => {}
        }
        // Share the HTTP pool across directory changes, never across saved connections.
        let client = if let Op::Test(p, c) = &op {
            S3::new(self.book.draft(p.clone(), c.clone())?)?
        } else if let Some(client) = &self.connection {
            client.clone()
        } else {
            let client = S3::new(self.book.account(self.book.active)?.clone())?;
            self.connection = Some(client.clone());
            client
        };
        if matches!(
            op,
            Op::Browse(..) | Op::Connect | Op::Preview(_) | Op::Delete(_) | Op::Rename(..)
        ) {
            self.player = None;
            self.work.view.preview = None;
        }
        let jobs = Arc::new(Mutex::new(self.work.view.jobs.clone()));
        let cancel = Arc::new(AtomicBool::new(false));
        let mut work = Work {
            history: self.work.history.clone(),
            view: self.work.view.clone(),
            token: self.work.token.clone(),
            media: None,
        };
        let worker_jobs = jobs.clone();
        let flag = cancel.clone();
        let worker = thread::Builder::new()
            .name("storage-io".into())
            .spawn(move || {
                let io = transfer::Transfer {
                    client,
                    cancel: flag,
                    jobs: worker_jobs,
                };
                let result = work.execute(op, &io);
                work.view.error = result.is_err();
                work.view.message = result.unwrap_or_else(|e| e.to_string());
                if let Ok(jobs) = io.jobs.lock() {
                    work.view.jobs = jobs.clone();
                }
                work
            })?;
        self.active = Some(Active {
            cancel,
            jobs,
            worker,
        });
        self.work.view.busy = true;
        self.work.view.message = "正在处理请求…".into();
        Ok(())
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        if let Some(task) = &self.active {
            task.cancel.store(true, Ordering::Release);
        }
    }
}
impl Work {
    fn item(&self, key: &str) -> Result<&Item> {
        self.view
            .items
            .iter()
            .find(|i| i.key == key)
            .or_else(|| self.history.get(key))
            .context("对象不在当前目录，请刷新")
    }
    fn file(&self, key: &str) -> Result<&Item> {
        let item = self.item(key)?;
        ensure!(!item.folder, "请选择文件");
        Ok(item)
    }
    fn list(&mut self, client: &S3, b: String, p: String, more: bool) -> Result<()> {
        ensure!(
            !b.is_empty() && self.view.buckets.contains(&b),
            "请选择有效的存储桶"
        );
        ensure!(p.is_empty() || p.ends_with('/'), "无效的前缀目录");
        let (entries, next) = client.list(&b, &p, if more { &self.token } else { "" })?;
        let mut seen = std::collections::HashSet::new();
        let entries: Vec<_> = entries
            .into_iter()
            .filter(|item| {
                seen.insert(item.key.clone()) && (!more || self.item(&item.key).is_err())
            })
            .collect();
        if more {
            ensure!(
                !entries.is_empty() || next.is_empty(),
                "存储服务返回重复的目录内容，请重试"
            );
            let history = Arc::make_mut(&mut self.history);
            for mut item in self.view.items.drain(..) {
                item.thumbnail = String::new();
                history.insert(item.key.clone(), item);
            }
        } else {
            self.view.directory_generation += 1;
            self.history = Default::default();
        }
        self.view.thumbnails.clear();
        self.view.items_offset = self.history.len();
        self.view.bucket = b;
        self.view.prefix = p;
        self.view.items = entries;
        self.token = next;
        self.view.more = !self.token.is_empty();
        Ok(())
    }
    fn execute(&mut self, op: Op, io: &transfer::Transfer) -> Result<String> {
        let c = &io.client;
        let v = &mut self.view;
        let b = v.bucket.clone();
        let prefix = v.prefix.clone();
        match op {
            Op::Test(..) | Op::Connect => {
                let bucket = &c.account.profile.bucket;
                let test = matches!(op, Op::Test(..));
                if bucket.is_empty() {
                    let names = c.buckets()?;
                    if !test {
                        v.buckets = names.clone();
                        v.bucket.clear();
                        v.prefix.clear();
                        v.items.clear();
                        v.thumbnails.clear();
                        v.items_offset = 0;
                        v.directory_generation += 1;
                        self.history = Default::default();
                        v.more = false;
                        self.token.clear();
                    }
                    return Ok(format!("连接成功 · {} 个存储桶", names.len()));
                }
                if test {
                    c.list(bucket, "", "")?;
                } else {
                    v.buckets = vec![bucket.clone()];
                    self.list(c, bucket.clone(), String::new(), false)?;
                }
                return Ok(format!("限定桶 {bucket} 可访问"));
            }
            Op::Browse(bucket, p) => self.list(c, bucket, p, false)?,
            Op::More => {
                ensure!(v.more, "已到末页");
                self.list(c, b, prefix, true)?;
            }
            Op::Thumbnails(keys) => {
                ensure!(keys.len() <= 24, "一次最多处理 24 个缩略图");
                v.thumbnails.clear();
                for item in &mut v.items {
                    item.thumbnail = String::new();
                }
                let mut count = 0;
                for key in keys {
                    io.check()?;
                    let item = v
                        .items
                        .iter()
                        .find(|i| i.key == key)
                        .or_else(|| self.history.get(&key));
                    let Some(item) = item.filter(|i| !i.folder) else {
                        continue;
                    };
                    if let Ok(img) = media::thumbnail(c, &b, item) {
                        if let Some(i) = v.items.iter_mut().find(|i| i.key == key) {
                            i.thumbnail = img;
                        } else {
                            v.thumbnails.push((key, img));
                        }
                        count += 1;
                    }
                }
                return Ok(format!("已生成 {count} 张缩略图 · 仅加载 4 MiB 以内图片"));
            }
            Op::Preview(k) => {
                let item = self.file(&k)?.clone();
                let (p, file) = media::preview(io, &b, &item)?;
                self.media = file;
                self.view.preview = Some(p);
                return Ok("已打开预览".into());
            }
            Op::Rotate => {
                media::rotate(v.preview.as_mut().context("请先预览图片")?)?;
                return Ok("已旋转预览，原图未修改".into());
            }
            op => {
                ensure!(!b.is_empty(), "请先进入存储桶");
                let update = !matches!(op, Op::Download(..));
                let result = io.batch(self, op);
                if update && !io.stopped() {
                    if let Err(e) = self.list(c, b, prefix, false) {
                        bail!("操作结果见任务记录，目录刷新失败 · {e}");
                    }
                }
                return result;
            }
        }
        Ok(format!(
            "已列出 {} 项",
            self.view.items_offset + self.view.items.len()
        ))
    }
}
