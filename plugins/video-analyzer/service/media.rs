use super::*;
use image::{imageops, DynamicImage, ImageFormat, RgbImage};
use std::{
    io::{Read, Seek},
    os::windows::process::CommandExt,
    process::{Command, Stdio},
};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
pub(super) struct Prepared {
    pub data: Detail,
    pub hashes: Vec<String>,
    pub fallback: Option<tempfile::TempDir>,
}

fn run(w: &Worker, cmd: &mut Command, seconds: u64) -> Result<String> {
    let mut log = tempfile::tempfile()?;
    let mut child = cmd
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log.try_clone()?)
        .spawn()
        .context("无法启动本机组件")?;
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if w.check().is_err()
            || start.elapsed().as_secs() >= seconds
            || log.metadata()?.len() > 16 << 20
        {
            let _ = child.kill();
            let _ = child.wait();
            w.check()?;
            bail!("媒体处理超时或日志超限")
        }
        thread::sleep(Duration::from_millis(60))
    };
    w.check()?;
    log.seek(std::io::SeekFrom::Start(
        log.metadata()?.len().saturating_sub(256 << 10),
    ))?;
    let mut buf = vec![];
    log.take(256 << 10).read_to_end(&mut buf)?;
    let log = String::from_utf8_lossy(&buf).to_string();
    if !status.success() {
        if status.code() == Some(0xc0000135u32 as i32) {
            bail!("缺少 DLL，请在组件页检查 VC++ x64 运行库")
        }
        let line = log
            .lines()
            .rev()
            .find(|s| !s.trim().is_empty())
            .unwrap_or("无法解码")
            .chars()
            .take(200)
            .collect::<String>();
        bail!("本机组件退出 {status} · {line}")
    }
    Ok(log)
}
fn ff(tool: &Path, file: &Path) -> Command {
    let mut cmd = Command::new(tool);
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-xerror",
        "-threads",
        "3",
        "-protocol_whitelist",
        "file,pipe",
        "-i",
    ])
    .arg(file);
    cmd
}
fn duration(log: &str) -> Result<f64> {
    let m = regex::Regex::new(r"Duration:\s*(\d+):(\d+):(\d+\.\d+)")?
        .captures(log)
        .context("无法读取视频时长，文件可能截断")?;
    let seconds =
        m[1].parse::<f64>()? * 3600. + m[2].parse::<f64>()? * 60. + m[3].parse::<f64>()?;
    ensure!(
        seconds > 0. && seconds <= 24. * 3600.,
        "仅支持 24 小时以内的视频"
    );
    Ok(seconds)
}
pub(super) fn parse_srt(raw: &str) -> String {
    let re=regex::Regex::new(r"^(\d{1,3}):([0-5]\d):([0-5]\d)[,.](\d{3})\s*-->\s*(\d{1,3}):([0-5]\d):([0-5]\d)[,.](\d{3})").unwrap();
    let mut lines = vec![];
    for block in raw.replace('\r', "").split("\n\n") {
        let mut iter = block.lines();
        let Some(c) = iter.find_map(|l| re.captures(l.trim())) else {
            continue;
        };
        let ms = |i: usize| -> u64 {
            let n = |i: usize| c[i].parse::<u64>().unwrap_or(0);
            ((n(i) * 60 + n(i + 1)) * 60 + n(i + 2)) * 1000 + n(i + 3)
        };
        let text = iter.collect::<Vec<_>>().join(" ");
        if ms(5) > ms(1) && !text.trim().is_empty() {
            lines.push(format!(
                "[{}:{}:{}.{:03} → {}:{}:{}.{:03}] {}",
                &c[1],
                &c[2],
                &c[3],
                &c[4],
                &c[5],
                &c[6],
                &c[7],
                &c[8],
                text.trim()
            ))
        }
    }
    lines.join("\n")
}
fn subtitle(file: &Path) -> Result<String> {
    let text = parse_srt(&String::from_utf8(assets::bounded_read(file, 4 << 20)?)?);
    ensure!(!text.is_empty(), "无有效字幕段");
    Ok(text)
}
fn speech(
    w: &Worker,
    tool: &Path,
    file: &Path,
    tmp: &Path,
    cfg: &Settings,
) -> Result<(String, String)> {
    let lang = LANGS[cfg.language];
    let model = assets::model(&w.root, cfg.model)?;
    let audio = tmp.join("speech.wav");
    w.stage("提取单声道语音");
    run(
        w,
        ff(tool, file)
            .args([
                "-v",
                "error",
                "-map",
                "0:a:0",
                "-ac",
                "1",
                "-ar",
                "16000",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&audio),
        1200,
    )?;
    let cli = || -> Result<String> {
        w.check()?;
        w.stage("Whisper.cpp 本地转写");
        let exe = assets::extract(&w.root, tmp)?;
        run(
            w,
            Command::new(exe)
                .current_dir(tmp)
                .arg("-m")
                .arg(&model)
                .arg("-f")
                .arg(&audio)
                .args(["-l", lang, "-t", "4", "-osrt", "-of", "speech", "-ng"]),
            14400,
        )?;
        subtitle(&tmp.join("speech.srt"))
    };
    let filter = || -> Result<String> {
        w.check()?;
        w.stage("FFmpeg Whisper 本地转写");
        let escape = |p: &Path| {
            p.to_string_lossy()
                .replace('\\', "/")
                .replace(':', r"\:")
                .replace('\'', r"'\''")
        };
        let arg = format!(
            "whisper=model='{}':language={lang}:destination=filter.srt:format=srt:use_gpu=false",
            escape(&model)
        );
        run(
            w,
            ff(tool, &audio)
                .current_dir(tmp)
                .args(["-v", "error", "-af", &arg, "-f", "null", "-"]),
            14400,
        )?;
        subtitle(&tmp.join("filter.srt"))
    };
    if cfg.engine == 2 {
        return Ok((filter()?, "FFmpeg Whisper".into()));
    }
    match cli() {
        Ok(text) => Ok((text, "Whisper.cpp".into())),
        Err(e) if cfg.engine == 0 => Ok((
            filter()
                .with_context(|| format!("Whisper.cpp 不可用（{e}），FFmpeg Whisper 回退也失败"))?,
            "FFmpeg Whisper 回退".into(),
        )),
        Err(e) => Err(e),
    }
}
pub(super) fn uniform(n: usize, k: usize) -> Vec<usize> {
    if n <= k {
        return (0..n).collect();
    }
    if k < 2 {
        return (0..k).collect();
    }
    (0..k).map(|i| i * (n - 1) / (k - 1)).collect()
}
fn signature(frame: &DynamicImage) -> Vec<i16> {
    frame
        .resize_exact(16, 9, imageops::FilterType::Triangle)
        .to_rgb8()
        .into_raw()
        .into_iter()
        .map(i16::from)
        .collect()
}
fn delta(a: &[i16], b: &[i16]) -> f32 {
    if a.is_empty() {
        return 255.;
    }
    a.iter()
        .zip(b)
        .map(|(x, y)| (x - y).abs() as f32)
        .sum::<f32>()
        / a.len() as f32
}
pub(super) fn classify(
    session: &mut ort::session::Session,
    frame: &DynamicImage,
) -> Result<Vec<f32>> {
    let image = frame
        .resize_exact(224, 224, imageops::FilterType::Triangle)
        .to_rgb8();
    let mut rgb = vec![0f32; 3 * 224 * 224];
    for (index, pixel) in image.pixels().enumerate() {
        for channel in 0..3 {
            rgb[channel * 224 * 224 + index] = (pixel[channel] as f32 / 255.
                - [0.485, 0.456, 0.406][channel])
                / [0.229, 0.224, 0.225][channel];
        }
    }
    let tensor = ort::value::Tensor::from_array(([1usize, 3, 224, 224], rgb))?.into_dyn();
    let name = session
        .inputs()
        .first()
        .context("视觉模型缺少输入")?
        .name()
        .to_string();
    let outputs = session.run(vec![(name, tensor)])?;
    let (_, values) = outputs[0].try_extract_tensor::<f32>()?;
    ensure!(values.len() == 1000, "图像语义输出异常");
    let mean = values.iter().sum::<f32>() / 1000.;
    let norm = values
        .iter()
        .map(|x| (x - mean).powi(2))
        .sum::<f32>()
        .sqrt()
        .max(1e-8);
    Ok(values.iter().map(|x| (x - mean) / norm).collect())
}
fn score(w: &Worker, paths: &[PathBuf], full: bool, d: &mut Detail) -> Result<Vec<usize>> {
    let ocr = full && crate::ai_tools::ocr::available();
    let mut model = if full {
        assets::vision(&w.root).ok()
    } else {
        None
    };
    if full && !ocr {
        d.notes.push_str("系统 OCR 不可用。")
    }
    if full && model.is_none() {
        d.notes
            .push_str("图像语义模型或系统 ONNX 运行库不可用，已保留画面变化筛选。")
    }
    let mut scores = vec![];
    let mut last = vec![];
    let mut last_text = String::new();
    let mut previous: Vec<f32> = vec![];
    let mut selected = vec![];
    let mut recognized = String::new();
    for (i, path) in paths.iter().enumerate() {
        w.check()?;
        w.stage(format!("筛选关键帧 {}/{}", i + 1, paths.len()));
        let frame = image::open(path)?;
        let sig = signature(&frame);
        let diff = delta(&last, &sig);
        let mut words = String::new();
        let mut vector = vec![];
        if ocr && (diff > 0.1 || i == 0) {
            let mut png = std::io::Cursor::new(Vec::new());
            frame.write_to(&mut png, ImageFormat::Png)?;
            match crate::ai_tools::ocr::recognize_bytes(png.get_ref(), None) {
                Ok(text) => words = text.split_whitespace().collect::<Vec<_>>().join(" "),
                Err(_) => {
                    if !d.notes.contains("OCR 识别失败") {
                        d.notes.push_str("部分帧 OCR 识别失败。")
                    }
                }
            }
        }
        if diff > 0.1 {
            if let Some(session) = model.as_mut() {
                match classify(session, &frame) {
                    Ok(v) => vector = v,
                    Err(_) => {
                        d.notes.push_str("向量推理失败，已回退画面差异。");
                        model = None;
                    }
                }
            }
        }
        let similarity = previous
            .iter()
            .zip(&vector)
            .map(|(x, y)| x * y)
            .sum::<f32>();
        let changed = !words.is_empty() && words != last_text;
        let selected_now = i == 0
            || i + 1 == paths.len()
            || changed
            || diff
                > if similarity > 0.92 {
                    20.
                } else if !vector.is_empty() && similarity < 0.55 {
                    2.
                } else {
                    6.
                };
        scores.push(serde_json::json!({"frame":i+1,"change":diff,"semantic_similarity":similarity,"ocr_changed":changed,"selected":selected_now}));
        if selected_now {
            if !words.is_empty() {
                recognized.push_str(&format!("{}\t{words}\n", i + 1))
            }
            selected.push(i);
            last = sig;
            last_text = words;
            previous = vector;
        }
    }
    if !recognized.is_empty() {
        fs::write(Path::new(&d.dir).join("ocr.tsv"), recognized)?
    }
    fs::write(
        Path::new(&d.dir).join("scores.json"),
        serde_json::to_vec_pretty(&scores)?,
    )?;
    Ok(selected)
}
fn sheets(w: &Worker, paths: &[PathBuf], selected: &[usize], out: &mut Prepared) -> Result<()> {
    let dir = PathBuf::from(&out.data.dir);
    for (index, chunk) in selected.chunks(9).enumerate() {
        w.check()?;
        w.stage(format!("生成分镜 {}", index + 1));
        let cols = chunk.len().min(3) as u32;
        let mut sheet = RgbImage::new(cols * 480, chunk.len().div_ceil(3) as u32 * 270);
        for (i, n) in chunk.iter().enumerate() {
            let frame = image::open(&paths[*n])?.thumbnail(480, 270).into_rgb8();
            let x = i as u32 % cols * 480 + (480 - frame.width()) / 2;
            let y = i as u32 / cols * 270 + (270 - frame.height()) / 2;
            imageops::replace(&mut sheet, &frame, x as i64, y as i64);
        }
        let mut encoded = vec![];
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut encoded, 85)
            .encode_image(&sheet)?;
        let name = format!("sheet-{:03}.jpg", index + 1);
        let mut path = dir.join(&name);
        if fs::write(&path, &encoded).is_err() {
            if out.fallback.is_none() {
                out.fallback = Some(tempfile::tempdir()?);
                out.data
                    .notes
                    .push_str("部分拼图仅临时预览，移除或关闭后将失效。")
            }
            path = out.fallback.as_ref().unwrap().path().join(name);
            fs::write(&path, &encoded)?;
        }
        out.hashes.push(assets::hash(&encoded));
        out.data.sheets.push(path.display().to_string());
    }
    out.data.sent = uniform(out.data.sheets.len(), 8);
    Ok(())
}
pub(super) fn prepare(w: &Worker, source: &sources::Source, cfg: &Settings) -> Result<Prepared> {
    w.stage("校验媒体工具");
    let prefs = Preferences::consumer(&w.root, false, true, false)?;
    let tool = prefs
        .verified_ffmpeg()
        .context("请在应用设置配置并校验 FFmpeg")?
        .0;
    prepare_with(w, source, cfg, &tool)
}
pub(super) fn prepare_with(
    w: &Worker,
    source: &sources::Source,
    cfg: &Settings,
    tool: &Path,
) -> Result<Prepared> {
    let tmp = tempfile::tempdir()?;
    let extract = |retry| -> Result<(PathBuf, f64, Vec<PathBuf>, bool)> {
        w.check()?;
        let file = sources::download(w, source, retry)?;
        w.stage("检测视频流和时长");
        let log = run(
            w,
            ff(tool, &file).args(["-map", "0:v:0", "-frames:v", "1", "-f", "null", "-"]),
            60,
        )?;
        let seconds = duration(&log)?;
        let count = cfg.budget.min((seconds * 3.).ceil().max(1.) as usize);
        let rate = count as f64 / seconds;
        let filter=format!("fps=fps={rate:.10}:round=up,scale=640:360:force_original_aspect_ratio=decrease:force_divisible_by=2");
        let dir = tmp.path().join(if retry { "backup" } else { "frames" });
        fs::create_dir(&dir)?;
        w.stage(format!("解码并检查完整性，预算 {} 帧", cfg.budget));
        let stats = run(
            w,
            ff(tool, &file)
                .args([
                    "-v",
                    "error",
                    "-progress",
                    "pipe:2",
                    "-map",
                    "0:v:0",
                    "-vf",
                    &filter,
                    "-threads",
                    "2",
                    "-q:v",
                    "3",
                ])
                .arg(dir.join("f%05d.jpg")),
            7200,
        )?;
        let end = stats
            .lines()
            .filter_map(|l| l.strip_prefix("out_time_us=")?.parse::<u64>().ok())
            .last()
            .unwrap_or_default() as f64
            / 1e6;
        ensure!(
            end + 1. / rate + 0.25 >= seconds * 0.98,
            "解码提前结束，来源可能截断"
        );
        let paths = (1..=count)
            .map(|n| dir.join(format!("f{n:05}.jpg")))
            .take_while(|p| p.is_file())
            .collect::<Vec<_>>();
        ensure!(!paths.is_empty(), "未提取到有效视频帧");
        Ok((file, seconds, paths, log.contains("Audio:")))
    };
    let (file, seconds, paths, audio) = match extract(false) {
        Ok(v) => v,
        Err(e) if !matches!(source, sources::Source::Local(_)) => {
            extract(true).with_context(|| format!("首选来源失败（{e}），备用来源仍不可用"))?
        }
        Err(e) => return Err(e),
    };
    let base = w.root.join("video-analyzer").join("results");
    fs::create_dir_all(&base)?;
    let dir = tempfile::Builder::new()
        .prefix(&format!(
            "{}-",
            chrono::Local::now().format("%Y%m%d-%H%M%S")
        ))
        .tempdir_in(base)?
        .keep();
    let mut d = Detail {
        dir: dir.display().to_string(),
        ..Default::default()
    };
    let srt = tmp.path().join("embedded.srt");
    w.stage("读取内嵌字幕");
    let text = run(
        w,
        ff(tool, &file)
            .args(["-v", "error", "-map", "0:s:0", "-c:s", "srt"])
            .arg(&srt),
        600,
    )
    .and_then(|_| subtitle(&srt));
    let text = match text {
        Ok(text) => {
            fs::copy(srt, dir.join("subtitle.srt"))?;
            d.source = "内嵌字幕".into();
            text
        }
        Err(_) if audio => match speech(w, tool, &file, tmp.path(), cfg) {
            Ok((text, source)) => {
                let srt = if source.starts_with("FFmpeg") {
                    "filter.srt"
                } else {
                    "speech.srt"
                };
                fs::copy(tmp.path().join(srt), dir.join("transcription.srt"))?;
                d.source = format!("{source} · {} · {}", MODELS[cfg.model], LANGS[cfg.language]);
                text
            }
            Err(e) => {
                w.check()?;
                d.notes.push_str(&format!(
                    "转写不可用（{e:#}），可仅使用分镜或安装组件后重试。"
                ));
                String::new()
            }
        },
        Err(_) => {
            d.source = "无字幕、无音轨".into();
            String::new()
        }
    };
    w.check()?;
    fs::write(dir.join("transcript.txt"), &text)?;
    d.transcript = text
        .chars()
        .scan(0usize, |used, c| {
            *used += c.len_utf8();
            (*used <= 512 * 1024).then_some(c)
        })
        .collect();
    if d.transcript.len() != text.len() {
        d.notes
            .push_str("字幕超长，发送预览仅含前 512 KiB，完整文本已在本机保存。")
    }
    let chosen = score(w, &paths, cfg.full, &mut d)?;
    d.frames = chosen.len();
    let timeline = chosen
        .iter()
        .enumerate()
        .map(|(i, n)| {
            format!(
                "{}\t{}\t{:.3}\n",
                i / 9 + 1,
                i % 9 + 1,
                seconds * (*n as f64) / paths.len() as f64
            )
        })
        .collect::<String>();
    fs::write(dir.join("timeline.tsv"), timeline)?;
    let frame_dir = dir.join("frames");
    fs::create_dir(&frame_dir)?;
    for (index, path) in paths.iter().enumerate() {
        w.check()?;
        let dest = frame_dir.join(format!("{:05}.jpg", index + 1));
        if fs::hard_link(path, &dest).is_err() {
            fs::copy(path, dest)?;
        }
    }
    d.timeline = chosen
        .chunks(9)
        .map(|items| {
            items
                .iter()
                .map(|n| format!("{:.2}s", seconds * (*n as f64) / paths.len() as f64))
                .collect::<Vec<_>>()
                .join(" · ")
        })
        .collect();
    let mut out = Prepared {
        data: d,
        hashes: vec![],
        fallback: None,
    };
    sheets(w, &paths, &chosen, &mut out)?;
    Ok(out)
}
