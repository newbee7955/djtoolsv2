use super::*;
fn doc(update: Update) -> Result<fs::Document> {
    let Update::Files(v) = update else {
        bail!("missing files")
    };
    v.doc.context("missing document")
}
pub fn check(dir: &Path, key: VerifyingKey) -> Result<()> {
    let temp = tempfile::tempdir()?;
    let root = temp.path().join("test-profile");
    let new = || Studio::new(&root, "acceptance", &dir.join("bundled"), key);
    std::fs::create_dir_all(&root)?;
    Studio::prepare(&root, &dir.join("bundled"), &key)?;
    let mut s = new()?;
    let path = "阶段测试.md".to_string();
    let d = doc(s.apply(Op::Files(File::Create {
        path: path.clone(),
        text: "# 测试\n豆角绿色标记".into(),
    }))?)?;
    let update = "# 测试\n豆角天蓝标记 与 Android".to_string();
    s.apply(Op::Files(File::Draft {
        path: path.clone(),
        text: update.clone(),
        version: d.version.clone(),
    }))?;
    drop(s);
    let mut s = new()?;
    let updated = doc(s.apply(Op::Files(File::Open { path: path.clone() }))?)?;
    ensure!(updated.draft.context("missing draft after reopen")?.text == update);
    ensure!(matches!(
        s.apply(Op::Files(File::DiscardDraft { path: path.clone() }))?,
        Update::Drafted
    ));
    ensure!(s.files.read(&path)?.draft.is_none());
    let saved = doc(s.apply(Op::Files(File::Save {
        path: path.clone(),
        text: update.clone(),
        version: d.version.clone(),
    }))?)?;
    ensure!(s
        .apply(Op::Files(File::Save {
            path: path.clone(),
            text: "old".into(),
            version: d.version
        }))
        .is_err());
    ensure!(s.files.read(&path)?.text == update);
    let Update::Files(v) = s.apply(Op::Files(File::Milestone {
        path: path.clone(),
        label: "测试版本".into(),
        text: update.clone(),
    }))?
    else {
        bail!("missing milestone")
    };
    let id = v.history[0].id.clone();
    ensure!(v.history[0].label == "测试版本");
    let Update::Files(v) = s.apply(Op::Files(File::CopySnapshot {
        path: path.clone(),
        id: id.clone(),
    }))?
    else {
        bail!("missing snapshot")
    };
    ensure!(v.clipboard.as_ref() == Some(&update));
    let Update::Files(v) = s.apply(Op::Files(File::DeleteSnapshot {
        path: path.clone(),
        id: id.clone(),
    }))?
    else {
        bail!("missing history")
    };
    ensure!(!v.history.iter().any(|h| h.id == id));
    ensure!(matches!(
        s.apply(Op::Check(saved.text.clone()))?,
        Update::Checked(_)
    ));
    Ok(())
}
