use super::*;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::TcpStream;

fn request(addr: &str, auth: &str, more: &str, body: &Value) -> Result<(u16, Value)> {
    let bytes = serde_json::to_vec(body)?;
    let mut conn = TcpStream::connect(addr)?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    write!(conn,"POST /mcp HTTP/1.1\r\nHost: {addr}\r\nAuthorization: {auth}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\n{more}Content-Length: {}\r\n\r\n",bytes.len())?;
    conn.write_all(&bytes)?;
    let mut response = String::new();
    conn.read_to_string(&mut response)?;
    let (header, body) = response.split_once("\r\n\r\n").unwrap();
    assert!(!header
        .to_lowercase()
        .contains("access-control-allow-origin"));
    let status = header.split_whitespace().nth(1).unwrap().parse()?;
    Ok((
        status,
        if body.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(body)?
        },
    ))
}

fn config(s: &mut Service) -> Result<(String, String)> {
    let view = s.handle(Op::CopyConnection)?;
    let conn: Value = serde_json::from_str(&view.connection.unwrap())?;
    assert_eq!(conn["transport"], "streamable-http");
    let addr = view
        .url
        .trim_start_matches("http://")
        .trim_end_matches("/mcp");
    assert!(addr.starts_with("127.0.0.1:"));
    let auth = conn["headers"]["Authorization"].as_str().unwrap();
    assert!(auth.starts_with("Bearer ") && auth.len() > 40);
    Ok((addr.to_owned(), auth.to_owned()))
}

#[test]
fn mcp_loopback_permissions_rotation_and_redacted_audit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::open(dir.path())?;
    let initial = s.view();
    assert!(!initial.enabled && !initial.running && initial.tools.iter().all(|t| !t.allowed));
    assert!(s.handle(Op::CopyConnection).is_err());
    assert!(s
        .handle(Op::Allow {
            name: "filesystem".into(),
            enabled: true
        })
        .is_err());
    s.handle(Op::Enable(true))?;
    let (addr, auth) = config(&mut s)?;
    let list = json!({"jsonrpc":"2.0","id":"L","method":"tools/list"});
    assert_eq!(request(&addr, "", "", &list)?.0, 401);
    assert_eq!(
        request(&addr, &auth, "Origin: https://external.invalid\r\n", &list)?.0,
        403
    );
    assert_ne!(
        request(&addr, &auth, "Host: attacker.invalid\r\n", &list)?.0,
        200
    );
    assert_ne!(
        request(&addr, &auth, "Authorization: other\r\n", &list)?.0,
        200
    );
    assert_eq!(
        request(&addr, &auth, "MCP-Protocol-Version: bad\r\n", &list)?.0,
        400
    );
    let start = json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}});
    assert_eq!(
        request(&addr, &auth, "", &start)?.1["result"]["protocolVersion"],
        "2025-06-18"
    );
    assert_eq!(
        request(
            &addr,
            &auth,
            "",
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        )?
        .0,
        202
    );
    assert_eq!(
        request(&addr, &auth, "", &list)?.1["result"]["tools"],
        json!([])
    );
    let call = json!({"jsonrpc":"2.0","id":42,"method":"tools/call","params":{"name":"base64-encode","arguments":{"input":"PRIVATE_SAMPLE"}}});
    assert!(request(&addr, &auth, "", &call)?.1["error"].is_object());
    assert!(s
        .view()
        .calls
        .iter()
        .any(|c| c.remote && c.status == "已拒绝"));
    s.handle(Op::Allow {
        name: "base64-encode".into(),
        enabled: true,
    })?;
    assert_eq!(
        request(&addr, &auth, "", &list)?.1["result"]["tools"][0]["name"],
        "base64-encode"
    );
    let reply = request(&addr, &auth, "", &call)?.1;
    assert_eq!(reply["id"], 42);
    assert_eq!(
        reply["result"]["content"][0]["text"],
        "UFJJVkFURV9TQU1QTEU="
    );
    let mut invalid = call.clone();
    invalid["params"]["arguments"]["path"] = json!("PRIVATE_SAMPLE");
    assert!(request(&addr, &auth, "", &invalid)?.1["error"].is_object());
    s.handle(Op::Allow {
        name: "minify-json".into(),
        enabled: true,
    })?;
    let echo = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"minify-json","arguments":{"input":json!({"attempt":auth}).to_string()}}});
    assert!(!request(&addr, &auth, "", &echo)?
        .1
        .to_string()
        .contains(&auth[7..]));
    let records = s.handle(Op::Refresh)?;
    assert!(records
        .calls
        .iter()
        .any(|c| c.remote && c.name == "base64-encode"));
    let visible = serde_json::to_string(&records)?;
    assert!(
        !visible.contains("PRIVATE_SAMPLE")
            && !visible.contains("UFJJVkFU")
            && !visible.contains(&auth[7..])
    );
    for f in std::fs::read_dir(dir.path())? {
        assert!(!String::from_utf8_lossy(&std::fs::read(f?.path())?).contains(&auth[7..]));
    }
    s.handle(Op::Rotate)?;
    let (_, new_auth) = config(&mut s)?;
    assert_ne!(new_auth, auth);
    assert_eq!(request(&addr, &auth, "", &list)?.0, 401);
    assert_eq!(request(&addr, &new_auth, "", &list)?.0, 200);
    s.handle(Op::Allow {
        name: "base64-encode".into(),
        enabled: false,
    })?;
    assert!(request(&addr, &new_auth, "", &call)?.1["error"].is_object());
    assert!(s.handle(Op::ClearCalls)?.calls.is_empty());
    assert!(!s.handle(Op::Enable(false))?.running);
    assert!(TcpStream::connect(addr).is_err());
    drop(s);
    assert!(!Service::open(dir.path())?.view().running);
    Ok(())
}

