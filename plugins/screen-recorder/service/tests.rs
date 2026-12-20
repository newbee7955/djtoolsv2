use super::*;

fn ready() -> View {
    View {
        engine: "synthetic".into(),
        monitors: vec!["test".into()],
        devices: vec![("dummy".into(), "虚拟麦克风".into())],
        ..Default::default()
    }
}

#[test]
fn options_reject_stale_and_invalid_inputs() {
    let v = ready();
    let mut s = Settings {
        fps: 60,
        seconds: Some(3600),
        monitor: Some(0),
        ..Default::default()
    };
    assert!(validate(&s, &v).is_ok());
    s.monitor = Some(1);
    assert!(validate(&s, &v).is_err());
    s.monitor = None;
    s.gif = true;
    assert!(validate(&s, &v).is_err());
    s.fps = 15;
    s.seconds = Some(60);
    assert!(validate(&s, &v).is_ok());
    s.mic = true;
    assert!(validate(&s, &v).is_err());
    s.gif = false;
    s.device = Some("lost".into());
    assert!(validate(&s, &v).is_err());
    s.device = Some("dummy".into());
    assert!(validate(&s, &v).is_ok());
    s.seconds = Some(0);
    assert!(validate(&s, &v).is_err());
    s.seconds = None;
    assert!(validate(&s, &v).is_ok());
}

#[test]
fn commands_are_idempotent_and_no_capture_without_start() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let mut svc = Service::new(temp.path())?;
    assert!(engine(temp.path()).is_err());
    assert!(svc.handle(Op::Open).is_err());
    assert!(svc.handle(Op::Locate).is_err());
    assert_eq!(svc.handle(Op::Poll)?.stage, Stage::Idle);
    assert!(!temp.path().read_dir()?.next().is_some());
    {
        let mut state = svc.state.lock().unwrap();
        state.view = ready();
        state.view.stage = Stage::Recording;
        state.view.elapsed = 42;
    }
    assert!(svc
        .handle(Op::Start(Settings {
            fps: 30,
            ..Default::default()
        }))
        .is_err());
    for _ in 0..2 {
        let v = svc.handle(Op::Mute {
            system: false,
            muted: true,
        })?;
        assert!(v.mic_muted && !v.system_muted);
    }
    assert_eq!(svc.handle(Op::Refresh)?.elapsed, 42);
    svc.handle(Op::Stop)?;
    svc.handle(Op::Cancel)?;
    let s = svc.state.lock().unwrap();
    assert!(s.stop && s.cancel && svc.job.is_none());
    Ok(())
}

#[test]
fn cancellation_discards_owned_temporary_files_only() -> Result<()> {
    let dest = tempfile::tempdir()?;
    let old = dest.path().join("old.mp4");
    fs::write(&old, b"old")?;
    let shared = Shared::default();
    let temp = tempfile::tempdir_in(dest.path())?;
    let path = temp.path().join("capture.mp4");
    fs::write(&path, b"synthetic")?;
    shared.lock().unwrap().cancel = true;
    assert!(publish(&path, dest.path(), false, &shared).is_err());
    drop(temp);
    assert!(!path.exists());
    assert_eq!(fs::read(old)?, b"old");
    assert_eq!(dest.path().read_dir()?.count(), 1);
    Ok(())
}

#[test]
fn desktop_arguments_use_physical_rect_and_pointer_flag() {
    // Never spawn this command. Only verify command construction.
    let mut c = Command::new("never-executed");
    let o = Settings {
        fps: 24,
        seconds: Some(10),
        ..Default::default()
    };
    encode::desktop(
        &mut c,
        &o,
        Area {
            x: -1200,
            y: -1,
            w: 601,
            h: 501,
        },
    );
    encode::video(&mut c, &o, Path::new("test.mp4"));
    let args = c
        .get_args()
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    for expected in [
        "-draw_mouse 0",
        "-offset_x -1200",
        "-offset_y -1",
        "-video_size 601x501",
        "-framerate 24",
        "-t 10",
    ] {
        assert!(args.contains(expected), "{args}");
    }
}

