use anyhow::{ensure, Result};
use dj_smb2::{SmbClient, SmbConfig};
use rand::RngCore;
use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const MAX_GRANTS: usize = 4096;
const TICKET_TTL: Duration = Duration::from_secs(12 * 3600);
const MAX_HTTP_HEADER: usize = 16 * 1024;

#[derive(Clone)]
struct StreamGrant {
    profile_id: String,
    path: String,
    cfg: SmbConfig,
    expires_at: Instant,
    remaining: Option<u64>,
}

struct Grants {
    map: HashMap<String, StreamGrant>,
    fifo: VecDeque<String>,
}

impl Grants {
    fn new() -> Self {
        Self {
            map: HashMap::new(),
            fifo: VecDeque::new(),
        }
    }

    fn prune(&mut self) {
        let now = Instant::now();
        self.map.retain(|_, g| g.expires_at > now);
        self.fifo.retain(|k| self.map.contains_key(k));
    }

    fn issue(&mut self, profile_id: &str, path: &str, cfg: SmbConfig, preview: bool) -> String {
        self.prune();
        let now = Instant::now();
        for (ticket, g) in &self.map {
            if !preview
                && g.remaining.is_none()
                && g.profile_id == profile_id
                && g.path == path
                && g.expires_at > now
            {
                return ticket.clone();
            }
        }
        while self.map.len() >= MAX_GRANTS {
            if let Some(oldest) = self.fifo.pop_front() {
                self.map.remove(&oldest);
            } else {
                break;
            }
        }
        let mut bytes = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let ticket = hex::encode(bytes);
        self.map.insert(
            ticket.clone(),
            StreamGrant {
                profile_id: profile_id.to_string(),
                path: path.to_string(),
                cfg,
                expires_at: now
                    + if preview {
                        Duration::from_secs(15)
                    } else {
                        TICKET_TTL
                    },
                remaining: preview.then_some(16 << 20),
            },
        );
        self.fifo.push_back(ticket.clone());
        ticket
    }

    fn get(&mut self, ticket: &str) -> Option<StreamGrant> {
        let now = Instant::now();
        if let Some(g) = self.map.get(ticket) {
            if g.expires_at > now {
                return Some(g.clone());
            }
        }
        self.map.remove(ticket);
        self.fifo.retain(|k| k != ticket);
        None
    }

    // All HTTP range requests for one frame share a single read budget.
    fn reserve(&mut self, ticket: &str, want: u64) -> u32 {
        let Some(grant) = self.map.get_mut(ticket) else {
            return 0;
        };
        if grant.expires_at <= Instant::now() {
            return 0;
        }
        if let Some(left) = &mut grant.remaining {
            let bytes = want.min(*left);
            *left -= bytes;
            return bytes as u32;
        }
        want as u32
    }

    fn revoke_profile(&mut self, profile_id: &str) {
        self.map.retain(|_, g| g.profile_id != profile_id);
        self.fifo.retain(|k| self.map.contains_key(k));
    }
}

