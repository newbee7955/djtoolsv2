use super::*;
use dj_studio::capture::Candidate;
use std::{
    collections::{HashSet, VecDeque},
    fs::{self, File},
    io::{Read, Seek},
    os::windows::fs::MetadataExt,
};

const SKIP: &[&str] = &[
    "node_modules",
    ".git",
    ".kb",
    "dist",
    "build",
    "out",
    "target",
    "__pycache__",
    ".venv",
    "$recycle.bin",
    "system volume information",
    ".ssh",
    "appdata",
    ".codex",
    ".claude",
];
const FORMATS:&str="txt md markdown json jsonl csv tsv xml yaml yml toml ini log js jsx ts tsx mjs cjs py java go rs c cpp h hpp cs rb php sh ps1 sql html htm css scss vue svelte pdf docx xlsx xls xlsb pptx png jpg jpeg webp gif bmp rtf odt ods odp rst";
#[derive(Default, Clone, Copy)]
pub(super) struct SkipStats {
    pub limit: usize,
    pub unsafe_path: usize,
    pub hidden_or_link: usize,
    pub ignored_dir: usize,
    pub blocked_ext: usize,
    pub unreadable: usize,
}
impl SkipStats {
    pub(super) fn summary(&self) -> String {
        let mut parts = Vec::new();
        for (label, n) in [
            ("达上限", self.limit),
            ("受限路径", self.unsafe_path),
            ("隐藏或链接", self.hidden_or_link),
            ("忽略目录", self.ignored_dir),
            ("禁收扩展名", self.blocked_ext),
            ("不可读取", self.unreadable),
        ] {
            if n > 0 {
                parts.push(format!("{label} {n}"));
            }
        }
        parts.join("、")
    }
}
pub(super) fn image(ext: &str) -> bool {
    matches!(ext, "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp")
}
pub(in crate::studio) struct Scan {
    pub(super) token: u64,
    pub(super) files: Vec<Entry>,
    pub(super) skipped: usize,
    pub(super) skip_reasons: SkipStats,
    pub(super) preview: Option<preview::Trial>,
}
#[derive(Clone)]
pub(super) struct Entry {
    pub path: PathBuf,
    pub card: Candidate,
    pub job: Option<i64>,
    pub hash: String,
    pub ext: String,
    pub link_only: bool,
}
fn digest(f: &mut File) -> Result<String> {
    if f.metadata()?.len() > 104_857_600 {
        let m = f.metadata()?;
        // Unified metadata digest format matching sources/local.rs:reference_fingerprint.
        return Ok(format!(
            "metadata:{}:{}",
            m.creation_time(),
            m.last_write_time()
        ));
    }
    let mut sha = Sha256::new();
    let size = std::io::copy(&mut f.take(104_857_601), &mut sha)?;
    ensure!(size <= 104_857_600, "单个文件超过 100 MiB");
    f.rewind()?;
    Ok(hex::encode(sha.finalize()))
}
impl Entry {
    pub fn check(&self) -> Result<File> {
        safe_source(&self.path)?;
        let mut f = session::pinned_local(&self.path, true)?
            .pop()
            .context("文件不可用")?;
        ensure!(self.hash == digest(&mut f)?, "预览后内容已变化，请重新选择");
        Ok(f)
    }
}
impl Default for Scan {
    fn default() -> Self {
        Self {
            token: rand::random::<u64>() | 1,
            files: vec![],
            skipped: 0,
            skip_reasons: SkipStats::default(),
            preview: None,
        }
    }
}
impl Scan {
    // A cloned library can share revision IDs, never the instance's nonce.
    pub(in crate::studio) fn matches(&self, token: u64) -> bool {
        token != 0 && token == self.token
    }
    pub(super) fn collect(&mut self, home: &Path, paths: Vec<String>) -> Result<api::Queued> {
        let (next, selection) = self.prepare(home, paths)?;
        *self = next;
        Ok(selection)
    }
    // Keep the active token, trial and candidates intact until discovery and
    // duplicate lookup have both succeeded. Never clone a trial or its grants.
    pub(super) fn prepare(&self, home: &Path, paths: Vec<String>) -> Result<(Self, api::Queued)> {
        crate::progress::check()?;
        let db = database(home)?;
        let mut next = Self::default();
        if self
            .files
            .iter()
            .any(|e| !e.card.blocked && !e.card.duplicate)
        {
            // Match path components, so retrying "docs" never removes "docs2".
            let roots = paths
                .iter()
                .filter(|p| !p.is_empty())
                .map(|p| PathBuf::from(p.to_lowercase()))
                .collect::<Vec<_>>();
            next.files.extend(
                self.files
                    .iter()
                    .filter(|e| {
                        let path = PathBuf::from(e.path.to_string_lossy().to_lowercase());
                        !roots.iter().any(|root| path.starts_with(root))
                    })
                    .cloned(),
            );
        }
        ensure!(
            next.files.len() + paths.len() <= 200 || next.files.is_empty(),
            "预览最多保留 200 个文件，请处理或清空已有预览后重试"
        );
        let start = next.files.len();
        let selection = next.discover(home, paths)?;
        // A pending duplicate cannot claim a hash ahead of the file the user
        // just chose. Persisted receipts still take precedence over every row.
        let mut hashes = HashSet::new();
        let mut stored = db.prepare(
            "SELECT EXISTS(SELECT 1 FROM capture_log l JOIN entries e
            ON e.id=l.entry WHERE l.hash=? AND NOT e.trashed AND l.done=1)",
        )?;
        let (previous, current) = next.files.split_at_mut(start);
        for e in current
            .iter_mut()
            .chain(previous)
            .filter(|e| !e.card.blocked)
        {
            crate::progress::check()?;
            let duplicate = !hashes.insert(e.hash.clone())
                || stored.query_row([&e.hash], |r| r.get::<_, bool>(0))?;
            e.card.duplicate = duplicate;
            e.card.status = if duplicate {
                "重复内容"
            } else if e.link_only {
                "超限或不支持解析 · 仅保留引用"
            } else if e.card.image {
                "图片 · 本地 OCR"
            } else {
                "可收录"
            }
            .into();
        }
        crate::progress::check()?;
        Ok((next, selection))
    }
    fn discover(&mut self, home: &Path, paths: Vec<String>) -> Result<api::Queued> {
        let start = self.files.len();
        let mut single_file = paths.len() == 1;
        let mut seen = self
            .files
            .iter()
            .map(|x| x.path.to_string_lossy().to_lowercase())
            .collect::<HashSet<_>>();
        let mut queue = VecDeque::from(paths.into_iter().map(PathBuf::from).collect::<Vec<_>>());
        let mut walked = 0;
        let mut bytes = 0;
        let mut last_report = std::time::Instant::now() - std::time::Duration::from_secs(1);
        while let Some(p) = queue.pop_front() {
            crate::progress::check()?;
            walked += 1;
            if last_report.elapsed().as_millis() >= 200 {
                last_report = std::time::Instant::now();
                crate::progress::report(&format!(
                    "正在扫描本地文件（已发现 {} 个，已遍历 {walked} 项）…",
                    self.files.len()
                ));
            }
            if self.files.len() >= 200 || walked > 10000 || bytes > 1_073_741_824 {
                let rest = queue.len() + 1;
                self.skipped += rest;
                self.skip_reasons.limit += rest;
                break;
            }
            if !seen.insert(p.to_string_lossy().to_lowercase()) {
                continue;
            }
            if p.starts_with(home)
                || p.to_str()
                    .and_then(|s| session::local_file(s).ok())
                    .is_none()
                || safe_source(&p.join("check")).is_err()
            {
                self.skipped += 1;
                self.skip_reasons.unsafe_path += 1;
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&p) else {
                self.skipped += 1;
                self.skip_reasons.unreadable += 1;
                continue;
            };
            if meta.file_attributes() & (0x400 | 0x2 | 0x4) != 0
                || p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                self.skipped += 1;
                self.skip_reasons.hidden_or_link += 1;
                continue;
            }
            if meta.is_dir() {
                // Even a directory with just one eligible child is a batch.
                single_file = false;
                let name = p
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase();
                if SKIP.contains(&name.as_str())
                    || p.join(".doujiao2-library").exists()
                    || p.join(".kb").exists()
                {
                    self.skipped += 1;
                    self.skip_reasons.ignored_dir += 1;
                    continue;
                }
                let Ok(_hold) = session::pinned_local(&p.join("probe"), false) else {
                    self.skipped += 1;
                    self.skip_reasons.unsafe_path += 1;
                    continue;
                };
                if let Ok(children) = fs::read_dir(&p) {
                    let mut children = children
                        .take(10001usize.saturating_sub(queue.len()))
                        .flatten()
                        .map(|e| e.path())
                        .collect::<Vec<_>>();
                    children.sort();
                    queue.extend(children);
                } else {
                    self.skipped += 1;
                    self.skip_reasons.unreadable += 1;
                }
                continue;
            }
            let ext = p
                .extension()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            if matches!(
                ext.as_str(),
                "exe"
                    | "dll"
                    | "lnk"
                    | "url"
                    | "scr"
                    | "com"
                    | "msi"
                    | "bat"
                    | "cmd"
                    | "pfx"
                    | "key"
                    | "pem"
                    | "env"
            ) {
                self.skipped += 1;
                self.skip_reasons.blocked_ext += 1;
                continue;
            }
            let blocked = meta.len() == 0;
            let link_only =
                meta.len() > 104_857_600 || !FORMATS.split_ascii_whitespace().any(|k| k == ext);
            let hash = if blocked {
                String::new()
            } else {
                let Ok(mut f) =
                    session::pinned_local(&p, true).and_then(|mut v| v.pop().context("无法读取"))
                else {
                    self.skipped += 1;
                    self.skip_reasons.unreadable += 1;
                    continue;
                };
                if meta.len() <= 104_857_600 {
                    bytes += meta.len();
                }
                let Ok(hash) = digest(&mut f) else {
                    self.skipped += 1;
                    self.skip_reasons.unreadable += 1;
                    continue;
                };
                hash
            };
            let card = Candidate {
                name: p.to_string_lossy().into(),
                size: meta.len(),
                status: if blocked {
                    "空文件".into()
                } else {
                    String::new()
                },
                duplicate: false,
                image: !link_only && image(&ext),
                blocked,
            };
            self.files.push(Entry {
                link_only,
                job: None,
                path: p,
                card,
                ext,
                hash,
            })
        }
        Ok(if single_file && self.files.len() == start + 1 {
            api::Queued::File(start)
        } else {
            api::Queued::Batch { start }
        })
    }
}
