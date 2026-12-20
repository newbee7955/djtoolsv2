//! The file browser owns the layout, filters, selection and all file actions.
//! IDs crossing the UI boundary refer to entries of the current revision.
use super::*;
#[path = "../../runtime-service/src/image_copy.rs"]
mod image_copy;
use dj_studio::{
    fs::{FileEntry, Op as F, View},
    Op,
};
use dj_workspace::Workspace;
pub const ID: &str = "file-workspace";
const FILTERS: [&str; 7] = [
    "全部文件",
    "最近打开",
    "我的收藏",
    "恢复草稿",
    "回收站",
    "搜索结果",
    "递归列表",
];
fn preview(bytes: &[u8]) -> Result<(String, String, bool)> {
    use base64::Engine;
    use image::{DynamicImage, ImageDecoder, ImageFormat, ImageReader};
    use std::io::Cursor;
    let mut decoder = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()?
        .into_decoder()?;
    let (width, height) = decoder.dimensions();
    ensure!(
        decoder.total_bytes() <= 128 * 1024 * 1024
            && u64::from(width) * u64::from(height) <= 32_000_000,
        "图片解码尺寸超过限制"
    );
    let exif = decoder.exif_metadata().ok().flatten().unwrap_or_default();
    let date = exif
        .windows(19)
        .find(|s| {
            s.iter().enumerate().all(|(i, c)| match i {
                4 | 7 | 13 | 16 => *c == b':',
                10 => *c == b' ',
                _ => c.is_ascii_digit(),
            })
        })
        .and_then(|s| std::str::from_utf8(s).ok())
        .unwrap_or("");
    let mut img = DynamicImage::from_decoder(decoder)?;
    let mut png = Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png)?;
    let full = png.get_ref().len() <= 6 * 1024 * 1024;
    if !full {
        img = img.thumbnail(960, 960);
        png = Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png)?;
    }
    let info = format!(
        "{width} × {height} · EXIF {} B  {date}  {}",
        exif.len(),
        if full {
            "原始分辨率"
        } else {
            "当前显示缩略图，复制原图保留原始分辨率"
        }
    );
    Ok((
        base64::engine::general_purpose::STANDARD.encode(png.into_inner()),
        info,
        full,
    ))
}

