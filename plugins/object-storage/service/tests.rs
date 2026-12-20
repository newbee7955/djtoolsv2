use super::*;
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Mock(Child);
impl Drop for Mock {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn fixture() -> Result<(Mock, Profile)> {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../object-storage/service/mock_s3.py");
    let mut mock = Mock(
        Command::new("python")
            .args(["-I", "-B"])
            .arg(script)
            .stdout(Stdio::piped())
            .spawn()?,
    );
    let mut line = String::new();
    BufReader::new(mock.0.stdout.take().unwrap()).read_line(&mut line)?;
    let port: u16 = line.trim().parse()?;
    Ok((mock, profile(&format!("127.0.0.1:{port}"))))
}
fn profile(host: &str) -> Profile {
    Profile {
        name: "fixture".into(),
        provider: "MinIO".into(),
        endpoint: host.into(),
        region: "us-east-1".into(),
        path_style: true,
        ..Default::default()
    }
}
fn auth() -> Credentials {
    Credentials {
        access: "fixture-access".into(),
        secret: "fixture-secret".into(),
    }
}
fn blank() -> Credentials {
    Credentials {
        access: String::new(),
        secret: String::new(),
    }
}
fn wait(s: &mut Service, op: Op) -> Result<View> {
    let now = Instant::now();
    let mut v = s.handle(op)?;
    while v.busy {
        ensure!(now.elapsed() < Duration::from_secs(15), "worker timeout");
        thread::sleep(Duration::from_millis(4));
        v = s.handle(Op::Refresh)?;
    }
    Ok(v)
}
fn run(s: &mut Service, op: Op) -> Result<View> {
    let view = wait(s, op)?;
    ensure!(!view.error, "{}", view.message);
    Ok(view)
}
#[test]
fn safe_profiles_and_credential_isolation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    assert!(s.handle(Op::Refresh)?.profiles.is_empty());
    for bad in [
        "example.org",
        "169.254.169.254",
        "localhost/?token=1",
        "user:pw@localhost",
        "localhost/path",
    ] {
        assert!(s.handle(Op::Save(profile(bad), auth()))?.error);
    }
    let view = run(&mut s, Op::Save(profile("localhost:9000"), auth()))?;
    let mut original = view.profiles[0].clone();
    for secret in ["fixture-access", "fixture-secret"] {
        assert!(!serde_json::to_string(&view)?.contains(secret));
        assert!(!format!("{:?}", auth()).contains(secret));
        assert!(!String::from_utf8_lossy(&std::fs::read(&s.path)?).contains(secret));
    }
    original.name = "updated".into();
    run(&mut s, Op::Save(original.clone(), blank()))?;
    original.endpoint = "127.0.0.1:9001".into();
    assert!(wait(&mut s, Op::Test(original, blank()))?.error);
    let second = run(&mut s, Op::Save(profile("localhost:9001"), auth()))?;
    run(&mut s, Op::Select(view.active))?;
    let mut reopened = Service::new(dir.path())?;
    let v = run(&mut reopened, Op::Remove(second.active))?;
    assert_eq!(v.profiles.len(), 1);
    assert_eq!(v.active, view.active);
    assert_eq!(v.profiles[0].name, "updated");
    Ok(())
}
#[test]
fn endpoint_styles_and_encoded_links() -> Result<()> {
    let mut p = profile("objects.example.org");
    p.tls = true;
    p.path_style = false;
    p.cdn = "https://cdn.example.org/root".into();
    let c = S3::new(Account {
        profile: p,
        auth: auth(),
    })?;
    assert_eq!(
        c.link("bucket", "前缀/a +&.txt", None)?,
        "https://cdn.example.org/root/%E5%89%8D%E7%BC%80/a%20%2B%26.txt"
    );
    assert!(c
        .link("bucket", "x", Some(60))?
        .starts_with("https://bucket.objects.example.org/x?X-Amz-Algorithm="));
    assert!(c.link("bucket", "../file", None).is_err());
    assert!(c.link("bucket", "file", Some(604801)).is_err());
    Ok(())
}
#[test]
fn signed_loopback_workflow() -> Result<()> {
    let (_server, p) = fixture()?;
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    let mut limited = p.clone();
    limited.bucket = "sample".into();
    run(&mut s, Op::Test(limited.clone(), auth()))?;
    limited.bucket = "restricted".into();
    assert!(wait(&mut s, Op::Test(limited, auth()))?.error);
    assert!(s.book.accounts.is_empty());
    run(&mut s, Op::Save(p.clone(), auth()))?;
    assert_eq!(run(&mut s, Op::Connect)?.buckets, ["sample"]);
    let browse = |prefix: &str| Op::Browse("sample".into(), prefix.into());
    let root = run(&mut s, browse(""))?;
    assert!(root.items.iter().any(|i| i.folder && i.key == "folder/"));
    assert_eq!(
        run(&mut s, browse("folder/"))?.items[0].key,
        "folder/inner.txt"
    );
    run(&mut s, browse(""))?;
    run(&mut s, Op::Folder("新目录".into()))?;
    assert!(wait(&mut s, Op::Folder("新目录".into()))?.error);
    assert!(wait(&mut s, Op::Folder("../bad".into()))?.error);
    assert!(wait(&mut s, Op::Delete(vec!["folder/".into()]))?.error);
    let text = run(&mut s, Op::Preview("hello.txt".into()))?
        .preview
        .unwrap()
        .text
        .unwrap();
    assert_eq!(text, "hello\nworld\r\n");
    let old = "hello.txt".to_string();
    let new = "中文 +#.txt".to_string();
    let failed = wait(&mut s, Op::Rename(old.clone(), "failure.txt".into()))?;
    assert!(failed.error && failed.items.iter().any(|i| i.key == old));
    let renamed = run(&mut s, Op::Rename(old.clone(), new.clone()))?;
    assert!(!renamed.items.iter().any(|i| i.key == old));
    let pic = dir.path().join("test.png");
    image::RgbImage::new(12, 17).save(&pic)?;
    let uploaded = run(&mut s, Op::Upload(vec![pic.display().to_string()]))?;
    assert_eq!(uploaded.jobs.last().unwrap().state, "已完成");
    let thumbs = run(&mut s, Op::Thumbnails(vec!["test.png".into()]))?;
    assert!(thumbs.items.iter().any(|i| !i.thumbnail.is_empty()));
    let preview = run(&mut s, Op::Preview("test.png".into()))?
        .preview
        .unwrap();
    assert_eq!((preview.width, preview.height), (12, 17));
    assert_eq!(run(&mut s, Op::Rotate)?.preview.unwrap().width, 17);
    run(&mut s, Op::ClosePreview)?;
    let local = dir.path().display().to_string();
    run(&mut s, Op::Download(vec![new.clone()], local.clone()))?;
    assert_eq!(std::fs::read_to_string(dir.path().join(&new))?, text);
    assert!(wait(&mut s, Op::Download(vec![new.clone()], local))?.error);
    let c = S3::new(Account {
        profile: p,
        auth: auth(),
    })?;
    let link = c.link("sample", &new, Some(2))?;
    let agent: ureq::Agent = ureq::Agent::config_builder().proxy(None).build().into();
    assert_eq!(agent.get(&link).call()?.body_mut().read_to_string()?, text);
    thread::sleep(Duration::from_millis(2100));
    assert!(matches!(
        agent.get(&link).call(),
        Err(ureq::Error::StatusCode(403))
    ));
    assert!(agent.get(c.link("sample", &new, Some(60))?).call().is_ok());
    assert!(wait(&mut s, Op::Rename("folder/".into(), "不应移动".into()))?.error);
    let moved = run(&mut s, Op::Rename("新目录/".into(), "资料".into()))?;
    assert!(moved.items.iter().any(|i| i.folder && i.key == "资料/"));
    assert!(!moved.items.iter().any(|i| i.key == "新目录/"));
    let deleted = run(
        &mut s,
        Op::Delete(vec![new, "test.png".into(), "资料/".into()]),
    )?;
    assert_eq!(deleted.items.len(), 1);
    assert!(run(&mut s, Op::Clear)?.jobs.is_empty());
    Ok(())
}
#[test]
fn multipart_progress_cancel_and_partial_failure() -> Result<()> {
    let (_server, mut p) = fixture()?;
    p.bucket = "sample".into();
    let dir = tempfile::tempdir()?;
    let mut s = Service::new(dir.path())?;
    run(&mut s, Op::Save(p, auth()))?;
    run(&mut s, Op::Connect)?;
    let size = 8 * 1024 * 1024 + 137;
    let data: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    let path = dir.path().join("multipart.bin");
    std::fs::write(&path, &data)?;
    let started = Instant::now();
    let v = s.handle(Op::Upload(vec![
        path.display().to_string(),
        dir.path().join("missing").display().to_string(),
    ]))?;
    let dispatch = started.elapsed();
    assert!(v.busy);
    let uploaded = wait(&mut s, Op::Refresh)?;
    let elapsed = started.elapsed();
    assert!(uploaded.error);
    assert_eq!(uploaded.jobs[0].done, size as u64);
    assert_eq!(uploaded.jobs[0].state, "已完成");
    assert_ne!(uploaded.jobs[1].state, "已完成");
    let dest = dir.path().join("download");
    std::fs::create_dir(&dest)?;
    let start = Instant::now();
    run(
        &mut s,
        Op::Download(vec!["multipart.bin".into()], dest.display().to_string()),
    )?;
    eprintln!("storage fixture bytes={size}, initial={dispatch:?}, upload+missing+list={elapsed:?}, download={:?}",start.elapsed());
    assert_eq!(std::fs::read(dest.join("multipart.bin"))?, data);
    let cancel = dir.path().join("cancel.bin");
    std::fs::write(&cancel, &data)?;
    assert!(
        s.handle(Op::Upload(vec![cancel.display().to_string()]))?
            .busy
    );
    thread::sleep(Duration::from_millis(120));
    let cancelled = wait(&mut s, Op::Cancel)?;
    assert!(cancelled.error);
    assert!(!run(&mut s, Op::Connect)?
        .items
        .iter()
        .any(|i| i.key == "cancel.bin"));
    Ok(())
}

