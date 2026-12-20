//! A small, offline Git reader. It accepts only loose, verified SHA-1 objects,
//! never executes Git, reads user configuration, follows alternates or applies
//! hooks, attributes, filters or external diff programs.
use super::*;
use flate2::read::ZlibDecoder;
use sha1::Sha1;
use std::io::Read;

fn oid(id: &str) -> Result<&str> {
    ensure!(
        id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "无效 Git 对象编号"
    );
    Ok(id)
}

struct Git {
    dir: PathBuf,
    remaining: usize,
}
impl Git {
    fn head(&self) -> Result<(String, String)> {
        let raw = String::from_utf8(disk::read(&self.dir.join("HEAD"), 1024)?)?;
        let Some(reference) = raw.trim().strip_prefix("ref: ") else {
            return Ok(("HEAD".into(), oid(raw.trim())?.into()));
        };
        let name = reference
            .strip_prefix("refs/heads/")
            .context("Git HEAD 指向不支持的引用")?;
        validate(name)?;
        let commit = String::from_utf8(
            disk::read(&self.dir.join(reference), 128).context("无本地分支记录或分支已打包")?,
        )?;
        Ok((name.into(), oid(commit.trim())?.into()))
    }
    fn object(&mut self, id: &str, kind: &str) -> Result<Vec<u8>> {
        oid(id)?;
        let path = self.dir.join("objects").join(&id[..2]).join(&id[2..]);
        let limit = self.remaining.min(2 * 1024 * 1024);
        let compressed = disk::read(&path, limit)
            .context("仅支持本地松散 Git 对象，打包对象或缺失记录不可读")?;
        let mut raw = Vec::new();
        ZlibDecoder::new(compressed.as_slice())
            .take(limit as u64 + 1)
            .read_to_end(&mut raw)?;
        ensure!(
            raw.len() <= limit && hex::encode(Sha1::digest(&raw)) == id,
            "Git 对象过大或内容不匹配"
        );
        self.remaining -= raw.len();
        let (header, data) = split(&raw, 0)?;
        ensure!(
            header == format!("{kind} {}", data.len()).as_bytes(),
            "Git 对象类型不符合预期"
        );
        Ok(data.to_vec())
    }
    fn content(&mut self, tree: &str, path: &str) -> Result<Option<String>> {
        let mut current = tree.to_string();
        for part in path.split('/') {
            let bytes = self.object(&current, "tree")?;
            let mut cursor = bytes.as_slice();
            loop {
                if cursor.is_empty() {
                    return Ok(None);
                }
                let (label, tail) = split(cursor, 0)?;
                let (mode, name) = split(label, b' ')?;
                ensure!(tail.len() >= 20, "Git 目录无效");
                cursor = &tail[20..];
                if name == part.as_bytes() {
                    ensure!(
                        matches!(mode, b"40000" | b"100644" | b"100755"),
                        "拒绝 Git 链接及子模块"
                    );
                    current = hex::encode(&tail[..20]);
                    break;
                }
            }
        }
        let raw = self.object(&current, "blob")?;
        let text = String::from_utf8(raw)?;
        check_text(&text)?;
        Ok(Some(text))
    }
}
fn split(data: &[u8], delimiter: u8) -> Result<(&[u8], &[u8])> {
    let at = data
        .iter()
        .position(|b| *b == delimiter)
        .context("Git 数据格式错误")?;
    Ok((&data[..at], &data[at + 1..]))
}

impl Workspace {
    pub(super) fn git(&self, path: &str) -> Result<View> {
        let doc = self.read(path)?;
        let mut git = Git {
            dir: self.root.join(".git"),
            remaining: 16 * 1024 * 1024,
        };
        let (branch, head) = git.head().context("工作区根目录缺少可读取的 Git HEAD")?;
        let mut id = head;
        let mut log = String::new();
        let mut base = None;
        for i in 0..20 {
            let bytes = match git.object(&id, "commit") {
                Ok(data) => data,
                Err(_) if i != 0 => {
                    log.push_str("更早的提交不可读取\n");
                    break;
                }
                Err(e) => return Err(e),
            };
            let commit = std::str::from_utf8(&bytes)?;
            let (header, body) = commit.split_once("\n\n").context("无效 Git 提交")?;
            let title = body
                .lines()
                .next()
                .unwrap_or("")
                .chars()
                .filter(|c| !c.is_control())
                .take(140)
                .collect::<String>();
            log.push_str(&format!("{}  {title}\n", &id[..9]));
            if i == 0 {
                let tree = header
                    .lines()
                    .find_map(|s| s.strip_prefix("tree "))
                    .context("Git 提交缺少目录")?;
                base = git.content(tree, path)?;
            }
            let Some(parent) = header.lines().find_map(|s| s.strip_prefix("parent ")) else {
                break;
            };
            id = oid(parent)?.into();
        }
        let status = match &base {
            None => "HEAD 中不存在",
            Some(old) if old == &doc.text => "与 HEAD 相同",
            Some(_) => "相对 HEAD 已修改",
        };
        let changes = diff(base.as_deref().unwrap_or(""), &doc.text);
        let mut v = self.view(parent(path), None)?;
        v.diff = format!("分支 {branch} · {status}\n\n当前分支最近提交\n{log}\n{changes}");
        bounded(v)
    }
}
