use anyhow::{ensure, Context, Result};
use std::{
    fs::File,
    io::{Read, Seek},
    path::Path,
};

pub(super) fn install(root: &Path, source: &Path, model: &str) -> Result<()> {
    let mut pins = crate::session::pinned_local(source, true)?;
    let file = pins.pop().context("无法打开离线模型压缩包")?;
    let dir = tempfile::tempdir_in(root)?;
    crate::progress::report_progress(format!("正在解压离线模型 {model}…"), 0);
    extract(file, dir.path(), &dj_embeddings::files(model)?)?;
    crate::progress::check()?;
    crate::progress::report_progress(format!("正在校验并导入本地模型 {model}…"), 98);
    dj_embeddings::import_model(root, model, dir.path())
}
fn extract(input: impl Read + Seek, dest: &Path, files: &[(String, String, u64)]) -> Result<()> {
    let mut zip = zip::ZipArchive::new(input).context("请使用 ZIP 格式的离线模型")?;
    ensure!(zip.len() <= 10000, "压缩包条目太多");
    let total_all: u64 = files.iter().map(|(_, _, len)| *len).sum();
    let mut done_all = 0u64;
    let mut last_report = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut prefix = None;
    let mut seen = std::collections::HashSet::new();
    for i in 0..zip.len() {
        crate::progress::check()?;
        let file = zip.by_index(i)?;
        let name = file.name();
        ensure!(
            !name.contains(['\\', ':'])
                && !name.starts_with('/')
                && !name.split('/').any(|part| part == "..")
                && !file.is_symlink(),
            "ZIP 路径无效"
        );
        if file.is_dir() {
            continue;
        }
        let Some((path, _, len)) = files
            .iter()
            .find(|(path, _, _)| name == path || name.ends_with(&format!("/{path}")))
        else {
            continue;
        };
        let parent = &name[..name.len() - path.len()];
        ensure!(
            prefix.get_or_insert_with(|| parent.to_owned()) == parent && seen.insert(path.as_str()),
            "请选择仅包含一个模型的 ZIP"
        );
        ensure!(file.size() == *len, "模型文件长度不符");
        // Only use a built-in path from the signed-in-code model specification.
        let dest = dest.join(path);
        std::fs::create_dir_all(dest.parent().context("目录无效")?)?;
        let mut output = File::create_new(dest)?;
        let mut data = file.take(*len + 1);
        let mut count = 0;
        while count < *len {
            crate::progress::check()?;
            let n = std::io::copy(&mut (&mut data).take(1 << 20), &mut output)?;
            ensure!(n > 0, "模型文件不完整");
            count += n;
            done_all += n;
            if last_report.elapsed().as_millis() >= 200 || done_all == total_all {
                last_report = std::time::Instant::now();
                let pct = if total_all > 0 {
                    ((done_all * 95) / total_all).min(95) as u8
                } else {
                    0
                };
                crate::progress::report_progress(
                    format!(
                        "正在解压离线模型（{path}）· {:.1} / {:.1} MiB",
                        done_all as f64 / (1024.0 * 1024.0),
                        total_all as f64 / (1024.0 * 1024.0),
                    ),
                    pct,
                );
            }
        }
        ensure!(count == *len && data.read(&mut [0])? == 0, "模型大小无效");
    }
    ensure!(seen.len() == files.len(), "缺少模型文件");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    fn fixture(names: &[&str]) -> Result<std::io::Cursor<Vec<u8>>> {
        let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for n in names {
            z.start_file(*n, zip::write::SimpleFileOptions::default())?;
            z.write_all(b"abc")?;
        }
        let mut buf = z.finish()?;
        buf.set_position(0);
        Ok(buf)
    }
    #[test]
    fn zip_extracts_only_the_exact_whitelist_and_sizes() -> Result<()> {
        let root = tempfile::tempdir()?;
        let files = vec![
            ("config.json".into(), String::new(), 3),
            ("onnx/file".into(), String::new(), 3),
        ];
        extract(
            fixture(&["b/config.json", "b/onnx/file", "b/other"])?,
            root.path(),
            &files,
        )?;
        assert_eq!(std::fs::read(root.path().join("onnx/file"))?, b"abc");
        assert!(!root.path().join("other").exists());
        for names in [
            vec!["../config.json", "onnx/file"],
            vec!["config.json", "b/onnx/file"],
            vec!["a/config.json", "b/config.json", "a/onnx/file"],
            vec!["only"],
        ] {
            let tmp = tempfile::tempdir()?;
            assert!(extract(fixture(&names)?, tmp.path(), &files).is_err());
        }
        let tmp = tempfile::tempdir()?;
        assert!(extract(
            fixture(&["config.json"])?,
            tmp.path(),
            &[("config.json".into(), "".into(), 2)]
        )
        .is_err());
        Ok(())
    }
}
