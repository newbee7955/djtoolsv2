//! Real HTTP loopback with an artificial provider. No real configuration or data.
use super::*;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
    time::Duration,
};
fn loopback_chat(
    reply: String,
    mut emit: impl FnMut(&str) -> Result<()>,
) -> Result<(Result<String>, Usage, Value)> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    let address = listener.local_addr()?;
    let handle = thread::spawn(move || -> Result<Value> {
        let (mut client, _) = listener.accept()?;
        client.set_read_timeout(Some(Duration::from_secs(8)))?;
        let mut source = BufReader::new(&client);
        let mut size = 0;
        let mut request = String::new();
        source.read_line(&mut request)?;
        ensure!(
            request.starts_with("POST /v1/chat/completions "),
            "bad request path"
        );
        loop {
            let mut header = String::new();
            ensure!(source.read_line(&mut header)? > 0, "incomplete headers");
            if header == "\r\n" {
                break;
            }
            if let Some(len) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                size = len.trim().parse::<usize>()?;
            }
        }
        let mut body = vec![0; size];
        source.read_exact(&mut body)?;
        let mime = if reply.trim_start().starts_with('{') {
            "application/json"
        } else {
            "text/event-stream"
        };
        write!(client,"HTTP/1.1 200 OK\r\nContent-Type: {mime}; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",reply.len())?;
        for part in reply.as_bytes().chunks(7) {
            if client.write_all(part).is_err() {
                break;
            }
        }
        Ok(serde_json::from_slice(&body)?)
    });
    let temp = tempfile::tempdir()?;
    let service = Service::open(temp.path())?;
    let entry = Entry {
        provider: Provider {
            model: "local-fixture".into(),
            base_url: format!("http://{address}/v1"),
            local: true,
            has_key: true,
            timeout_secs: 8,
            ..Default::default()
        },
        key: "fake-stream-api-key".into(),
    };
    let mut usage = Usage::default();
    let answer = service.chat_with_stream(&entry, "ask", "test-only", &mut usage, Some(&mut emit));
    Ok((answer, usage, handle.join().unwrap()?))
}
fn frame(content: &str) -> String {
    format!(
        "data: {}\r\n\r\n",
        json!({"choices":[{"index":0,"delta":{"content":content}}]})
    )
}
const DONE: &str = "data: [DONE]\r\n\r\n";
#[test]
fn sends_stream_accepts_sse_only_shows_visible_deltas_counts_usage_once() -> Result<()> {
    let mut chunks = vec![];
    let reply = format!(
        ": keepalive\r\n\r\ndata: {}\r\n\r\n{}{}data: {}\r\n\r\n{DONE}",
        json!({"choices":[{"index":0,"delta":{"role":"assistant","reasoning_content":"HIDDEN"}},{"index":1,"delta":{"content":"other-choice"}}]}),
        frame("北京"),
        frame("，晴 ☀"),
        json!({"choices":[],"usage":{"prompt_tokens":10,"completion_tokens":3,"total_tokens":13}})
    );
    let (answer, usage, request) = loopback_chat(reply, |s| {
        chunks.push(s.to_owned());
        Ok(())
    })?;
    assert_eq!(request["stream"], true);
    assert_eq!(answer?, "北京，晴 ☀");
    assert_eq!(chunks, ["北京", "，晴 ☀"]);
    assert_eq!((usage.input, usage.output, usage.total), (10, 3, 13));
    Ok(())
}
#[test]
fn accepts_ordinary_json_if_stream_is_ignored_without_retrying() -> Result<()> {
    let mut chunks = vec![];
    let reply = serde_json::to_string_pretty(
        &json!({"choices":[{"message":{"role":"assistant","content":"  兼容普通 JSON  "}}],"usage":{"prompt_tokens":5}}),
    )?;
    let (answer, usage, request) = loopback_chat(reply, |s| {
        chunks.push(s.to_owned());
        Ok(())
    })?;
    assert_eq!(request["stream"], true);
    assert_eq!(answer?, "兼容普通 JSON");
    assert_eq!(chunks, ["兼容普通 JSON"]);
    assert_eq!(usage.total, 5);
    Ok(())
}
#[test]
fn cancellation_stops_after_first_delta() -> Result<()> {
    let mut chunks = vec![];
    let (answer, _, _) = loopback_chat(format!("{}{}{DONE}", frame("一"), frame("二")), |s| {
        chunks.push(s.to_owned());
        Err(anyhow!("synthetic-cancel"))
    })?;
    assert_eq!(answer.unwrap_err().to_string(), "synthetic-cancel");
    assert_eq!(chunks, ["一"]);
    Ok(())
}
#[test]
fn credentials_split_across_frames_and_partial_failures_are_not_accepted() -> Result<()> {
    let mut public = String::new();
    let (answer, _, _) = loopback_chat(
        format!(
            "{}{}{}{DONE}",
            frame("公开文本fake-str"),
            frame("eam-api"),
            frame("-key")
        ),
        |s| {
            public.push_str(s);
            Ok(())
        },
    )?;
    assert!(answer.is_err());
    assert_eq!(public, "公开文本");
    for raw in [
        frame("未结束的回答"),
        format!(
            "{}data: {}\n\n{DONE}",
            frame("正文"),
            json!({"error":{"message":"SECRET-MESSAGE"}})
        ),
        format!("{}{DONE}", frame(&"A".repeat(24 * 1024 + 1))),
    ] {
        let (answer, _, _) = loopback_chat(raw, |_| Ok(()))?;
        assert!(!answer.unwrap_err().to_string().contains("SECRET-MESSAGE"));
    }
    Ok(())
}
