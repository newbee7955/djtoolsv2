//! Trust the pinned archive, never an arbitrary executable or DLL in the profile.
use super::*;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    io::{Read, Seek, Write},
    sync::LazyLock,
    time::SystemTime,
};
// Git LFS pointer and normalization are linked in docs/migration/video-analyzer.md.
const VISION: &str = "squeezenet1.1-7.onnx";
const VISION_HASH: &str = "1eeff551a67ae8d565ca33b572fc4b66e3ef357b0eb2863bb9ff47a918cc4088";
const VISION_LEN: u64 = 4956208;
pub fn vision(root: &Path) -> Result<ort::session::Session> {
    let graph = bounded_read(&dir(root).join(VISION), VISION_LEN)?;
    ensure!(hash(&graph) == VISION_HASH, "视觉模型校验失败");
    let env = dj_embeddings::environment()?;
    Ok(ort::session::Session::builder(env)?
        .with_intra_threads(2)
        .map_err(|e| anyhow::anyhow!("{e}"))?
        .commit_from_memory(&graph)?)
}
const ENGINE: &str = "whisper-bin-x64.zip";
const ENGINE_HASH: &str = "7d8be46ecd31828e1eb7a2ecdd0d6b314feafd82163038ab6092594b0a063539";
const SPECS: [(u64, &str); 3] = [
    (
        32152673,
        "818710568da3ca15689e31a743197b520007872ff9576237bda97bd1b469c3d7",
    ),
    (
        59707625,
        "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
    ),
    (
        574041195,
        "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
    ),
];
pub fn bounded_read(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut v = vec![];
    fs::File::open(path)?.take(limit + 1).read_to_end(&mut v)?;
    ensure!(v.len() as u64 <= limit, "文件过大");
    Ok(v)
}
pub fn hash(data: &[u8]) -> String {
    hex::encode(Sha256::digest(data))
}
fn dir(root: &Path) -> PathBuf {
    root.join("video-analyzer").join("components")
}
fn model_name(index: usize) -> String {
    format!("ggml-{}.bin", MODELS[index])
}
fn verify(path: &Path, bytes: u64, expected: &str) -> Result<fs::File> {
    let mut file = fs::File::open(path).context("请在组件页安装或离线导入所选组件")?;
    let n = file.metadata()?.len();
    ensure!(
        if bytes == 0 {
            n <= 128 << 20
        } else {
            bytes == n
        },
        "组件大小不匹配"
    );
    let mut digest = Sha256::new();
    std::io::copy(&mut file, &mut digest)?;
    ensure!(
        hex::encode(digest.finalize()) == expected,
        "组件 SHA-256 不匹配，请下载指定版本"
    );
    file.rewind()?;
    Ok(file)
}
pub fn model(root: &Path, index: usize) -> Result<PathBuf> {
    let path = dir(root).join(model_name(index));
    let (len, sha) = SPECS[index];
    verify(&path, len, sha)?;
    Ok(path)
}
pub fn extract(root: &Path, to: &Path) -> Result<PathBuf> {
    let file = verify(&dir(root).join(ENGINE), 0, ENGINE_HASH)?;
    let mut zip = zip::ZipArchive::new(file)?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        let Some(path) = entry.enclosed_name() else {
            continue;
        };
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let name = name.to_ascii_lowercase();
        if name == "whisper-cli.exe" || name.ends_with(".dll") {
            let mut file = fs::File::create_new(to.join(name))?;
            std::io::copy(&mut entry, &mut file)?;
        }
    }
    let exe = to.join("whisper-cli.exe");
    ensure!(exe.is_file(), "组件包中无 whisper-cli");
    Ok(exe)
}
fn download(w: &Worker, url: &str, to: &Path, bytes: u64) -> Result<()> {
    let mut cfg = ureq::Agent::config_builder()
        .max_redirects(8)
        .timeout_global(Some(Duration::from_secs(1200)));
    if let Some(p) = Preferences::consumer(&w.root, false, false, true)?.proxy()? {
        cfg = cfg.proxy(if p.is_empty() {
            None
        } else {
            Some(ureq::Proxy::new(&p).map_err(|_| anyhow::anyhow!("代理地址无效"))?)
        })
    }
    let agent: ureq::Agent = cfg.build().into();
    fs::create_dir_all(to.parent().unwrap())?;
    let mut old = fs::metadata(to).map_or(0, |m| m.len());
    let mut request = agent.get(url);
    if old > 0 && old < bytes {
        request = request.header("Range", format!("bytes={old}-"))
    } else {
        old = 0
    }
    let mut response = request
        .call()
        .map_err(|_| anyhow::anyhow!("组件下载失败，请重试或离线导入"))?;
    if response.status().as_u16() != 206 {
        old = 0
    }
    let mut out = fs::File::options()
        .create(true)
        .write(true)
        .append(old != 0)
        .truncate(old == 0)
        .open(to)?;
    let mut reader = response.body_mut().as_reader();
    let mut buffer = [0; 65536];
    loop {
        w.check()?;
        let n = reader.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        old += n as u64;
        ensure!(
            old <= if bytes == 0 { 128 << 20 } else { bytes },
            "下载大小超限"
        );
        out.write_all(&buffer[..n])?;
        w.stage(format!(
            "下载 {} · {} KiB / {}",
            to.file_name().unwrap().to_string_lossy(),
            old / 1024,
            if bytes == 0 {
                "未知".into()
            } else {
                format!("{} KiB", bytes / 1024)
            }
        ));
    }
    out.sync_all()?;
    Ok(())
}
fn install(w: &Worker, source: &Path) -> Result<()> {
    let bytes = source.metadata()?.len();
    let (name, sha, len) = if bytes == VISION_LEN {
        (VISION.into(), VISION_HASH, VISION_LEN)
    } else if let Some(index) = SPECS.iter().position(|(len, _)| *len == bytes) {
        (model_name(index), SPECS[index].1, bytes)
    } else {
        (ENGINE.into(), ENGINE_HASH, 0)
    };
    let dest = dir(&w.root);
    let mut file = verify(source, len, sha)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dest)?;
    std::io::copy(&mut file, &mut tmp)?;
    tmp.as_file().sync_all()?;
    verify(tmp.path(), len, sha)?;
    w.check()?;
    tmp.persist(dest.join(name))?;
    Ok(())
}
#[derive(Clone, Debug)]
pub(super) struct ProbeSnapshot {
    ffmpeg: bool,
    engine: bool,
    model: bool,
    ocr: bool,
    vision: bool,
    onnx: bool,
    missing_vc: Vec<&'static str>,
}