#[test]
#[ignore = "需要 DJ_RECORDER_TEST_FFMPEG 指向独立测试版 ffmpeg.exe；仅生成合成画面和正弦波"]
fn synthetic_mux_and_gif() -> Result<()> {
    let exe = PathBuf::from(std::env::var_os("DJ_RECORDER_TEST_FFMPEG").context("缺少测试组件")?);
    ensure!(exe.is_absolute() && exe.is_file(), "测试 FFmpeg 不可用");
    let dest = tempfile::tempdir()?;
    let temp = tempfile::tempdir_in(dest.path())?;
    let work = temp.path();
    let video = work.join("video.mp4");
    let s = Settings {
        fps: 15,
        seconds: Some(2),
        ..Default::default()
    };
    let mut command = encode::command(&exe);
    command.args([
        "-nostdin",
        "-f",
        "lavfi",
        "-i",
        "testsrc2=size=320x180:rate=15:duration=3",
    ]);
    encode::video(&mut command, &s, &video);
    let start = Instant::now();
    let mut process = encode::Process::start(command)?;
    ensure!(process.0.wait()?.success(), "合成视频编码失败");
    let encoded = start.elapsed();
    let mut tracks = vec![];
    for (freq, rate) in [(440, 44100), (880, 48000)] {
        let path = work.join(format!("{freq}.pcm"));
        let mut out = std::io::BufWriter::new(File::create_new(&path)?);
        for i in 0..rate * 2 {
            let t = i as f32 / rate as f32;
            let value = if (0.75..1.25).contains(&t) {
                0
            } else {
                ((t * std::f32::consts::TAU * freq as f32).sin() * 14000.) as i16
            };
            out.write_all(&value.to_le_bytes())?;
        }
        out.flush()?;
        tracks.push(audio::Track {
            path,
            format: "s16le",
            rate,
            channels: 1,
        });
    }
    let shared = Shared::default();
    let t = Instant::now();
    let muxed = encode::finish(&exe, &video, work, &s, &tracks, &shared)?;
    let mux = t.elapsed();
    let (destfile, _, bytes) = publish(&muxed, dest.path(), false, &shared)?;
    let decode = |input: &Path, args: &[&str]| -> Result<Vec<u8>> {
        let out = encode::command(&exe)
            .args(["-nostdin", "-i"])
            .arg(input)
            .args(args)
            .arg("pipe:1")
            .stdout(Stdio::piped())
            .output()?;
        ensure!(out.status.success(), "合成成品无法解码");
        Ok(out.stdout)
    };
    let pcm = decode(
        &destfile,
        &["-vn", "-ar", "48000", "-ac", "1", "-f", "s16le"],
    )?;
    let samples = pcm
        .chunks_exact(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]) as f64)
        .collect::<Vec<_>>();
    assert!(
        (95000..100000).contains(&samples.len()),
        "samples={}",
        samples.len()
    );
    let rms = |s: &[f64]| (s.iter().map(|v| v * v).sum::<f64>() / s.len() as f64).sqrt();
    assert!(rms(&samples[8000..28000]) > 1500.);
    assert!(rms(&samples[41000..55000]) < 60.);
    assert!(rms(&samples[70000..86000]) > 1500.);
    for freq in [440., 880.] {
        let n = 24000;
        let a = |phase: f64| {
            samples[..n]
                .iter()
                .enumerate()
                .map(|(i, x)| x * (std::f64::consts::TAU * freq * i as f64 / 48000. + phase).cos())
                .sum::<f64>()
                / n as f64
        };
        assert!(a(0.).hypot(a(std::f64::consts::FRAC_PI_2)) > 1000.);
    }
    let frames = decode(&destfile, &["-an", "-f", "rawvideo", "-pix_fmt", "gray"])?;
    assert_eq!(frames.len(), 320 * 180 * 30);
    let t = Instant::now();
    let gif = encode::finish(
        &exe,
        &video,
        work,
        &Settings { gif: true, ..s },
        &[],
        &shared,
    )?;
    let gif_time = t.elapsed();
    let gif_bytes = gif.metadata()?.len();
    use image::AnimationDecoder;
    let decoder = image::codecs::gif::GifDecoder::new(std::io::BufReader::new(File::open(&gif)?))?;
    let frames = decoder.into_frames().collect_frames()?;
    assert_eq!(frames.len(), 30);
    let ms = frames
        .iter()
        .map(|f| {
            let (a, b) = f.delay().numer_denom_ms();
            a / b
        })
        .sum::<u32>();
    assert!((1950..=2050).contains(&ms));
    eprintln!("320×180 15fps 30帧 · 视频 {encoded:?}, 混音 {mux:?}, GIF {gif_time:?}, MP4 {bytes}B, GIF {gif_bytes}B, GIF {ms}ms, 解码音频 {} 帧",samples.len());
    Ok(())
}
