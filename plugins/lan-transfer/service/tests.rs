use super::*;
fn request(host: &str, path: &str, body: Option<&str>, cookie: &str) -> String {
    let mut socket = TcpStream::connect(host).unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let method = if body.is_some() { "POST" } else { "GET" };
    let data = body.unwrap_or("");
    write!(socket,"{method} {path} HTTP/1.1\r\nHost: {host}\r\nX-DJ: 1\r\nCookie: {cookie}\r\nContent-Length: {}\r\n\r\n{data}",data.len()).unwrap();
    let mut reply = String::new();
    socket.read_to_string(&mut reply).unwrap();
    reply
}
fn cookie(res: &str) -> &str {
    res.split("Set-Cookie: ")
        .nth(1)
        .unwrap()
        .split(';')
        .next()
        .unwrap()
}
#[test]
fn loopback_session_files_and_messages() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("profile");
    fs::create_dir(&root)?;
    let inbox = temp.path().join("inbox");
    fs::create_dir(&inbox)?;
    let mut service = Service::new(&root)?;
    assert!(service.handle(Op::Refresh)?.address.is_empty());
    assert!(service.handle(Op::Start("0.0.0.0".into())).is_err());
    service.handle(Op::Directory(Some(inbox.display().to_string())))?;
    service.handle(Op::Direct(true))?;
    let view = service.handle(Op::Start("127.0.0.1".into()))?;
    let host = view.address.trim_start_matches("http://");
    assert!(view.qr.starts_with(b"\x89PNG"));
    assert!(request(host, "/", None, "").contains("局域网快传"));
    assert!(request(host, "/state", None, "").contains("401"));
    let ticket = service.state.lock().unwrap().ticket.clone();
    let response = request(host, "/pair", Some(&ticket), "");
    let session = cookie(&response);
    assert!(request(host, "/pair", Some(&ticket), "").contains("401"));
    assert!(request(host, "/pair", Some(&view.pin), "").contains("401"));
    service.handle(Op::Direct(false))?;
    let denied = service.state.lock().unwrap().ticket.clone();
    assert!(request(host, "/pair", Some(&denied), "").contains("401"));
    assert_eq!(service.handle(Op::Refresh)?.devices.len(), 1);
    assert!(request(host, "/message", Some("a\nb"), session).contains("200"));
    let view = service.handle(Op::Send("c\nd".into()))?;
    assert_eq!(view.messages[0].text, "a\nb");
    assert!(request(host, "/state", None, session).contains("c\\nd"));
    let path = temp.path().join("test.txt");
    fs::write(&path, "abc")?;
    let view = service.handle(Op::Share(vec![path.display().to_string()]))?;
    let url = format!("/file/{}", view.shared[0].id);
    assert!(request(host, &url, None, session).ends_with("abc"));
    service.handle(Op::Unshare(view.shared[0].id.clone()))?;
    assert!(request(host, &url, None, session).contains("404"));
    for name in ["../x", "..%5Cx", "nul.txt", "lpt1", "x%3Ay", "foo.", "%00"] {
        assert!(request(host, &format!("/upload/{name}"), Some("bad"), session).contains("400"));
    }
    for data in ["one", "two"] {
        let res = request(host, "/upload/a.txt", Some(data), session);
        assert!(res.contains("200"), "{res}")
    }
    assert_eq!(fs::read_to_string(inbox.join("a.txt"))?, "one");
    assert_eq!(fs::read_to_string(inbox.join("a (1).txt"))?, "two");
    let view = service.handle(Op::Clear)?;
    assert!(view.messages.is_empty());
    assert_eq!(view.received.len(), 2);
    service.handle(Op::Delete(view.received[0].id.clone()))?;
    assert!(!inbox.join("a (1).txt").exists());
    let pin = service.handle(Op::Rotate)?.pin;
    assert!(request(host, "/state", None, session).contains("401"));
    let new = request(host, "/pair", Some(&pin), "");
    let key = cookie(&new);
    assert!(request(host, "/leave", Some(""), key).contains("200"));
    assert!(service.handle(Op::Stop)?.address.is_empty());
    assert!(TcpStream::connect_timeout(&host.parse()?, Duration::from_millis(150)).is_err());
    let mut second = Service::new(&root)?;
    assert_eq!(second.handle(Op::Refresh)?.received.len(), 1);
    Ok(())
}
#[test]
fn upload_caps_interruption_and_shutdown() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("profile");
    fs::create_dir(&root)?;
    let folder = tmp.path().join("inbox");
    fs::create_dir(&folder)?;
    let mut service = Service::new(&root)?;
    service.handle(Op::Directory(Some(folder.display().to_string())))?;
    let v = service.handle(Op::Start("127.0.0.1".into()))?;
    let host = v.address.trim_start_matches("http://");
    let res = request(host, "/pair", Some(&v.pin), "");
    let k = cookie(&res);
    let partial = |len: u64| -> Result<TcpStream> {
        let mut socket = TcpStream::connect(host)?;
        write!(socket,"POST /upload/file.txt HTTP/1.1\r\nHost: {host}\r\nX-DJ: 1\r\nCookie: {k}\r\nContent-Length: {len}\r\n\r\n")?;
        Ok(socket)
    };
    let mut over = partial((256 << 20) + 1)?;
    let mut response = String::new();
    over.read_to_string(&mut response)?;
    assert!(response.contains("413"));
    let a = partial(10)?;
    let b = partial(10)?;
    for _ in 0..100 {
        if service.state.lock().unwrap().uploads == 2 {
            break;
        }
        thread::sleep(Duration::from_millis(20))
    }
    assert!(request(host, "/upload/file.txt", Some("x"), k).contains("429"));
    drop(a);
    let start = Instant::now();
    drop(service);
    assert!(start.elapsed() < Duration::from_secs(4));
    drop(b);
    assert_eq!(fs::read_dir(folder)?.count(), 0);
    Ok(())
}
