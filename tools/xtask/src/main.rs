//! Local development only. The private key never travels with the portable directory.
use anyhow::{bail, ensure, Context, Result};
use dj_catalog::{developer_manifest, inspect, now, pack, validate};
use dj_contract::{valid_profile, Manifest, TOOL_ID};
use dj_devtools_engine as engine;
use dj_supervisor::Worker;
use ed25519_dalek::SigningKey;
use rand::RngCore;
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}
fn target() -> PathBuf {
    env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| root().join("target"))
}
fn key() -> Result<SigningKey> {
    let private = root().join("build/local.key");
    fs::create_dir_all(private.parent().unwrap())?;
    if !private.exists() {
        let mut bytes = [0; 32];
        rand::rngs::OsRng.fill_bytes(&mut bytes);
        let mut f = fs::File::create_new(&private)?;
        f.write_all(&bytes)?;
        f.sync_all()?;
    }
    let b = fs::read(private)?;
    Ok(SigningKey::from_bytes(b.as_slice().try_into()?))
}
fn manifest(v: &str) -> Manifest {
    developer_manifest(
        v,
        engine::actions()
            .into_iter()
            .map(|(group, id, title, hint, extra)| {
                let (example, example_extra) = engine::example(id);
                dj_contract::Command {
                    id: format!("{TOOL_ID}.{id}"),
                    title: title.into(),
                    group: group.into(),
                    hint: hint.into(),
                    extra: extra.into(),
                    example: example.into(),
                    example_extra: example_extra.into(),
                }
            })
            .collect(),
    )
}
fn check() -> Result<()> {
    let m: Manifest = serde_json::from_slice(&fs::read("plugins/dev-toys/plugin.json")?)?;
    validate(&m)?;
    ensure!(
        m == manifest("2.0.0"),
        "清单与插件不一致，请先核实权限，再运行 cargo xtask plugin manifest dev-toys"
    );
    ensure!(m
        .commands
        .first()
        .is_some_and(|c| c.id == "dev-toys.format-json"));
    println!(
        "dev-toys {} / {} commands / host 2 / wire 1.0 OK",
        m.version,
        m.commands.len()
    );
    Ok(())
}
fn cargo(args: &[&str]) -> Result<()> {
    let status = Command::new(env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
        .args(args)
        .status()?;
    ensure!(status.success(), "cargo failed");
    Ok(())
}
fn build(v: &str) -> Result<Vec<u8>> {
    let mut args = vec!["build", "--locked", "--release", "-p", "dj-dev-toys"];
    if v == "2.0.1" {
        args.extend(["--features", "candidate"]);
    }
    cargo(&args)?;
    Ok(fs::read(target().join("release/dj-dev-toys.exe"))?)
}
fn package(dir: &Path, key: &SigningKey) -> Result<()> {
    workers(dir, key, "all")
}
fn workers(dir: &Path, key: &SigningKey, only: &str) -> Result<()> {
    for (id, binary) in [
        ("markdown-editor", "dj-markdown.exe"),
        ("knowledge-base", "dj-knowledge.exe"),
    ] {
        if only != "all" && only != id {
            continue;
        }
        cargo(&[
            "build",
            "--release",
            "--locked",
            "-p",
            "dj-documents",
            "--bin",
            binary.strip_suffix(".exe").unwrap(),
        ])?;
        let m = dj_catalog::panel_manifest(id)?;
        let image = fs::read(target().join("release").join(binary))?;
        let path = pack(dir, &m, &image, key, now() + 365 * 24 * 3600)?;
        ensure!(inspect(&path, &key.verifying_key())? == m);
        println!("signed panel {id} {}", m.version);
    }
    if only != "all" && only != "dev-toys" {
        return Ok(());
    }
    for version in ["2.0.0", "2.0.1"] {
        let m = manifest(version);
        let image = build(version)?;
        let path = pack(dir, &m, &image, key, now() + 365 * 24 * 3600)?;
        ensure!(inspect(&path, &key.verifying_key())? == m);
        println!("signed offline fixture {}", path.display());
    }
    Ok(())
}
fn sandbox(profile: &str) -> Result<()> {
    ensure!(valid_profile(profile), "配置名无效");
    let temp = tempfile::tempdir()?;
    let k = SigningKey::from_bytes(&rand::random());
    let m = manifest("2.0.0");
    let image = build(&m.version)?;
    let path = pack(temp.path(), &m, &image, &k, now() + 3600)?;
    let mut db = dj_catalog::Catalog::open(&temp.path().join(profile), &k.verifying_key())?;
    let ids: Vec<String> = engine::actions().into_iter().map(|a| a.1.into()).collect();
    db.install(&path, true, |m, b| {
        Worker::verified(b, &m.id, &m.version, 1, &ids)?.close();
        Ok(())
    })?;
    let (m, b) = db.verified()?;
    let mut worker = Worker::verified(&b, &m.id, &m.version, 2, &ids)?;
    for (.., id, _, _, _) in engine::actions() {
        let (input, extra) = engine::example(id);
        let value = worker
            .run(id, input, extra, None)?
            .map_err(anyhow::Error::msg)
            .with_context(|| format!("dev-toys.{id}"))?;
        ensure!(!value.is_empty(), "{id}");
        println!(
            "profile={profile} actor=fixture dev-toys@{} command={id} result=ok",
            m.version
        );
    }
    ensure!(worker.run("format-json", r#"{"a":}"#, "", None)?.is_err());
    worker.close();
    Ok(())
}
fn main() -> Result<()> {
    env::set_current_dir(root())?;
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() == 2 && args[0] == "workers" {
        ensure!(matches!(
            args[1].as_str(),
            "all" | "dev-toys" | "knowledge-base" | "markdown-editor"
        ));
        return workers(&root().join("build/bundled"), &key()?, &args[1]);
    }
    if args == ["public-key"] {
        println!("{}", hex::encode(key()?.verifying_key().as_bytes()));
        return Ok(());
    }
    ensure!(
        args.len() >= 3 && args[0] == "plugin" && args[2] == TOOL_ID,
        "cargo xtask plugin manifest|check|run|test|pack dev-toys"
    );
    let mut profile = "fixture".to_string();
    for pair in args[3..].chunks(2) {
        ensure!(pair.len() == 2, "缺少参数");
        match pair[0].as_str() {
            "--profile" => profile = pair[1].clone(),
            "--target" if pair[1] == "x86_64-pc-windows-msvc" => {}
            _ => bail!("参数或目标不支持"),
        }
    }
    if args[1] == "manifest" {
        let m = manifest("2.0.0");
        validate(&m)?;
        fs::write(
            "plugins/dev-toys/plugin.json",
            serde_json::to_string_pretty(&m)? + "\n",
        )?;
    }
    check()?;
    match args[1].as_str() {
        "manifest" | "check" => Ok(()),
        "pack" => package(&root().join("build/bundled"), &key()?),
        "run" => sandbox(&profile),
        "test" => {
            cargo(&[
                "test",
                "--locked",
                "-p",
                "dj-contract",
                "-p",
                "dj-catalog",
                "-p",
                "dj-plugin-service",
                "-p",
                "dj-plugin-sdk",
                "-p",
                "dj-supervisor",
                "-p",
                "dj-devtools-engine",
            ])?;
            sandbox(&profile)
        }
        _ => bail!("unknown command"),
    }
}