static VERIFIED_CACHE: LazyLock<Mutex<HashMap<PathBuf, (u64, Option<SystemTime>, &'static str)>>> =
    LazyLock::new(Default::default);

fn check_verified(path: &Path, bytes: u64, expected: &'static str, allow_cache: bool) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        if let Ok(mut cache) = VERIFIED_CACHE.lock() {
            cache.remove(path);
        }
        return false;
    };
    let len = meta.len();
    let size_ok = if bytes == 0 {
        len <= 128 << 20
    } else {
        len == bytes
    };
    if !size_ok {
        if let Ok(mut cache) = VERIFIED_CACHE.lock() {
            cache.remove(path);
        }
        return false;
    }
    let mtime = meta.modified().ok();
    if allow_cache {
        if let Ok(cache) = VERIFIED_CACHE.lock() {
            if cache.get(path) == Some(&(len, mtime, expected)) {
                return true;
            }
        }
    }
    let ok = verify(path, bytes, expected).is_ok();
    if let Ok(mut cache) = VERIFIED_CACHE.lock() {
        if ok {
            cache.insert(path.to_path_buf(), (len, mtime, expected));
        } else {
            cache.remove(path);
        }
    }
    ok
}

fn check_model(root: &Path, index: usize, allow_cache: bool) -> bool {
    let Some(&(len, sha)) = SPECS.get(index) else {
        return false;
    };
    check_verified(&dir(root).join(model_name(index)), len, sha, allow_cache)
}

pub(super) fn build_component_view(
    snap: &ProbeSnapshot,
    model_index: usize,
) -> (String, Vec<ComponentItem>) {
    let model_name_str = MODELS.get(model_index).copied().unwrap_or(MODELS[0]);
    let model_size_str = MODEL_SIZES
        .get(model_index)
        .copied()
        .unwrap_or(MODEL_SIZES[0]);
    let runtime_text = if snap.missing_vc.is_empty() {
        "VC++ 已安装".to_owned()
    } else {
        format!("缺少 {}，请安装 VC++ x64", snap.missing_vc.join("、"))
    };
    let ready = |v| if v { "就绪" } else { "不可用" };
    let summary = format!(
        "FFmpeg {} · Whisper 1.9.1 {} · {} {} · Windows OCR {} · 图像语义 {} · ONNX {} · {runtime_text}",
        ready(snap.ffmpeg),
        ready(snap.engine),
        model_name_str,
        ready(snap.model),
        ready(snap.ocr),
        ready(snap.vision),
        ready(snap.onnx)
    );

    let vision_ready = snap.vision && snap.onnx;
    let vision_detail = match (snap.vision, snap.onnx) {
        (true, true) => "SqueezeNet 向量去重 · 模型与 ONNX 运行环境就绪".into(),
        (false, true) => "SqueezeNet 模型（约 5 MB）未安装 · ONNX 就绪".into(),
        (true, false) => "SqueezeNet 已安装 · 系统 ONNX 运行环境不可用".into(),
        (false, false) => "需安装 SqueezeNet（约 5 MB），且系统 ONNX 环境不可用".into(),
    };

    let items = vec![
        ComponentItem {
            id: "ffmpeg".into(),
            name: "FFmpeg".into(),
            detail: if snap.ffmpeg {
                "抽帧与音频解码 · 已通过应用设置校验".into()
            } else {
                "抽帧与音频解码 · 请前往应用设置配置".into()
            },
            ready: snap.ffmpeg,
            action: Some(ComponentAction::SettingsFfmpeg),
        },
        ComponentItem {
            id: "engine".into(),
            name: "Whisper 1.9.1".into(),
            detail: if snap.engine {
                "本地语音转写引擎 · SHA-256 校验通过".into()
            } else {
                "本地语音转写引擎 · 尚未安装 whisper.cpp x64".into()
            },
            ready: snap.engine,
            action: Some(ComponentAction::Install(Component::Engine)),
        },
        ComponentItem {
            id: "model".into(),
            name: "语音模型".into(),
            detail: format!(
                "{model_name_str}（{model_size_str}）· {}",
                if snap.model {
                    "已下载并校验"
                } else {
                    "尚未下载"
                }
            ),
            ready: snap.model,
            action: Some(ComponentAction::Install(Component::Model)),
        },
        ComponentItem {
            id: "ocr".into(),
            name: "Windows OCR".into(),
            detail: if snap.ocr {
                "系统自带文字识别 · 用于完整帧筛选".into()
            } else {
                "系统缺少 OCR 语言包 · 可在 Windows 语言设置添加".into()
            },
            ready: snap.ocr,
            action: None,
        },
        ComponentItem {
            id: "vision".into(),
            name: "图像语义 & ONNX".into(),
            detail: vision_detail,
            ready: vision_ready,
            action: if snap.vision && !snap.onnx {
                None
            } else {
                Some(ComponentAction::Install(Component::Vision))
            },
        },
        ComponentItem {
            id: "runtime".into(),
            name: "VC++ 运行库".into(),
            detail: if snap.missing_vc.is_empty() {
                "x64 系统依赖 · 运行库已安装".into()
            } else {
                format!("x64 系统依赖 · 缺少 {}", snap.missing_vc.join("、"))
            },
            ready: snap.missing_vc.is_empty(),
            action: Some(ComponentAction::Runtime),
        },
    ];
    (summary, items)
}

