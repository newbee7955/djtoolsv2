use super::*;
impl Studio {
    pub(super) fn workspace(&mut self, op: Op) -> Result<Update> {
        use Op::*;
        let files = |v: fs::View| -> Result<Update> { Ok(Update::Files(Box::new(v))) };
        let note = |v: kb::View| -> Result<Update> { Ok(Update::Knowledge(Box::new(v))) };
        match op {
            Files(cmd) => {
                #[cfg(feature = "markdown")]
                match &cmd {
                    File::Open { .. }
                    | File::Save { .. }
                    | File::Revert { .. }
                    | File::Create { .. }
                    | File::Draft { .. }
                    | File::DiscardDraft { .. }
                    | File::Probe { .. }
                    | File::Reveal { .. }
                    | File::RenameDocument { .. }
                    | File::Milestone { .. }
                    | File::CopySnapshot { .. }
                    | File::DeleteSnapshot { .. }
                    | File::Repository { .. }
                    | File::History { .. }
                    | File::Diff { .. }
                    | File::Git { .. } => {
                        self.md.ensure_ready()?;
                    }
                    _ => self.md.stop(),
                }
                let draft = matches!(cmd, File::Draft { .. } | File::DiscardDraft { .. });
                #[cfg(feature = "markdown")]
                if let File::Probe { path, version } = &cmd {
                    let v = self.files.handle(File::Probe {
                        path: path.clone(),
                        version: version.clone(),
                    })?;
                    return if v.external.is_some() {
                        files(v)
                    } else {
                        self.dispatch(Op::Settings)
                    };
                }
                let result = self.files.handle(cmd)?;
                if draft {
                    Ok(Update::Drafted)
                } else {
                    files(result)
                }
            }
            Mount { path, write } => {
                self.stop();
                safe_source(Path::new(&path))?;
                files(if write {
                    self.files.mount_writable(Path::new(&path))?
                } else {
                    self.files.mount(Path::new(&path))?
                })
            }
            Import { path, dir } => {
                safe_source(Path::new(&path))?;
                files(self.files.import(Path::new(&path), &dir)?)
            }
            Export { path, target } => {
                safe_source(Path::new(&target))?;
                self.files.export(&path, Path::new(&target))?;
                Ok(Update::Notice("文件已导出".into()))
            }

            _ => bail!("未知插件操作"),
        }
    }
}
