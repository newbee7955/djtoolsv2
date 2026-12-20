//! Pinned offline model bundle checksums. The UI may download these exact files
//! after approval. The runtime never discovers models in other user profiles.
use anyhow::{bail, ensure, Context, Result};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Copy, Clone)]
pub(super) struct Asset {
    pub path: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}
pub(super) struct Spec {
    pub repo: &'static str,
    pub dimensions: usize,
    pub eos: Option<i64>,
    pub assets: [Asset; 4],
}

pub(super) fn spec(model: &str) -> Result<Spec> {
    let (repo, dimensions, eos, entries) = match model {
        "bge-base-zh-v1.5" => (
            "Xenova/bge-base-zh-v1.5",
            768,
            None,
            [
                (
                    102_868_746,
                    "b665f3bba56c3119bc76ba131ebcc544d720a7408cb11581bdf354aaa0198d43",
                ),
                (
                    439_124,
                    "7dfbf1966ebf99d471c3796e9b457329d2b2182b817e144f1e904b957745c839",
                ),
                (
                    366,
                    "9261e7d79b44c8195c1cada2b453e55b00aeb81e907a6664974b4d7776172ab3",
                ),
                (
                    938,
                    "855206771223efad2dfb8e212a716b20c4c71c8094309ca2da79d31bacb03276",
                ),
            ],
        ),
        "bge-m3" => (
            "Xenova/bge-m3",
            1024,
            None,
            [
                (
                    569_694_530,
                    "0826f8c1ab9edf1801db86c61919d4d108e8bfc0b809ec823ad366882ff0b77d",
                ),
                (
                    17_082_821,
                    "6710678b12670bc442b99edc952c4d996ae309a7020c1fa0096dd245c2faf790",
                ),
                (
                    1_173,
                    "7e4c1cc848840aeccdd763458c18dd525eb0f795c992e00ebe9c28554e7db2d4",
                ),
                (
                    770,
                    "734a79bf12d388c1467a4e3ab625f45de7f6906cffcfb93a1eca1787504bed95",
                ),
            ],
        ),
        "qwen3-embedding-0.6b" => (
            "onnx-community/Qwen3-Embedding-0.6B-ONNX",
            1024,
            Some(151643),
            [
                (
                    613_527_631,
                    "87cd124e0ef1fd1f223ebc283efccbaeac386d0b08344701c46975d0657b591f",
                ),
                (
                    11_423_705,
                    "def76fb086971c7867b829c23a26261e38d9d74e02139253b38aeb9df8b4b50a",
                ),
                (
                    9_731,
                    "977648852447cb6587327ff3205b0a84cf2fc9f05621d6c8e88a497caafab2e1",
                ),
                (
                    1_576,
                    "66a10929782f3c9a3cd5dec90e2a95c60e05736134a63cd54479eeae80bed175",
                ),
            ],
        ),
        _ => bail!("不支持的本地向量模型"),
    };
    let paths = [
        "onnx/model_quantized.onnx",
        "tokenizer.json",
        "tokenizer_config.json",
        "config.json",
    ];
    let assets = std::array::from_fn(|i| Asset {
        path: paths[i],
        bytes: entries[i].0,
        sha256: entries[i].1,
    });
    Ok(Spec {
        repo,
        dimensions,
        eos,
        assets,
    })
}

/// Each tuple contains a relative filename, an HTTPS URL and the pinned byte length.
pub fn files(model: &str) -> Result<Vec<(String, String, u64)>> {
    let spec = spec(model)?;
    Ok(spec
        .assets
        .iter()
        .map(|a| {
            (
                a.path.to_owned(),
                format!(
                    "https://huggingface.co/{}/resolve/main/{}",
                    spec.repo, a.path
                ),
                a.bytes,
            )
        })
        .collect())
}

// Avoid following directory junctions or file symlinks in either model tree.
fn plain(path: &Path) -> Result<fs::Metadata> {
    let meta = fs::symlink_metadata(path)?;
    ensure!(!meta.file_type().is_symlink(), "模型路径不能是链接");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(
            meta.file_attributes() & 0x400 == 0,
            "模型路径不能是重解析点"
        );
    }
    Ok(meta)
}

fn check_dir(dir: &Path) -> Result<()> {
    ensure!(plain(dir)?.is_dir(), "请选择模型目录");
    ensure!(
        plain(&dir.join("onnx"))?.is_dir(),
        "模型目录中缺少 onnx 文件夹"
    );
    Ok(())
}

fn check_file(dir: &Path, asset: Asset) -> Result<SystemTime> {
    let meta = plain(&dir.join(asset.path))
        .with_context(|| format!("模型文件缺失或无法读取 {}", asset.path))?;
    ensure!(
        meta.is_file() && meta.len() == asset.bytes,
        "模型文件大小不匹配 {}",
        asset.path
    );
    Ok(meta.modified()?)
}

