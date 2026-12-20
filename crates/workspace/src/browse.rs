use super::*;
use std::collections::{BTreeSet, VecDeque};

const MAX_ENTRIES: usize = 1000;
const SCAN_LIMIT: usize = 10_000;
impl Workspace {
    pub(super) fn blank(&self, dir: &str) -> View {
        View {
            root: self.root.to_string_lossy().into_owned(),
            root_id: self.root_id.clone(),
            dir: dir.into(),
            read_only: self.read_only,
            recent: self
                .state
                .recent
                .iter()
                .filter(|s| validate(s).is_ok())
                .cloned()
                .collect(),
            favorites: self
                .state
                .favorites
                .iter()
                .filter(|s| validate(s).is_ok())
                .cloned()
                .collect(),
            drafts: self
                .state
                .drafts
                .keys()
                .filter(|s| validate(s).is_ok())
                .cloned()
                .collect(),
            trash: self.state.trash.clone(),
            ..Default::default()
        }
    }
    pub(super) fn view(&self, dir: &str, doc: Option<Document>) -> Result<View> {
        let mut v = self.blank(dir);
        v.doc = doc;
        v.truncated = self.walk(dir, false, |e| {
            if v.entries.len() >= MAX_ENTRIES {
                return Ok(false);
            }
            v.entries.push(e);
            Ok(true)
        })?;
        v.entries
            .sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase()));
        bounded(v)
    }
    /// Collect a bounded snapshot once so page navigation cannot reorder
    /// entries under an existing row selection.
    pub fn scan(&self, dir: &str) -> Result<(Vec<FileEntry>, bool)> {
        let mut entries = Vec::new();
        let partial = self.walk(dir, true, |e| {
            entries.push(e);
            Ok(true)
        })?;
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        Ok((entries, partial))
    }
    pub fn read_large_text(&self, path: &str) -> Result<Option<String>> {
        if !paths::text(path) {
            return Ok(None);
        }
        let bytes =
            disk::read(&self.path(path)?, 2 * 1024 * 1024).context("只读预览上限为 2 MiB")?;
        let text = String::from_utf8(bytes).context("仅可预览 UTF-8 文本")?;
        ensure!(!text.contains('\0'), "不支持二进制内容");
        Ok(Some(text))
    }
    fn walk(
        &self,
        dir: &str,
        recurse: bool,
        mut callback: impl FnMut(FileEntry) -> Result<bool>,
    ) -> Result<bool> {
        let mut todo = VecDeque::from([dir.to_string()]);
        let mut seen = 0;
        let mut skipped = false;
        while let Some(current) = todo.pop_front() {
            let path = if current.is_empty() {
                self.root.clone()
            } else {
                self.path(&current)?
            };
            let pin = Pin::new(&path, false);
            if pin.is_err() && current != dir {
                skipped = true;
                continue;
            }
            let pin = pin?;
            let files = fs::read_dir(&path);
            if files.is_err() && current != dir {
                skipped = true;
                continue;
            }
            for item in files? {
                seen += 1;
                if seen > SCAN_LIMIT {
                    return Ok(true);
                }
                let Ok(item) = item else {
                    skipped = true;
                    continue;
                };
                let Ok(name) = item.file_name().into_string() else {
                    continue;
                };
                let id = join(&current, &name);
                if validate(&id).is_err() {
                    continue;
                }
                let Ok(m) = item.metadata() else {
                    skipped = true;
                    continue;
                };
                if !m.is_file() && !m.is_dir() {
                    continue;
                }
                if pin.check_entry(&item, m.is_dir()).is_err() {
                    skipped = true;
                    continue;
                }
                if m.is_dir() && recurse {
                    todo.push_back(id.clone())
                }
                let e = FileEntry {
                    is_dir: m.is_dir(),
                    is_text: m.is_file() && paths::text(&id) && m.len() <= MAX_TEXT_BYTES as u64,
                    path: id,
                    name,
                    size: m.len(),
                    modified: m.modified().map(millis).unwrap_or(0),
                    snippet: String::new(),
                };
                if !callback(e)? {
                    return Ok(true);
                }
            }
        }
        Ok(skipped)
    }
    pub(super) fn search(&self, query: &str) -> Result<View> {
        let key = query.trim().to_lowercase();
        ensure!(!key.is_empty() && key.len() <= 1024, "请输入有效的搜索词");
        let mut v = self.blank("");
        let mut bytes = 0;
        v.truncated = self.walk("", true, |mut e| {
            if v.entries.len() >= MAX_ENTRIES || bytes > 64 * 1024 * 1024 {
                return Ok(false);
            }
            if e.is_text {
                bytes += e.size;
                if let Ok(doc) = self.read(&e.path) {
                    let text = doc.text.to_lowercase();
                    if let Some(pos) = text.find(&key) {
                        let first = text[..pos].char_indices().rev().nth(28).map_or(0, |t| t.0);
                        e.snippet = text[first..]
                            .chars()
                            .take(160)
                            .collect::<String>()
                            .replace(['\r', '\n'], " ");
                    }
                }
            }
            if !e.snippet.is_empty() || e.name.to_lowercase().contains(&key) {
                v.entries.push(e);
            }
            Ok(true)
        })?;
        bounded(v)
    }
    /// Explicitly chosen paths only. An empty *id* deliberately selects the root.
    /// Drafts are kept out of batch imports, including the optional draft field.
    pub fn documents(&self, paths: &[String]) -> Result<Vec<Document>> {
        ensure!(
            !paths.is_empty() && paths.len() <= 512,
            "请选择 1 至 512 个文件或目录"
        );
        let mut ids = BTreeSet::new();
        for id in paths {
            let path = if id.is_empty() {
                self.root.clone()
            } else {
                self.path(id)?
            };
            let _pin = Pin::new(path.parent().context("缺少父目录")?, false)?;
            if fs::symlink_metadata(&path)?.is_dir() {
                let partial = self.walk(id, true, |e| {
                    if e.is_text {
                        ids.insert(e.path);
                    }
                    Ok(ids.len() <= 512)
                })?;
                ensure!(!partial, "可读取的文件过多或有文件被占用，请缩小选择范围");
            } else {
                ensure!(paths::text(id), "请选择支持的文本文件");
                ids.insert(id.clone());
            }
        }
        let mut out = Vec::new();
        let mut bytes = 0;
        for path in ids {
            let mut doc = self.read(&path)?;
            bytes += doc.text.len();
            ensure!(bytes <= 8 * 1024 * 1024, "本次文档超过 8 MiB，请分批选择");
            doc.draft = None;
            out.push(doc);
        }
        ensure!(!out.is_empty(), "未找到可导入的文本文件");
        Ok(out)
    }
}
