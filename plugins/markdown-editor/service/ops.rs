use super::*;
impl Studio {
    pub(super) fn editor(&mut self, op: Op) -> Result<Update> {
        use Op::*;
        let files = |v: fs::View| -> Result<Update> { Ok(Update::Files(Box::new(v))) };
        let note = |v: kb::View| -> Result<Update> { Ok(Update::Knowledge(Box::new(v))) };
        match op {
            OpenExternal {
                path,
                write,
                new_text,
            } => {
                self.md.ensure_ready()?;
                let path = Path::new(&path);
                safe_source(path)?;
                files(self.files.open_external(path, write, new_text)?)
            }
            SaveAs { target, text } => {
                self.md.ensure_ready()?;
                safe_source(Path::new(&target))?;
                self.files.save_as(Path::new(&target), &text)?;
                Ok(Update::Notice("已另存副本，编辑器仍保留当前文档".into()))
            }
            Check(text) => {
                ensure!(
                    text.len() <= dj_contract::INPUT_LIMIT,
                    "文档检查支持 256 KiB 以内的文本"
                );
                Ok(Update::Checked(self.md.run("check", &text, "", None)?))
            }

            _ => bail!("未知插件操作"),
        }
    }
}
