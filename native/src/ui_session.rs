//! A process-local cache of a single runtime. Pin before verifying, never
//! reuse trust across processes, versions, or changes to the DLL inventory.
use super::*;
use std::{
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    sync::Mutex,
};

struct Image {
    dir: PathBuf,
    abi: Option<String>,
    dlls: BTreeSet<String>,
    _pins: Vec<File>,
}
#[derive(Default)]
struct State {
    image: Option<Image>,
    verifications: usize,
}
pub struct UiSession {
    home: PathBuf,
    key: VerifyingKey,
    state: Mutex<State>,
}
fn pin(path: &Path, directory: bool) -> Result<File> {
    // FILE_SHARE_READ denies replacement, deletion and writes. Open the
    // reparse point itself and reject it, including on the two directories.
    let flags = 0x00200000 | if directory { 0x02000000 } else { 0 };
    let file = File::options()
        .read(true)
        .share_mode(1)
        .custom_flags(flags)
        .open(path)?;
    let m = file.metadata()?;
    ensure!(
        m.file_attributes() & 0x400 == 0 && if directory { m.is_dir() } else { m.is_file() },
        "运行时文件类型错误"
    );
    Ok(file)
}
fn inventory(dir: &Path) -> Result<BTreeSet<String>> {
    let mut out = BTreeSet::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e
            .file_name()
            .into_string()
            .map_err(|_| anyhow::anyhow!("无效运行时文件名"))?;
        if name.to_ascii_lowercase().ends_with(".dll") {
            ensure!(e.file_type()?.is_file(), "运行时不能使用链接");
            out.insert(name);
        }
    }
    Ok(out)
}
impl UiSession {
    pub fn new(home: PathBuf, key: VerifyingKey) -> Self {
        Self {
            home,
            key,
            state: Mutex::default(),
        }
    }
    pub fn verifications(&self) -> usize {
        self.state
            .lock()
            .map(|s| s.verifications)
            .unwrap_or_default()
    }
    pub fn resolve(&self, r: &Runtime) -> Result<PathBuf> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| anyhow::anyhow!("运行时验证中断"))?;
        let (v, dir) = select_ui(&self.home, r)?;
        if v.major != 2 {
            return resolve_ui(&self.home, r, &self.key);
        }
        if let Some(image) = &state.image {
            if image.dir == dir {
                ensure!(inventory(&dir)? == image.dlls, "运行时动态库清单已改变");
                check_abi(r, &image.abi)?;
                return Ok(dir.join("dj-ui.exe"));
            }
        }
        let mut pins = vec![
            pin(&self.home, true)?,
            pin(&dir, true)?,
            pin(&dir.join("dj-ui.exe"), false)?,
            pin(&dir.join("ui.sig"), false)?,
        ];
        let dlls = inventory(&dir)?;
        ensure!(
            dlls.len() == 2 && dlls.contains(GPUI_DLL),
            "共享动态库缺失或包含额外文件"
        );
        for name in &dlls {
            pins.push(pin(&dir.join(name), false)?);
        }
        let abi = verify_ui(&dir, &v, &self.key)?;
        check_abi(r, &abi)?;
        ensure!(inventory(&dir)? == dlls, "运行时动态库清单已改变");
        state.image = Some(Image {
            dir: dir.clone(),
            abi,
            dlls,
            _pins: pins,
        });
        state.verifications += 1;
        Ok(dir.join("dj-ui.exe"))
    }
}
