//! CPU inference from the user's explicitly prepared 2.0 model bundle.
//! Prefix queries in the AI service before calling embed; documents are raw.
mod assets;
use anyhow::{bail, ensure, Context, Result};
pub use assets::{files, import_model, is_ready, mirror_urls, remove_model};
pub fn environment() -> Result<&'static ort::environment::Environment> {
    ENVIRONMENT.as_ref().map_err(|e| anyhow::anyhow!("{e}"))
}
use ort::{session::Session, value::Tensor};
use std::{
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};
use tokenizers::{Tokenizer, TruncationParams};

#[cfg(windows)]
fn runtime() -> Result<PathBuf> {
    use std::{ffi::OsString, os::windows::ffi::OsStringExt};
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut path = vec![0u16; 32768];
    // SAFETY: the writable buffer is valid for exactly the advertised length.
    let n = unsafe { GetSystemDirectoryW(path.as_mut_ptr(), path.len() as u32) } as usize;
    ensure!(n > 0 && n < path.len(), "无法定位 Windows 系统目录");
    let dll = PathBuf::from(OsString::from_wide(&path[..n])).join("onnxruntime.dll");
    ensure!(
        dll.is_absolute() && dll.is_file(),
        "系统缺少 ONNX Runtime 1.17 或更高版本，请更新 Windows 或改用 Ollama"
    );
    Ok(dll)
}

#[cfg(not(windows))]
fn runtime() -> Result<PathBuf> {
    bail!("本机 ONNX 推理需要 Windows 系统运行时，请改用 Ollama")
}

struct Runner {
    session: Session,
    tokenizer: Tokenizer,
    dimensions: usize,
    eos: Option<i64>,
}

// ORT admits a single environment per process, including after the last
// session is released. Keep it alive while permitting model weights to unload.
static ENVIRONMENT: LazyLock<Result<ort::environment::Environment>> = LazyLock::new(|| {
    Ok(ort::init_from(runtime()?)
        .context("系统 ONNX Runtime 不兼容，请更新 Windows 或改用 Ollama")?
        .with_telemetry(false)
        .build()?)
});

impl Runner {
    fn load(graph: &[u8], tokenizer: &[u8], dimensions: usize, eos: Option<i64>) -> Result<Self> {
        let env = ENVIRONMENT.as_ref().map_err(|e| anyhow::anyhow!("{e}"))?;
        let threads =
            std::thread::available_parallelism().map_or(1, |n| n.get().div_ceil(2).min(4));
        let session = Session::builder(env)?
            .with_intra_threads(threads)
            .map_err(|e| anyhow::anyhow!("{e}"))?
            .commit_from_memory(graph)
            .context("模型加载失败，请检查 Windows ONNX Runtime 与模型是否兼容")?;
        let mut tokenizer =
            Tokenizer::from_bytes(tokenizer).map_err(|_| anyhow::anyhow!("无法加载模型分词器"))?;
        tokenizer.with_padding(None);
        tokenizer
            .with_truncation(Some(TruncationParams {
                max_length: if eos.is_some() { 511 } else { 512 },
                ..Default::default()
            }))
            .map_err(|_| anyhow::anyhow!("无法设置分词长度"))?;
        Ok(Self {
            session,
            tokenizer,
            dimensions,
            eos,
        })
    }

    fn run_with_meta(&mut self, texts: &[String]) -> Result<EmbedResult> {
        let mut vectors = Vec::with_capacity(texts.len());
        let mut truncated_indices = Vec::new();
        for (i, text) in texts.iter().enumerate() {
            let (vec, truncated) = self.encode_with_meta(text)?;
            if truncated {
                truncated_indices.push(i);
            }
            vectors.push(vec);
        }
        Ok(EmbedResult {
            vectors,
            truncated_count: truncated_indices.len(),
            truncated_indices,
        })
    }

    #[cfg(test)]
    fn run(&mut self, texts: &[String]) -> Result<Vec<Vec<f32>>> {
        Ok(self.run_with_meta(texts)?.vectors)
    }

