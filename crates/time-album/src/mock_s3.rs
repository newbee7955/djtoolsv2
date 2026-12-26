//! Deterministic localhost mock S3 server for offline unit and smoke tests.
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

#[derive(Clone, Default)]
pub struct MockS3State {
    pub deny_list_buckets: bool,
    pub buckets: Vec<String>,
    pub objects: BTreeMap<(String, String), Vec<u8>>,
    pub last_auth_header: Option<String>,
}

pub struct MockS3Server {
    pub endpoint: String,
    pub state: Arc<Mutex<MockS3State>>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl MockS3Server {
    pub fn start(initial: MockS3State) -> anyhow::Result<Self> {
        Self::start_with_pages(initial, VecDeque::new())
    }

    pub fn start_with_pages(
        initial: MockS3State,
        mut pages: VecDeque<(u16, String)>,
    ) -> anyhow::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let state = Arc::new(Mutex::new(initial));
        let stop = Arc::new(AtomicBool::new(false));
        let st = state.clone();
        let stopped = stop.clone();
        let worker = thread::Builder::new()
            .name("dj-mock-s3".into())
            .spawn(move || {
                while !stopped.load(Ordering::Acquire) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                            let _ = handle_conn(&mut stream, &st, &mut pages);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::park_timeout(Duration::from_millis(15));
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(Self {
            endpoint: format!("http://127.0.0.1:{port}"),
            state,
            stop,
            worker: Some(worker),
        })
    }
}

impl Drop for MockS3Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(w) = self.worker.take() {
            w.thread().unpark();
            let _ = w.join();
        }
    }
}

fn handle_conn(
    stream: &mut TcpStream,
    state: &Arc<Mutex<MockS3State>>,
    pages: &mut VecDeque<(u16, String)>,
) -> std::io::Result<()> {
    let mut buf = vec![0u8; 32768];
    let n = stream.read(&mut buf)?;
    if n == 0 {
        return Ok(());
    }
    let req = String::from_utf8_lossy(&buf[..n]);
    let mut lines = req.split("\r\n");
    let first = lines.next().unwrap_or("");
    let target = first.split_whitespace().nth(1).unwrap_or("/");
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut range_hdr: Option<String> = None;
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("authorization") {
                state.lock().unwrap().last_auth_header = Some(v.trim().to_string());
            } else if k.eq_ignore_ascii_case("range") {
                range_hdr = Some(v.trim().to_string());
            }
        }
    }

    let trimmed = path.trim_start_matches('/');
    let guard = state.lock().unwrap();
    if trimmed.is_empty() {
        if guard.deny_list_buckets {
            let xml = "<Error><Code>AccessDenied</Code></Error>";
            return write_rsp(stream, 403, "application/xml", xml.as_bytes(), None);
        }
        let mut xml = String::from("<ListAllMyBucketsResult><Buckets>");
        for b in &guard.buckets {
            xml.push_str(&format!("<Bucket><Name>{b}</Name></Bucket>"));
        }
        xml.push_str("</Buckets></ListAllMyBucketsResult>");
        return write_rsp(stream, 200, "application/xml", xml.as_bytes(), None);
    }

    let (bucket, key) = trimmed.split_once('/').unwrap_or((trimmed, ""));
    if key.is_empty() {
        if let Some((status, body)) = pages.pop_front() {
            return write_rsp(stream, status, "application/xml", body.as_bytes(), None);
        }
        if !guard.buckets.iter().any(|b| b == bucket) {
            return write_rsp(
                stream,
                404,
                "application/xml",
                b"<Error><Code>NoSuchBucket</Code></Error>",
                None,
            );
        }
        let mut prefix = String::new();
        let mut max_keys = 1000usize;
        let mut cursor: Option<usize> = None;
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=') {
                if k == "prefix" {
                    prefix = percent_decode(v);
                } else if k == "max-keys" {
                    max_keys = v.parse().unwrap_or(1000);
                } else if k == "continuation-token" {
                    cursor = v.parse().ok();
                }
            }
        }
        let matching: Vec<(&String, &Vec<u8>)> = guard
            .objects
            .iter()
            .filter(|((b, k), _)| b == bucket && k.starts_with(&prefix))
            .map(|((_, k), data)| (k, data))
            .collect();
        let start = cursor.unwrap_or(0).min(matching.len());
        let end = (start + max_keys).min(matching.len());
        let truncated = end < matching.len();
        let mut xml = format!(
            "<ListBucketResult><IsTruncated>{}</IsTruncated>",
            if truncated { "true" } else { "false" }
        );
        if truncated {
            xml.push_str(&format!(
                "<NextContinuationToken>{end}</NextContinuationToken>"
            ));
        }
        for (k, data) in &matching[start..end] {
            xml.push_str(&format!(
                "<Contents><Key>{k}</Key><Size>{}</Size><LastModified>2025-06-15T10:00:00Z</LastModified></Contents>",
                data.len()
            ));
        }
        xml.push_str("</ListBucketResult>");
        return write_rsp(stream, 200, "application/xml", xml.as_bytes(), None);
    }

    let decoded_key = percent_decode(key);
    let Some(data) = guard.objects.get(&(bucket.to_string(), decoded_key)) else {
        return write_rsp(
            stream,
            404,
            "application/xml",
            b"<Error><Code>NoSuchKey</Code></Error>",
            None,
        );
    };
    if let Some(r) = range_hdr.and_then(|s| s.strip_prefix("bytes=").map(str::to_owned)) {
        if let Some((a, b)) = r.split_once('-') {
            let start = a
                .parse::<usize>()
                .unwrap_or(0)
                .min(data.len().saturating_sub(1));
            let end = b
                .parse::<usize>()
                .unwrap_or(data.len().saturating_sub(1))
                .min(data.len().saturating_sub(1));
            if start <= end && !data.is_empty() {
                return write_rsp(
                    stream,
                    206,
                    "application/octet-stream",
                    &data[start..=end],
                    Some((start, end, data.len())),
                );
            }
        }
    }
    write_rsp(stream, 200, "application/octet-stream", data, None)
}

fn write_rsp(
    stream: &mut TcpStream,
    code: u16,
    mime: &str,
    body: &[u8],
    content_range: Option<(usize, usize, usize)>,
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        206 => "Partial Content",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let mut head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n",
        body.len()
    );
    if let Some((s, e, total)) = content_range {
        head.push_str(&format!("Content-Range: bytes {s}-{e}/{total}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(body)?;
    stream.flush()
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(v) =
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or(""), 16)
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
