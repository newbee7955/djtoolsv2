use super::*;
use serde_json::json;
use std::{
    io::{BufRead, BufReader},
    os::windows::fs::FileExt,
};
use subtle::ConstantTimeEq;
const LIMIT: u64 = 256 << 20;
fn respond(w: &mut TcpStream, status: u16, kind: &str, extra: &str, data: &[u8]) -> Result<()> {
    write!(w,"HTTP/1.1 {status} Response\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; connect-src 'self'; script-src 'self'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'\r\n{extra}\r\n",data.len())?;
    w.write_all(data)?;
    Ok(())
}
fn reply(w: &mut TcpStream, status: u16, data: &str) -> Result<()> {
    respond(w, status, "text/plain; charset=utf-8", "", data.as_bytes())
}
// Windows shutdown on a duplicated socket need not cancel an outstanding
// synchronous read. Check for shutdown while retaining a 12 s idle allowance.
struct Incoming(TcpStream, Shared);
impl Read for Incoming {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::ErrorKind;
        let start = Instant::now();
        loop {
            match self.0.read(buf) {
                Err(err) if matches!(err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock)
                    && start.elapsed().as_secs() < 12 && self.1.lock().unwrap().active => continue,
                other => return other,
            }
        }
    }
}
pub(super) fn serve(mut socket: TcpStream, ip: IpAddr, state: Shared) {
    if request(&mut socket, ip, state).is_err() {
        let _ = reply(
            &mut socket,
            400,
            "请求无效或文件不可用，请检查文件名和接收目录",
        );
    }
}
fn request(w: &mut TcpStream, ip: IpAddr, state: Shared) -> Result<()> {
    w.set_read_timeout(Some(Duration::from_millis(400)))?;
    w.set_write_timeout(Some(Duration::from_secs(3)))?;
    let host = w.local_addr()?.to_string();
    let mut r = BufReader::new(Incoming(w.try_clone()?, state.clone()));
    let mut raw = vec![];
    let start = Instant::now();
    while !raw.ends_with(b"\r\n\r\n") {
        ensure!(
            start.elapsed().as_secs() < 15
                && r.by_ref()
                    .take(16385 - raw.len() as u64)
                    .read_until(b'\n', &mut raw)?
                    > 0
                && raw.len() <= 16384
        );
    }
    let mut headers = [httparse::EMPTY_HEADER; 48];
    let mut req = httparse::Request::new(&mut headers);
    ensure!(req.parse(&raw)?.is_complete());
    let header = |key: &str| -> Result<Option<&str>> {
        let mut all = req
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(key));
        let one = all.next();
        ensure!(all.next().is_none());
        Ok(one.map(|h| std::str::from_utf8(h.value)).transpose()?)
    };
    ensure!(
        header("Host")? == Some(host.as_str())
            && header("Origin")?.is_none_or(|s| s == format!("http://{host}"))
            && header("Transfer-Encoding")?.is_none()
    );
    let method = req.method.unwrap_or("");
    let path = req.path.unwrap_or("");
    if method == "GET" && path == "/" {
        return respond(
            w,
            200,
            "text/html; charset=utf-8",
            "",
            include_bytes!("mobile.html"),
        );
    }
    if method == "GET" && path == "/mobile.js" {
        return respond(
            w,
            200,
            "text/javascript; charset=utf-8",
            "",
            include_bytes!("mobile.js"),
        );
    }
    let len = header("Content-Length")?.unwrap_or("0").parse::<u64>()?;
    if method == "POST" {
        ensure!(header("X-DJ")? == Some("1") && header("Content-Length")?.is_some())
    } else {
        ensure!(method == "GET" && len == 0)
    }
    let token = header("Cookie")?
        .unwrap_or("")
        .split(';')
        .find_map(|s| s.trim().strip_prefix("djlan="))
        .unwrap_or("");
    let mut text = String::new();
    if method == "POST" && !path.starts_with("/upload/") {
        if len > TEXT as u64 {
            return reply(w, 413, "内容超过 64 KiB");
        }
        ensure!(r.by_ref().take(len).read_to_string(&mut text)? as u64 == len);
    }
    let mut s = state.lock().unwrap();
    s.expire();
    ensure!(s.active);
    if method == "POST" && path == "/pair" {
        if !s.attempts.allow(12) || s.sessions.len() >= 32 {
            drop(s);
            return reply(w, 429, "请求过多，请稍后再试");
        }
        if !(bool::from(text.as_bytes().ct_eq(s.pin.as_bytes()))
            || (s.direct && bool::from(text.as_bytes().ct_eq(s.ticket.as_bytes()))))
        {
            drop(s);
            return reply(w, 401, "配对码已更新或输入有误");
        }
        let ua = header("User-Agent")?.unwrap_or("");
        let os = ["iPhone", "iPad", "Android", "Windows", "Macintosh"]
            .into_iter()
            .find(|k| ua.contains(k))
            .unwrap_or("浏览器");
        let key = secret();
        let now = Instant::now();
        s.sessions.insert(
            key.clone(),
            Session {
                ip,
                name: format!("{os} · {ip}"),
                created: now,
                seen: now,
                rate: Default::default(),
            },
        );
        s.rotate();
        drop(s);
        return respond(
            w,
            200,
            "text/plain",
            &format!(
                "Set-Cookie: djlan={key}; HttpOnly; SameSite=Strict; Path=/; Max-Age=3600\r\n"
            ),
            b"ok",
        );
    }
    let Some(user) = s.sessions.get_mut(token).filter(|u| u.ip == ip) else {
        drop(s);
        return reply(w, 401, "请重新配对");
    };
    if !user.rate.allow(120) {
        drop(s);
        return reply(w, 429, "操作过于频繁");
    }
    user.seen = Instant::now();
    let sender = user.name.clone();
    match (method, path) {
        ("GET", "/state") => {
            let files = s
                .shared
                .iter()
                .map(|(i, _)| json!({"id":i.id,"name":i.name,"size":i.bytes}))
                .collect::<Vec<_>>();
            let body = json!({"files":files,"messages":s.hist.messages});
            drop(s);
            respond(w, 200, "application/json", "", &serde_json::to_vec(&body)?)
        }
        ("POST", "/leave") => {
            s.sessions.remove(token);
            drop(s);
            reply(w, 200, "ok")
        }
        ("POST", "/message") => {
            s.message(sender, text)?;
            drop(s);
            reply(w, 200, "ok")
        }
        ("GET", p) if p.starts_with("/file/") => {
            let id = &p[6..];
            let Some((item, file)) = s.shared.iter().find(|(i, _)| i.id == id).cloned() else {
                drop(s);
                return reply(w, 404, "已撤销共享");
            };
            drop(s);
            let encoded: String = url::form_urlencoded::byte_serialize(item.name.as_bytes())
                .collect::<String>()
                .replace('+', "%20");
            write!(w,"HTTP/1.1 200 OK\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Disposition: attachment; filename*=UTF-8''{encoded}\r\nContent-Type: application/octet-stream\r\nX-Content-Type-Options: nosniff\r\nContent-Length: {}\r\n\r\n",item.bytes)?;
            let mut buf = vec![0; 65536];
            let mut offset = 0;
            while offset < item.bytes {
                {
                    let mut s = state.lock().unwrap();
                    s.expire();
                    if !s.sessions.contains_key(token) || !s.shared.iter().any(|(i, _)| i.id == id)
                    {
                        return Ok(());
                    }
                }
                let max = (item.bytes - offset).min(buf.len() as u64) as usize;
                let n = file.seek_read(&mut buf[..max], offset)?;
                if n == 0 {
                    break;
                }
                w.write_all(&buf[..n])?;
                offset += n as u64;
            }
            Ok(())
        }
        ("POST", p) if p.starts_with("/upload/") => {
            if len > LIMIT {
                drop(s);
                return reply(w, 413, "单个文件不能超过 256 MiB");
            }
            if s.uploads >= 2 {
                drop(s);
                return reply(w, 429, "已有两个上传任务，请稍后重试");
            }
            let name = url::form_urlencoded::parse(format!("f={}", &p[8..]).as_bytes())
                .next()
                .context("无文件名")?
                .1
                .into_owned();
            validate_name(&name)?;
            let _pins = s.dir()?;
            let folder = s.folder.clone();
            s.uploads += 1;
            drop(s);
            let result = upload(&mut r, &state, token, folder, name, len, sender);
            state.lock().unwrap().uploads -= 1;
            result?;
            reply(w, 200, "ok")
        }
        _ => {
            drop(s);
            reply(w, 404, "请求不存在")
        }
    }
}
fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.encode_utf16().count() <= 160
            && !name.starts_with(['.', ' '])
            && !name.ends_with(['.', ' '])
            && !name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*', '~'])
            && !name
                .chars()
                .any(|c| c.is_control()
                    || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
    );
    let stem = name.split('.').next().unwrap().trim().to_ascii_lowercase();
    ensure!(
        !matches!(
            stem.as_str(),
            "con" | "prn" | "aux" | "nul" | "clock$" | "conin$" | "conout$"
        ) && !["com", "lpt"]
            .iter()
            .any(
                |x| stem.strip_prefix(x).is_some_and(|v| v.chars().count() == 1
                    && v.chars().any(|c| c.is_ascii_digit() || "¹²³".contains(c)))
            )
    );
    Ok(())
}
fn upload(
    r: &mut impl Read,
    state: &Shared,
    token: &str,
    folder: PathBuf,
    name: String,
    len: u64,
    sender: String,
) -> Result<()> {
    let mut tmp = tempfile::Builder::new()
        .prefix(".lan-")
        .tempfile_in(&folder)?;
    let mut remain = len;
    let mut buf = vec![0; 65536];
    let start = Instant::now();
    while remain > 0 {
        ensure!(start.elapsed().as_secs() < 1800);
        let max = remain.min(buf.len() as u64) as usize;
        let n = r.read(&mut buf[..max])?;
        ensure!(n != 0);
        ensure!(state.lock().unwrap().sessions.contains_key(token));
        tmp.write_all(&buf[..n])?;
        remain -= n as u64;
    }
    tmp.as_file().sync_all()?;
    let mut s = state.lock().unwrap();
    s.expire();
    ensure!(s.active && s.sessions.contains_key(token) && folder == s.folder);
    let p = Path::new(&name);
    let stem = p.file_stem().unwrap().to_string_lossy();
    let ext = p
        .extension()
        .map(|v| format!(".{}", v.to_string_lossy()))
        .unwrap_or_default();
    for i in 0..1000 {
        let name = if i == 0 {
            name.clone()
        } else {
            format!("{stem} ({i}){ext}")
        };
        let target = folder.join(&name);
        let path = target.display().to_string();
        local_file(&path)?;
        match tmp.persist_noclobber(&target) {
            Ok(file) => {
                drop(file);
                let mut h = s.hist.clone();
                let m = fs::metadata(&target)?;
                let id = secret();
                h.stamps.insert(id.clone(), stamp(&m)?);
                h.received.insert(
                    0,
                    Item {
                        id,
                        name,
                        path,
                        bytes: len,
                        time: time(),
                        sender,
                    },
                );
                if h.received.len() > 1000 {
                    if let Some(old) = h.received.pop() {
                        h.stamps.remove(&old.id);
                    }
                }
                if let Err(e) = s.save(h) {
                    let _ = fs::remove_file(&target);
                    return Err(e);
                }
                return Ok(());
            }
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => tmp = e.file,
            Err(e) => return Err(e.into()),
        }
    }
    anyhow::bail!("同名文件过多")
}
