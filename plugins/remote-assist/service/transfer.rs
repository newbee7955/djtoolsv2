//! Session-bound, negotiated transfers. Clipboard publication is a user action,
//! never a listener. No path supplied by the other endpoint becomes a local path.
use super::wire::{CLIP, FILE};
use anyhow::{anyhow, bail, ensure, Context, Result};
use dj_studio::assist::{Op, Transfer, View};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{Cursor, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
use tempfile::NamedTempFile;
mod clipboard;
#[cfg(test)]
mod tests;

const RECEIVING: u8 = 1;
const TEXT: u8 = 2;
const IMAGE: u8 = 4;
const PATHS: u8 = 8;
const STEP: usize = 15 * 1024;
const MAX_FILES: usize = 24;
const MAX_HISTORY: usize = 100;
const MAX_SIZE: u64 = 64 << 30;
const HEADER: usize = 17;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
enum Kind {
    File,
    Paths,
    Text,
    Image,
}
impl Kind {
    fn lane(self) -> u8 {
        if matches!(self, Self::File | Self::Paths) {
            FILE
        } else {
            CLIP
        }
    }
    fn limit(self) -> u64 {
        match self {
            Self::Text => 1 << 20,
            Self::Image => 16 << 20,
            _ => MAX_SIZE,
        }
    }
    fn allowed(self, local: u8, peer: u8, receiving: bool) -> bool {
        let common = local & peer;
        let accepts = if receiving { local } else { peer };
        match self {
            Kind::File => accepts & RECEIVING != 0,
            Kind::Paths => common & PATHS != 0 && accepts & RECEIVING != 0,
            Kind::Text => common & TEXT != 0,
            Kind::Image => common & IMAGE != 0,
        }
    }
}
#[derive(Serialize, Deserialize)]
enum Packet {
    Policy(u8),
    Offer {
        id: u64,
        kind: Kind,
        name: String,
        size: u64,
    },
    Ready(u64),
    End(u64, [u8; 32]),
    Saved(u64),
    Reject(u64),
    Cancel(u64),
    Failure(u64),
}
enum Body {
    Send(Box<dyn Read + Send>),
    Await,
    File(NamedTempFile, PathBuf),
    Bytes(Vec<u8>),
}
struct Job {
    kind: Kind,
    name: String,
    size: u64,
    offset: u64,
    hash: Sha256,
    body: Body,
    ready: bool,
    waiting_ack: bool,
    stamp: Instant,
}
impl Job {
    fn new(kind: Kind, name: String, size: u64, body: Body) -> Self {
        Self {
            kind,
            name,
            size,
            offset: 0,
            hash: Sha256::new(),
            body,
            ready: false,
            waiting_ack: false,
            stamp: Instant::now(),
        }
    }
    fn incoming(&self) -> bool {
        !matches!(self.body, Body::Send(_))
    }
    fn write(&mut self, offset: u64, bytes: &[u8]) -> Result<()> {
        ensure!(
            offset == self.offset
                && !bytes.is_empty()
                && bytes.len() <= STEP
                && offset + bytes.len() as u64 <= self.size,
            "数据分块顺序或长度异常"
        );
        match &mut self.body {
            Body::File(tmp, _) => tmp.write_all(bytes)?,
            Body::Bytes(out) => out.extend_from_slice(bytes),
            _ => bail!("未授权接收此文件"),
        }
        self.hash.update(bytes);
        self.offset += bytes.len() as u64;
        self.stamp = Instant::now();
        Ok(())
    }
    fn block(&mut self, id: u64) -> Result<Vec<u8>> {
        let Body::Send(input) = &mut self.body else {
            bail!("方向错误")
        };
        let n = (self.size - self.offset).min(STEP as u64) as usize;
        if n == 0 {
            ensure!(input.read(&mut [0u8; 1])? == 0, "源文件已变化");
            self.waiting_ack = true;
            return Ok(serde_json::to_vec(&Packet::End(
                id,
                self.hash.clone().finalize().into(),
            ))?);
        }
        let mut bytes = Vec::with_capacity(HEADER + n);
        bytes.push(0);
        bytes.extend(id.to_be_bytes());
        bytes.extend(self.offset.to_be_bytes());
        bytes.resize(HEADER + n, 0);
        input.read_exact(&mut bytes[HEADER..])?;
        self.hash.update(&bytes[HEADER..]);
        self.offset += n as u64;
        self.stamp = Instant::now();
        Ok(bytes)
    }
}
#[derive(Default)]
pub(super) struct Transfers {
    session: String,
    local: u8,
    peer: u8,
    jobs: HashMap<u64, Job>,
    running: VecDeque<u64>,
    outbox: VecDeque<(u8, u64, Vec<u8>)>,
    seen: VecDeque<u64>,
    folder: PathBuf,
}
fn filename(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 240
            && name.trim() == name
            && !name.ends_with('.')
            && !name.contains(['\\', '/', ':', '*', '?', '"', '<', '>', '|'])
            && !name
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')),
        "无效或不安全的文件名"
    );
    let base = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    ensure!(
        !matches!(
            base.as_str(),
            "NUL" | "CON" | "AUX" | "PRN" | "CONIN$" | "CONOUT$"
        ) && !((base.starts_with("LPT") || base.starts_with("COM"))
            && base[3..].chars().count() == 1),
        "保留文件名"
    );
    Ok(())
}
fn local_path(path: &Path, dir: bool) -> Result<PathBuf> {
    use std::{
        os::windows::fs::MetadataExt,
        path::{Component, Prefix},
    };
    let Some(Component::Prefix(prefix)) = path.components().next() else {
        bail!("请选择本机绝对路径")
    };
    let drive = match prefix.kind() {
        Prefix::Disk(c) | Prefix::VerbatimDisk(c) => c,
        _ => bail!("仅允许本机磁盘"),
    };
    let root = [drive as u16, 58, 92, 0];
    let ty = unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) };
    ensure!(
        matches!(ty, 2 | 3 | 6) && path.is_absolute(),
        "不支持网络或设备路径"
    );
    for parent in path.ancestors() {
        let meta = parent.symlink_metadata()?;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "不支持重解析点或符号链接"
        );
    }
    let m = path.metadata()?;
    ensure!(
        if dir { m.is_dir() } else { m.is_file() },
        "请选择已存在的本机目录或普通文件"
    );
    Ok(path.to_owned())
}
fn id_new() -> Result<u64> {
    use ring::rand::{SecureRandom, SystemRandom};
    let mut id = [0; 8];
    SystemRandom::new()
        .fill(&mut id)
        .map_err(|_| anyhow!("无法分配传输编号"))?;
    Ok(u64::from_be_bytes(id).max(1))
}
fn row(v: &mut View, id: u64) -> Option<&mut Transfer> {
    let key = id.to_string();
    v.transfers.iter_mut().find(|t| t.id == key)
}
fn terminal(v: &mut View, id: u64, status: &str) {
    if let Some(t) = row(v, id) {
        t.status = status.into();
        t.terminal = true;
        t.ask = false;
    }
}
fn record(v: &mut View, id: u64, j: &Job) {
    if v.transfers.len() >= MAX_HISTORY {
        if let Some(i) = v.transfers.iter().position(|t| t.terminal) {
            v.transfers.remove(i);
        }
    }
    let ask = matches!(j.body, Body::Await);
    let name = match j.kind {
        Kind::File => j.name.clone(),
        Kind::Paths => format!("剪贴板文件 · {}", j.name),
        Kind::Text => "剪贴板文字".into(),
        Kind::Image => "剪贴板图片".into(),
    };
    v.transfers.push(Transfer {
        id: id.to_string(),
        name,
        size: j.size,
        done: 0,
        status: if ask {
            "等待确认"
        } else if j.incoming() {
            "接收中"
        } else {
            "等待对方确认"
        }
        .into(),
        incoming: j.incoming(),
        terminal: false,
        ask,
    });
}
impl Transfers {
    fn authorized(&mut self, v: &View) -> Result<()> {
        ensure!(
            v.control && v.phase == "connected" && !v.session.is_empty(),
            "仅限已授权的控制会话"
        );
        if self.session.is_empty() {
            self.session = v.session.clone();
        }
        ensure!(self.session == v.session, "会话已变更，请重新授权");
        Ok(())
    }
    fn queue(&mut self, lane: u8, id: u64, p: Packet) -> Result<()> {
        ensure!(self.outbox.len() < 128, "消息积压，请稍后重试");
        self.outbox.push_back((lane, id, serde_json::to_vec(&p)?));
        Ok(())
    }
    fn status(&self, v: &mut View) {
        let mut types = vec![];
        if self.local & self.peer & TEXT != 0 {
            types.push("文字")
        }
        if self.local & self.peer & IMAGE != 0 {
            types.push("图片")
        }
        if self.local & self.peer & PATHS != 0 {
            types.push("文件")
        }
        v.sync = format!(
            "对方接收文件{} · 剪贴板{}",
            if self.peer & RECEIVING != 0 {
                "已开启"
            } else {
                "已关闭"
            },
            if types.is_empty() {
                "未协商".into()
            } else {
                format!("可手动发送 {}", types.join("、"))
            }
        );
    }
    fn remove(&mut self, id: u64) -> Option<Job> {
        self.running.retain(|i| *i != id);
        self.outbox.retain(|(_, i, _)| *i != id);
        self.jobs.remove(&id)
    }
    fn stop(&mut self, v: &mut View, id: u64, msg: &str, p: Packet) -> Result<()> {
        if let Some(j) = self.remove(id) {
            terminal(v, id, msg);
            self.queue(j.kind.lane(), id, p)?;
        }
        Ok(())
    }
    fn revoke(&mut self, v: &mut View, folder_changed: bool) -> Result<()> {
        let revoked = self
            .jobs
            .iter()
            .filter(|(_, j)| {
                !j.kind.allowed(self.local, self.peer, j.incoming())
                    || (folder_changed && j.incoming() && j.kind.lane() == FILE)
            })
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in revoked {
            self.stop(v, id, "授权已更改", Packet::Cancel(id))?;
        }
        self.status(v);
        Ok(())
    }
    pub fn command(&mut self, op: Op, v: &mut View) -> Result<()> {
        self.authorized(v)?;
        match op {
            Op::Options {
                files,
                folder,
                text,
                images,
                paths,
            } => {
                let next = if files {
                    local_path(Path::new(&folder), true)?
                } else {
                    PathBuf::from(&folder)
                };
                let changed = next != self.folder;
                self.folder = next;
                self.local = files as u8 * RECEIVING
                    | text as u8 * TEXT
                    | images as u8 * IMAGE
                    | paths as u8 * PATHS;
                v.files = files;
                v.folder = folder;
                v.text = text;
                v.images = images;
                v.paths = paths;
                self.revoke(v, changed)?;
                self.outbox.retain(|(_, i, _)| *i != 0);
                self.queue(CLIP, 0, Packet::Policy(self.local))?;
            }
            Op::Send(paths) => self.files(paths, Kind::File, v)?,
            Op::SendClipboard => {
                let mask = self.local & self.peer;
                ensure!(
                    mask & (TEXT | IMAGE | PATHS) != 0,
                    "双方须先允许相同剪贴板类型"
                );
                match clipboard::read(mask)? {
                    clipboard::Payload::Paths(paths) => self.files(paths, Kind::Paths, v)?,
                    clipboard::Payload::Data(kind, data) => {
                        ensure!(
                            kind.lane() == CLIP
                                && !data.is_empty()
                                && data.len() as u64 <= kind.limit(),
                            "剪贴板内容过大或为空"
                        );
                        self.offer(
                            Job::new(
                                kind,
                                String::new(),
                                data.len() as u64,
                                Body::Send(Box::new(Cursor::new(data))),
                            ),
                            v,
                        )?;
                    }
                }
            }
            Op::Decide(raw, accept) => {
                let id = raw.parse()?;
                let j = self.jobs.get(&id).context("文件请求已结束")?;
                ensure!(matches!(j.body, Body::Await), "该请求已处理");
                if !accept {
                    return self.stop(v, id, "已拒绝", Packet::Reject(id));
                }
                ensure!(
                    j.kind.allowed(self.local, self.peer, true),
                    "接收权限已关闭"
                );
                let result = (|| -> Result<Body> {
                    let folder = local_path(&self.folder, true)?;
                    let dest = folder.join(&j.name);
                    ensure!(!dest.try_exists()?, "同名文件已存在，未覆盖");
                    Ok(Body::File(NamedTempFile::new_in(folder)?, dest))
                })();
                match result {
                    Ok(body) => {
                        let j = self.jobs.get_mut(&id).unwrap();
                        j.body = body;
                        j.stamp = Instant::now();
                        if let Some(t) = row(v, id) {
                            t.ask = false;
                            t.status = "接收中".into();
                        }
                        self.queue(FILE, id, Packet::Ready(id))?;
                    }
                    Err(e) => {
                        self.stop(v, id, "无法创建接收文件", Packet::Failure(id))?;
                        return Err(e);
                    }
                }
            }
            Op::Cancel(raw) => {
                let id = raw.parse()?;
                self.stop(v, id, "已取消", Packet::Cancel(id))?;
            }
            Op::ClearTransfers => v.transfers.retain(|t| !t.terminal),
            _ => bail!("无效传输操作"),
        }
        Ok(())
    }
    fn files(&mut self, paths: Vec<String>, kind: Kind, v: &mut View) -> Result<()> {
        ensure!(
            kind.allowed(self.local, self.peer, false),
            "对方未开启文件接收或剪贴板权限"
        );
        ensure!(
            !paths.is_empty() && paths.len() + self.jobs.len() <= MAX_FILES,
            "每个会话同时最多 24 项"
        );
        let mut jobs = Vec::new();
        for raw in paths {
            let path = local_path(Path::new(&raw), false)?;
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .context("无效文件名")?
                .to_owned();
            filename(&name)?;
            let file = File::open(&path)?;
            let size = file.metadata()?.len();
            ensure!(size <= MAX_SIZE, "每个文件最多 64 GiB");
            jobs.push(Job::new(kind, name, size, Body::Send(Box::new(file))));
        }
        for j in jobs {
            self.offer(j, v)?;
        }
        Ok(())
    }
    fn offer(&mut self, j: Job, v: &mut View) -> Result<()> {
        ensure!(
            self.jobs.len() < MAX_FILES && j.kind.allowed(self.local, self.peer, false),
            "请确认接收权限和任务数量"
        );
        let id = id_new()?;
        ensure!(!self.jobs.contains_key(&id), "重复的任务编号");
        self.queue(
            j.kind.lane(),
            id,
            Packet::Offer {
                id,
                kind: j.kind,
                name: j.name.clone(),
                size: j.size,
            },
        )?;
        record(v, id, &j);
        self.jobs.insert(id, j);
        Ok(())
    }
    fn receive(
        &mut self,
        lane: u8,
        id: u64,
        kind: Kind,
        name: String,
        size: u64,
        v: &mut View,
    ) -> Result<()> {
        ensure!(
            id != 0
                && kind.lane() == lane
                && !self.jobs.contains_key(&id)
                && !self.seen.contains(&id)
                && row(v, id).is_none(),
            "重复或无效的任务请求"
        );
        if self.seen.len() >= 1024 {
            self.seen.pop_front();
        }
        self.seen.push_back(id);
        if !kind.allowed(self.local, self.peer, true)
            || size > kind.limit()
            || self.jobs.len() >= MAX_FILES
            || (lane == FILE && filename(&name).is_err())
            || (lane == CLIP
                && (!name.is_empty()
                    || size == 0
                    || self
                        .jobs
                        .values()
                        .any(|j| j.incoming() && j.kind.lane() == CLIP)))
        {
            return self.queue(lane, id, Packet::Reject(id));
        }
        let body = if lane == FILE {
            Body::Await
        } else {
            self.queue(CLIP, id, Packet::Ready(id))?;
            Body::Bytes(Vec::new())
        };
        let j = Job::new(kind, name, size, body);
        record(v, id, &j);
        self.jobs.insert(id, j);
        Ok(())
    }
    fn finish(&mut self, v: &mut View, id: u64, hash: [u8; 32]) -> Result<()> {
        let j = self.remove(id).context("任务已失效")?;
        let lane = j.kind.lane();
        let result = (|| -> Result<()> {
            ensure!(
                j.kind.allowed(self.local, self.peer, true)
                    && j.offset == j.size
                    && <[u8; 32]>::from(j.hash.finalize()) == hash,
                "大小或 SHA-256 校验失败"
            );
            match j.body {
                Body::File(tmp, path) => {
                    local_path(&self.folder, true)?;
                    ensure!(
                        path.parent() == Some(self.folder.as_path()),
                        "接收目录已变更"
                    );
                    tmp.persist_noclobber(&path).map_err(|e| e.error)?;
                    if j.kind == Kind::Paths {
                        if clipboard::publish_path(&path).is_err() {
                            v.sync = "文件已保存，但剪贴板正忙".into();
                        }
                    }
                }
                Body::Bytes(data) => {
                    clipboard::publish(j.kind, data)?;
                    v.sync = "已接收一次剪贴板内容".into();
                }
                _ => bail!("文件未经确认"),
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                terminal(v, id, "已接收并校验");
                self.queue(lane, id, Packet::Saved(id))?;
            }
            Err(e) => {
                terminal(v, id, "校验或保存失败");
                self.queue(lane, id, Packet::Failure(id))?;
                return Err(e);
            }
        }
        Ok(())
    }
    pub fn incoming(&mut self, lane: u8, data: &[u8], v: &mut View) -> Result<()> {
        self.authorized(v)?;
        ensure!(
            matches!(lane, FILE | CLIP) && (1..=16384).contains(&data.len()),
            "无效传输帧"
        );
        if data[0] == 0 {
            ensure!(data.len() > HEADER, "无效分块");
            let id = u64::from_be_bytes(data[1..9].try_into()?);
            let offset = u64::from_be_bytes(data[9..17].try_into()?);
            let Some(j) = self.jobs.get_mut(&id) else {
                return Ok(());
            };
            ensure!(j.kind.lane() == lane && j.incoming(), "不匹配的分块");
            if !j.kind.allowed(self.local, self.peer, true)
                || j.write(offset, &data[HEADER..]).is_err()
            {
                return self.stop(v, id, "分块或写入失败", Packet::Failure(id));
            }
            if let Some(t) = row(v, id) {
                t.done = j.offset;
            }
            return Ok(());
        }
        let packet: Packet = serde_json::from_slice(data).context("无效传输消息")?;
        let id = match packet {
            Packet::Policy(mask) => {
                ensure!(lane == CLIP && (mask & !15) == 0, "无效权限消息");
                self.peer = mask;
                return self.revoke(v, false);
            }
            Packet::Offer {
                id,
                kind,
                name,
                size,
            } => return self.receive(lane, id, kind, name, size, v),
            Packet::Ready(id)
            | Packet::End(id, _)
            | Packet::Saved(id)
            | Packet::Reject(id)
            | Packet::Cancel(id)
            | Packet::Failure(id) => id,
        };
        let Some(j) = self.jobs.get_mut(&id) else {
            return Ok(());
        };
        ensure!(lane == j.kind.lane(), "传输通道不匹配");
        match packet {
            Packet::Ready(_) if !j.incoming() && !j.ready => {
                j.ready = true;
                j.stamp = Instant::now();
                self.running.push_back(id);
                if let Some(t) = row(v, id) {
                    t.status = "发送中".into();
                }
            }
            Packet::End(_, hash) if j.incoming() => return self.finish(v, id, hash),
            Packet::Saved(_) if j.waiting_ack => {
                self.remove(id);
                terminal(v, id, "对方已接收并校验");
            }
            Packet::Cancel(_) | Packet::Reject(_) | Packet::Failure(_) => {
                self.remove(id);
                terminal(
                    v,
                    id,
                    match packet {
                        Packet::Cancel(_) => "对方已取消",
                        Packet::Reject(_) => "对方已拒绝",
                        _ => "对方校验或保存失败",
                    },
                );
            }
            _ => bail!("传输状态不匹配"),
        }
        Ok(())
    }
    pub fn poll(&mut self, v: &mut View, mut send: impl FnMut(u8, Vec<u8>) -> bool) -> Result<()> {
        self.authorized(v)?;
        let expired = self
            .jobs
            .iter()
            .filter(|(_, j)| j.stamp.elapsed() > Duration::from_secs(180))
            .map(|(id, _)| *id)
            .collect::<Vec<_>>();
        for id in expired {
            self.stop(v, id, "等待超时", Packet::Cancel(id))?;
        }
        for _ in 0..8 {
            if self.outbox.is_empty() {
                let Some(id) = self.running.pop_front() else {
                    break;
                };
                let Some(j) = self.jobs.get_mut(&id) else {
                    continue;
                };
                if !j.kind.allowed(self.local, self.peer, false) {
                    self.stop(v, id, "对方已关闭授权", Packet::Cancel(id))?;
                    continue;
                }
                match j.block(id) {
                    Ok(bytes) => {
                        if !j.waiting_ack {
                            self.running.push_back(id);
                        }
                        self.outbox.push_back((j.kind.lane(), id, bytes));
                    }
                    Err(_) => {
                        self.stop(v, id, "源文件读取失败", Packet::Failure(id))?;
                        continue;
                    }
                }
            }
            let Some((lane, id, data)) = self.outbox.front() else {
                break;
            };
            if !send(*lane, data.clone()) {
                break;
            }
            if let (Some(t), Some(j)) = (row(v, *id), self.jobs.get(id)) {
                if !j.incoming() {
                    t.done = j.offset;
                    if j.waiting_ack {
                        t.status = "等待校验".into();
                    }
                }
            }
            self.outbox.pop_front();
        }
        Ok(())
    }
}
