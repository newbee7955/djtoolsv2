//! Stateless Streamable HTTP with one JSON-RPC message per connection.
use super::{run, scoped, Shared};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const MAX_HEADER: usize = 16 * 1024;
const MAX_BODY: usize = 4 * 1024 * 1024 + 4096;
const TIMEOUT: Duration = Duration::from_secs(3);
pub(super) struct Server {
    pub port: u16,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl Server {
    pub fn bind(port: u16, state: Shared) -> Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        // One bounded request at a time limits memory even for image inputs.
        let worker = thread::Builder::new()
            .name("dj-local-mcp".into())
            .spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut socket, addr)) if addr.ip().is_loopback() => {
                            if socket.set_nonblocking(false).is_err()
                                || socket.set_write_timeout(Some(TIMEOUT)).is_err()
                            {
                                continue;
                            }
                            let (status, body) = serve(&mut socket, port, &state)
                                .unwrap_or_else(|status| (status, json!({"error":status})));
                            let _ = respond(&mut socket, status, body);
                            if status >= 400 {
                                drain_rejected(&mut socket);
                            }
                        }
                        Ok(_) => {}
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::park_timeout(Duration::from_millis(25))
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            port,
            stop,
            worker: Some(worker),
        })
    }
    pub fn running(&self) -> bool {
        self.worker.as_ref().is_some_and(|t| !t.is_finished())
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            worker.thread().unpark();
            let _ = worker.join();
        }
    }
}

type Http<T> = std::result::Result<T, u16>;

// Authentication/Origin failures are answered before buffering any untrusted
// body. Closing a Windows socket with unread bytes can replace that HTTP status
// with WSAECONNRESET. Send FIN first and discard only a bounded in-flight tail.
fn drain_rejected(stream: &mut TcpStream) {
    if stream.shutdown(std::net::Shutdown::Write).is_err() {
        return;
    }
    let deadline = Instant::now() + Duration::from_millis(250);
    let mut buf = [0u8; 8192];
    let mut discarded = 0;
    while discarded < MAX_BODY {
        match receive(stream, &mut buf, deadline) {
            Ok(n) => discarded += n,
            Err(_) => break,
        }
    }
}

fn respond(stream: &mut TcpStream, status: u16, body: Value) -> Result<()> {
    let text = if status == 202 {
        String::new()
    } else {
        body.to_string()
    };
    let reason = match status {
        200 => "OK",
        202 => "Accepted",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Content Too Large",
        415 => "Unsupported Media Type",
        _ => "Bad Request",
    };
    let extra = match status {
        405 => "Allow: POST\r\n",
        401 => "WWW-Authenticate: Bearer\r\n",
        _ => "",
    };
    write!(stream,"HTTP/1.1 {status} {reason}\r\n{extra}Content-Type: application/json\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{text}",text.len())?;
    Ok(())
}

fn authorize(state: &Shared, auth: &[u8]) -> Http<()> {
    let state = state.lock().map_err(|_| 503u16)?;
    let token = auth.strip_prefix(b"Bearer ").ok_or(401u16)?;
    if !state.config.enabled
        || state.config.token.is_empty()
        || !bool::from(token.ct_eq(state.config.token.as_bytes()))
    {
        return Err(401);
    }
    Ok(())
}

fn receive(stream: &mut TcpStream, buf: &mut [u8], deadline: Instant) -> Http<usize> {
    let timeout = deadline
        .checked_duration_since(Instant::now())
        .ok_or(408u16)?;
    stream.set_read_timeout(Some(timeout)).map_err(|_| 408u16)?;
    let n = stream.read(buf).map_err(|_| 408u16)?;
    if n == 0 {
        return Err(400);
    }
    Ok(n)
}

