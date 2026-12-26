//! Device identity and account requests. Persist only DPAPI-protected state.
//! An account grant is not sufficient on its own: both the signed peer key
//! and the target's locally scoped screen approval must match the live lease.
use super::*;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

#[derive(Serialize, Deserialize, Clone, Default)]
pub(super) struct Consent {
    pub grant: String,
    pub control: bool,
    pub display: String,
}
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub(super) struct Config {
    pub url: String,
    pub seed: [u8; 32],
    pub email: String,
    pub token: String,
    pub fps: u8,
    pub desktop_fps: Option<u8>,
    pub codec: VideoMode,
    pub quality: u8,
    // Keep quality readable by 2.10.1 if a user rolls back the plugin.
    pub desktop_quality: Option<u8>,
    pub fast: bool,
    pub relay: bool,
    pub approvals: BTreeMap<String, Consent>,
    pub paused: bool,
    pub folder: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            url: "wss://signal.doujiao.dev/v1/signal".into(),
            seed: rand::random(),
            email: String::new(),
            token: String::new(),
            fps: 30,
            desktop_fps: None,
            codec: VideoMode::default(),
            quality: 2,
            desktop_quality: None,
            fast: true,
            relay: false,
            approvals: BTreeMap::new(),
            paused: false,
            folder: String::new(),
        }
    }
}
impl Config {
    pub fn preferred_fps(&self) -> u8 {
        self.desktop_fps.unwrap_or(self.fps)
    }
    pub fn initial_fps(&self) -> u8 {
        if self.codec == VideoMode::Jpeg {
            self.fps
        } else {
            self.preferred_fps()
        }
    }
    pub fn preferred_quality(&self) -> u8 {
        // The old unnamed Balanced preset was also the first-run default.
        self.desktop_quality.unwrap_or(match self.quality {
            1 => 2,
            value => value,
        })
    }
}
pub(super) const PREFIX: &[u8] = &[48, 42, 48, 5, 6, 3, 43, 101, 112, 3, 33, 0];
pub(super) fn key(der: &str) -> Result<VerifyingKey> {
    let bytes = STANDARD.decode(der)?;
    ensure!(
        bytes.len() == 44 && bytes.starts_with(PREFIX),
        "设备标识无效"
    );
    Ok(VerifyingKey::from_bytes(bytes[12..].try_into()?)?)
}
pub(super) fn code(der: &str) -> Result<String> {
    key(der)?;
    let hash = Sha256::digest(STANDARD.decode(der)?);
    let n = hash[..6].iter().fold(0_u64, |v, b| (v << 8) + *b as u64) % 900000000 + 100000000;
    Ok(n.to_string())
}
pub(super) fn pretty(id: &str) -> String {
    if id.len() == 9 && id.bytes().all(|b| b.is_ascii_digit()) {
        format!("{} {} {}", &id[..3], &id[3..6], &id[6..])
    } else {
        id.into()
    }
}
pub(super) fn clean(s: &str) -> String {
    s.chars().filter(|x| !x.is_whitespace()).collect()
}
pub(super) fn normalize(raw: &str) -> Result<String> {
    let mut raw = raw.trim().to_string();
    if raw.is_empty() {
        return Ok(Config::default().url);
    }
    if !raw.contains("://") {
        raw = format!("wss://{raw}")
    }
    ensure!(
        raw.len() < 2048 && !raw.chars().any(char::is_control),
        "无效服务地址"
    );
    let mut url = url::Url::parse(&raw)?;
    ensure!(
        url.username().is_empty()
            && url.password().is_none()
            && url.fragment().is_none()
            && url.has_host(),
        "地址不能含用户名、密码或片段"
    );
    let local = matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"));
    let scheme = match url.scheme() {
        "http" | "ws" if local => "ws",
        "https" | "http" | "wss" | "ws" => "wss",
        _ => bail!("请选择安全的 WebSocket 服务"),
    };
    url.set_scheme(scheme)
        .map_err(|_| anyhow::anyhow!("无效协议"))?;
    if url.path() == "/" {
        url.set_path("/v1/signal")
    }
    Ok(url.into())
}
pub(super) fn verify(public: &str, sig: &str, body: &str) -> Result<()> {
    let sig = Signature::from_slice(&STANDARD.decode(sig)?)?;
    key(public)?
        .verify_strict(body.as_bytes(), &sig)
        .context("会话签名无效")
}
impl Config {
    pub fn public(&self) -> String {
        let public = SigningKey::from_bytes(&self.seed).verifying_key();
        STANDARD.encode([PREFIX, public.as_bytes()].concat())
    }
    pub fn sign(&self, data: &str) -> String {
        STANDARD.encode(
            SigningKey::from_bytes(&self.seed)
                .sign(data.as_bytes())
                .to_bytes(),
        )
    }
    pub fn id(&self) -> String {
        code(&self.public()).expect("local SPKI")
    }
    pub fn public_url(&self) -> String {
        self.url.split('?').next().unwrap_or("").into()
    }
    pub fn origin(&self) -> String {
        let url = url::Url::parse(&self.url).expect("validated endpoint");
        url.origin()
            .ascii_serialization()
            .replacen("wss://", "https://", 1)
            .replacen("ws://", "http://", 1)
    }
    pub fn clear(&mut self) {
        use zeroize::Zeroize;
        self.token.zeroize();
        self.email.clear();
        self.approvals.clear();
        self.paused = false;
    }
    pub fn call(&self, route: &str, body: Option<Value>, auth: bool) -> Result<Value> {
        let endpoint = format!("{}/v1/account/{route}", self.origin());
        let client = crate::net::agent(None, 10)?;
        if auth {
            ensure!(!self.token.is_empty(), "请先登录账号")
        }
        let request = |header: &str| format!("Bearer {header}");
        let reply = match body {
            Some(data) => {
                let mut req = client.post(&endpoint);
                if auth {
                    req = req.header("Authorization", request(&self.token))
                }
                req.send_json(data)
            }
            None => {
                let mut req = client.get(&endpoint);
                if auth {
                    req = req.header("Authorization", request(&self.token))
                }
                req.call()
            }
        };
        match reply {
            Ok(mut r) => {
                ensure!(r.status().is_success(), "账号服务拒绝重定向");
                r.body_mut()
                    .with_config()
                    .limit(256 * 1024)
                    .read_json()
                    .context("无效账号响应")
            }
            Err(ureq::Error::StatusCode(n)) => bail!(
                "{}",
                match n {
                    400 => "信息格式或验证码有误",
                    401 => "登录信息无效或已过期",
                    403 => "请检查邀请、验证码或设备权限",
                    404 => "服务未启用该账号功能",
                    409 => "账号或设备已绑定",
                    428 => "请先完成浏览器中的人机验证，粘贴凭证再提交",
                    429 => "操作过于频繁，请稍后重试",
                    _ => "账号服务暂不可用",
                }
            ),
            Err(_) => bail!("无法连接账号服务，请检查地址或网络"),
        }
    }
    pub fn devices(&self) -> Result<Vec<Device>> {
        let devices = self.call("devices", None, true)?;
        let grants = self.call("grants", None, true)?;
        let rows = devices["devices"].as_array().context("设备列表格式错误")?;
        let grants = grants["grants"].as_array().context("授权列表格式错误")?;
        let me = self.public();
        let mut out = vec![];
        for row in rows.iter().take(200) {
            let peer = field(row, "publicKey")?;
            let id = code(&peer)?;
            ensure!(id == row["deviceCode"], "设备身份校验失败");
            let mut dev = Device {
                key: peer.clone(),
                code: id,
                name: field(row, "name")?.chars().take(100).collect(),
                mine: peer == me,
                online: row["online"] == true,
                ..Default::default()
            };
            for g in grants {
                if g["controllerKey"] == me && g["targetKey"] == peer && row["kind"] == "windows" {
                    dev.grant = field(g, "grantId")?;
                    dev.can_control = g["permission"] == "control";
                }
                if g["controllerKey"] == peer && g["targetKey"] == me {
                    dev.allowed = field(g, "grantId")?;
                    if let Some(a) = self.approvals.get(&peer).filter(|a| a.grant == dev.allowed) {
                        dev.display = format!(
                            "{} · {}",
                            if a.control { "控制" } else { "查看" },
                            a.display
                        );
                    }
                }
            }
            out.push(dev)
        }
        Ok(out)
    }
    fn bind(&self, existing: bool) -> Result<()> {
        let challenge = field(
            &self.call("devices/challenge", Some(json!({})), true)?,
            "challenge",
        )?;
        let kind = if existing {
            "doujiao-account-reprove-v1"
        } else {
            "doujiao-account-bind-v1"
        };
        let signature = self.sign(&json!([kind, challenge, self.id(), "windows"]).to_string());
        let mut data = json!({"challenge":challenge,"deviceCode":self.id(),"publicKey":self.public(),
            "signature":signature,"name":"豆角 Windows","kind":"windows"});
        if existing {
            data["existingOnly"] = json!(true)
        }
        self.call("devices/bind", Some(data), true)?;
        Ok(())
    }
    pub fn update(&mut self, op: Op) -> Result<String> {
        match op {
            Op::Login {
                purpose,
                email,
                password,
                invite,
                code,
                proof,
            } => {
                ensure!(
                    email.contains('@')
                        && email.len() <= 254
                        && !email.chars().any(char::is_whitespace),
                    "请输入有效邮箱"
                );
                let mut data = json!({"email":email});
                if !proof.is_empty() {
                    ensure!(
                        proof.len() == 24 && proof.bytes().all(|x| x.is_ascii_hexdigit()),
                        "请输入 24 位人机验证凭证"
                    );
                    data["humanProof"] = json!(proof);
                }
                match purpose.as_str() {
                    "register/code" | "reset/code" => {
                        if purpose == "register/code" && !invite.is_empty() {
                            data["invite"] = json!(invite)
                        }
                        self.call(&purpose, Some(data), false)?;
                        return Ok("已请求验证码，请检查邮箱".into());
                    }
                    "register/complete" | "reset/complete" => {
                        ensure!(
                            code.len() == 6 && code.bytes().all(|b| b.is_ascii_digit()),
                            "请输入六位验证码"
                        );
                        ensure!(
                            password.chars().count() >= 15 && password.len() <= 256,
                            "新密码至少 15 个字符，最多 256 字节"
                        );
                        self.call(
                            &purpose,
                            Some(json!({"email":email,"password":password,"code":code})),
                            false,
                        )?;
                        return Ok("操作完成，请登录".into());
                    }
                    "login" => {
                        ensure!(!password.is_empty() && password.len() <= 512, "请输入密码");
                        data["password"] = json!(password);
                        let value = self.call("login", Some(data), false)?;
                        let token = field(&value, "token")?;
                        ensure!(
                            token.len() <= 4096 && token.bytes().all(|x| x.is_ascii_graphic()),
                            "登录响应无效"
                        );
                        let email = field(&value, "email")?;
                        if email != self.email {
                            self.clear()
                        }
                        self.email = email;
                        self.token = token;
                        if self.devices()?.iter().any(|d| d.mine) {
                            self.bind(true)?
                        }
                    }
                    _ => bail!("未知账号操作"),
                }
            }
            Op::Account => {
                let mail = field(&self.call("me", None, true)?, "email")?;
                ensure!(mail == self.email, "登录信息无效或已过期");
                if self.devices()?.iter().any(|d| d.mine) {
                    self.bind(true)?
                }
            }
            Op::Bind => self.bind(false)?,
            Op::Unbind(public) => {
                self.call("devices/unbind", Some(json!({"publicKey":public})), true)?;
                if public == self.public() {
                    self.approvals.clear()
                } else {
                    self.approvals.remove(&public);
                }
            }
            Op::Trust {
                key,
                control,
                display,
            } => {
                ensure!(
                    self.devices()?.iter().any(|d| d.key == key && !d.mine),
                    "先绑定目标设备"
                );
                let v = self.call(
                    "grants",
                    Some(json!({"controllerKey":key,"permission":permission(control)})),
                    true,
                )?;
                self.approvals.insert(
                    key,
                    Consent {
                        grant: field(&v, "grantId")?,
                        control,
                        display,
                    },
                );
            }
            Op::Revoke(grant) => {
                self.call("grants/revoke", Some(json!({"grantId":grant})), true)?;
                self.approvals.retain(|_, v| v.grant != grant);
            }
            _ => bail!("不支持的账号操作"),
        }
        Ok("账号和设备状态已更新".into())
    }
}
pub(super) fn field(v: &Value, key: &str) -> Result<String> {
    Ok(v[key]
        .as_str()
        .filter(|s| !s.is_empty() && s.len() <= 4096)
        .context("服务响应缺少字段")?
        .into())
}
pub(super) fn permission(b: bool) -> &'static str {
    if b {
        "control"
    } else {
        "view"
    }
}
