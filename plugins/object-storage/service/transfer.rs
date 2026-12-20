use super::*;

pub(super) struct Transfer {
    pub client: S3,
    pub cancel: Arc<AtomicBool>,
    pub jobs: Arc<Mutex<Vec<Job>>>,
}
fn leaf(name: &str) -> Result<&str> {
    ensure!(
        !name.trim().is_empty()
            && name.len() <= 255
            && name.trim() == name
            && !matches!(name, "." | "..")
            && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            && !name.chars().any(char::is_control)
            && !name.ends_with('.'),
        "请输入合法的单层名称"
    );
    let stem = name
        .split('.')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_uppercase();
    ensure!(
        !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem[3..].chars().count() == 1),
        "Windows 保留名称"
    );
    Ok(name)
}
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
impl Transfer {
    pub fn stopped(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.stopped(), "已取消，请刷新目录核对已完成项");
        Ok(())
    }
    fn progress(&self, done: u64, total: u64) {
        if let Some(job) = self.jobs.lock().unwrap().last_mut() {
            job.done = done;
            job.total = total;
        }
    }
    pub fn batch(&self, w: &Work, op: Op) -> Result<String> {
        let b = &w.view.bucket;
        let prefix = &w.view.prefix;
        let (action, keys) = match &op {
            Op::Upload(paths) => ("上传", paths.clone()),
            Op::Download(keys, _) => ("下载", keys.clone()),
            Op::Delete(keys) => ("删除", keys.clone()),
            Op::Folder(name) => ("新建目录", vec![name.clone()]),
            Op::Rename(key, _) => ("重命名", vec![key.clone()]),
            _ => bail!("不支持该操作"),
        };
        ensure!((1..=200).contains(&keys.len()), "请一次选择 1 至 200 项");
        let mut failed = 0;
        for key in &keys {
            self.check()?;
            let display = if matches!(&op, Op::Upload(_)) {
                Path::new(key)
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            } else {
                key.clone()
            };
            {
                let mut jobs = self.jobs.lock().unwrap();
                if jobs.len() >= 200 {
                    jobs.remove(0);
                }
                jobs.push(Job {
                    key: display,
                    action: action.into(),
                    state: "进行中".into(),
                    ..Default::default()
                });
            }
            let result: Result<()> = (|| match &op {
                Op::Upload(_) => {
                    let path = Path::new(key);
                    let name = leaf(
                        path.file_name()
                            .and_then(|s| s.to_str())
                            .context("文件名无效")?,
                    )?;
                    let dest = format!("{prefix}{name}");
                    ensure!(w.item(&dest).is_err(), "目标已存在，请先重命名");
                    self.upload(b, &dest, path)
                }
                Op::Download(_, dir) => {
                    let item = w.file(key)?;
                    let name = leaf(key.strip_prefix(prefix).context("前缀已改变")?)?;
                    let dir = Path::new(dir);
                    ensure!(dir.is_absolute() && dir.is_dir(), "请选择下载目录");
                    let dest = dir.join(name);
                    ensure!(!dest.try_exists()?, "同名文件已存在，未覆盖");
                    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
                    self.download(b, item, tmp.as_file_mut(), true)?;
                    tmp.as_file().sync_all()?;
                    self.check()?;
                    tmp.persist_noclobber(dest).map_err(|e| e.error)?;
                    Ok(())
                }
                Op::Folder(name) => {
                    let dest = format!("{prefix}{}/", leaf(name)?);
                    ensure!(
                        w.item(&dest).is_err() && self.client.list(b, &dest, "")?.0.is_empty(),
                        "此目录已存在"
                    );
                    self.client
                        .request("PUT", b, &dest, &[], &[("if-none-match", "*")], &[])?;
                    Ok(())
                }
                Op::Delete(_) => {
                    let item = w.item(key)?;
                    if item.folder {
                        ensure!(
                            self.client.list(b, key, "")?.0.is_empty(),
                            "仅能删除空目录，请先移除其中的对象"
                        );
                    }
                    self.delete(b, item)
                }
                Op::Rename(_, name) => {
                    let from = w.item(key)?;
                    let mut dest = format!("{prefix}{}", leaf(name)?);
                    if from.folder {
                        // An S3 prefix is not an object. Only move a real zero-byte
                        // directory marker, never recursively copy or remove its children.
                        dest.push('/');
                        for dir in [key, &dest] {
                            let (children, next) = self.client.list(b, dir, "")?;
                            ensure!(
                                children.is_empty() && next.is_empty(),
                                "只能重命名空目录，且目标目录不能包含对象"
                            );
                        }
                        let head = self.client.request("HEAD", b, key, &[], &[], &[])?;
                        ensure!(length(&head) == Some(0), "目录标记含有数据，已保留原目录");
                    }
                    ensure!(w.item(&dest).is_err(), "新名称已存在");
                    self.client.copy(b, from, &dest)?;
                    let head = self.client.request("HEAD", b, &dest, &[], &[], &[])?;
                    ensure!(
                        length(&head) == Some(from.size),
                        "目标大小不符，已保留原对象"
                    );
                    self.check()?;
                    if from.folder {
                        let (children, next) = self.client.list(b, key, "")?;
                        ensure!(
                            children.is_empty() && next.is_empty(),
                            "原目录已变化，已保留两个目录"
                        );
                    }
                    self.delete(b, from)
                        .context("新对象已复制，删除旧对象失败，请刷新后核对")
                }
                _ => bail!("操作无效"),
            })();
            self.jobs.lock().unwrap().last_mut().unwrap().state = match result {
                Ok(()) => "已完成".into(),
                Err(e) => {
                    failed += 1;
                    e.to_string()
                }
            };
        }
        self.check()?;
        ensure!(
            failed == 0,
            "{action}失败 {failed} / {} 项，详见任务记录",
            keys.len()
        );
        Ok(format!("{action}完成 · {} 项", keys.len()))
    }
    fn delete(&self, b: &str, item: &Item) -> Result<()> {
        let mut h = vec![];
        if !item.etag.is_empty() {
            h.push(("if-match", item.etag.as_str()));
        }
        self.client.request("DELETE", b, &item.key, &[], &h, &[])?;
        Ok(())
    }
    pub fn download(&self, b: &str, item: &Item, out: &mut File, record: bool) -> Result<String> {
        let mut response = self.client.request("GET", b, &item.key, &[], &[], &[])?;
        if let Some(n) = length(&response) {
            ensure!(n == item.size, "对象大小已改变，请刷新");
        }
        let mime = response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let mut reader = response.body_mut().as_reader();
        let mut buffer = vec![0; 128 * 1024];
        let mut done = 0;
        loop {
            self.check()?;
            let n = reader.read(&mut buffer)?;
            if n == 0 {
                break;
            }
            done += n as u64;
            ensure!(done <= item.size, "对象大小已改变");
            out.write_all(&buffer[..n])?;
            if record {
                self.progress(done, item.size);
            }
        }
        ensure!(done == item.size, "下载不完整，未保存");
        Ok(mime)
    }
    fn upload(&self, b: &str, key: &str, path: &Path) -> Result<()> {
        const PART: u64 = 8 * 1024 * 1024;
        ensure!(
            path.is_absolute() && path.symlink_metadata()?.is_file(),
            "仅支持本地普通文件"
        );
        let mut file = File::open(path)?;
        let total = file.metadata()?.len();
        ensure!(total <= PART * 10000, "单文件超过 10000 个分块");
        self.progress(0, total);
        let mut buffer = vec![0; total.min(PART) as usize];
        let condition = [("if-none-match", "*")];
        if total <= PART {
            file.read_exact(&mut buffer)?;
            self.check()?;
            self.client
                .request("PUT", b, key, &[], &condition, &buffer)?;
            self.progress(total, total);
            return Ok(());
        }
        let xml = s3::xml(
            self.client
                .request("POST", b, key, &[("uploads", "")], &[], &[])?,
        )?;
        let upload = s3::field(s3::parse(&xml)?.root_element(), "UploadId");
        ensure!(!upload.is_empty(), "服务未返回分块上传编号");
        let id = [("uploadId", upload.as_str())];
        let result: Result<()> = (|| {
            let mut manifest = String::from("<CompleteMultipartUpload>");
            let mut done = 0;
            for number in 1..=total.div_ceil(PART) {
                self.check()?;
                let n = (total - done).min(PART) as usize;
                file.read_exact(&mut buffer[..n])?;
                let part = self.client.request(
                    "PUT",
                    b,
                    key,
                    &[id[0], ("partNumber", &number.to_string())],
                    &[],
                    &buffer[..n],
                )?;
                let tag = part
                    .headers()
                    .get("etag")
                    .context("分块缺少 ETag")?
                    .to_str()?;
                manifest.push_str(&format!(
                    "<Part><PartNumber>{number}</PartNumber><ETag>{}</ETag></Part>",
                    escape(tag)
                ));
                done += n as u64;
                self.progress(done, total);
            }
            manifest.push_str("</CompleteMultipartUpload>");
            self.check()?;
            let xml = s3::xml(self.client.request(
                "POST",
                b,
                key,
                &id,
                &condition,
                manifest.as_bytes(),
            )?)?;
            ensure!(
                s3::parse(&xml)?
                    .root_element()
                    .has_tag_name("CompleteMultipartUploadResult"),
                "服务未确认分块合并"
            );
            Ok(())
        })();
        if result.is_err()
            && self
                .client
                .request("DELETE", b, key, &id, &[], &[])
                .is_err()
        {
            bail!("上传未完成且分块清理失败，请检查服务端未完成的上传");
        }
        result
    }
}
fn length(reply: &s3::Reply) -> Option<u64> {
    reply
        .headers()
        .get("content-length")?
        .to_str()
        .ok()?
        .parse()
        .ok()
}