    // A single variable-length row avoids padding overhead and keeps the
    // peak memory bounded even for the larger multilingual models.
    fn encode_with_meta(&mut self, text: &str) -> Result<(Vec<f32>, bool)> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|_| anyhow::anyhow!("本地模型分词失败"))?;
        let truncated = !encoding.get_overflowing().is_empty();
        let mut ids: Vec<i64> = encoding.get_ids().iter().copied().map(i64::from).collect();
        if let Some(eos) = self.eos {
            if ids.last() != Some(&eos) {
                ids.push(eos);
            }
        }
        let n = ids.len();
        ensure!((1..=512).contains(&n), "无效的分词长度");
        let mut inputs = Vec::new();
        for input in self.session.inputs() {
            let name = input.name();
            let tensor = match name {
                "input_ids" => Tensor::from_array(([1, n], ids.clone()))?.into_dyn(),
                "attention_mask" => Tensor::from_array(([1, n], vec![1i64; n]))?.into_dyn(),
                "token_type_ids" => Tensor::from_array(([1, n], vec![0i64; n]))?.into_dyn(),
                "position_ids" => {
                    Tensor::from_array(([1, n], (0..n as i64).collect::<Vec<_>>()))?.into_dyn()
                }
                "cache_position" => {
                    Tensor::from_array(([n], (0..n as i64).collect::<Vec<_>>()))?.into_dyn()
                }
                name if name.starts_with("past_key_values.") => {
                    let shape = input.dtype().tensor_shape().context("缺少注意力缓存维度")?;
                    ensure!(
                        shape.len() == 4 && shape[1] > 0 && shape[3] > 0,
                        "模型注意力缓存维度无效"
                    );
                    Tensor::from_array(([1, shape[1], 0, shape[3]], Vec::<f32>::new()))?.into_dyn()
                }
                _ => bail!("不支持的 ONNX 模型输入 {name}"),
            };
            inputs.push((name.to_owned(), tensor));
        }
        let outputs = self.session.run(inputs).context("本地 ONNX 推理失败")?;
        let output = outputs
            .get("last_hidden_state")
            .or_else(|| outputs.get("sentence_embedding"))
            .or_else(|| outputs.keys().next().and_then(|key| outputs.get(key)))
            .context("模型未返回向量")?;
        let (shape, data) = output.try_extract_tensor::<f32>()?;
        let d = self.dimensions;
        let row = if shape[..] == [1, n as i64, d as i64] {
            if self.eos.is_some() {
                &data[(n - 1) * d..]
            } else {
                &data[..d]
            }
        } else {
            ensure!(shape[..] == [1, d as i64], "模型输出维度不匹配");
            data
        };
        let norm = row
            .iter()
            .map(|&x| f64::from(x).powi(2))
            .sum::<f64>()
            .sqrt();
        ensure!(norm.is_finite() && norm > 0., "模型输出无效");
        Ok((row.iter().map(|&x| (f64::from(x) / norm) as f32).collect(), truncated))
    }
}

struct Cached {
    stamp: assets::Stamp,
    runner: Runner,
    last_use: Instant,
}
static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
const IDLE: Duration = Duration::from_secs(300);

fn release_idle() {
    let mut delay = IDLE;
    loop {
        std::thread::sleep(delay);
        let Ok(mut cache) = CACHE.lock() else {
            return;
        };
        let Some(loaded) = cache.as_ref() else {
            return;
        };
        delay = IDLE.saturating_sub(loaded.last_use.elapsed());
        if delay.is_zero() {
            *cache = None;
            return;
        }
    }
}

/// Embedding vectors together with truncation metadata for callers that want
/// to surface a notice when an input exceeds the model token limit.
#[derive(Debug, Clone)]
pub struct EmbedResult {
    pub vectors: Vec<Vec<f32>>,
    pub truncated_count: usize,
    pub truncated_indices: Vec<usize>,
}

/// Reuses one verified session during a rebuild. No remote fallback is used.
pub fn embed(root: &Path, model: &str, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    Ok(embed_with_meta(root, model, texts)?.vectors)
}