pub(super) fn refresh_model_status(
    root: &Path,
    model_index: usize,
    snapshot: &mut Option<ProbeSnapshot>,
    view: &mut View,
) {
    let Some(snap) = snapshot.as_mut() else {
        return;
    };
    snap.model = check_model(root, model_index, true);
    let (summary, items) = build_component_view(snap, model_index);
    view.components = summary;
    view.component_items = items;
}

pub fn manage(w: &Worker, op: Op, cfg: &Settings) -> Result<()> {
    let dest = dir(&w.root);
    w.stage("检查离线组件");
    match op {
        Op::Install(component) => {
            fs::create_dir_all(&dest)?;
            let (name, url, len) = if matches!(component, Component::Vision) {
                (VISION.to_owned(),format!("https://media.githubusercontent.com/media/onnx/models/main/validated/vision/classification/squeezenet/model/{VISION}"),VISION_LEN)
            } else if matches!(component, Component::Engine) {
                (
                    ENGINE.into(),
                    format!(
                        "https://github.com/ggml-org/whisper.cpp/releases/download/v1.9.1/{ENGINE}"
                    ),
                    0,
                )
            } else {
                let name = model_name(cfg.model);
                let url =
                    format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{name}");
                (name, url, SPECS[cfg.model].0)
            };
            let part = dest.join(format!("{name}.part"));
            download(w, &url, &part, len)?;
            install(w, &part)?;
            let _ = fs::remove_file(part);
        }
        Op::InstallModel(index) => {
            ensure!(index < MODELS.len(), "无效的语音模型");
            fs::create_dir_all(&dest)?;
            let name = model_name(index);
            let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{name}");
            let part = dest.join(format!("{name}.part"));
            download(w, &url, &part, SPECS[index].0)?;
            install(w, &part)?;
            let _ = fs::remove_file(part);
        }
        Op::Import(p) => {
            let path = Path::new(&p);
            ensure!(
                path.is_absolute() && !p.starts_with(r"\\"),
                "请选择本机文件"
            );
            fs::create_dir_all(&dest)?;
            install(w, path)?
        }
        _ => {}
    }
    w.check()?;
    let model_index = w.lock().view.settings.model;
    let dll = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join("System32");
    let missing_vc = ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll"]
        .into_iter()
        .filter(|name| !dll.join(name).is_file())
        .collect::<Vec<_>>();
    let ffmpeg = Preferences::consumer(&w.root, false, true, false)?
        .verified_ffmpeg()
        .is_some();
    let snap = ProbeSnapshot {
        ffmpeg,
        engine: check_verified(&dest.join(ENGINE), 0, ENGINE_HASH, false),
        model: check_model(&w.root, model_index, false),
        ocr: crate::ai_tools::ocr::available(),
        vision: check_verified(&dest.join(VISION), VISION_LEN, VISION_HASH, false),
        onnx: dj_embeddings::environment().is_ok(),
        missing_vc,
    };
    let (status, items) = build_component_view(&snap, model_index);
    let mut s = w.lock();
    s.probe_snapshot = Some(snap);
    s.view.components = status;
    s.view.component_items = items;
    Ok(())
}
