pub(crate) fn safe_source(path: &Path) -> Result<()> {
    // Compare normal directory components, including relocated and named
    // profiles. Never open a protected path just to decide whether to deny it.
    for dir in path.ancestors().skip(1).filter_map(Path::file_name) {
        let name = dir.to_string_lossy().to_lowercase();
        ensure!(
            !["doujiao", "doujiao2", "djtools", "豆角", "豆角工具箱"]
                .iter()
                .any(|root| name == *root
                    || name.strip_prefix(root).is_some_and(|s| s.starts_with('-'))),
            "不允许访问豆角应用及配置目录"
        );
    }
    if path.is_absolute() {
        ensure!(
            !path
                .ancestors()
                .skip(1)
                .any(|p| p.join(".kb").join("kb.json").is_file()),
            "不能从 1.x 知识库读写文件，请先复制到独立位置"
        );
    }
    Ok(())
}