fn serve(stream: &mut TcpStream, port: u16, state: &Shared) -> Http<(u16, Value)> {
    let deadline = Instant::now() + TIMEOUT;
    let mut buf = Zeroizing::new(vec![0; MAX_HEADER]);
    let mut n = 0;
    let mut headers = [httparse::EMPTY_HEADER; 64];
    let mut req = httparse::Request::new(&mut headers);
    loop {
        if n == MAX_HEADER {
            return Err(413);
        }
        let old = n;
        n += receive(stream, &mut buf[n..], deadline)?;
        if buf[old.saturating_sub(3)..n]
            .windows(4)
            .any(|b| b == b"\r\n\r\n")
        {
            break;
        }
    }
    let httparse::Status::Complete(start) = req.parse(&buf[..n]).map_err(|_| 400u16)? else {
        return Err(400);
    };
    let header = |name: &str| -> Http<Option<&str>> {
        let mut fields = req
            .headers
            .iter()
            .filter(|h| h.name.eq_ignore_ascii_case(name));
        let value = fields
            .next()
            .map(|h| std::str::from_utf8(h.value))
            .transpose()
            .map_err(|_| 400u16)?;
        if fields.next().is_some() {
            return Err(400);
        }
        Ok(value)
    };
    let host = format!("127.0.0.1:{port}");
    if header("Host")? != Some(host.as_str())
        || header("Origin")?.is_some_and(|origin| origin != format!("http://{host}"))
        || header("Sec-Fetch-Site")?.is_some_and(|v| !matches!(v, "none" | "same-origin"))
    {
        return Err(403);
    }
    let auth = header("Authorization")?.ok_or(401u16)?.as_bytes();
    authorize(state, auth)?;
    if req.path != Some("/mcp") {
        return Err(404);
    }
    if req.method != Some("POST") {
        return Err(405);
    }
    if header("Transfer-Encoding")?.is_some()
        || header("Content-Encoding")?.is_some()
        || header("MCP-Protocol-Version")?.is_some_and(|v| !VERSIONS.contains(&v))
    {
        return Err(400);
    }
    let mime = header("Content-Type")?
        .unwrap_or_default()
        .split(';')
        .next()
        .unwrap_or_default()
        .trim();
    if !mime.eq_ignore_ascii_case("application/json") {
        return Err(415);
    }
    let len = header("Content-Length")?
        .ok_or(411u16)?
        .parse::<usize>()
        .map_err(|_| 400u16)?;
    if len > MAX_BODY {
        return Err(413);
    }
    if n - start > len {
        return Err(400);
    }
    let mut body = Zeroizing::new(vec![0; len]);
    let mut read = n - start;
    body[..read].copy_from_slice(&buf[start..n]);
    while read < len {
        read += receive(stream, &mut body[read..], deadline)?;
    }
    let message: Value = serde_json::from_slice(&body).map_err(|_| 400u16)?;
    // A slow upload must not survive a credential rotation.
    authorize(state, auth)?;
    rpc(state, &message)
}

fn rpc(state: &Shared, msg: &Value) -> Http<(u16, Value)> {
    if msg["jsonrpc"] != "2.0" {
        return Err(400);
    }
    let method = msg["method"].as_str().ok_or(400u16)?;
    if msg.get("id").is_none() && method.starts_with("notifications/") {
        return Ok((202, Value::Null));
    }
    let id = &msg["id"];
    if !id.is_i64() && !id.is_u64() && !id.is_string() {
        return Err(400);
    }
    let error = |code: i32, message: &str| {
        Ok((
            200,
            json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}}),
        ))
    };
    let params = &msg["params"];
    let result = match method {
        "initialize" => {
            let version = params["protocolVersion"]
                .as_str()
                .filter(|v| VERSIONS.contains(v))
                .unwrap_or(VERSIONS[0]);
            json!({"protocolVersion":version,"capabilities":{"tools":{}},"serverInfo":{"name":"doujiao-local-tools","version":env!("CARGO_PKG_VERSION")}})
        }
        "ping" => json!({}),
        "tools/list" => {
            let tools=state.lock().map_err(|_|503u16)?.tools().into_iter().filter(|t|t.allowed&&t.available)
            .map(|t|json!({"name":t.name,"title":t.label,"description":t.description,
                "inputSchema":scoped::schema(&t.name),
                "annotations":{"readOnlyHint":!matches!(t.name.as_str(),"kb_ingest_text"|"markdown_create"|"clipboard_write"),"openWorldHint":false,"destructiveHint":false}})).collect::<Vec<_>>();
            json!({"tools":tools})
        }
        "tools/call" => {
            let Some(name) = params["name"].as_str() else {
                return error(-32602, "Unknown tool");
            };
            let args = &params["arguments"];
            let serialized;
            let input = if matches!(name, super::RECENT | super::SEARCH | super::REGION) {
                serialized = if args.is_null() && name == super::RECENT {
                    "{}".into()
                } else {
                    args.to_string()
                };
                serialized.as_str()
            } else if scoped::scoped(name) {
                serialized = if name == "markdown_list" && args.is_null() {
                    "{}".to_owned()
                } else {
                    args.to_string()
                };
                serialized.as_str()
            } else if name == super::SCREEN
                && (args.is_null() || args.as_object().is_some_and(|a| a.is_empty()))
            {
                ""
            } else if let Some(text) = args["input"]
                .as_str()
                .filter(|_| args.as_object().is_some_and(|a| a.len() == 1))
            {
                text
            } else {
                return error(-32602, "Expected one string input");
            };
            {
                let mut guard = state.lock().map_err(|_| 503u16)?;
                if !guard.config.allowed.contains(name) {
                    if super::TOOLS.iter().any(|(id, _, _)| *id == name) {
                        guard.record(name, true, "已拒绝", Instant::now());
                    }
                    return error(-32602, "Tool unavailable");
                }
            }
            match run(state, name, input, true) {
                Ok(output) => {
                    let guard = state.lock().map_err(|_| 503u16)?;
                    if !guard.config.enabled || !guard.config.allowed.contains(name) {
                        return Err(403);
                    }
                    let text = output.replace(&guard.config.token, "[redacted]");
                    json!({"content":[{"type":"text","text":text}],"isError":false})
                }
                Err(_) => {
                    json!({"content":[{"type":"text","text":"工具执行失败，请检查输入格式与长度"}],"isError":true})
                }
            }
        }
        _ => return error(-32601, "Method not found"),
    };
    Ok((200, json!({"jsonrpc":"2.0","id":id,"result":result})))
}