pub struct StreamServer {
    port: Mutex<Option<u16>>,
    grants: Arc<Mutex<Grants>>,
    stop: Arc<AtomicBool>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl StreamServer {
    pub fn new() -> Self {
        Self {
            port: Mutex::new(None),
            grants: Arc::new(Mutex::new(Grants::new())),
            stop: Arc::new(AtomicBool::new(false)),
            worker: Mutex::new(None),
        }
    }

    fn ensure_started(&self) -> Result<u16> {
        let mut port_guard = self.port.lock().unwrap();
        if let Some(p) = *port_guard {
            return Ok(p);
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let grants = self.grants.clone();
        let stop = self.stop.clone();
        let handle = thread::Builder::new()
            .name("dj-samba-stream".into())
            .spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((stream, addr)) if addr.ip().is_loopback() => {
                            let g = grants.clone();
                            let s = stop.clone();
                            thread::spawn(move || handle_http(stream, g, s));
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(15));
                        }
                        Err(_) => break,
                    }
                }
            })?;
        *port_guard = Some(port);
        *self.worker.lock().unwrap() = Some(handle);
        Ok(port)
    }

    pub fn issue_url(&self, profile_id: &str, path: &str, cfg: SmbConfig) -> Result<String> {
        ensure!(!path.trim().is_empty(), "无效的串流文件路径");
        let port = self.ensure_started()?;
        let ticket = self
            .grants
            .lock()
            .unwrap()
            .issue(profile_id, path, cfg, false);
        Ok(format!(
            "http://127.0.0.1:{port}/samba/stream?ticket={ticket}"
        ))
    }

    pub fn with_thumbnail_url<T>(
        &self,
        profile_id: &str,
        path: &str,
        cfg: SmbConfig,
        f: impl FnOnce(&str) -> Option<T>,
    ) -> Option<T> {
        let port = self.ensure_started().ok()?;
        let ticket = self.grants.lock().ok()?.issue(profile_id, path, cfg, true);
        let result = f(&format!(
            "http://127.0.0.1:{port}/samba/stream?ticket={ticket}"
        ));
        let mut grants = self.grants.lock().ok()?;
        grants.map.remove(&ticket);
        grants.fifo.retain(|key| key != &ticket);
        result
    }

    pub fn revoke_profile(&self, profile_id: &str) {
        if let Ok(mut g) = self.grants.lock() {
            g.revoke_profile(profile_id);
        }
    }

    pub fn shutdown(&self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut w) = self.worker.lock() {
            if let Some(handle) = w.take() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for StreamServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn mime_for_path(path: &str) -> &'static str {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "mkv" => "video/x-matroska",
        "avi" => "video/x-msvideo",
        "flv" => "video/x-flv",
        "wmv" => "video/x-ms-wmv",
        "3gp" => "video/3gpp",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        "ogg" => "audio/ogg",
        "m4a" => "audio/mp4",
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        _ => "application/octet-stream",
    }
}