#[test]
fn desktop_trial_needs_permission_but_no_listener_and_no_retained_text() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::open(dir.path())?;
    let trial = || Op::Run {
        name: "minify-json".into(),
        input: r#"{ "invoice": 4 }"#.into(),
    };
    assert!(s.handle(trial()).is_err());
    s.handle(Op::Allow {
        name: "minify-json".into(),
        enabled: true,
    })?;
    drop(s);
    let mut s = Service::open(dir.path())?;
    let view = s.handle(trial())?;
    assert_eq!(view.output.as_deref(), Some(r#"{"invoice":4}"#));
    assert!(!view.running);
    assert!(s.view().output.is_none());
    assert!(!serde_json::to_string(&s.view())?.contains("invoice"));
    Ok(())
}

#[test]
fn ocr_only_accepts_bounded_png_bytes() {
    assert!(ocr::recognize("file:///C:/invalid").is_err());
    assert!(ocr::recognize("YWJj").is_err());
    assert!(ocr::recognize(&"A".repeat(5_000_000)).is_err());
}

#[test]
fn enabled_local_service_restores_its_private_endpoint_until_explicitly_stopped() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut first = Service::open(dir.path())?;
    first.handle(Op::Enable(true))?;
    let original = config(&mut first)?;
    drop(first);
    let mut second = Service::open(dir.path())?;
    assert!(second.view().running);
    let restored = config(&mut second)?;
    assert!(restored == original);
    second.handle(Op::Enable(false))?;
    second.handle(Op::Enable(true))?;
    assert!(config(&mut second)?.1 != original.1);
    second.handle(Op::Enable(false))?;
    Ok(())
}

