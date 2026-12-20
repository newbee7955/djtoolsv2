//! Explicit Git actions. The offline HEAD viewer in git.rs never launches Git.
use super::*;
use std::{
    io::Read,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn git_executable() -> Result<PathBuf> {
    #[cfg(windows)]
    {
        for base in ["ProgramFiles", "ProgramW6432", "LocalAppData"] {
            if let Some(root) = std::env::var_os(base) {
                let exe = PathBuf::from(root).join(if base == "LocalAppData" {
                    r"Programs\Git\cmd\git.exe"
                } else {
                    r"Git\cmd\git.exe"
                });
                if exe.is_file() {
                    return Ok(exe);
                }
            }
        }
        anyhow::bail!("未找到 Git，请安装 Git for Windows")
    }
    #[cfg(not(windows))]
    Ok("/usr/bin/git".into())
}

// Git opens the index, logs, object files and refs by name. Check every
// existing entry for links, including junctions below refs and objects.
// Keep directories pinned for the duration of the operation.
fn pin_metadata(dir: &Path) -> Result<Vec<Pin>> {
    let mut pins = Vec::new();
    let mut count = 0;
    let mut todo = vec![(dir.to_owned(), 0)];
    while let Some((path, depth)) = todo.pop() {
        ensure!(
            depth < 32 && pins.len() < 1024,
            "Git 元数据目录过多，请使用外部 Git 工具"
        );
        let pin = Pin::new(&path, false)?;
        for entry in fs::read_dir(&path)? {
            count += 1;
            ensure!(count <= 20000, "Git 元数据过多，请先从外部整理仓库");
            let entry = entry?;
            let child = entry.file_type()?.is_dir();
            pin.check_entry(&entry, child)
                .context("Git 元数据包含链接或被占用")?;
            if child {
                todo.push((entry.path(), depth + 1))
            }
        }
        pins.push(pin);
    }
    Ok(pins)
}
impl Workspace {
    fn git_run(&self, args: &[&str]) -> Result<String> {
        let mut cmd = Command::new(git_executable()?);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        for (k, _) in std::env::vars_os() {
            if k.to_string_lossy().to_uppercase().starts_with("GIT_") {
                cmd.env_remove(k);
            }
        }
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        let mut child = cmd
            .current_dir(&self.root)
            .env("LC_ALL", "C")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", null)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ALLOW_PROTOCOL", "")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .args([
                "--no-pager",
                "--literal-pathspecs",
                "--git-dir=.git",
                "--work-tree=.",
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "gc.auto=0",
                "-c",
                "maintenance.auto=false",
                "-c",
                "user.name=Doujiao",
                "-c",
                "user.email=doujiao@localhost",
            ])
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().context("无法读取 Git 输出")?;
        let reader = std::thread::spawn(move || {
            let mut data = Vec::new();
            output
                .take(MAX_TEXT_BYTES as u64 + 1)
                .read_to_end(&mut data)?;
            Ok::<_, std::io::Error>(data)
        });
        let start = Instant::now();
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(
                    status.success(),
                    "Git 操作失败，请检查仓库状态、文件是否被忽略及是否有修改"
                );
                break;
            }
            if start.elapsed() > Duration::from_secs(12) {
                let _ = child.kill();
                let _ = child.wait();
                anyhow::bail!("Git 操作超时，请检查仓库状态")
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        let data = reader
            .join()
            .map_err(|_| anyhow::anyhow!("读取 Git 失败"))??;
        ensure!(data.len() <= MAX_TEXT_BYTES, "Git 输出过大");
        Ok(String::from_utf8(data)?)
    }

    pub(super) fn repository(&mut self, path: &str, action: GitAction) -> Result<View> {
        use GitAction::*;
        let doc = self.read(path)?;
        let dir = self.root.join(".git");
        let mut v = self.blank(parent(path));
        let tool = self.git_run(&["--version"])?;
        if matches!(action, Init) {
            self.writable()?;
            ensure!(!dir.try_exists()?, "当前工作区已经包含 Git 仓库");
            self.git_run(&["init", "--template=", "--initial-branch=main"])?;
            v.message = "已初始化本地 Git 仓库".into();
        } else if matches!(action, Status) && !dir.try_exists()? {
            v.diff = format!("{}尚未初始化仓库", tool);
            return Ok(v);
        }
        let _pins = pin_metadata(&dir)?;
        // Reject repository-specific executable settings and redirected metadata.
        let config = Locked::open(&dir.join("config"), false, false)?;
        let cfg = String::from_utf8(config.bytes(65536)?)?;
        let mut core = false;
        for line in cfg.lines().map(str::trim) {
            if line.starts_with('[') {
                let section = line.to_ascii_lowercase();
                core = section == "[core]";
                ensure!(
                    core || section == "[user]"
                        || section.starts_with("[remote \"")
                        || section.starts_with("[branch \""),
                    "此仓库包含自定义配置，请使用外部 Git 工具"
                );
            } else if core && !line.is_empty() && !line.starts_with(['#', ';']) {
                let key = line
                    .split('=')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_ascii_lowercase();
                ensure!(
                    matches!(
                        key.as_str(),
                        "repositoryformatversion"
                            | "filemode"
                            | "bare"
                            | "logallrefupdates"
                            | "symlinks"
                            | "ignorecase"
                            | "autocrlf"
                            | "precomposeunicode"
                            | "longpaths"
                    ),
                    "拒绝自定义 Git 核心配置"
                );
            }
        }
        for name in [
            "commondir",
            "objects/info/alternates",
            "config.worktree",
            "MERGE_HEAD",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
            "rebase-merge",
            "rebase-apply",
        ] {
            ensure!(
                !dir.join(name).try_exists()?,
                "仓库使用外部路径或存在进行中的 Git 操作"
            );
        }
        let _file = Locked::open(&self.path(path)?, false, false)?;
        if matches!(action, Restore { .. }) {
            drop(_file)
        }
        if let Commit { message, version } = &action {
            self.writable()?;
            ensure!(
                !message.trim().is_empty() && message.len() <= 1024,
                "请填写提交说明（最多 1024 字节）"
            );
            let lock = Locked::open(&self.path(path)?, false, false)?;
            ensure!(
                self.decode(path, &lock)?.version == *version,
                "文件已变化，请重新打开"
            );
            let tracked = self.git_run(&["ls-files", "--", path])?;
            if tracked.is_empty() {
                self.git_run(&["add", "--intent-to-add", "--", path])?;
            }
            self.git_run(&[
                "commit",
                "--no-gpg-sign",
                "--only",
                "-m",
                message.trim(),
                "--",
                path,
            ])?;
            v.message = "已提交当前文件".into();
        }
        let status = self.git_run(&[
            "status",
            "--porcelain",
            "--branch",
            "--ignore-submodules=all",
            "--",
            path,
        ])?;
        v.diff = format!("{tool}{status}");
        if status.starts_with("## No commits yet") || matches!(action, Init) {
            return Ok(v);
        }
        let log = self.git_run(&["log", "-100", "--format=%H%x09%ct%x09%s", "--", path])?;
        for line in log.lines() {
            let mut cells = line.splitn(3, '\t');
            let id = cells.next().unwrap_or_default();
            ensure!(
                id.len() == 40 && id.bytes().all(|b| b.is_ascii_hexdigit()),
                "无效 Git 提交"
            );
            v.history.push(Revision {
                id: id.into(),
                path: path.into(),
                created: cells
                    .next()
                    .context("缺少提交时间")?
                    .parse::<u64>()?
                    .saturating_mul(1000),
                label: cells.next().unwrap_or_default().into(),
                size: 0,
            });
        }
        if let Compare { id } | Restore { id, .. } | Copy { id } = &action {
            ensure!(
                v.history.iter().any(|h| &h.id == id),
                "请选择当前文件的提交"
            );
            let mode = self.git_run(&["ls-tree", id, "--", path])?;
            ensure!(
                mode.starts_with("100644 blob ") || mode.starts_with("100755 blob "),
                "此提交不含对应普通文件"
            );
            let text = self.git_run(&["cat-file", "blob", &format!("{id}:{path}")])?;
            check_text(&text)?;
            match action {
                Restore { version, .. } => return self.save(path, &version, &text, false),
                Copy { .. } => v.clipboard = Some(text),
                _ => v.diff.push_str(&diff(&text, &doc.text)),
            }
        }
        bounded(v)
    }
}