/// Hash the bytes actually consumed by the runtime. No path is sent to ORT, so
/// the graph cannot resolve auxiliary files next to the selected directory.
pub(super) fn verified(dir: &Path, asset: Asset, mut target: impl Write) -> Result<()> {
    check_file(dir, asset)?;
    let mut file = File::open(dir.join(asset.path))?.take(asset.bytes + 1);
    let mut hash = Sha256::new();
    let mut block = vec![0u8; 256 * 1024];
    let mut bytes = 0;
    loop {
        let len = file.read(&mut block)?;
        if len == 0 {
            break;
        }
        hash.update(&block[..len]);
        target.write_all(&block[..len])?;
        bytes += len as u64;
    }
    ensure!(
        bytes == asset.bytes && hex::encode(hash.finalize()) == asset.sha256,
        "模型文件 SHA-256 校验失败 {}",
        asset.path
    );
    Ok(())
}

pub(super) fn install(destination: &Path, source: &Path, assets: &[Asset]) -> Result<()> {
    check_dir(source).context("请选含 tokenizer.json 和 onnx 子目录的模型文件夹")?;
    let parent = destination.parent().context("模型目录无效")?;
    fs::create_dir_all(parent)?;
    ensure!(plain(parent)?.is_dir(), "模型目录无效");
    let mut staged = Vec::new();
    for asset in assets {
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        verified(source, *asset, &mut temp)?;
        temp.as_file().sync_all()?;
        staged.push((temp, asset.path));
    }
    // Every byte has been verified. Replacing a file of the same immutable
    // revision is idempotent. Leave unrelated user files in place.
    fs::create_dir_all(destination)?;
    ensure!(plain(destination)?.is_dir(), "模型目录无效");
    fs::create_dir_all(destination.join("onnx"))?;
    check_dir(destination)?;
    for (temp, relative) in staged {
        temp.persist(destination.join(relative))?;
    }
    Ok(())
}

pub fn import_model(root: &Path, model: &str, source: &Path) -> Result<()> {
    let spec = spec(model)?;
    let source = if source.join("onnx").is_dir() {
        source.to_owned()
    } else if source.join(model).is_dir() {
        source.join(model)
    } else {
        source.join(spec.repo.rsplit('/').next().unwrap_or(model))
    };
    install(&root.join("models").join(model), &source, &spec.assets)
}

pub fn mirror_urls(model: &str, relative: &str) -> Result<Vec<String>> {
    let spec = spec(model)?;
    Ok(vec![
        format!(
            "https://hf-mirror.com/{}/resolve/main/{}",
            spec.repo, relative
        ),
        format!(
            "https://huggingface.co/{}/resolve/main/{}",
            spec.repo, relative
        ),
    ])
}

pub fn remove_model(root: &Path, model: &str) -> Result<()> {
    let _ = spec(model)?;
    let dir = root.join("models").join(model);
    if dir.exists() {
        fs::remove_dir_all(&dir)?;
    }
    Ok(())
}

#[derive(PartialEq)]
pub(super) struct Stamp {
    pub dir: PathBuf,
    modified: Vec<SystemTime>,
}

pub(super) fn stamp(root: &Path, model: &str, spec: &Spec) -> Result<Stamp> {
    let parent = root.join("models");
    ensure!(plain(&parent)?.is_dir(), "缺少本地模型目录");
    let dir = parent.join(model);
    check_dir(&dir)?;
    let modified = spec
        .assets
        .iter()
        .map(|a| check_file(&dir, *a))
        .collect::<Result<_>>()?;
    Ok(Stamp { dir, modified })
}

// The global settings page queries all three models on each refresh. Cache
// readiness only for unchanged files. The inference path always hashes the
// actual bytes before it creates a new session, independently of this cache.
pub fn is_ready(root: &Path, model: &str) -> bool {
    use std::sync::Mutex;
    static CHECKED: Mutex<Vec<(Stamp, bool)>> = Mutex::new(Vec::new());
    let Ok(spec) = spec(model) else {
        return false;
    };
    let Ok(stamp) = stamp(root, model, &spec) else {
        return false;
    };
    if let Ok(cache) = CHECKED.lock() {
        if let Some((_, ok)) = cache.iter().find(|(s, _)| *s == stamp) {
            return *ok;
        }
    }
    // Small metadata files first, to reject incomplete bundles cheaply.
    let ok = spec
        .assets
        .iter()
        .rev()
        .all(|asset| verified(&stamp.dir, *asset, std::io::sink()).is_ok());
    if let Ok(mut cache) = CHECKED.lock() {
        cache.retain(|(s, _)| s.dir != stamp.dir);
        if cache.len() >= 3 {
            cache.remove(0);
        }
        cache.push((stamp, ok));
    }
    ok
}