#[test]
fn rejecting_a_slow_request_still_sends_clean_http_status() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut service = Service::open(dir.path())?;
    service.handle(Op::Enable(true))?;
    let (addr, _) = config(&mut service)?;
    let mut conn = TcpStream::connect(&addr)?;
    conn.set_read_timeout(Some(std::time::Duration::from_secs(4)))?;
    conn.write_all(format!("POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: 32768\r\n\r\n").as_bytes())?;
    std::thread::sleep(std::time::Duration::from_millis(60));
    conn.write_all(&[b'a'; 32768])?;
    let mut reply = String::new();
    conn.read_to_string(&mut reply)?;
    assert!(reply.starts_with("HTTP/1.1 401"));
    Ok(())
}

#[test]
fn scoped_tools_need_individual_grants_and_live_plugins() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    let dir = tmp.path().join("output");
    std::fs::create_dir_all(&root)?;
    std::fs::create_dir(&dir)?;
    let mut s = Service::open(&root)?;
    let allow = |name: &str| Op::Allow {
        name: name.into(),
        enabled: true,
    };
    assert!(s.handle(allow("markdown_read")).is_err());
    assert!(s.handle(allow("kb_search")).is_err());
    let on = dj_studio::State {
        installed: true,
        enabled: true,
        ..Default::default()
    };
    s.panels(&dj_studio::Shelf {
        md: on.clone(),
        kb: on,
        ..Default::default()
    });
    assert!(s.handle(allow("markdown_read")).is_err());
    s.handle(Op::Directory(Some(dir.to_string_lossy().into())))?;
    for name in [
        "markdown_create",
        "markdown_read",
        "markdown_list",
        "kb_ingest_text",
        "kb_search",
        "kb_read",
    ] {
        assert!(
            !s.view()
                .tools
                .iter()
                .find(|t| t.name == name)
                .unwrap()
                .allowed
        );
        s.handle(allow(name))?;
    }
    std::fs::create_dir(dir.join("子目录"))?;
    let nested = json!({"path":"子目录/测试.md","content":"受控内容"}).to_string();
    assert!(run(&s.state, "markdown_create", &nested, false).is_err());
    s.handle(Op::Subdirectories(true))?;
    assert!(run(&s.state, "markdown_create", &nested, false).is_err());
    for name in ["markdown_read", "markdown_list", "markdown_create"] {
        s.handle(allow(name))?;
    }
    run(&s.state, "markdown_create", &nested, false)?;
    assert!(run(&s.state, "markdown_create", &nested, false).is_err());
    assert!(run(&s.state, "markdown_list", "{}", false)?.contains("子目录/测试.md"));
    let read = json!({"path":"子目录/测试.md"}).to_string();
    assert!(run(&s.state, "markdown_read", &read, false)?.contains("受控内容"));
    for path in [
        "子目录/../逃逸.md",
        "子目录/.hidden.md",
        "子目录/NUL.md",
        "子目录//test.md",
        "子目录/missing/note.md",
    ] {
        assert!(run(
            &s.state,
            "markdown_create",
            &json!({"path":path,"content":"no"}).to_string(),
            false
        )
        .is_err());
    }
    s.handle(Op::Subdirectories(false))?;
    for name in ["markdown_read", "markdown_list", "markdown_create"] {
        s.handle(allow(name))?;
    }
    assert!(run(&s.state, "markdown_read", &read, false).is_err());
    assert!(!run(&s.state, "markdown_list", "{}", false)?.contains("子目录/测试.md"));
    let md = json!({"path":"验收.md","content":"# 周五"}).to_string();
    run(&s.state, "markdown_create", &md, false)?;
    assert!(run(&s.state, "markdown_create", &md, false).is_err());
    for name in [
        "../outside.md",
        "D:\\outside.md",
        "NUL.md",
        "test.exe",
        "test.md:stream.md",
        "a/b.md",
    ] {
        assert!(run(
            &s.state,
            "markdown_read",
            &json!({"path":name}).to_string(),
            false
        )
        .is_err());
        assert!(run(
            &s.state,
            "markdown_create",
            &json!({"path":name,"content":"no"}).to_string(),
            false
        )
        .is_err());
    }
    assert!(run(&s.state, "markdown_read", r#"{"path":"验收.md"}"#, false)?.contains("周五"));
    assert!(run(&s.state, "markdown_list", "{}", false)?.contains("验收.md"));
    s.handle(Op::Enable(true))?;
    let (addr, auth) = config(&mut s)?;
    let rpc = json!({"jsonrpc":"2.0","id":15,"method":"tools/call","params":{"name":"markdown_read","arguments":{"path":"验收.md"}}});
    let read = request(&addr, &auth, "", &rpc)?.1;
    assert!(read["result"]["content"][0]["text"]
        .as_str()
        .unwrap()
        .contains("周五"));
    let bad = json!({"jsonrpc":"2.0","id":16,"method":"tools/call","params":{"name":"markdown_read","arguments":{"path":"验收.md","extra":"bad"}}});
    assert_eq!(
        request(&addr, &auth, "", &bad)?.1["result"]["isError"],
        true
    );
    let public = json!({"jsonrpc":"2.0","id":17,"method":"tools/list"});
    let tools = request(&addr, &auth, "", &public)?.1;
    let first = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "markdown_create")
        .unwrap();
    assert_eq!(first["annotations"]["readOnlyHint"], false);
    assert_eq!(first["inputSchema"]["required"], json!(["path", "content"]));
    assert!(s
        .handle(Op::Directory(Some(root.to_string_lossy().into())))
        .is_err());
    s.handle(Op::Directory(None))?;
    assert!(request(&addr, &auth, "", &rpc)?.1["error"].is_object());
    s.handle(Op::Enable(false))?;
    assert!(run(&s.state, "markdown_list", "{}", false).is_err());
    let query = r#"{"query":"天蓝标记"}"#;
    run(
        &s.state,
        "kb_ingest_text",
        r#"{"title":"测试","text":"天蓝标记对应周五"}"#,
        false,
    )?;
    assert!(!run(&s.state, "kb_search", query, false)?.contains("周五"));
    use dj_knowledge::{Action, Filter, Knowledge, Op as Note};
    let mut k = Knowledge::open(&root)?;
    let id = k
        .handle(Note::List {
            filter: Filter::Review,
            query: String::new(),
            offset: 0,
        })?
        .cards[0]
        .id;
    k.handle(Note::Change {
        id,
        action: Action::Publish,
    })?;
    let result: Value = serde_json::from_str(&run(&s.state, "kb_search", query, false)?)?;
    let read = json!({"path":result["items"][0]["path"]}).to_string();
    assert!(run(&s.state, "kb_read", &read, false)?.contains("周五"));
    k.handle(Note::Change {
        id,
        action: Action::Private(true),
    })?;
    assert!(run(&s.state, "kb_read", &read, false).is_err());
    s.panels(&Default::default());
    assert!(run(&s.state, "kb_ingest_text", r#"{"text":"no"}"#, false).is_err());
    assert!(!Service::open(&root)?.view().tools.iter().any(|t| t.allowed));
    Ok(())
}

#[test]
fn show_connection_and_new_tools_require_explicit_grants() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::open(dir.path())?;
    assert!(s.handle(Op::ShowConnection).is_err());
    s.handle(Op::Enable(true))?;
    let shown = s.handle(Op::ShowConnection)?;
    assert!(shown.connection.is_none());
    assert!(shown
        .preview_connection
        .as_deref()
        .is_some_and(|c| c.contains("Authorization")));
    assert!(s
        .handle(Op::SetOcrLanguage("invalid-lang-999".into()))
        .is_err());
    let v = s.handle(Op::SetOcrLanguage(String::new()))?;
    assert!(v.ocr_language.is_empty());
    for tool in ["screen_capture_fullscreen", "clipboard_write"] {
        assert!(run(&s.state, tool, "", false).is_err());
    }
    Ok(())
}
