use crate::session::{local_file, pinned_local};
use anyhow::{ensure, Context, Result};
use dj_studio::lan::{Item, Message, Op, View};
use rand::{rngs::OsRng, Rng};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{Read, Write},
    net::{IpAddr, Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
mod http;
#[cfg(test)]
mod tests;
type Shared = Arc<Mutex<State>>;
const TEXT: usize = 65536;
fn secret() -> String {
    hex::encode(OsRng.gen::<[u8; 32]>())
}
fn time() -> String {
    chrono::Local::now().format("%m-%d %H:%M:%S").to_string()
}
fn ips() -> Result<Vec<String>> {
    use windows_sys::Win32::NetworkManagement::IpHelper::*;
    let mut size = 0;
    // The table consists of a DWORD count followed by six DWORDs per IPv4 address.
    unsafe { GetIpAddrTable(std::ptr::null_mut(), &mut size, 0) };
    ensure!((4..=1048576).contains(&size), "无法获取网卡");
    let mut buf = vec![0u32; size.div_ceil(4) as usize];
    ensure!(
        unsafe { GetIpAddrTable(buf.as_mut_ptr().cast(), &mut size, 0) } == 0,
        "网卡已变化，请刷新"
    );
    let mut out = vec![];
    for r in buf[1..].chunks_exact(6).take(buf[0] as usize) {
        let ip = Ipv4Addr::from(r[0].to_ne_bytes());
        if (ip.is_private() || ip.is_link_local())
            && (r[5] >> 16) & (MIB_IPADDR_DISCONNECTED | MIB_IPADDR_DELETED) == 0
        {
            out.push(ip.to_string())
        }
    }
    out.sort();
    out.dedup();
    out.push("127.0.0.1".into());
    Ok(out)
}
fn qr(url: &str) -> Result<Vec<u8>> {
    let code = qrcode::QrCode::new(url)?;
    let n = code.width();
    let w = (n + 8) * 8;
    let mut pixels = vec![255; w * w];
    for y in 0..n {
        for x in 0..n {
            if code[(x, y)] == qrcode::Color::Dark {
                for i in 0..8 {
                    let start = ((y + 4) * 8 + i) * w + (x + 4) * 8;
                    pixels[start..start + 8].fill(0)
                }
            }
        }
    }
    let mut bytes = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut bytes, w as u32, w as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.write_header()?.write_image_data(&pixels)?;
    }
    Ok(bytes)
}
struct Session {
    ip: IpAddr,
    name: String,
    created: Instant,
    seen: Instant,
    rate: Rate,
}
#[derive(Default)]
struct Rate {
    window: Option<Instant>,
    count: u32,
}
impl Rate {
    fn allow(&mut self, limit: u32) -> bool {
        if self.window.is_none_or(|t| t.elapsed().as_secs() >= 60) {
            self.window = Some(Instant::now());
            self.count = 0
        }
        self.count += 1;
        self.count <= limit
    }
}
#[derive(Default, Serialize, Deserialize, Clone)]
struct History {
    received: Vec<Item>,
    messages: Vec<Message>,
    stamps: HashMap<String, String>,
}
struct State {
    root: PathBuf,
    folder: PathBuf,
    hist: History,
    shared: Vec<(Item, Arc<File>)>,
    direct: bool,
    pin: String,
    ticket: String,
    generated: Instant,
    previous: HashMap<String, Instant>,
    sessions: HashMap<String, Session>,
    attempts: Rate,
    uploads: usize,
    active: bool,
}
impl State {
    fn rotate(&mut self) {
        self.previous.retain(|_, t| t.elapsed().as_secs() < 300);
        loop {
            let pin = OsRng.gen_range(100000..1000000).to_string();
            if !self.previous.contains_key(&pin) {
                self.pin = pin;
                break;
            }
        }
        self.generated = Instant::now();
        self.previous.insert(self.pin.clone(), self.generated);
        self.ticket = secret();
    }
    fn expire(&mut self) {
        if self.generated.elapsed().as_secs() >= 300 {
            self.rotate()
        }
        self.sessions
            .retain(|_, s| s.created.elapsed().as_secs() < 3600);
    }
    fn save(&mut self, h: History) -> Result<()> {
        dj_profile::vault::save(&self.root.join("lan-history.dat"), &h)?;
        self.hist = h;
        Ok(())
    }
    fn message(&mut self, sender: String, text: String) -> Result<()> {
        ensure!(
            !text.trim().is_empty() && text.len() <= TEXT,
            "消息不能为空或超过 64 KiB"
        );
        let mut h = self.hist.clone();
        h.messages.push(Message {
            sender,
            text,
            time: time(),
        });
        if h.messages.len() > 50 {
            h.messages.remove(0);
        }
        self.save(h)
    }
    fn item(&self, id: &str) -> Result<Item> {
        self.hist
            .received
            .iter()
            .find(|i| i.id == id)
            .cloned()
            .context("未找到接收项")
    }
    fn dir(&self) -> Result<Vec<File>> {
        validate_dir(&self.root, &self.folder)?;
        if !self.folder.exists() && self.folder == default_dir()? {
            let _guard = pinned_local(&self.folder, false)?;
            fs::create_dir(&self.folder)?;
        }
        pinned_local(&self.folder.join("check"), false)
    }
}
fn default_dir() -> Result<PathBuf> {
    Ok(
        PathBuf::from(std::env::var_os("USERPROFILE").context("无法读取用户目录")?)
            .join("Downloads")
            .join("局域网快传"),
    )
}
fn validate_dir(root: &Path, p: &Path) -> Result<()> {
    dj_workspace::external(p, root)?;
    local_file(&p.join("check").display().to_string())?;
    Ok(())
}
fn explorer(p: &Path, select: bool) -> Result<()> {
    let mut command = std::process::Command::new(
        PathBuf::from(std::env::var_os("SystemRoot").context("无法定位资源管理器")?)
            .join("explorer.exe"),
    );
    if select {
        command.arg("/select,");
    }
    command.arg(p).spawn()?;
    Ok(())
}
pub(crate) struct Service {
    state: Shared,
    server: Option<Server>,
    interfaces: Vec<String>,
    cached: (String, Vec<u8>),
}
impl Service {
    pub(crate) fn new(root: &Path) -> Result<Self> {
        let hist = dj_profile::vault::load(&root.join("lan-history.dat"))?;
        Ok(Self {
            server: None,
            interfaces: vec![],
            cached: Default::default(),
            state: Arc::new(Mutex::new(State {
                root: root.into(),
                folder: PathBuf::new(),
                hist,
                shared: vec![],
                direct: false,
                pin: String::new(),
                ticket: String::new(),
                generated: Instant::now(),
                previous: Default::default(),
                sessions: Default::default(),
                attempts: Default::default(),
                uploads: 0,
                active: false,
            })),
        })
    }
    fn stop(&mut self) {
        if let Some(server) = self.server.take() {
            server.quit.store(true, Ordering::Release);
            {
                let mut s = self.state.lock().unwrap();
                s.active = false;
                s.sessions.clear();
                s.shared.clear();
            }
            let _ = server.worker.join();
            self.cached = Default::default();
        }
    }
    pub(crate) fn handle(&mut self, op: Op) -> Result<View> {
        if matches!(op, Op::Stop | Op::Start(_)) {
            self.stop();
        }
        if self.server.is_none() {
            self.interfaces = ips()?;
        }
        let mut s = self.state.lock().unwrap();
        let mut prefs = dj_profile::lan(&s.root)?;
        match &op {
            Op::Direct(b) => {
                prefs.auto_pin_in_qr = *b;
                dj_profile::set_lan(&s.root, &prefs)?;
            }
            Op::Directory(d) => {
                if let Some(p) = d {
                    let path = Path::new(p);
                    validate_dir(&s.root, path)?;
                    pinned_local(&path.join("check"), false)?;
                }
                prefs.save_directory = d.clone();
                dj_profile::set_lan(&s.root, &prefs)?;
            }
            _ => {}
        }
        s.folder = match prefs.save_directory {
            Some(p) => p.into(),
            None => default_dir()?,
        };
        if s.direct != prefs.auto_pin_in_qr {
            s.direct = prefs.auto_pin_in_qr;
            s.rotate();
        }
        match op {
            Op::Start(ip) => {
                ensure!(self.interfaces.contains(&ip), "请选择当前局域网地址");
                s.dir()?;
                self.server = Some(Server::start(ip.parse()?, self.state.clone())?);
                s.rotate();
                s.active = true;
            }
            Op::Rotate => {
                s.sessions.clear();
                s.rotate();
            }
            Op::Folder => {
                let _pins = s.dir()?;
                explorer(&s.folder, false)?;
            }
            Op::Share(paths) => {
                ensure!(paths.len() + s.shared.len() <= 1000, "最多共享 1000 个文件");
                let mut items = vec![];
                for path in paths {
                    let p = local_file(&path)?;
                    dj_workspace::external(p, &s.root)?;
                    let f = pinned_local(p, true)?.pop().context("无法读取文件")?;
                    let name = p.file_name().unwrap().to_string_lossy().into_owned();
                    items.push((
                        Item {
                            id: secret(),
                            name,
                            path,
                            bytes: f.metadata()?.len(),
                            time: time(),
                            sender: String::new(),
                        },
                        Arc::new(f),
                    ));
                }
                s.shared.extend(items);
            }
            Op::Unshare(id) => s.shared.retain(|(i, _)| i.id != id),
            Op::Open(ref id) | Op::Locate(ref id) | Op::Delete(ref id) => {
                let item = s.item(id)?;
                let p = local_file(&item.path)?;
                dj_workspace::external(p, &s.root)?;
                let _parents = pinned_local(p, false)?;
                if matches!(op, Op::Delete(_)) && !p.try_exists()? {
                    let mut h = s.hist.clone();
                    h.received.retain(|i| i.id != *id);
                    h.stamps.remove(id);
                    s.save(h)?;
                } else {
                    let pins = pinned_local(p, true)?;
                    let m = pins.last().unwrap().metadata()?;
                    ensure!(
                        m.len() == item.bytes && s.hist.stamps.get(id) == Some(&stamp(&m)?),
                        "文件已被替换或修改，请在目录中手动处理"
                    );
                    match op {
                        Op::Delete(_) => {
                            drop(pins);
                            fs::remove_file(p)?;
                            let mut h = s.hist.clone();
                            h.received.retain(|i| i.id != *id);
                            h.stamps.remove(id);
                            s.save(h)?;
                        }
                        Op::Locate(_) => explorer(p, true)?,
                        _ => {
                            ensure!(safe_open(&item.name), "此类型请定位后检查文件再打开");
                            explorer(p, false)?;
                        }
                    }
                }
            }
            Op::Send(t) => s.message("电脑".into(), t)?,
            Op::Clear => {
                let mut h = s.hist.clone();
                h.messages.clear();
                s.save(h)?;
            }
            _ => {}
        }
        s.expire();
        let mut v = View {
            ips: self.interfaces.clone(),
            folder: s.folder.display().to_string(),
            direct: s.direct,
            uploads: s.uploads,
            received: s.hist.received.clone(),
            messages: s.hist.messages.clone(),
            shared: s.shared.iter().map(|(i, _)| i.clone()).collect(),
            ..Default::default()
        };

        if let Some(server) = &self.server {
            v.ip = server.addr.ip().to_string();
            v.address = format!("http://{}", server.addr);
            v.pin = s.pin.clone();
            v.devices = s
                .sessions
                .values()
                .filter(|c| c.seen.elapsed().as_secs() < 10)
                .map(|c| c.name.clone())
                .collect();
            let url = if s.direct {
                format!("{}/#pair={}", v.address, s.ticket)
            } else {
                v.address.clone()
            };
            if self.cached.0 != url {
                let data = qr(&url)?;
                self.cached = (url, data)
            }
            v.qr = self.cached.1.clone();
        }
        Ok(v)
    }
}
fn stamp(m: &fs::Metadata) -> Result<String> {
    use std::os::windows::fs::MetadataExt;
    Ok(format!("{}-{}", m.creation_time(), m.last_write_time()))
}
fn safe_open(name: &str) -> bool {
    matches!(
        name.rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "jpg"
            | "jpeg"
            | "png"
            | "gif"
            | "webp"
            | "mp4"
            | "mov"
            | "mp3"
            | "wav"
            | "pdf"
            | "txt"
            | "bmp"
            | "heic"
    )
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop()
    }
}
struct Server {
    addr: std::net::SocketAddr,
    quit: Arc<AtomicBool>,
    worker: JoinHandle<()>,
}
impl Server {
    fn start(ip: Ipv4Addr, state: Shared) -> Result<Self> {
        let listener = TcpListener::bind((ip, 0))?;
        let addr = listener.local_addr()?;
        listener.set_nonblocking(true)?;
        let quit = Arc::new(AtomicBool::new(false));
        let done = quit.clone();
        let worker = thread::Builder::new().spawn(move || {
            let mut jobs: Vec<(TcpStream, JoinHandle<()>)> = vec![];
            while !done.load(Ordering::Acquire) {
                jobs.retain(|(_, job)| !job.is_finished());
                let Ok((socket, peer)) = listener.accept() else {
                    thread::sleep(Duration::from_millis(25));
                    continue;
                };
                let IpAddr::V4(ip) = peer.ip() else { continue };
                if jobs.len() >= 16 || !(ip.is_loopback() || ip.is_private() || ip.is_link_local()) {
                    continue;
                }
                // A Windows accepted socket can inherit the listener's nonblocking mode.
                if socket.set_nonblocking(false).is_err() { continue; }
                let Ok(control) = socket.try_clone() else { continue };
                let state = state.clone();
                if let Ok(job) = thread::Builder::new().spawn(move || http::serve(socket, peer.ip(), state)) {
                    jobs.push((control, job));
                }
            }
            drop(listener);
            for (socket, _) in &jobs {
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
            for (_, job) in jobs {
                let _ = job.join();
            }
        })?;
        Ok(Self { addr, quit, worker })
    }
}