#[test]
#[ignore = "compares 1.x and 2.x, requires the reference sources and Node with TS support"]
fn compare_local_text_read() -> Result<()> {
    let (_server, p) = fixture()?;
    let c = S3::new(Account {
        profile: p.clone(),
        auth: auth(),
    })?;
    let expected = "same content\n".repeat(32000);
    c.request("PUT", "sample", "bench.txt", &[], &[], expected.as_bytes())?;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/perf/storage13.mjs");
    let mut old = vec![];
    let mut new = vec![];
    // Alternate client order. Keep the same object and server alive. Skip the
    // first request per batch, excluding Node startup and dynamic imports.
    for order in [[false, true], [true, false]] {
        for legacy in order {
            if legacy {
                let out = Command::new("node").arg(&path).arg(&p.endpoint).output()?;
                assert!(
                    out.status.success(),
                    "{}",
                    String::from_utf8_lossy(&out.stderr)
                );
                old.extend(serde_json::from_slice::<Vec<f64>>(&out.stdout)?);
            } else {
                for i in 0..12 {
                    let start = Instant::now();
                    let text = c
                        .request("GET", "sample", "bench.txt", &[], &[], &[])?
                        .body_mut()
                        .with_config()
                        .limit(512 * 1024)
                        .read_to_string()?;
                    let ms = start.elapsed().as_secs_f64() * 1e3;
                    assert_eq!(text.len(), expected.len());
                    assert!(text == expected);
                    if i > 0 {
                        new.push(ms)
                    }
                }
            }
        }
    }
    for (i, mut times) in [old, new].into_iter().enumerate() {
        times.sort_by(f64::total_cmp);
        assert_eq!(times.len(), 22);
        println!(
            "{}x loopback read {} bytes, n=22 median {:.3} ms, p95 {:.3} ms",
            i + 1,
            expected.len(),
            (times[10] + times[11]) * 0.5,
            times[20]
        );
    }
    Ok(())
}

#[test]
fn directory_updates_keep_earlier_batches_and_reject_old_locations() {
    let mut model = View::default();
    let batch = |offset: usize| View {
        directory_generation: 5,
        bucket: "synthetic".into(),
        items_offset: offset,
        items: (offset..offset + 200)
            .map(|i| Item {
                key: format!("object-{i}"),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    for start in (0..1200).step_by(200) {
        model.apply_update(batch(start));
        model.apply_update(batch(start));
        assert_eq!(model.items.len(), start + 200);
        assert_eq!(model.items[0].key, "object-0");
    }
    model.apply_update(View {
        directory_generation: 6,
        ..batch(0)
    });
    model.apply_update(batch(200));
    assert!(model.error);
    assert_eq!(model.items.len(), 200);
    assert_eq!(model.directory_generation, 6);
}
