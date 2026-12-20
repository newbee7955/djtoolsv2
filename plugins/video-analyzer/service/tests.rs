use super::*;
#[test]
fn selection_and_subtitle_boundaries() {
    assert_eq!(media::uniform(57, 8), [0, 8, 16, 24, 32, 40, 48, 56]);
    for n in 2..=500 {
        let sample = media::uniform(n, 8);
        assert_eq!(sample.len(), 8.min(n));
        assert_eq!(sample[0], 0);
        assert_eq!(sample.last(), Some(&(n - 1)));
    }
    assert_eq!(media::parse_srt("1\r\n00:00:01,005 --> 00:00:02,006\r\n甲\r\n乙\r\n\r\n2\n00:00:08,001 --> 00:00:03,000\n坏段"),
        "[00:00:01.005 → 00:00:02.006] 甲 乙");
    assert_eq!(media::parse_srt("broken"), "");
}
#[test]
fn queues_profile_and_rejection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut svc = Service::new(dir.path())?;
    let path = dir.path().join("片段.mp4");
    fs::write(&path, "corrupt")?;
    let p = path.display().to_string();
    let view = svc.handle(Op::Add(vec![p.clone(), p, "absent".into()]))?;
    assert_eq!(view.tasks.len(), 1);
    assert!(svc
        .handle(Op::Configure(Settings {
            budget: 501,
            ..Default::default()
        }))
        .is_err());
    svc.handle(Op::Configure(Settings {
        budget: 96,
        ..Default::default()
    }))?;
    assert_eq!(
        Service::new(dir.path())?
            .handle(Op::Refresh)?
            .settings
            .budget,
        96
    );
    assert!(svc.handle(Op::SaveOnly(1)).is_err());
    assert!(svc.handle(Op::Remove(Some(1)))?.tasks.is_empty());
    assert!(path.exists());
    assert!(assets::manage(
        &svc.worker,
        Op::Import(path.display().to_string()),
        &Settings::default()
    )
    .is_err());
    Ok(())
}