pub struct Model {
    image: Option<(String, bool)>,
    large_text: Option<String>,
    epoch: u64,
    loaded: usize,
    patch_from: usize,
    root: PathBuf,
    files: Workspace,
    data: View,
    rows: Vec<FileEntry>,
    filter: usize,
    selected: Option<usize>,
    edit: Option<(&'static str, String)>,
    notice: String,
}
fn by_index(id: &str, prefix: &str) -> Option<usize> {
    id.strip_prefix(prefix)?.parse().ok()
}
fn stamp(ms: u64) -> String {
    if ms == 0 {
        return String::new();
    }
    chrono::DateTime::from_timestamp((ms / 1000) as i64, 0)
        .map(|t| {
            t.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}
// Keep the location within the two-line API 2 subtitle. Only abbreviate the
// display string. File operations always use the original root and directory.
fn location(profile: &Path, root: &str, dir: &str) -> String {
    let mut path = if Path::new(root) == profile.join("documents") {
        "豆角本地目录".to_owned()
    } else {
        root.trim_end_matches(['\\', '/']).to_owned()
    };
    if !dir.is_empty() {
        path.push_str(" / ");
        path.push_str(&dir.replace('/', " / "));
    }
    if path.chars().count() <= 38 {
        return path;
    }
    let head: String = path.chars().take(9).collect();
    let tail: String = path
        .chars()
        .rev()
        .take(24)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    format!("{head} … {tail}")
}

fn pick(path: Option<String>) -> Result<String> {
    let p = path.context("尚未选择目录或文件")?;
    studio::safe_source(Path::new(&p).join("check").as_path())?;
    Ok(p)
}
impl Model {
    pub fn new(
        root: &Path,
        _dir: &Path,
        _key: VerifyingKey,
        _profile: &str,
        _kill: Interrupt,
    ) -> Result<Self> {
        let mut files = Workspace::open(root)?;
        let mut notice = String::new();
        if let Some(p) = paths(root)?.workspace {
            let p = Path::new(&p);
            if studio::safe_source(&p.join("check"))
                .and_then(|_| dj_workspace::external(p, root))
                .and_then(|_| files.mount_writable(p).map(|_| ()))
                .is_err()
            {
                notice = "自定义工作区不可用，已返回本机目录".into()
            }
        }
        let mut model = Self {
            root: root.to_owned(),
            files,
            image: None,
            large_text: None,
            epoch: 0,
            loaded: 200,
            patch_from: 0,
            data: View::default(),
            rows: vec![],
            filter: 0,
            selected: None,
            edit: None,
            notice,
        };
        model.list(String::new(), 0)?;
        Ok(model)
    }
    fn update(&mut self, v: View) {
        if self.filter == 6 {
            self.filter = 0
        }
        self.epoch = self.epoch.wrapping_add(1);
        self.loaded = 200;
        self.patch_from = 0;
        self.rows = match self.filter {
            1 => Some(&v.recent),
            2 => Some(&v.favorites),
            3 => Some(&v.drafts),
            _ => None,
        }
        .map(|names| {
            names
                .iter()
                .map(|p| {
                    v.entries
                        .iter()
                        .find(|f| &f.path == p)
                        .cloned()
                        .unwrap_or_else(|| FileEntry {
                            path: p.clone(),
                            name: p.clone(),
                            is_text: true,
                            ..Default::default()
                        })
                })
                .collect()
        })
        .unwrap_or_else(|| v.entries.clone());
        self.selected = None;
        self.edit = None;
        self.data = v;
    }
    fn list(&mut self, dir: String, filter: usize) -> Result<()> {
        let v = self.files.handle(F::List { dir })?;
        self.filter = filter;
        self.update(v);
        Ok(())
    }
    fn link(&mut self, id: &str, op: Op) -> Result<()> {
        let (root, writable) = self.files.share();
        bridge::route(
            id,
            bridge::Link::Document {
                root,
                writable,
                op: Box::new(op),
            },
        )?;
        self.notice = "已发送到目标插件".into();
        self.edit = None;
        Ok(())
    }
    fn selected(&self) -> Result<&FileEntry> {
        self.selected
            .and_then(|i| self.rows.get(i))
            .context("请先选中文件")
    }
    fn begin(&mut self, id: &'static str, name: String) -> Result<()> {
        ensure!(!self.data.read_only, "当前工作区只读");
        self.edit = Some((id, name));
        Ok(())
    }
    pub fn handle(&mut self, event: Event) -> Result<()> {
        if event.id.starts_with("continue-") {
            ensure!(
                event.id == format!("continue-{}-{}", self.epoch, self.loaded)
                    && self.loaded < self.rows.len(),
                "列表已变更，请刷新"
            );
            self.patch_from = self.loaded;
            self.loaded = (self.loaded + 200).min(self.rows.len());
            return Ok(());
        }
        self.patch_from = 0;
        let lock = fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.root.join("files.lock"))?;
        lock.lock()?;
        self.files.reload()?;
        self.notice.clear();
        if event.id == "copy-original" && self.image.is_some() {
            let path = self.selected()?.path.clone();
            image_copy::original(&self.files.image_bytes(&path)?)?;
            self.notice = "已按原始分辨率复制图片".into();
            return Ok(());
        }
        self.image = None;
        self.large_text = None;
        let id = event.id.as_str();
        let folder = self.data.dir.clone();
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        if id == "center" {
            return bridge::open(None);
        }
        if let Some(plugin) = id.strip_prefix("app:") {
            return bridge::open(Some(plugin));
        }
        if let Some(i) = by_index(id, "filter-").filter(|n| *n < 5) {
            return self.list(String::new(), i);
        }
        if let Some(i) = by_index(id, "options-").filter(|i| *i < self.rows.len()) {
            self.edit = None;
            self.selected = if self.selected == Some(i) {
                None
            } else {
                Some(i)
            };
            return Ok(());
        }
        if let Some(i) = by_index(id, "ingest-") {
            let p = self.rows.get(i).context("项目已变更")?.path.clone();
            return self.link(dj_studio::KB, Op::PreviewBatch(vec![p]));
        }
        if id == "scan" {
            let (entries, partial) = self.files.scan(&folder)?;
            self.rows = entries;
            self.data.truncated = partial;
            self.epoch = self.epoch.wrapping_add(1);
            self.loaded = 200;
            self.patch_from = 0;
            self.filter = 6;
            self.selected = None;
            self.edit = None;
            return Ok(());
        }
        let cmd = match id {
            "show-folder" => F::Reveal { path: folder },
            "locate" => {
                self.files.handle(F::Reveal {
                    path: self.selected()?.path.clone(),
                })?;
                return Ok(());
            }
            "all" => F::Home,
            "write" | "read" => {
                let p = pick(event.path)?;
                let mount = Path::new(&p);
                let data = if id == "write" {
                    self.files.mount_writable(mount)?
                } else {
                    self.files.mount(mount)?
                };
                self.filter = 0;
                self.update(data);
                return Ok(());
            }
            "refresh-folder" => return self.list(folder, 0),
            "up" => {
                return self.list(
                    folder
                        .rsplit_once('/')
                        .map(|(s, _)| s.to_string())
                        .unwrap_or_default(),
                    0,
                )
            }
            "search" => {
                let q = event.value("query").trim().to_owned();
                if q.is_empty() {
                    return self.list(String::new(), 0);
                }
                let view = self.files.handle(F::Search { query: q })?;
                self.filter = 5;
                self.update(view);
                return Ok(());
            }
            "new" => return self.begin("新建文档", format!("{prefix}未命名.md")),
            "mkdir" => return self.begin("新建文件夹", format!("{prefix}新建文件夹")),
            "rename" => return self.begin("移动或重命名", self.selected()?.path.clone()),
            "copy" => {
                return self.begin("复制到", format!("{prefix}副本-{}", self.selected()?.name))
            }
            "abort" => {
                self.edit = None;
                return Ok(());
            }
            "commit" => {
                let path = event.value("path").trim().replace('\\', "/");
                ensure!(!path.is_empty(), "请输入名称");
                match self.edit.as_ref().context("请先选择操作")?.0 {
                    "新建文档" => {
                        let path = if path.rsplit('/').next().unwrap().contains('.') {
                            path
                        } else {
                            format!("{path}.md")
                        };
                        return self.link(
                            dj_studio::MD,
                            Op::Files(F::Create {
                                path,
                                text: String::new(),
                            }),
                        );
                    }
                    "新建文件夹" => F::Mkdir { path },
                    "移动或重命名" => F::Move {
                        path: self.selected()?.path.clone(),
                        to: path,
                    },
                    "复制到" => F::Copy {
                        path: self.selected()?.path.clone(),
                        to: path,
                    },
                    _ => bail!("操作已失效"),
                }
            }
            "import" => {
                let path = pick(event.path)?;
                let v = self.files.import(Path::new(&path), &folder)?;
                self.filter = 0;
                self.update(v);
                return Ok(());
            }
            "export" => {
                let target = pick(event.path)?;
                self.files
                    .export(&self.selected()?.path, Path::new(&target))?;
                self.notice = "已导出副本".into();
                return Ok(());
            }
            "trash" => F::Trash {
                path: self.selected()?.path.clone(),
            },
            "batch" => return self.link(dj_studio::KB, Op::PreviewBatch(vec![folder])),
            _ => {
                if let Some(i) = by_index(id, "open-") {
                    let f = self.rows.get(i).context("文件列表已变化")?;
                    if f.is_dir {
                        return self.list(f.path.clone(), 0);
                    }
                    if !f.is_text {
                        self.selected = Some(i);
                        if let Some(text) = self.files.read_large_text(&f.path)? {
                            ensure!(
                                serde_json::to_vec(&text)?.len() < 10 * 1024 * 1024,
                                "文本转义后超过窗口上限"
                            );
                            self.large_text = Some(text);
                            self.notice = "超过编辑器容量，已切换为只读预览".into();
                            return Ok(());
                        }
                        let (encoded, info, full) = preview(&self.files.image_bytes(&f.path)?)?;
                        self.notice = info;
                        self.image = Some((encoded, full));
                        return Ok(());
                    }
                    return self.link(
                        dj_studio::MD,
                        Op::Files(F::Open {
                            path: f.path.clone(),
                        }),
                    );
                }
                if let Some(i) = by_index(id, "star-") {
                    F::Favorite {
                        path: self.rows.get(i).context("项目无效")?.path.clone(),
                    }
                } else if let Some(i) = by_index(id, "restore-") {
                    F::Restore {
                        id: self.data.trash.get(i).context("回收记录已失效")?.id.clone(),
                    }
                } else {
                    bail!("未知的文件操作")
                }
            }
        };
        let home = matches!(
            cmd,
            F::Home | F::Mkdir { .. } | F::Copy { .. } | F::Move { .. }
        );
        let v = self.files.handle(cmd)?;
        if home {
            self.filter = 0
        }
        self.update(v);
        Ok(())
    }
    pub fn view(&mut self) -> Screen {
        let d = &self.data;
        let mut s = Screen {
            title: "文件工作区".into(),
            image: self.image.as_ref().map(|v| v.0.clone()),
            image_copy: self.image.as_ref().is_some_and(|v| v.1),
            heading: if self.filter == 0 {
                "文件工作区"
            } else {
                FILTERS[self.filter]
            }
            .into(),
            subtitle: format!(
                "{}   ·   {}",
                if d.read_only { "只读" } else { "可读写" },
                location(&self.root, &d.root, &d.dir)
            ),
            notice: if self.notice.is_empty() {
                d.message.clone()
            } else {
                self.notice.clone()
            },
            ..Default::default()
        };
        s.nav.push(btn("", "位置"));
        for (i, name) in FILTERS[..5].iter().enumerate() {
            s.nav
                .push(btn(format!("filter-{i}"), *name).active(self.filter == i))
        }
        s.nav.extend([
            btn("", "工作目录"),
            btn("all", "豆角本地目录"),
            btn("show-folder", "打开当前目录"),
            btn("scan", "递归列出此目录"),
            btn("read", "打开目录 · 只读").pick("folder"),
            btn("write", "打开目录 · 读写")
                .ask("授权对接下来选择的目录进行真实读写操作，直到关闭窗口？")
                .pick("folder"),
        ]);
        if std::env::var_os("DOUJIAO_DOCK").is_none() {
            s.nav.extend([btn("", "应用"), btn("center", "插件中心")]);
            for app in bridge::apps().into_iter().filter(|a| a.id != ID) {
                s.nav.push(btn(format!("app:{}", app.id), app.title))
            }
        }
        if !d.read_only {
            s.toolbar = vec![
                btn("import", "导入文件").pick("open"),
                btn("mkdir", "新建文件夹"),
                btn("new", "＋ 新建文档").active(true),
            ];
        }
        let mut commands = vec![btn("search", "搜索"), btn("refresh-folder", "刷新")];
        if self.image.as_ref().is_some_and(|v| !v.1) {
            s.toolbar
                .push(btn("copy-original", "复制原图").active(true));
        }
        if self.filter == 6 {
            s.heading = format!("递归列表 · 共 {} 项", self.rows.len());
        }
        if self.filter != 4 {
            let count = self.rows.len();
            let take = self.loaded.min(count);
            let offset = if self.patch_from != 0 {
                self.patch_from
            } else if let Some(i) = self.selected.filter(|i| *i < take) {
                i / 200 * 200
            } else {
                0
            };
            s.cursor = Some(dj_surface::RowCursor {
                selected: self.selected,
                epoch: self.epoch,
                offset,
                total: count,
                next: if take < count {
                    format!("continue-{}-{}", self.epoch, self.loaded)
                } else {
                    String::new()
                },
            });
        }
        if let Some(value) = &self.large_text {
            s.editor = Some(Editor {
                result: Some(value.clone()),
                hint: "只读预览显示于输出区域".into(),
                commands: vec![btn("refresh-folder", "返回目录")],
                ..Default::default()
            });
            return s;
        }
        if !d.dir.is_empty() {
            commands.push(btn("up", "上一级"));
        }
        commands
            .push(btn("batch", "预览收录此目录").ask("读取本目录已保存的文本，并在知识库预览？"));
        s.filters.push((
            Field {
                id: "query".into(),
                hint: "搜索文件名或内容".into(),
                enter: "search".into(),
                ..Default::default()
            },
            commands,
        ));
        if let Some((label, text)) = &self.edit {
            s.filters.push((
                Field {
                    id: "path".into(),
                    hint: (*label).into(),
                    enter: "commit".into(),
                    set: Some(text.clone()),
                    focus: true,
                },
                vec![btn("commit", *label).active(true), btn("abort", "取消")],
            ));
        } else if let Some(i) = self.selected {
            if let Some(item) = self.rows.get(i) {
                s.menu.push(btn("locate", "资源管理器定位"));
                if item.is_text || item.is_dir {
                    s.menu.push(ingest(i, item));
                }
                if !item.is_dir {
                    s.menu.push(
                        btn("export", "导出副本")
                            .pick(item.path.rsplit_once('.').map_or("txt", |(_, ext)| ext)),
                    );
                }
                if !d.read_only {
                    s.menu.extend([
                        btn("rename", "移动 / 改名"),
                        btn("copy", "复制到"),
                        btn("trash", "移到回收站")
                            .ask(format!("将 {} 移到当前工作区的回收站？", item.path)),
                    ]);
                }
            }
        }
        if self.filter == 4 {
            for (i, item) in d.trash.iter().enumerate() {
                s.rows.push(Entry {
                    label: item.path.clone(),
                    meta: stamp(item.created),
                    actions: vec![btn(format!("restore-{i}"), "恢复")],
                    ..Default::default()
                });
            }
        } else {
            let start = s.cursor.as_ref().map_or(0, |c| c.offset);
            for (i, item) in self.rows.iter().enumerate().skip(start).take(200) {
                let fav = d.favorites.contains(&item.path);
                let on = self.selected == Some(i);
                let mut info = stamp(item.modified);
                if !item.is_dir {
                    if !info.is_empty() {
                        info.push_str("   ·   ")
                    }
                    if item.size < 1024 {
                        info.push_str(&format!("{} B", item.size));
                    } else {
                        info.push_str(&format!("{:.1} KB", item.size as f64 / 1024.));
                    }
                }
                // Keep the full row for the name, even in relaxed density.
                let context = if !item.snippet.is_empty() {
                    item.snippet.chars().take(90).collect::<String>()
                } else if self.filter != 0 {
                    item.path.clone()
                } else {
                    String::new()
                };
                let (detail, meta) = if context.is_empty() {
                    (info, String::new())
                } else {
                    (context, info)
                };
                s.rows.push(Entry {
                    id: format!("open-{i}"),
                    label: item.name.clone(),
                    active: on,
                    detail,
                    badge: if item.is_dir {
                        "目录"
                    } else if item.is_text {
                        "文本"
                    } else {
                        "文件"
                    }
                    .into(),
                    meta,
                    right: Some(ingest(i, item)),
                    actions: vec![
                        btn(format!("star-{i}"), if fav { "已收藏" } else { "收藏" }).active(fav),
                        btn(format!("options-{i}"), "操作"),
                    ],
                });
            }
        }
        s.note = if s.rows.is_empty() {
            "暂无内容，可新建文档或打开本机目录".into()
        } else {
            format!(
                "{} 项{}",
                if self.filter == 4 {
                    s.rows.len()
                } else {
                    self.loaded.min(self.rows.len())
                },
                if d.truncated {
                    "  ·  列表已截断，请缩小范围"
                } else {
                    ""
                }
            )
        };
        s
    }
}
fn ingest(i: usize, f: &FileEntry) -> Button {
    btn(format!("ingest-{i}"), "收录到知识库")
        .ask(format!("将 {} 已保存的内容发送到知识库预览？", f.path))
}
pub fn rpc(_: &Path, _: &Path, _: VerifyingKey, _: &str, _: String, _: String) -> Result<String> {
    bail!("不支持此请求")
}
pub fn self_test(root: &Path, dir: &Path, key: VerifyingKey) -> Result<()> {
    let mut m = Model::new(root, dir, key, "health", Interrupt::default())?;
    let event = |id: &str| Event {
        id: id.into(),
        ..Default::default()
    };
    m.handle(event("mkdir"))?;
    let mut add = event("commit");
    add.values.insert("path".into(), "roundtrip".into());
    m.handle(add)?;
    m.handle(event("refresh-folder"))?;
    ensure!(m.view().rows.iter().any(|r| r.label == "roundtrip"));
    m.handle(event("options-0"))?;
    m.handle(event("trash"))?;
    m.handle(event("filter-4"))?;
    ensure!(!m.view().rows.is_empty(), "回收站未返回记录");
    m.handle(event("restore-0"))?;
    m.handle(event("refresh-folder"))?;
    ensure!(!m.view().rows.is_empty());
    ensure!(m.handle(event("open-99999")).is_err());
    Ok(())
}
#[cfg(test)]
mod tests {
    #[test]
    fn abbreviate_only_long_locations() {
        let p = std::path::Path::new("profile");
        let local = p.join("documents");
        assert_eq!(
            super::location(p, local.to_str().unwrap(), "子目录/🦀"),
            "豆角本地目录 / 子目录 / 🦀"
        );
        assert_eq!(super::location(p, r"D:\media", ""), r"D:\media");
        let long = super::location(
            p,
            r"D:\external",
            &format!("{}/最后一层", "相册".repeat(50)),
        );
        assert!(long.starts_with("D:") && long.ends_with("最后一层") && long.contains('…'));
    }
    #[test]
    fn batches_preserve_selection_and_ignore_stale_offsets() -> anyhow::Result<()> {
        use super::*;
        let dir = tempfile::tempdir()?;
        let key = ed25519_dalek::SigningKey::from_bytes(&[0; 32]).verifying_key();
        let mut model = Model::new(dir.path(), dir.path(), key, "health", Interrupt::default())?;
        let docs = dir.path().join("documents");
        for i in 0..427 {
            std::fs::write(docs.join(format!("row-{i:03}.md")), "test")?;
        }
        let event = |id: &str| Event {
            id: id.to_owned(),
            ..Default::default()
        };
        model.handle(event("refresh-folder"))?;
        let view = model.view();
        assert_eq!(view.rows.len(), 200);
        assert!(view.rows[0].meta.is_empty() && view.rows[0].detail.ends_with("4 B"));
        let next = view.cursor.unwrap().next;
        model.handle(event("options-23"))?;
        model.handle(event(&next))?;
        let more = model.view();
        assert_eq!(more.rows.len(), 200);
        let second = more.cursor.unwrap();
        assert_eq!((second.offset, second.selected), (200, Some(23)));
        assert!(model.handle(event(&next)).is_err());
        model.handle(event("options-249"))?;
        assert_eq!(model.view().cursor.unwrap().selected, Some(249));
        model.handle(event(&second.next))?;
        let last = model.view();
        assert_eq!(last.rows.len(), 27);
        assert!(last.cursor.unwrap().next.is_empty());
        model.handle(event("scan"))?;
        let again = model.view().cursor.unwrap();
        assert_eq!((again.offset, again.total, again.selected), (0, 427, None));
        assert!(model.handle(event(&next)).is_err());
        Ok(())
    }

    #[test]
    fn image_preview_roundtrip() -> anyhow::Result<()> {
        use base64::Engine;
        use std::io::Cursor;
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgba8(17, 9).write_to(&mut png, image::ImageFormat::Png)?;
        let (value, info, full) = super::preview(png.get_ref())?;
        assert!(full && info.contains("17 × 9"));
        let data = base64::engine::general_purpose::STANDARD.decode(value)?;
        assert_eq!(image::load_from_memory(&data)?.width(), 17);
        assert!(super::preview(b"not an image").is_err());
        Ok(())
    }

    #[test]
    fn parses_indexes_without_path_injection() {
        assert_eq!(super::by_index("open-24", "open-"), Some(24));
        assert_eq!(super::by_index("open-../../abc", "open-"), None);
    }

    #[test]
    fn refresh_reloads_disk_entries_and_updates_the_wire_view() -> anyhow::Result<()> {
        use super::*;
        use std::time::Instant;
        let dir = tempfile::tempdir()?;
        let key = ed25519_dalek::SigningKey::from_bytes(&[0; 32]).verifying_key();
        let mut model = Model::new(dir.path(), dir.path(), key, "health", Interrupt::default())?;
        let docs = dir.path().join("documents");
        for i in 0..120 {
            std::fs::write(docs.join(format!("文档 {i:03}.md")), "# fixture")?;
        }
        for round in 0..4 {
            let changed = docs.join("外部新增.md");
            if round == 1 {
                std::fs::write(&changed, "extra")?;
            }
            if round == 2 {
                std::fs::remove_file(&changed)?;
            }
            let started = Instant::now();
            model.handle(Event {
                id: "refresh-folder".into(),
                ..Default::default()
            })?;
            let scanned = Instant::now();
            let view = model.view();
            let prepared = Instant::now();
            let mut encoded = Vec::new();
            dj_surface::write(&mut encoded, &view)?;
            let decoded: Screen = dj_surface::read(&mut encoded.as_slice())?;
            eprintln!(
                "scan {:?}, view {:?}, protocol {:?}, {} bytes",
                scanned - started,
                prepared - scanned,
                prepared.elapsed(),
                encoded.len()
            );
            assert_eq!(decoded.rows.len(), 120 + usize::from(round == 1));
            assert_eq!(
                decoded.rows.iter().any(|r| r.label == "外部新增.md"),
                round == 1
            );
            for (row, entry) in decoded.rows.iter().zip(&model.rows) {
                assert_eq!(row.label, entry.name);
                assert!(row.meta.is_empty());
                assert_eq!(
                    row.detail,
                    format!("{}   ·   {} B", stamp(entry.modified), entry.size)
                );
            }
        }
        Ok(())
    }
}
