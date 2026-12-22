//! Signed tool catalogue and native view model. The renderer never receives
//! paths to worker programs, the signature store or the computation permit.
use super::*;
use dj_contract::{is_stream_hash, Status};
pub const ID: &str = "dev-toys";
fn aliases(group: &str) -> &'static str {
    match group {
        "JSON / YAML" => "json yaml format minify validate 校验",
        "编解码" => "base64 url html jwt token decode encode 令牌",
        "哈希" => "md5 sha sha256 sha512 hmac checksum hash 摘要",
        "时间" => "timestamp time date cron epoch unix 定时",
        "正则" => "regex regexp pattern match test 匹配",
        "生成器" => "uuid guid password color hex rgb hsl 拾色器",
        "文本差异" => "diff compare difference merge 对比",
        "二维码" => "qrcode qr barcode code",
        _ => "",
    }
}
pub struct Model {
    session: Session,
    suspended: bool,
    root: PathBuf,
    status: Box<Status>,
    index: usize,
    receipt: Option<u64>,
    reset: Option<(String, String)>,
    result: Option<String>,
    clipboard: Option<String>,
    clipboard_png: Option<String>,
    output: String,
    notice: String,
}
fn create(
    root: &Path,
    dir: &Path,
    key: VerifyingKey,
    profile: &str,
    interrupt: Interrupt,
) -> Result<Session> {
    let repo = dir.join("bundled");
    session::prepare(root, profile, &repo, key)?;
    Session::new(root, profile, &repo, key, interrupt)
}
impl Model {
    pub fn new(
        root: &Path,
        dir: &Path,
        key: VerifyingKey,
        profile: &str,
        kill: Interrupt,
    ) -> Result<Self> {
        let session = create(root, dir, key, profile, kill)?;
        let mut m = Self {
            session,
            suspended: false,
            root: root.into(),
            status: Box::default(),
            index: 0,
            receipt: None,
            reset: None,
            result: None,
            clipboard: None,
            clipboard_png: None,
            output: String::new(),
            notice: String::new(),
        };
        if let Err(e) = m.dispatch(Request::Open) {
            m.dispatch(Request::Status)?;
            m.notice = e.to_string();
        }
        if m.status.active {
            if let Ok(saved) = vault::load::<String>(&root.join("dev-toys-selection.dat")) {
                if let Some(pos) = m.commands().iter().position(|c| c.id == saved) {
                    m.select(pos)?;
                }
            }
        }
        Ok(m)
    }
    fn commands(&self) -> &[dj_contract::Command] {
        self.status
            .installed
            .as_ref()
            .map(|m| m.commands.as_slice())
            .unwrap_or_default()
    }
    fn action(&self) -> &str {
        self.commands()
            .get(self.index)
            .and_then(|c| c.id.split_once('.'))
            .map_or("", |(_, a)| a)
    }
    fn select(&mut self, n: usize) -> Result<()> {
        let c = self.commands().get(n).context("找不到指定工具")?;
        self.reset = Some((c.example.clone(), c.example_extra.clone()));
        self.index = n;
        self.output.clear();
        self.receipt = None;
        self.notice.clear();
        Ok(())
    }
    fn dispatch(&mut self, req: Request) -> Result<()> {
        let op = match &req {
            Request::Run { .. } => "run",
            Request::Copy { .. } => "clipboard",
            Request::Save { .. } => "save",
            Request::Install { .. } => "install",
            Request::Enable { .. } => "enable",
            Request::Uninstall => "uninstall",
            Request::Rollback => "rollback",
            Request::Permissions { .. } => "permission",
            Request::Open => "open",
            Request::Stop => "stop",
            _ => "session",
        };
        let reply = self.session.dispatch(req);
        if let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(self.root.join("events.log"))
        {
            let verdict = match &reply {
                Err(_) | Ok(Reply::Error { .. }) => "error",
                Ok(Reply::Status { .. }) if op == "run" => "interrupted",
                _ => "ok",
            };
            let _ = writeln!(
                f,
                "{} actor=desktop plugin=dev-toys version={} event={op} result={verdict}",
                dj_catalog::now(),
                self.session.audit_version()
            );
        }
        match reply? {
            Reply::Status { status, info } => {
                let opened = !self.status.active && status.active;
                self.status = status;
                if opened {
                    self.select(self.index.min(self.commands().len().saturating_sub(1)))?;
                }
                if !self.status.active {
                    self.receipt = None;
                }
                self.notice = info;
            }
            Reply::Output {
                receipt,
                action,
                value,
            } => {
                ensure!(action == self.action(), "工具已切换，请重新运行");
                self.receipt = Some(receipt);
                self.notice = format!("处理完成   ·   {} 字节", value.len());
                self.output = value.clone();
                self.result = Some(value);
            }
            Reply::Clipboard { value } => {
                if self.action() == "qr-code" {
                    self.clipboard_png = Some(
                        value
                            .strip_prefix("data:image/png;base64,")
                            .context("图片格式无效")?
                            .into(),
                    );
                } else {
                    self.clipboard = Some(value);
                }
                self.receipt = None;
                self.notice = "已复制到剪贴板".into();
            }
            Reply::Saved => {
                self.receipt = None;
                self.notice = "已保存 PNG".into();
            }
            Reply::Error { reason } => bail!("{reason}"),
            Reply::Notice { info } => self.notice = info,
            _ => {}
        }
        Ok(())
    }
    pub fn idle(&mut self) -> bool {
        if self.session.suspend() {
            self.suspended = true;
            return true;
        }
        false
    }
    pub fn handle(&mut self, e: Event) -> Result<()> {
        if self.suspended {
            // Administratively closing or disabling a tool must not wake it.
            if !matches!(
                e.id.as_str(),
                "stop" | "close" | "disable" | "remove" | "uninstall" | "rollback"
            ) {
                self.session.dispatch(Request::Open)?;
            }
            self.suspended = false;
        }
        if let Some(variant) = e.values.get("$choice") {
            let index: usize = variant
                .strip_prefix("select-")
                .context("无效选项")?
                .parse()?;
            ensure!(
                self.status.active && index < self.commands().len(),
                "工具已变更，请重新选择"
            );
            if self.index != index {
                self.index = index;
                self.receipt = None;
                self.reset = None;
            }
        }
        if let Some(index) = e.id.strip_prefix("select-") {
            self.select(index.parse()?)?;
            vault::save(
                &self.root.join("dev-toys-selection.dat"),
                &self.commands()[self.index].id,
            )?;
            return Ok(());
        }
        let s = &self.status;
        let request = match e.id.as_str() {
            "center" => return bridge::open(None),
            "permissions" => Request::Close,
            "open" => Request::Open,
            "close" => Request::Stop,
            "enable" => Request::Enable { on: !s.enabled },
            "install" => Request::Install {
                version: s.available.clone().context("没有离线包")?,
                digest: s.digest.clone(),
                approve: true,
            },
            "rollback" => Request::Rollback,
            "uninstall" => Request::Uninstall,
            "allow-copy" => Request::Permissions {
                copy: !s.allow_copy,
                files: s.allow_files,
            },
            "allow-files" => Request::Permissions {
                copy: s.allow_copy,
                files: !s.allow_files,
            },
            "example" => return self.select(self.index),
            "$swap" => {
                let input = e.value("input");
                let result = e.value("result");
                ensure!(
                    self.action() != "qr-code" && self.receipt.is_some() && result == self.output,
                    "请先运行工具再互换"
                );
                ensure!(
                    result.len() + e.value("extra").len() <= dj_contract::INPUT_LIMIT,
                    "结果超过输入上限"
                );
                self.reset = Some((result, e.value("extra")));
                self.result = Some(input.clone());
                self.output = input;
                self.receipt = None;
                self.notice = "已交换输入与结果，可继续处理".into();
                return Ok(());
            }
            "clear" => {
                self.output.clear();
                self.reset = Some(Default::default());
                self.receipt = None;
                self.notice.clear();
                return Ok(());
            }
            "run" | "file" => {
                let file = if e.id == "file" {
                    Some(e.path.clone().context("请选择文件")?)
                } else {
                    None
                };
                let input = e.value("input");
                let extra = e.value("extra");
                ensure!(
                    input.len() + extra.len() <= dj_contract::INPUT_LIMIT,
                    "输入文本过长"
                );
                self.receipt = None;
                self.output.clear();
                self.result = Some(String::new());
                Request::Run {
                    action: self.action().into(),
                    input,
                    extra,
                    file,
                }
            }
            "copy" => Request::Copy {
                receipt: self.receipt.context("请重新运行")?,
            },
            "save" => Request::Save {
                receipt: self.receipt.context("请重新生成二维码")?,
                path: e.path.context("请指定文件名")?,
            },
            _ => bail!("无效的工具操作"),
        };
        self.dispatch(request)
    }
    pub fn view(&mut self) -> Screen {
        let s = &self.status;
        let mut v = Screen {
            title: "开发者工具".into(),
            search: s.active,
            notice: self.notice.clone(),
            note: "本地处理，输入和结果不会写入日志".into(),
            clipboard: self.clipboard.take(),
            clipboard_png: self.clipboard_png.take(),
            ..Default::default()
        };
        v.nav.push(btn("permissions", "运行权限").active(!s.active));
        let allow_copy = btn(
            "allow-copy",
            if s.allow_copy {
                "复制已允许"
            } else {
                "允许复制"
            },
        )
        .active(s.allow_copy);
        let allow_files = btn(
            "allow-files",
            if s.allow_files {
                "文件已允许"
            } else {
                "允许文件"
            },
        )
        .active(s.allow_files);
        if !s.active {
            if std::env::var_os("DOUJIAO_DOCK").is_none() {
                v.nav.push(btn("center", "返回插件中心"));
            }
            v.heading = "运行权限".into();
            v.subtitle = "计算模块在独立沙箱运行。文件与剪贴板授权仅对本次窗口有效。".into();
            if s.enabled && !s.quarantined && s.installed.is_some() {
                v.toolbar.push(btn("open", "打开工具").active(true));
            }
            let mut actions = vec![];
            if let Some(ver) = &s.available {
                actions.push(btn("install", format!("安装 {ver}")).ask(format!(
                    "安装已签名的计算模块 {ver}？\n新增权限声明 {} 项。切换版本后撤销窗口授权。",
                    s.added.len()
                )));
            }
            if s.installed.is_some() {
                actions.push(btn("enable", if s.enabled { "禁用" } else { "启用" }));
                if s.previous.is_some() {
                    actions.push(btn("rollback", "回滚").ask("恢复上个计算模块并撤销窗口授权？"));
                }
                actions.push(
                    btn("uninstall", "卸载模块").ask("卸载计算模块？可从本地签名包重新安装。"),
                );
            }
            v.rows.push(Entry {
                label: "开发者工具计算模块".into(),
                detail: s.installed.as_ref().map_or("尚未安装".into(), |m| {
                    format!("v{}   ·   {} 个命令", m.version, m.commands.len())
                }),
                actions,
                ..Default::default()
            });
            if s.quarantined {
                v.rows.push(Entry {
                    label: "连续异常已暂停，请禁用后重新启用".into(),
                    ..Default::default()
                })
            }
            if s.enabled && s.installed.is_some() {
                v.rows.push(Entry {
                    label: "写入剪贴板".into(),
                    detail: "仅在点击复制时写入当前结果".into(),
                    actions: vec![allow_copy],
                    ..Default::default()
                });
                v.rows.push(Entry {
                    label: "处理所选文件".into(),
                    detail: "读取所选文件用于哈希或编码，另存二维码到新文件".into(),
                    actions: vec![allow_files],
                    ..Default::default()
                });
            }
            return v;
        }
        let mut group = "";
        for (i, c) in self.commands().iter().enumerate() {
            if c.group != group {
                group = &c.group;
                v.nav.push(btn("", group));
            }
            let action = c.id.split_once('.').map_or("", |(_, id)| id);
            let mut preset = dj_surface::Preset {
                heading: c.title.clone(),
                subtitle: format!("开发者工具    /    {}     ·     {}", c.group, c.hint),
                hint: c.hint.clone(),
                extra: c.extra.clone(),
                sample: (c.example.clone(), c.example_extra.clone()),
                ..Default::default()
            };
            if action == "base64-encode" || is_stream_hash(action) {
                preset
                    .commands
                    .push(btn("file", "选择文件并运行").pick("open"));
            }
            v.presets.insert(format!("select-{i}"), preset);
            v.nav.push(
                btn(format!("select-{i}"), c.title.clone())
                    .active(self.index == i)
                    .filter(format!(
                        "{} {} {} {} {}",
                        c.title,
                        c.id,
                        c.group,
                        c.hint,
                        aliases(&c.group)
                    )),
            );
        }
        let Some(cmd) = self.commands().get(self.index) else {
            return v;
        };
        v.heading = cmd.title.clone();
        v.subtitle = format!("开发者工具    /    {}     ·     {}", cmd.group, cmd.hint);
        v.toolbar = vec![
            btn("example", "载入示例"),
            btn("clear", "清空"),
            btn("run", "运行    Ctrl + Enter").active(true),
        ];
        let mut ed = Editor {
            run: "run".into(),
            hint: cmd.hint.clone(),
            extra: cmd.extra.clone(),
            footer: vec![allow_copy, allow_files, btn("close", "结束插件进程")],
            ..Default::default()
        };
        let action = self.action();
        if matches!(action, "format-json" | "yaml-to-json") {
            ed.extra_choices = Some(("缩进".into(), vec!["2".into(), "4".into(), "tab".into()]));
        }
        ed.live = matches!(action, "color" | "qr-code" | "checksum")
            || is_stream_hash(action)
            || action.starts_with("hmac-")
            || action.starts_with("regex")
            || action.starts_with("diff-");
        ed.periodic = action == "time-now";
        if !ed.periodic {
            ed.commands.push(if action == "jwt-decode" {
                btn("$paste-run", "粘贴并解析")
            } else {
                btn("$paste", "粘贴")
            });
            if !ed.extra.is_empty() && (action.starts_with("diff-") || action.starts_with("regex"))
            {
                ed.commands.push(btn("$paste-extra", "粘贴第二栏"));
            }
        }
        if action == "color" {
            ed.commands.push(btn("$color", "拾色器"));
            ed.swatch = self
                .output
                .lines()
                .next()
                .and_then(|v| u32::from_str_radix(v.trim_start_matches('#'), 16).ok());
        }
        if (action.starts_with("diff-") || action.starts_with("regex"))
            && self.output.len() < 65536
            && self.output.lines().count() <= 300
        {
            use dj_surface::Ink;
            (ed.colored, ed.ink) = self
                .output
                .lines()
                .map(|l| {
                    let c = if l.starts_with("+ ") || l.contains("{+") {
                        Ink::Positive
                    } else if l.starts_with("- ") || l.contains("[-") {
                        Ink::Negative
                    } else if l.contains('【') || l.starts_with('#') {
                        Ink::Emphasis
                    } else {
                        Ink::Muted
                    };
                    ((l.to_owned(), c.legacy_rgb()), c)
                })
                .unzip();
        }
        if self.action() == "base64-encode" || is_stream_hash(self.action()) {
            ed.commands.push(btn("file", "选择文件并运行").pick("open"));
        }
        if self.receipt.is_some() {
            if action == "qr-code" {
                ed.output.push(btn("copy", "复制图片"));
                ed.output.push(btn("save", "另存 PNG").pick("png"));
            } else {
                if !ed.periodic {
                    ed.output.push(btn("$swap", "互换"));
                }
                ed.output.push(btn("copy", "复制结果"));
            }
        }
        ed.reset = self.reset.take();
        ed.result = self.result.take();
        v.editor = Some(ed);
        v
    }
}
impl Drop for Model {
    fn drop(&mut self) {
        self.session.close()
    }
}
pub fn rpc(
    root: &Path,
    dir: &Path,
    key: VerifyingKey,
    profile: &str,
    action: String,
    input: String,
) -> Result<String> {
    let mut session = create(root, dir, key, profile, Interrupt::default())?;
    session.dispatch(Request::Open)?;
    let reply = session.dispatch(Request::Run {
        action,
        input,
        extra: String::new(),
        file: None,
    })?;
    session.close();
    match reply {
        Reply::Output { value, .. } => Ok(value),
        Reply::Error { reason } => bail!("{reason}"),
        _ => bail!("计算模块未返回结果"),
    }
}
pub fn self_test(root: &Path, dir: &Path, key: VerifyingKey) -> Result<()> {
    let mut m = Model::new(root, dir, key, "health", Interrupt::default())?;
    ensure!(
        m.commands().len() == 46 && m.view().editor.is_some(),
        "工具目录缺失"
    );
    let index = m
        .commands()
        .iter()
        .position(|cmd| cmd.id == "dev-toys.format-json")
        .context("缺少 JSON 格式化")?;
    ensure!(m.view().presets.len() == 46);
    let mut invalid = Event {
        id: "run".into(),
        ..Default::default()
    };
    invalid.values.insert("$choice".into(), "select-999".into());
    ensure!(m.handle(invalid).is_err());
    let mut e = Event {
        id: "run".into(),
        ..Default::default()
    };
    e.values.insert("$choice".into(), format!("select-{index}"));
    e.values.insert("input".into(), r#"{"a":12}"#.into());
    m.handle(e)?;
    ensure!(m.view().editor.unwrap().result.unwrap().contains('\n'));
    ensure!(m
        .handle(Event {
            id: "copy".into(),
            ..Default::default()
        })
        .is_err());
    let mut swap = Event {
        id: "$swap".into(),
        ..Default::default()
    };
    swap.values.insert("input".into(), r#"{"a":12}"#.into());
    swap.values.insert("result".into(), m.output.clone());
    m.handle(swap)?;
    let swapped = m.view().editor.context("缺少互换结果")?;
    ensure!(swapped.reset.context("缺少新输入")?.0.contains('\n'));
    ensure!(swapped.result.as_deref() == Some(r#"{"a":12}"#));
    let qr = m
        .commands()
        .iter()
        .position(|c| c.id == "dev-toys.qr-code")
        .context("缺少二维码")?;
    m.handle(Event {
        id: format!("select-{qr}"),
        ..Default::default()
    })?;
    drop(m);
    let mut m = Model::new(root, dir, key, "health", Interrupt::default())?;
    ensure!(m.action() == "qr-code", "未恢复上次选择");
    m.handle(Event {
        id: "allow-copy".into(),
        ..Default::default()
    })?;
    let mut qr = Event {
        id: "run".into(),
        ..Default::default()
    };
    qr.values.insert("input".into(), "preview-10".into());
    qr.values
        .insert("extra".into(), "M 240 #000000 #ffffff".into());
    m.handle(qr)?;
    m.handle(Event {
        id: "copy".into(),
        ..Default::default()
    })?;
    ensure!(
        m.view()
            .clipboard_png
            .is_some_and(|value| value.starts_with("iVBORw0KGgo")),
        "未获得 PNG 剪贴板图像"
    );
    ensure!(m
        .handle(Event {
            id: "copy".into(),
            ..Default::default()
        })
        .is_err());
    Ok(())
}
