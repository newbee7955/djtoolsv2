include!("links.rs");
pub fn rpc(id: &str, name: &str, input: &str) -> Result<String> {
    let image = store()?.entry(id)?;
    let mut child = Command::new(&image)
        .current_dir(image.parent().unwrap())
        .arg("--rpc")
        .env("DOUJIAO_ID", id)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    write(&mut child.stdin.take().unwrap(), &(name, input))?;
    let response = read::<Result<String, String>>(&mut child.stdout.take().unwrap());
    let status = child.wait()?;
    ensure!(status.success(), "插件服务已退出");
    response?.map_err(anyhow::Error::msg)
}
pub fn respond(root: &Path, key: VerifyingKey) -> Result<()> {
    let (name, input) = read::<(String, String)>(&mut std::io::stdin().lock())?;
    let action = || -> Result<String> {
        #[cfg(feature = "knowledge")]
        if name.starts_with("config.") {
            let repo = env::current_exe()?.parent().unwrap().join("bundled");
            return studio::Studio::new(root, &profile()?, &repo, key)?.config_rpc(&name, &input);
        }
        #[cfg(any(feature = "knowledge", feature = "markdown"))]
        return ai_tools::extension(root, &name, &input);
        #[cfg(feature = "tools")]
        return dj_devtools_engine::run(&name, &input, "", None).map_err(anyhow::Error::msg);
        #[cfg(not(any(feature="knowledge",feature="markdown",feature="tools")))]
        anyhow::bail!("插件未提供此服务")
    };
    write(
        &mut std::io::stdout().lock(),
        &action().map_err(|e| e.to_string()),
    )
}

pub fn open_home() -> Result<()> {
    use dj_studio::Home;
    let o = dj_profile::options(&base()?)?;
    match o.home {
        Home::Files if enabled("file-workspace") => open(Some("file-workspace")),
        Home::Library if enabled(dj_studio::KB) => open(Some(dj_studio::KB)),
        Home::Ask if enabled(dj_studio::KB) => route(dj_studio::KB, Link::Ask),
        _ => open(None),
    }
}
