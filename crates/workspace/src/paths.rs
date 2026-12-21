use anyhow::{Context, Result, ensure};
use std::path::{Component, Path};
pub fn text(name: &str) -> bool {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e)
        .unwrap_or("")
        .to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "md" | "mdx"
            | "markdown"
            | "mdown"
            | "mkd"
            | "txt"
            | "text"
            | "rst"
            | "org"
            | "adoc"
            | "json"
            | "jsonl"
            | "jsonc"
            | "csv"
            | "tsv"
            | "toml"
            | "ini"
            | "yaml"
            | "yml"
            | "xml"
            | "log"
            | "conf"
            | "cfg"
            | "html"
            | "htm"
            | "css"
            | "sql"
            | "tex"
            | "srt"
            | "vtt"
            | "rs"
            | "java"
            | "py"
            | "cpp"
            | "h"
            | "c"
            | "go"
            | "ts"
            | "tsx"
            | "jsx"
            | "vue"
            | "kt"
            | "swift"
            | "cs"
            | "rb"
            | "diff"
            | "patch"
    ) || matches!(
        name.rsplit('/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str(),
        "readme" | "license" | "changelog" | "authors"
    )
}
pub fn allowed_file(name: &str) -> bool {
    text(name)
        || matches!(
            name.rsplit('.')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase()
                .as_str(),
            "png"
                | "jpg"
                | "jpeg"
                | "webp"
                | "avif"
                | "heic"
                | "gif"
                | "bmp"
                | "svg"
                | "ico"
                | "tiff"
                | "pdf"
                | "doc"
                | "docx"
                | "xls"
                | "xlsx"
                | "ppt"
                | "pptx"
                | "epub"
                | "odt"
                | "rtf"
                | "ods"
                | "zip"
                | "7z"
                | "rar"
                | "tar"
                | "gz"
                | "flac"
                | "ogg"
                | "opus"
                | "aac"
                | "mp3"
                | "wav"
                | "m4a"
                | "webm"
                | "mp4"
                | "avi"
                | "mkv"
                | "mov"
                | "bin"
        )
}
fn name_ok(name: &str) -> bool {
    let lower = name.to_lowercase();
    let stem = lower.split('.').next().unwrap_or("").trim_end();
    !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.ends_with([' ', '.'])
        && !name
            .chars()
            .any(|c| c.is_control() || r#"/\:*?"<>|~"#.contains(c))
        && !matches!(
            stem,
            "nul" | "con" | "aux" | "prn" | "conin$" | "conout$" | "clock$"
        )
        && !["com", "lpt"].iter().any(|p| {
            stem.strip_prefix(p)
                .is_some_and(|t| t.chars().count() == 1 && "0123456789¹²³".contains(t))
        })
        && !["doujiao", "doujiao2", "djtools", "豆角"]
            .iter()
            .any(|token| lower == *token || lower.starts_with(&format!("{token}-")))
        && !matches!(
            lower.as_str(),
            "windows"
                | "program files"
                | "program files (x86)"
                | "programdata"
                | "system volume information"
                | "system32"
                | "syswow64"
                | "startup"
                | "$recycle.bin"
                | "appdata"
                | "ntuser.dat"
                | "desktop.ini"
                | "autorun.inf"
                | "kb-config.json"
        )
}
pub fn validate(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 1024
            && id.split('/').count() <= 40
            && id.split('/').all(name_ok),
        "无效或受保护的文件名"
    );
    Ok(())
}
pub fn parent(id: &str) -> &str {
    id.rsplit_once('/').map(|p| p.0).unwrap_or("")
}
pub fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.into()
    } else {
        format!("{dir}/{name}")
    }
}
pub fn under(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|s| s.starts_with('/'))
}
pub fn external_lexical(path: &Path, profile: &Path) -> Result<()> {
    ensure!(
        path.is_absolute() && path.to_str().is_some(),
        "仅支持本地绝对路径"
    );
    #[cfg(windows)]
    {
        use std::path::Prefix;
        ensure!(
            matches!(path.components().next(),Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_))),
            "拒绝设备及网络路径"
        );
    }
    let mut count = 0;
    let mut cursor = path.components();
    while let Some(c) = cursor.next() {
        match c {
            Component::Normal(s) => {
                count += 1;
                if s.eq_ignore_ascii_case("AppData")
                    && cursor
                        .as_path()
                        .to_string_lossy()
                        .replace('\\', "/")
                        .to_lowercase()
                        .starts_with("local/temp/")
                {
                    continue;
                }
                ensure!(
                    s.to_str().is_some_and(|s| s.starts_with(".tmp")
                        && s.chars().skip(4).all(|c| c.is_ascii_alphanumeric()))
                        || name_ok(s.to_str().context("路径编码不支持")?),
                    "不能访问此系统目录、旧版配置或受保护路径"
                );
            }
            Component::RootDir | Component::Prefix(_) => (),
            _ => anyhow::bail!("非法路径"),
        }
    }
    let key = |p: &Path| {
        format!(
            "{}/",
            p.to_string_lossy()
                .replace('\\', "/")
                .trim_end_matches('/')
                .to_lowercase()
        )
    };
    let a = key(path);
    let b = key(profile);
    ensure!(
        count > 0 && !a.starts_with(&b) && !b.starts_with(&a),
        "拒绝卷根目录或配置目录"
    );
    Ok(())
}
pub fn external(path: &Path, profile: &Path) -> Result<()> {
    external_lexical(path, profile)?;
    ensure!(
        !path
            .ancestors()
            .any(|p| p.join(".kb").join("kb.json").is_file()),
        "不能使用 1.x 知识库目录"
    );
    Ok(())
}
pub fn valid_token(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn validate_profile(profile: &Path) -> Result<()> {
    for part in profile.components() {
        if let Component::Normal(raw) = part {
            let name = raw.to_string_lossy().to_lowercase();
            if name == "doujiao2" {
                break;
            }
            ensure!(
                !["doujiao", "djtools", "豆角"]
                    .iter()
                    .any(|old| name == *old || name.starts_with(&format!("{old}-"))),
                "请使用独立的 2.0 配置目录"
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_lexical_validates_without_touching_disk() {
        let profile = Path::new(r"C:\Users\demo\Doujiao2\profile");
        // Non-existent path on a normal drive letter passes lexical check without I/O.
        assert!(external_lexical(Path::new(r"Z:\nonexistent-smb-share\photos"), profile).is_ok());
        // Profile overlap rejected.
        assert!(external_lexical(profile, profile).is_err());
        assert!(external_lexical(&profile.join("sub"), profile).is_err());
        // UNC / non-disk path rejected.
        assert!(external_lexical(Path::new(r"\\server\share\photos"), profile).is_err());
    }
}
