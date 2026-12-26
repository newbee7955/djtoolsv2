//! Windows shell capture is scoped to a single native profile.
use anyhow::{bail, ensure, Context, Result};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE},
    RegKey,
};
const ROOTS: [(&str, &str); 3] = [
    (r"*\shell", "%1"),
    (r"Directory\shell", "%1"),
    (r"Directory\Background\shell", "%V"),
];
pub(crate) struct Launch {
    pub profile: String,
    pub smoke: bool,
    pub hidden: bool,
    pub paths: Vec<String>,
}
pub(crate) fn parse(mut args: impl Iterator<Item = String>) -> Result<Launch> {
    let mut launch = Launch {
        profile: dj_native::PROFILE.into(),
        smoke: false,
        hidden: false,
        paths: vec![],
    };
    let mut seen = HashSet::new();
    while let Some(opt) = args.next() {
        let path = match opt.as_str() {
            "--profile" => {
                launch.profile = args.next().context("缺少配置名")?;
                continue;
            }
            "--hidden" => {
                launch.hidden = true;
                continue;
            }
            "--self-test" => {
                launch.smoke = true;
                continue;
            }
            "--kb-ingest" => args.next().context("缺少文件路径")?,
            _ => opt
                .strip_prefix("--kb-ingest=")
                .context("不支持的启动参数")?
                .to_string(),
        };
        let path = path.trim_matches('"').to_owned();
        crate::session::local_file(&path)?;
        crate::studio::safe_source(&Path::new(&path).join("check"))?;
        ensure!(
            path.len() <= 32768 && launch.paths.len() < 200,
            "单次最多收录 200 个路径"
        );
        if seen.insert(path.to_lowercase()) {
            launch.paths.push(path)
        }
    }
    ensure!(
        launch.paths.is_empty() || (!launch.smoke && !launch.hidden),
        "收录需要在原生窗口确认"
    );
    ensure!(
        dj_contract::valid_profile(&launch.profile),
        "配置名仅接受小写英文、数字和短横线"
    );
    Ok(launch)
}
fn verb(base: &str, profile: &str) -> String {
    format!("{base}\\Doujiao2.Knowledge.{profile}")
}
fn menu(classes: &RegKey, profile: &str, exe: &str, on: bool) -> Result<()> {
    ensure!(
        dj_contract::valid_profile(profile)
            && !exe.contains(['"', '%', '\n', '\r'])
            && Path::new(exe).is_absolute(),
        "程序或配置路径无效"
    );
    for (base, _) in ROOTS {
        if let Ok(k) = classes.open_subkey(verb(base, profile)) {
            ensure!(
                k.get_value::<String, _>("Doujiao2Owner")
                    .is_ok_and(|id| id == profile),
                "存在同名菜单，未覆盖"
            );
        }
    }
    for (base, argument) in ROOTS {
        let path = verb(base, profile);
        if on {
            let (key, _) = classes.create_subkey(&path)?;
            key.set_value("Doujiao2Owner", &profile)?;
            let suffix = if profile == dj_native::PROFILE {
                "".into()
            } else {
                format!(" · {profile}")
            };
            key.set_value("", &format!("收录到豆角知识库（2.0{suffix}）"))?;
            key.set_value("Icon", &format!("\"{exe}\",0"))?;
            key.set_value("MultiSelectModel", &"Player")?;
            key.create_subkey("command")?.0.set_value("",&format!("\"{exe}\" --profile {profile} --open knowledge-base --kb-ingest=\"{argument}\""))?;
        } else if let Ok(key) = classes.open_subkey_with_flags(&path, KEY_READ | KEY_WRITE) {
            ensure!(
                key.get_value::<String, _>("Doujiao2Owner")? == profile,
                "菜单所有者不匹配"
            );
            if key.open_subkey("command").is_ok() {
                key.delete_subkey("command")?;
            }
            drop(key);
            classes.delete_subkey(path)?;
        }
    }
    Ok(())
}
pub fn install(profile: &str, on: bool) -> Result<()> {
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey_with_flags(r"Software\Classes", KEY_READ | KEY_WRITE)?;
    let path = crate::bridge::host()?;
    menu(&key, profile, path.to_str().context("程序路径无效")?, on)?;
    unsafe {
        use windows_sys::Win32::UI::Shell::*;
        SHChangeNotify(
            SHCNE_ASSOCCHANGED as i32,
            SHCNF_IDLIST,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    Ok(())
}
pub fn installed(profile: &str) -> bool {
    let Some(exe) = crate::bridge::host().ok() else {
        return false;
    };
    let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Classes") else {
        return false;
    };
    ROOTS.iter().all(|(base, arg)| {
        let Ok(k) = key.open_subkey(verb(base, profile)) else {
            return false;
        };
        k.get_value::<String, _>("Doujiao2Owner")
            .is_ok_and(|v| v == profile)
            && k.open_subkey("command")
                .and_then(|c| c.get_value::<String, _>(""))
                .is_ok_and(|v| {
                    v == format!(
                        "\"{}\" --profile {profile} --open knowledge-base --kb-ingest=\"{arg}\"",
                        exe.display()
                    )
                })
    })
}
pub fn queue(root: &Path, paths: Vec<String>) -> Result<()> {
    ensure!((1..=200).contains(&paths.len()), "一次最多选择 200 个路径");
    let dir = root.join("inbox");
    fs::create_dir_all(&dir)?;
    ensure!(
        fs::read_dir(&dir)?.take(512).count() < 512,
        "待收录队列已满，请先打开知识库"
    );
    let file = dir.join(format!("{:032x}.capture", rand::random::<u128>()));
    crate::vault::save(&file, &paths)
}
#[derive(Default)]
pub struct Inbox {
    pub paths: Vec<String>,
    files: Vec<PathBuf>,
}
impl Inbox {
    // Files are immutable and named per launch. Never consume requests which
    // arrived during discovery or on a failed/cancelled preview.
    pub fn acknowledge(self) -> Result<()> {
        for file in self.files {
            fs::remove_file(file)?;
        }
        Ok(())
    }
}

pub fn pending(root: &Path) -> Result<Inbox> {
    let dir = root.join("inbox");
    let mut inbox = Inbox::default();
    if !dir.is_dir() {
        return Ok(inbox);
    }
    let mut seen = HashSet::new();
    for item in fs::read_dir(&dir)?.take(512) {
        let entry = item?;
        let p = entry.path();
        if !entry.file_type()?.is_file() || p.extension().is_none_or(|k| k != "capture") {
            continue;
        }
        if SystemTime::now()
            .duration_since(entry.metadata()?.modified()?)
            .unwrap_or_default()
            >= Duration::from_secs(3600)
        {
            fs::remove_file(p)?;
            continue;
        }
        let batch = crate::vault::load::<Vec<String>>(&p)?;
        // Preserve each Explorer invocation intact. The visible scan is
        // bounded to 200 files; further requests stay encrypted in the inbox.
        ensure!(batch.len() <= 200, "右键收录请求过大");
        if inbox.paths.len() + batch.len() > 200 {
            break;
        }
        inbox.paths.extend(
            batch
                .into_iter()
                .filter(|path| seen.insert(path.to_lowercase())),
        );
        inbox.files.push(p);
    }
    inbox.paths.sort_unstable();
    Ok(inbox)
}
pub fn hotkey(raw: &str) -> Result<(u32, u32)> {
    if raw.trim().is_empty() {
        return Ok((0, 0));
    }
    let mut mods = 0;
    let mut vk = 0;
    for key in raw.to_ascii_uppercase().split('+').map(str::trim) {
        let m = match key {
            "ALT" => MOD_ALT,
            "CTRL" | "CONTROL" | "COMMANDORCONTROL" => MOD_CONTROL,
            "SHIFT" => MOD_SHIFT,
            "WIN" | "SUPER" => MOD_WIN,
            _ => {
                ensure!(vk == 0, "快捷键只能包含一个主键");
                vk = match key {
                    "SPACE" => 32,
                    k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => {
                        k.as_bytes()[0] as u32
                    }
                    k if k.starts_with('F') => {
                        111 + k[1..]
                            .parse::<u32>()
                            .ok()
                            .filter(|v| (1..=24).contains(v))
                            .context("功能键无效")?
                    }
                    _ => bail!("主键支持字母、数字、Space 或 F1 至 F24"),
                };
                continue;
            }
        };
        ensure!(mods & m == 0, "请勿重复使用修饰键");
        mods |= m
    }
    ensure!(vk != 0 && mods != 0, "必须同时指定修饰键和主键");
    Ok((mods | MOD_NOREPEAT, vk))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn argv_paths_are_not_options() -> anyhow::Result<()> {
        let p = parse(
            [
                "--profile",
                "alpha",
                "--kb-ingest=D:\\资料\\a b.md",
                "--kb-ingest",
                "D:\\中文",
                "--kb-ingest",
                "D:\\中文",
            ]
            .into_iter()
            .map(str::to_owned),
        )?;
        assert_eq!(p.profile, "alpha");
        assert_eq!(p.paths, ["D:\\资料\\a b.md", "D:\\中文"]);
        for args in [
            vec!["--kb-ingest"],
            vec!["--kb-ingest", "--hidden"],
            vec!["--open knowledge-base --kb-ingest=\\\\remote\\secret"],
            vec!["--open knowledge-base --kb-ingest=C:\\AppData\\djtools\\old.md"],
            vec!["--open knowledge-base --kb-ingest=D:\\a.md", "--self-test"],
        ] {
            assert!(parse(args.into_iter().map(str::to_owned)).is_err());
        }
        Ok(())
    }
    #[test]
    fn menu_roundtrip_does_not_overwrite_or_delete_other_verbs() -> anyhow::Result<()> {
        use winreg::{enums::HKEY_CURRENT_USER, RegKey};
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let sandbox = format!(
            "Software\\Doujiao2\\ShellTest-{:016x}",
            rand::random::<u64>()
        );
        let (key, _) = user.create_subkey(&sandbox)?;
        let other = r"*\shell\DoujiaoKnowledgeBase\command";
        key.create_subkey(other)?.0.set_value("", &"v1")?;
        menu(&key, "demo", "C:\\开 发\\dj-core.exe", true)?;
        let mut n = 0;
        for (base, argument) in ROOTS {
            let entry = key.open_subkey(format!("{base}\\Doujiao2.Knowledge.demo"))?;
            let command: String = entry.open_subkey("command")?.get_value("")?;
            assert_eq!(command,format!("\"C:\\开 发\\dj-core.exe\" --profile demo --open knowledge-base --kb-ingest=\"{argument}\""));
            n += 1;
        }
        assert_eq!(n, 3);
        menu(&key, "demo", "C:\\开 发\\dj-core.exe", false)?;
        assert!(key.open_subkey(r"*\shell\Doujiao2.Knowledge.demo").is_err());
        assert_eq!(key.open_subkey(other)?.get_value::<String, _>("")?, "v1");
        let collision = r"Directory\shell\Doujiao2.Knowledge.demo";
        key.create_subkey(collision)?
            .0
            .set_value("", &"unrelated")?;
        assert!(menu(&key, "demo", "C:\\开 发\\dj-core.exe", true).is_err());
        assert!(key.open_subkey(r"*\shell\Doujiao2.Knowledge.demo").is_err());
        assert_eq!(
            key.open_subkey(collision)?.get_value::<String, _>("")?,
            "unrelated"
        );
        drop(key);
        user.delete_subkey_all(&sandbox)?;
        Ok(())
    }
    #[test]
    fn queue_retains_overflow_for_the_next_scan() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        for n in 0..6 {
            queue(
                dir.path(),
                (0..200).map(|i| format!("item-{n}-{i}")).collect(),
            )?;
        }
        let mut seen = HashSet::new();
        for _ in 0..7 {
            let batch = pending(dir.path())?;
            if batch.paths.is_empty() {
                break;
            }
            assert!(batch.paths.len() <= 200);
            seen.extend(batch.paths.iter().cloned());
            batch.acknowledge()?;
        }
        assert_eq!(seen.len(), 1200);
        Ok(())
    }
    #[test]
    fn queue_batches_multiple_launches_once_and_protects_paths() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        for p in ["D:\\sensitive-a.txt", "D:\\b.txt", "d:\\B.txt"] {
            queue(dir.path(), vec![p.into()])?;
        }
        for ent in std::fs::read_dir(dir.path().join("inbox"))? {
            assert!(!String::from_utf8_lossy(&std::fs::read(ent?.path())?).contains("sensitive-a"));
        }
        let batch = pending(dir.path())?;
        assert_eq!(batch.paths.len(), 2);
        assert_eq!(pending(dir.path())?.paths, batch.paths);
        queue(dir.path(), vec!["arrived-during-scan".into()])?;
        batch.acknowledge()?;
        let remaining = pending(dir.path())?;
        assert_eq!(remaining.paths, ["arrived-during-scan"]);
        remaining.acknowledge()?;
        assert!(pending(dir.path())?.paths.is_empty());
        Ok(())
    }
    #[test]
    fn keys_require_unambiguous_shortcuts() {
        assert!(hotkey("Ctrl+Shift+K").is_ok());
        assert!(hotkey("Ctrl+Shift+X").is_ok());
        assert!(hotkey("K").is_err());
        assert!(hotkey("Alt+Alt+K").is_err());
    }
}
