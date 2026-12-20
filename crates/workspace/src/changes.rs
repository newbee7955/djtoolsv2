use super::*;

impl Workspace {
    /// Validate the dialog result before switching roots, leaving the previous
    /// workspace active on failure. New files are always created exclusively.
    pub fn open_external(
        &mut self,
        target: &Path,
        write: bool,
        new_text: Option<String>,
    ) -> Result<View> {
        paths::external(target, &self.profile)?;
        let root = target.parent().context("无效目录")?;
        paths::external(root, &self.profile)?;
        let path = target
            .file_name()
            .and_then(|v| v.to_str())
            .context("无效文件名")?
            .to_owned();
        let mut next = Self::connect(&self.profile, root, !write, false)?;
        let op = if let Some(text) = new_text {
            Op::Create { path, text }
        } else {
            Op::Open { path }
        };
        let view = next.handle(op)?;
        *self = next;
        Ok(view)
    }
    pub fn image_bytes(&self, path: &str) -> Result<Vec<u8>> {
        ensure!(
            matches!(
                path.rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "jpeg" | "jpg" | "png" | "bmp" | "gif" | "webp" | "tiff"
            ),
            "此图片格式暂不支持"
        );
        disk::read(&self.path(path)?, MAX_FILE)
    }
    pub fn import(&mut self, source: &Path, dir: &str) -> Result<View> {
        self.writable()?;
        paths::external(source, &self.profile)?;
        let name = source
            .file_name()
            .and_then(|p| p.to_str())
            .context("无效文件名")?;
        let path = join(dir, name);
        ensure!(paths::allowed_file(name), "不支持导入此文件类型");
        let bytes = disk::read(source, MAX_FILE)?;
        disk::atomic(&self.path(&path)?, &bytes, false)?;
        let mut v = self.view(dir, None)?;
        v.message = format!("已导入 {name}，点击文件名可打开");
        Ok(v)
    }
    pub fn export(&self, path: &str, target: &Path) -> Result<View> {
        paths::external(target, &self.profile)?;
        ensure!(
            paths::allowed_file(path)
                && target.extension().is_some_and(|ext| Path::new(path)
                    .extension()
                    .is_some_and(|s| s.eq_ignore_ascii_case(ext))),
            "请保留文件原扩展名"
        );
        disk::atomic(target, &disk::read(&self.path(path)?, MAX_FILE)?, false)?;
        let mut v = self.view(parent(path), None)?;
        v.message = "已导出文件".into();
        Ok(v)
    }
    pub fn save_as(&self, target: &Path, text: &str) -> Result<View> {
        paths::external(target, &self.profile)?;
        ensure!(
            target
                .file_name()
                .and_then(|p| p.to_str())
                .is_some_and(paths::text),
            "请另存为文本文件"
        );
        ensure!(
            text.len() <= MAX_TEXT_BYTES * 4 && !text.contains('\0'),
            "另存内容过大或含空字符"
        );
        disk::atomic(target, text.as_bytes(), false)?;
        let mut v = self.view("", None)?;
        v.message = "已另存为新文件".into();
        Ok(v)
    }
    pub(super) fn transfer(&mut self, path: &str, to: &str, copy: bool) -> Result<View> {
        self.writable()?;
        let src = self.path(path)?;
        let dst = self.path(to)?;
        ensure!(
            !under(&to.to_lowercase(), &path.to_lowercase()),
            "不能操作自身或移动到子目录"
        );
        let _src_pin = Pin::new(src.parent().context("缺少源目录")?, false)?;
        let _dst_pin = Pin::new(dst.parent().context("缺少目标目录")?, false)?;
        ensure!(!dst.try_exists()?, "已存在同名文件或目录");
        let is_dir = fs::symlink_metadata(&src)?.is_dir();
        ensure!(is_dir || paths::allowed_file(to), "请使用支持的目标扩展名");
        if copy {
            if is_dir {
                let stage = dst.with_file_name(format!(".dj2-{}.part", nonce()));
                fs::create_dir(&stage)?;
                copy_tree(&src, &stage, &mut 0, &mut 0)?;
                Locked::open(&stage, true, true)?.relocate(&dst)?;
            } else {
                ensure!(paths::allowed_file(path), "不支持复制此文件类型");
                disk::atomic(&dst, &disk::read(&src, MAX_FILE)?, false)?;
            }
        } else {
            ensure!(
                self.state.drafts.keys().all(|p| !under(p, to)),
                "目标路径已有草稿，请先处理草稿"
            );
            let mut state = self.state.clone();
            state.remap(path, to);
            if is_dir {
                check_tree(&src, &mut 0, 0)?;
            }
            let locked = Locked::open(&src, is_dir, true)?;
            locked.relocate(&dst)?;
            self.persist(state)?;
        }
        self.view(parent(to), None)
    }
    fn trash_path(&self, id: &str) -> Result<PathBuf> {
        ensure!(paths::valid_token(id), "无效回收站记录");
        // Keep the payload on the source volume for non-destructive atomic moves.
        let dir = self
            .root
            .join(format!(".dj2-trash-{}", &self.root_id[..16]));
        let _pin = Pin::new(&dir, true)?;
        Ok(dir.join(id))
    }
    pub(super) fn trash(&mut self, path: &str) -> Result<View> {
        self.writable()?;
        let file = self.path(path)?;
        let _pin = Pin::new(file.parent().context("无效文件")?, false)?;
        let m = fs::symlink_metadata(&file)?;
        if m.is_dir() {
            check_tree(&file, &mut 0, 0)?;
        }
        let locked = Locked::open(&file, m.is_dir(), true)?;
        let id = nonce();
        let target = self.trash_path(&id)?;
        let mut state = self.state.clone();
        state.remap(path, &format!(".{id}"));
        state.trash.insert(
            0,
            Revision {
                label: String::new(),
                id,
                path: path.into(),
                created: millis(SystemTime::now()),
                size: m.len(),
            },
        );
        // Record where to restore the file before removing its visible name.
        let previous = self.state.clone();
        self.persist(state)?;
        if let Err(e) = locked.relocate(&target) {
            self.persist(previous)?;
            return Err(e);
        }
        drop(locked);
        self.view(parent(path), None)
    }
    pub(super) fn restore(&mut self, id: &str) -> Result<View> {
        self.writable()?;
        let path = self
            .state
            .trash
            .iter()
            .find(|e| e.id == id)
            .context("未找到回收站条目")?
            .path
            .clone();
        let target = self.path(&path)?;
        let source = self.trash_path(id)?;
        let _pin = Pin::new(source.parent().context("无效回收站")?, false)?;
        let locked = Locked::open(&source, fs::symlink_metadata(&source)?.is_dir(), true)?;
        locked.relocate(&target)?;
        drop(locked);
        let mut state = self.state.clone();
        state.trash.retain(|e| e.id != id);
        state.remap(&format!(".{id}"), &path);
        self.persist(state)?;
        self.view(parent(&path), None)
    }
}
fn copy_tree(src: &Path, dst: &Path, entries: &mut usize, bytes: &mut usize) -> Result<()> {
    let _src = Pin::new(src, false)?;
    let _dst = Pin::new(dst, false)?;
    for entry in fs::read_dir(src)? {
        *entries += 1;
        ensure!(
            *entries <= 1000 && src.components().count() < 64,
            "目录层级过深或文件过多"
        );
        let entry = entry?;
        let name = entry
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("文件名编码不支持"))?;
        validate(&name)?;
        let target = dst.join(&name);
        if entry.file_type()?.is_dir() {
            fs::create_dir(&target)?;
            copy_tree(&entry.path(), &target, entries, bytes)?;
        } else {
            ensure!(paths::allowed_file(&name), "源目录包含不支持复制的类型");
            let data = disk::read(&entry.path(), MAX_FILE)?;
            *bytes += data.len();
            ensure!(*bytes <= MAX_FILE * 4, "复制超出 256 MiB");
            disk::atomic(&target, &data, false)?;
        }
    }
    Ok(())
}

fn check_tree(dir: &Path, count: &mut usize, depth: usize) -> Result<()> {
    ensure!(depth <= 40, "目录层级过深");
    let _pin = Pin::new(dir, false)?;
    for item in fs::read_dir(dir)? {
        *count += 1;
        ensure!(*count <= 10000, "目录过大，请分批处理");
        let entry = item?;
        let name = entry.file_name();
        validate(name.to_str().context("目录包含无法编码的文件名")?)
            .context("目录包含受保护文件、隐藏目录或旧版资料")?;
        if entry.file_type()?.is_dir() {
            check_tree(&entry.path(), count, depth + 1)?;
        } else {
            Locked::open(&entry.path(), false, false)?;
        }
    }
    Ok(())
}