fn write_simple(stream: &mut TcpStream, code: u16, reason: &str, body: &str) {
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn parse_range(header: &str, total: u64) -> Option<(u64, u64)> {
    let rest = header.trim().strip_prefix("bytes=")?;
    if rest.contains(',') || rest.starts_with('-') {
        return None;
    }
    let (start_s, end_s) = rest.split_once('-')?;
    let start: u64 = start_s.trim().parse().ok()?;
    let end: u64 = if end_s.trim().is_empty() {
        total.checked_sub(1)?
    } else {
        end_s.trim().parse().ok()?
    };
    if total == 0 || start >= total || end >= total || start > end {
        return None;
    }
    Some((start, end))
}

fn handle_http(mut stream: TcpStream, grants: Arc<Mutex<Grants>>, stop: Arc<AtomicBool>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(30)));
    let mut buf = vec![0u8; MAX_HTTP_HEADER];
    let mut n = 0usize;
    loop {
        if n == MAX_HTTP_HEADER {
            write_simple(&mut stream, 413, "Payload Too Large", "Header too large");
            return;
        }
        match stream.read(&mut buf[n..]) {
            Ok(0) => return,
            Ok(k) => {
                n += k;
                if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => return,
        }
    }

    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    if !matches!(req.parse(&buf[..n]), Ok(httparse::Status::Complete(_))) {
        write_simple(&mut stream, 400, "Bad Request", "Malformed HTTP request");
        return;
    }

    let get_hdr = |name: &str| -> Option<String> {
        req.headers
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .and_then(|h| std::str::from_utf8(h.value).ok())
            .map(str::to_string)
    };

    if get_hdr("Origin").is_some() {
        write_simple(
            &mut stream,
            403,
            "Forbidden",
            "Cross-origin requests are blocked",
        );
        return;
    }

    let method = req.method.unwrap_or("");
    if method == "OPTIONS" {
        let _ = stream.write_all(
            b"HTTP/1.1 204 No Content\r\nAccess-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Range, Accept-Ranges, Content-Range, Content-Type\r\nConnection: close\r\n\r\n",
        );
        return;
    }
    if method != "GET" && method != "HEAD" {
        write_simple(&mut stream, 405, "Method Not Allowed", "Method Not Allowed");
        return;
    }

    let raw_target = req.path.unwrap_or("");
    let (path_only, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));
    if path_only != "/samba/stream" {
        write_simple(&mut stream, 404, "Not Found", "Not Found");
        return;
    }
    let ticket = query
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == "ticket")
        .map(|(_, v)| v)
        .unwrap_or("");
    let Some(grant) = grants.lock().unwrap().get(ticket) else {
        write_simple(
            &mut stream,
            403,
            "Forbidden",
            "Invalid or expired stream ticket",
        );
        return;
    };

    let Ok(mut client) = SmbClient::connect(&grant.cfg) else {
        write_simple(
            &mut stream,
            502,
            "Bad Gateway",
            "Unable to reach Samba share",
        );
        return;
    };
    let Ok((fid, total_size)) = client.open_read(&grant.path) else {
        write_simple(&mut stream, 404, "Not Found", "Remote file unavailable");
        return;
    };

    let mime = mime_for_path(&grant.path);
    let range_hdr = get_hdr("Range");
    let (status_line, start, end) = if let Some(rh) = range_hdr.as_deref() {
        if let Some((s, e)) = parse_range(rh, total_size) {
            ("HTTP/1.1 206 Partial Content", s, e)
        } else {
            let _ = client.close_file(fid);
            let resp = format!(
                "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{total_size}\r\nConnection: close\r\n\r\n"
            );
            let _ = stream.write_all(resp.as_bytes());
            return;
        }
    } else if total_size == 0 {
        ("HTTP/1.1 200 OK", 0, 0)
    } else {
        ("HTTP/1.1 200 OK", 0, total_size - 1)
    };

    let content_len = if total_size == 0 { 0 } else { end - start + 1 };
    let mut head = format!(
        "{status_line}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {content_len}\r\nCache-Control: no-cache\r\nConnection: close\r\n"
    );
    if status_line.contains("206") {
        head.push_str(&format!(
            "Content-Range: bytes {start}-{end}/{total_size}\r\n"
        ));
    }
    head.push_str("\r\n");

    if stream.write_all(head.as_bytes()).is_err() {
        let _ = client.close_file(fid);
        return;
    }
    if method == "HEAD" || content_len == 0 {
        let _ = stream.flush();
        let _ = client.close_file(fid);
        return;
    }

    let mut pos = start;
    let stop_at = end + 1;
    while pos < stop_at && !stop.load(Ordering::Acquire) {
        let want = grants
            .lock()
            .unwrap()
            .reserve(ticket, (stop_at - pos).min(65536));
        if want == 0 {
            break;
        }
        match client.read_at(fid, pos, want) {
            Ok(chunk) if chunk.is_empty() => break,
            Ok(chunk) => {
                if stream.write_all(&chunk).is_err() {
                    break;
                }
                pos += chunk.len() as u64;
            }
            Err(_) => break,
        }
    }
    let _ = stream.flush();
    let _ = client.close_file(fid);
}

#[test]
fn preview_budget_is_shared_and_independent_from_playback() {
    let mut grants = Grants::new();
    let play = grants.issue("nas", "a.mp4", SmbConfig::default(), false);
    let preview = grants.issue("nas", "a.mp4", SmbConfig::default(), true);
    assert_ne!(play, preview);
    assert_eq!(grants.reserve(&preview, (16 << 20) - 3), (16 << 20) - 3);
    assert_eq!(grants.reserve(&preview, 65536), 3);
    assert_eq!(grants.reserve(&preview, 65536), 0);
    assert_eq!(grants.reserve(&play, 65536), 65536);
    grants.revoke_profile("nas");
    assert_eq!(grants.reserve(&play, 65536), 0);
}