/// Like [`embed`], also reporting which inputs were truncated at the model's
/// maximum token length.
pub fn embed_with_meta(root: &Path, model: &str, texts: &[String]) -> Result<EmbedResult> {
    let spec = assets::spec(model)?;
    if texts.is_empty() {
        return Ok(EmbedResult {
            vectors: Vec::new(),
            truncated_count: 0,
            truncated_indices: Vec::new(),
        });
    }
    ensure!(
        texts.len() <= 128
            && texts
                .iter()
                .all(|s| !s.trim().is_empty() && s.len() <= 65536),
        "待向量化的内容为空或过长"
    );
    let stamp = assets::stamp(root, model, &spec)
        .context("本地模型文件缺失或不完整，请先下载或导入模型")?;
    let mut cache = CACHE
        .lock()
        .map_err(|_| anyhow::anyhow!("本地推理服务不可用"))?;
    if cache.as_ref().is_none_or(|c| c.stamp != stamp) {
        let was_empty = cache.take().is_none();
        let mut graph = Vec::with_capacity(spec.assets[0].bytes as usize);
        let mut tokenizer = Vec::with_capacity(spec.assets[1].bytes as usize);
        assets::verified(&stamp.dir, spec.assets[0], &mut graph)?;
        assets::verified(&stamp.dir, spec.assets[1], &mut tokenizer)?;
        for asset in &spec.assets[2..] {
            assets::verified(&stamp.dir, *asset, std::io::sink())?;
        }
        let runner = Runner::load(&graph, &tokenizer, spec.dimensions, spec.eos)?;
        if was_empty {
            std::thread::Builder::new()
                .name("dj-onnx-idle".into())
                .spawn(release_idle)?;
        }
        *cache = Some(Cached {
            stamp,
            runner,
            last_use: Instant::now(),
        });
    }
    let current = cache.as_mut().context("本地模型未加载")?;
    let res = current.runner.run_with_meta(texts);
    current.last_use = Instant::now();
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Result;
    use assets::{install, Asset};

    #[cfg(windows)]
    #[test]
    fn windows_runtime_runs_an_actual_onnx_graph_offline() -> Result<()> {
        // ONNX IR 9, opset 13. Gather([[1,0],[3,4],[0,1]], input_ids).
        let graph = hex::decode(concat!(
            "08093aa0010a290a01570a09696e7075745f69647312116c6173745f68696464656e5f7374617465",
            "22064761746865721206646a746573742a230803080210014201574a180000803f00000000000040",
            "4000008040000000000000803f5a1c0a09696e7075745f696473120f0a0d080712090a0208010a03",
            "12016e62280a116c6173745f68696464656e5f737461746512130a110801120d0a0208010a031201",
            "6e0a0208024202100d",
        ))?;
        let tokenizer = br#"{"version":"1.0","pre_tokenizer":{"type":"Whitespace"},"model":{"type":"WordLevel","vocab":{"[UNK]":0,"alpha":1,"beta":2},"unk_token":"[UNK]"}}"#;
        let mut runner = Runner::load(&graph, tokenizer, 2, None)?;
        let rows = runner.run(&["alpha beta".into(), "beta".into()])?;
        assert_eq!(rows, vec![vec![0.6, 0.8], vec![0., 1.]]);
        let mut last = Runner::load(&graph, tokenizer, 2, Some(2))?;
        let meta = last.run_with_meta(&["alpha ".repeat(800), "alpha beta".into()])?;
        assert_eq!(meta.vectors, vec![vec![0., 1.]; 2]);
        assert_eq!(meta.truncated_count, 1);
        assert_eq!(meta.truncated_indices, vec![0]);
        assert!(Runner::load(&graph, tokenizer, 3, None)?
            .run(&["alpha".into()])
            .is_err());
        Ok(())
    }

    #[test]
    fn import_stages_only_digest_verified_bytes_and_preserves_previous_data() -> Result<()> {
        let root = tempfile::tempdir()?;
        let source = tempfile::tempdir()?;
        let file = "onnx/model_quantized.onnx";
        let asset = Asset {
            path: file,
            bytes: 3,
            sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        };
        std::fs::create_dir(source.path().join("onnx"))?;
        std::fs::write(source.path().join(file), b"abc")?;
        std::fs::write(source.path().join("unrelated.dll"), b"unused")?;
        let destination = root.path().join("profile");
        install(&destination, source.path(), &[asset])?;
        assert!(!destination.join("unrelated.dll").exists());
        std::fs::write(source.path().join(file), b"123")?;
        assert!(install(&destination, source.path(), &[asset]).is_err());
        assert_eq!(std::fs::read(destination.join(file))?, b"abc");
        Ok(())
    }

    #[test]
    fn supported_downloads_are_bounded_and_offline_selection_fails_closed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        for (model, repo, size) in [
            ("bge-base-zh-v1.5", "Xenova/bge-base-zh-v1.5", 102_868_746),
            ("bge-m3", "Xenova/bge-m3", 569_694_530),
            (
                "qwen3-embedding-0.6b",
                "onnx-community/Qwen3-Embedding-0.6B-ONNX",
                613_527_631,
            ),
        ] {
            let downloads = files(model)?;
            assert_eq!(downloads.len(), 4);
            assert!(downloads
                .iter()
                .any(|(name, _, bytes)| name == "onnx/model_quantized.onnx" && *bytes == size));
            for (name, url, _) in downloads {
                assert_eq!(
                    url,
                    format!("https://huggingface.co/{repo}/resolve/main/{name}")
                );
            }
            assert!(!is_ready(dir.path(), model));
            assert!(embed(dir.path(), model, &["知识".into()]).is_err());
            assert!(import_model(dir.path(), model, dir.path()).is_err());
            assert!(!is_ready(dir.path(), model));
        }
        assert!(files("../bad").is_err());
        assert!(import_model(dir.path(), "../bad", dir.path()).is_err());
        Ok(())
    }

    #[test]
    fn matching_file_sizes_do_not_establish_model_readiness() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let id = "bge-base-zh-v1.5";
        let path = temp.path().join("models").join(id);
        std::fs::create_dir_all(path.join("onnx"))?;
        for (name, _, size) in files(id)? {
            std::fs::File::create(path.join(name))?.set_len(size)?;
        }
        assert!(!is_ready(temp.path(), id));
        Ok(())
    }
}