#[test]
fn structured_components_and_configure_model_sync() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut svc = Service::new(dir.path())?;
    let media_path = dir.path().join("demo.mp4");
    fs::write(&media_path, "placeholder")?;
    svc.handle(Op::Add(vec![media_path.display().to_string()]))?;

    assets::manage(&svc.worker, Op::Probe, &Settings::default())?;
    assert!(!dir.path().join("video-analyzer").exists());

    let probed = svc.handle(Op::Refresh)?;
    assert_eq!(probed.component_items.len(), 6);
    let ids: Vec<&str> = probed
        .component_items
        .iter()
        .map(|item| item.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["ffmpeg", "engine", "model", "ocr", "vision", "runtime"]
    );
    assert_eq!(
        probed.component_items[0].action,
        Some(ComponentAction::SettingsFfmpeg)
    );
    assert_eq!(
        probed.component_items[1].action,
        Some(ComponentAction::Install(Component::Engine))
    );
    assert_eq!(
        probed.component_items[2].action,
        Some(ComponentAction::Install(Component::Model))
    );
    assert!(probed.component_items[2].detail.contains(MODELS[1]));
    assert!(probed.component_items[2].detail.contains(MODEL_SIZES[1]));
    assert!(!probed.component_items[2].ready);
    assert_eq!(probed.component_items[3].action, None);
    assert_eq!(
        probed.component_items[5].action,
        Some(ComponentAction::Runtime)
    );
    assert!(probed.components.contains(MODELS[1]));

    // Switching speech model via Configure immediately updates model component item
    // without touching the existing queue or selection.
    let updated = svc.handle(Op::Configure(Settings {
        model: 2,
        budget: 96,
        ..Default::default()
    }))?;
    assert_eq!(updated.tasks.len(), 1);
    assert_eq!(updated.selected, 1);
    assert_eq!(updated.settings.model, 2);
    assert_eq!(updated.component_items.len(), 6);
    assert!(updated.component_items[2].detail.contains(MODELS[2]));
    assert!(updated.component_items[2].detail.contains(MODEL_SIZES[2]));
    assert!(!updated.component_items[2].ready);
    assert!(updated.components.contains(MODELS[2]));

    // Out-of-range InstallModel is rejected synchronously.
    assert!(svc.handle(Op::InstallModel(MODELS.len())).is_err());

    // View without component_items still deserializes via #[serde(default)].
    let legacy_json = r#"{"settings":{},"tasks":[],"selected":0,"detail":{"transcript":"","source":"","notes":"","frames":0,"sheets":[],"timeline":[],"same_batch":[],"sent":[],"dir":"","report":"","thinking":"","chat":""},"busy":false,"stage":"","episodes":[],"model":"","binding":"","components":"legacy","notice":""}"#;
    let parsed: View = serde_json::from_str(legacy_json)?;
    assert_eq!(parsed.components, "legacy");
    assert!(parsed.component_items.is_empty());
    Ok(())
}
#[test]
fn no_network_without_approval_and_chat_isolation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let mut svc = Service::new(root.path())?;
    {
        let mut s = svc.worker.lock();
        for n in 0..2 {
            s.add(sources::Source::Local(format!("{n}.mp4")));
            s.jobs[n].data.report = format!("report{n}");
            s.jobs[n].data.chat = format!("chat{n}");
            s.view.tasks[n].review = true;
        }
    }
    svc.handle(Op::ClearChat(1))?;
    let v = svc.handle(Op::Select(1))?;
    assert_eq!(v.detail.report, "report0");
    assert!(v.detail.chat.is_empty());
    let v = svc.handle(Op::SaveOnly(1))?;
    assert!(v.tasks[0].finished);
    assert!(!v.tasks[0].review);
    assert_eq!(svc.handle(Op::Select(2))?.detail.chat, "chat1");
    assert!(svc
        .worker
        .generate(2, "", None, "", Some("test"), false)
        .is_err());
    svc.handle(Op::Cancel)?;
    assert!(svc.worker.check().is_err());
    Ok(())
}
#[test]
#[ignore = "requires DJ_ANALYZER_FIXTURE_FFMPEG pointing at the test FFmpeg"]
fn synthetic_video() -> Result<()> {
    use std::process::Command;
    let ff = PathBuf::from(
        std::env::var_os("DJ_ANALYZER_FIXTURE_FFMPEG").context("fixture FFmpeg missing")?,
    );
    let root = tempfile::tempdir()?;
    let svc = Service::new(root.path())?;
    let path = root.path().join("test.mkv");
    let srt = root.path().join("fixture.srt");
    fs::write(&srt, "1\n00:00:00,100 --> 00:00:02,950\n视频测试\n")?;
    ensure!(
        Command::new(&ff)
            .args([
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x180:rate=12:duration=4",
                "-i"
            ])
            .arg(&srt)
            .args(["-c:v", "mpeg4", "-c:s", "srt"])
            .arg(&path)
            .status()?
            .success(),
        "fixture creation failed"
    );
    let source = sources::Source::Local(path.display().to_string());
    let start = Instant::now();
    let result = media::prepare_with(
        &svc.worker,
        &source,
        &Settings {
            budget: 8,
            ..Default::default()
        },
        &ff,
    )?;
    eprintln!(
        "4s / 320x180 / 12fps / 8 frames · {} ms",
        start.elapsed().as_millis()
    );
    assert!(result.data.transcript.contains("视频测试"));
    assert!((2..=8).contains(&result.data.frames));
    assert_eq!(result.data.sent, [0]);
    assert!(Path::new(&result.data.sheets[0]).is_file());
    let file = fs::OpenOptions::new().write(true).open(&path)?;
    file.set_len(file.metadata()?.len() / 2)?;
    drop(file);
    assert!(media::prepare_with(&svc.worker, &source, &Settings::default(), &ff).is_err());
    Ok(())
}
#[test]
#[ignore = "requires DJ_ANALYZER_FIXTURE_MODEL and system ONNX"]
fn signed_visual_fixture() -> Result<()> {
    let source = std::env::var("DJ_ANALYZER_FIXTURE_MODEL")?;
    let root = tempfile::tempdir()?;
    let svc = Service::new(root.path())?;
    assert!(!root.path().join("video-analyzer").exists());
    assets::manage(&svc.worker, Op::Import(source), &Settings::default())?;
    let start = Instant::now();
    let mut session = assets::vision(root.path())?;
    let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(300, 170, |x, y| {
        image::Rgb([x as u8, y as u8, 128])
    }));
    let a = media::classify(&mut session, &image)?;
    let b = media::classify(&mut session, &image)?;
    assert_eq!(a.len(), 1000);
    assert!(a.iter().zip(b).map(|(x, y)| x * y).sum::<f32>() > 0.999);
    eprintln!(
        "verified SqueezeNet + 2 synthetic inferences · {} ms",
        start.elapsed().as_millis()
    );
    Ok(())
}
#[test]
fn binding_retry_and_scoped_follow_up() -> Result<()> {
    use dj_studio::ai::{Draft, Op as AiOp, Provider};
    use std::io::{BufRead, BufReader, Read, Write};
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let url = format!("http://{}/v1", listener.local_addr()?);
    let root = tempfile::tempdir()?;
    let mut ai = crate::ai::Service::open(root.path())?;
    let view = ai.handle(AiOp::Save(Draft {
        provider: Provider {
            base_url: url,
            model: "test-video".into(),
            name: "fixture".into(),
            vision: true,
            ..Default::default()
        },
        key: None,
    }))?;
    let binding = dj_studio::selection(
        view.chat("video-analyzer")
            .context("missing fixture model")?,
    );
    let svc = Service::new(root.path())?;
    let mut jpg = vec![];
    image::codecs::jpeg::JpegEncoder::new(&mut jpg).encode_image(&image::RgbImage::new(32, 32))?;
    let sheet = root.path().join("sheet.jpg");
    fs::write(&sheet, &jpg)?;
    {
        let mut s = svc.worker.lock();
        s.add(sources::Source::Local("offline.mp4".into()));
        s.view.tasks[0].review = true;
        let j = &mut s.jobs[0];
        j.data.dir = root.path().display().to_string();
        j.data.sheets.push(sheet.display().to_string());
        j.hashes.push(assets::hash(&jpg));
        j.data.sent.push(0);
    }
    assert!(svc
        .worker
        .generate(1, "stale", None, "", Some("NO"), true)
        .is_err());
    let monitor = thread::spawn(move || -> Result<Vec<serde_json::Value>> {
        let mut bodies = vec![];
        for code in [400, 200, 200] {
            let (mut stream, _) = listener.accept()?;
            stream.set_read_timeout(Some(Duration::from_secs(5)))?;
            let mut reader = BufReader::new(&stream);
            let mut len = 0;
            loop {
                let mut line = String::new();
                ensure!(reader.read_line(&mut line)? > 0, "truncated request");
                if line == "\r\n" {
                    break;
                }
                if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                    len = value.trim().parse::<usize>()?
                }
            }
            let mut data = vec![0; len];
            reader.read_exact(&mut data)?;
            bodies.push(serde_json::from_slice(&data)?);
            let reply = r#"{"choices":[{"message":{"content":"fixture-report","reasoning_content":"fixture-thinking"}}]}"#;
            write!(stream,"HTTP/1.1 {code} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",reply.len())?;
        }
        Ok(bodies)
    });
    svc.worker
        .generate(1, &binding, None, "one-shot", Some("approved"), true)?;
    svc.worker
        .generate(1, &binding, Some("question"), "", None, false)?;
    let bodies = monitor.join().unwrap()?;
    assert_eq!(bodies[0]["stream"], true);
    assert_eq!(bodies[1]["stream"], false);
    assert!(bodies[1].to_string().contains("data:image/jpeg;base64,"));
    assert!(bodies[1].to_string().contains("approved"));
    assert!(!bodies[2].to_string().contains("base64"));
    assert!(!bodies[2].to_string().contains("one-shot"));
    assert!(bodies[2].to_string().contains("fixture-report"));
    assert!(bodies[2].to_string().contains("question"));
    let v = svc.worker.lock().snapshot();
    assert_eq!(v.detail.report, "fixture-report");
    assert_eq!(v.detail.thinking, "fixture-thinking");
    assert!(v.detail.chat.contains("question"));
    Ok(())
}
#[test]
#[ignore = "requires public Whisper ZIP, Tiny and synthetic speech in DJ_ANALYZER_SPEECH_DIR"]
fn synthetic_speech() -> Result<()> {
    let Some(base) = std::env::var_os("DJ_ANALYZER_SPEECH_DIR").map(PathBuf::from) else {
        eprintln!("no speech fixtures, skipped");
        return Ok(());
    };
    let ff = PathBuf::from(
        std::env::var_os("DJ_ANALYZER_FIXTURE_FFMPEG").context("FFmpeg fixture unavailable")?,
    );
    let root = tempfile::tempdir()?;
    let svc = Service::new(root.path())?;
    let cfg = Settings {
        model: 0,
        language: 2,
        budget: 8,
        ..Default::default()
    };
    for name in ["analyzer-whisper13.zip", "analyzer-tiny13.bin"] {
        assets::manage(
            &svc.worker,
            Op::Import(base.join(name).display().to_string()),
            &cfg,
        )?;
    }
    let file = root.path().join("fixture.mkv");
    let status = std::process::Command::new(&ff)
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=blue:size=320x180:r=10",
            "-i",
        ])
        .arg(base.join("analyzer-speech13.wav"))
        .args(["-shortest", "-c:v", "mpeg4", "-c:a", "pcm_s16le"])
        .arg(&file)
        .status()?;
    ensure!(status.success(), "synthetic fixture generation error");
    let started = Instant::now();
    let out = media::prepare_with(
        &svc.worker,
        &sources::Source::Local(file.display().to_string()),
        &cfg,
        &ff,
    )?;
    eprintln!(
        "synthetic speech, CLI + FFmpeg, {} ms · {} · {}",
        started.elapsed().as_millis(),
        out.data.source,
        out.data.transcript
    );
    ensure!(
        out.data.source.contains("Whisper.cpp")
            && out.data.transcript.to_lowercase().contains("test"),
        "no speech transcript: {}",
        out.data.notes
    );
    assert_eq!(out.data.frames, 2);
    assert!(Path::new(&out.data.dir).join("transcription.srt").exists());
    Ok(())
}
