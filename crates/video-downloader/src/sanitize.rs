use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};

fn is_reserved_device_name(stem: &str) -> bool {
    let lower = stem.to_ascii_lowercase();
    matches!(lower.as_str(), "con" | "prn" | "aux" | "nul")
        || ((lower.starts_with("com") || lower.starts_with("lpt"))
            && lower.len() == 4
            && lower.as_bytes()[3].is_ascii_digit()
            && lower.as_bytes()[3] != b'0')
}

pub fn sanitize_filename(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        if matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || ch.is_control() {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_end_matches(['.', ' ']);
    let mut truncated: String = trimmed.chars().take(180).collect();
    truncated = truncated.trim_end_matches(['.', ' ']).to_string();
    if truncated.is_empty() || is_reserved_device_name(&truncated) {
        if truncated.is_empty() {
            return "video".to_string();
        }
        return format!("_{truncated}");
    }
    truncated
}

pub fn validate_output_filename(filename: &str, allowed_exts: &[&str]) -> Result<()> {
    let filename = filename.trim();
    ensure!(
        !filename.is_empty() && filename.chars().count() <= 240,
        "无效的下载文件名"
    );
    ensure!(
        !filename.ends_with('.') && !filename.ends_with(' '),
        "无效的下载文件名"
    );
    ensure!(
        !filename.chars().any(|c| matches!(
            c,
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'
        ) || c.is_control()),
        "无效的下载文件名"
    );
    let stem = filename.split('.').next().unwrap_or("");
    ensure!(!is_reserved_device_name(stem), "无效的下载文件名");
    let ext = Path::new(filename)
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    ensure!(
        allowed_exts
            .iter()
            .any(|allowed| *allowed == "*" || *allowed == ext),
        "不支持的下载文件格式: .{ext}"
    );
    Ok(())
}

pub fn next_available_path(dir: &Path, filename: &str) -> Result<(PathBuf, String)> {
    validate_output_filename(filename, &["mp4", "m4s", "flv", "*"])?;
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return Ok((candidate, filename.to_string()));
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("无效文件名")?;
    let ext = path
        .extension()
        .and_then(|s| s.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    for i in 1..=9999u32 {
        let next_name = format!("{stem} ({i}){ext}");
        let next = dir.join(&next_name);
        if !next.exists() {
            return Ok((next, next_name));
        }
    }
    anyhow::bail!("该目录包含过多同名文件")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_and_validate_filenames() {
        assert_eq!(
            sanitize_filename("a/b\\c:d*e?f\"g<h>i|j. "),
            "a_b_c_d_e_f_g_h_i_j"
        );
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("   ...  "), "video");
        assert!(validate_output_filename("demo.mp4", &["mp4", "m4s", "flv"]).is_ok());
        assert!(validate_output_filename("con.mp4", &["mp4"]).is_err());
        assert!(validate_output_filename("bad.exe", &["mp4", "m4s", "flv"]).is_err());
        assert!(validate_output_filename("bad.. ", &["mp4"]).is_err());
    }

    #[test]
    fn next_available_avoids_overwrite() {
        let dir = tempfile::tempdir().unwrap();
        let (p0, n0) = next_available_path(dir.path(), "clip.mp4").unwrap();
        assert_eq!(n0, "clip.mp4");
        std::fs::write(&p0, b"1").unwrap();
        let (p1, n1) = next_available_path(dir.path(), "clip.mp4").unwrap();
        assert_eq!(n1, "clip (1).mp4");
        assert_ne!(p0, p1);
    }
}
