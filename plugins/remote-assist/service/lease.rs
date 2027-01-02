use super::*;
pub(super) struct AccountResult {
    cfg: Config,
    outcome: Result<String>,
    devices: Option<Vec<Device>>,
    purpose: String,
}
type Reply = mpsc::Receiver<Result<(String, Instant)>>;
pub(super) struct Lease {
    pub id: String,
    pub grant: String,
    until: Instant,
    checked: Instant,
    job: Option<Reply>,
}
impl Lease {
    pub fn new(id: String, grant: String) -> Self {
        Self {
            id,
            grant,
            until: Instant::now() + Duration::from_secs(15),
            checked: Instant::now(),
            job: None,
        }
    }
    pub fn end(self, cfg: &Config) {
        if !self.id.is_empty() {
            let cfg = cfg.clone();
            std::thread::spawn(move || {
                let _ = cfg.call("leases/end", Some(json!({"leaseId":self.id})), true);
            });
        }
    }
}
fn deadline(v: &Value, start: Instant) -> Result<Instant> {
    let ttl = v["expiresAt"]
        .as_u64()
        .context("缺少访问有效期")?
        .saturating_sub(now_ms());
    let end = start + Duration::from_millis(ttl.min(30_000));
    ensure!(end > Instant::now(), "已超过授权期限");
    Ok(end)
}
fn scope(cfg: &Config, key: &str, grant: &str, ctl: bool) -> Result<String> {
    ensure!(
        !cfg.paused && !cfg.token.is_empty(),
        "可信访问已暂停或账号已退出"
    );
    let consent = cfg.approvals.get(key).context("这台设备未获本机授权")?;
    ensure!(
        consent.grant == grant && (!ctl || consent.control) && !consent.display.is_empty(),
        "授权范围不匹配"
    );
    Ok(consent.display.clone())
}
impl Service {
    pub(super) fn account_action(&mut self, op: Op) -> Result<()> {
        ensure!(self.account.is_none(), "正在处理账号请求");
        if let Op::Trust { display, .. } = &op {
            screen::find(display)?;
        }
        let purpose = match &op {
            Op::Login { purpose, .. } => purpose.split('/').next().unwrap_or("").to_owned(),
            _ => String::new(),
        };
        if !matches!(op, Op::Account)
            && !self.view.session.is_empty()
            && (self.lease.is_some() || matches!(op, Op::Login { .. }))
        {
            self.stop("账号或授权已变更");
        }
        // Revocation takes effect locally even if the server is offline.
        match &op {
            Op::Unbind(key) => {
                if key == &self.cfg.public() {
                    self.cfg.approvals.clear()
                } else {
                    self.cfg.approvals.remove(key);
                }
                self.save()?;
            }
            Op::Revoke(id) => {
                self.cfg.approvals.retain(|_, v| &v.grant != id);
                self.save()?;
            }
            _ => {}
        }
        self.view.human_url.clear();
        self.view.account_message.clear();
        let mut cfg = self.cfg.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("support-account".into())
            .spawn(move || {
                let mut outcome = cfg.update(op);
                let devices = if outcome.is_ok() && !cfg.token.is_empty() {
                    match cfg.devices() {
                        Ok(d) => Some(d),
                        Err(e) => {
                            outcome = Err(e);
                            None
                        }
                    }
                } else {
                    None
                };
                let _ = tx.send(AccountResult {
                    cfg,
                    outcome,
                    devices,
                    purpose,
                });
            })?;
        self.account = Some(rx);
        Ok(())
    }
    pub(super) fn poll_account(&mut self) {
        let Some(rx) = &self.account else { return };
        let done = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => {
                self.account = None;
                self.view.account_message = "账号服务已退出".into();
                return;
            }
            Ok(done) => done,
        };
        self.account = None;
        let message = match done.outcome {
            Ok(message) => message,
            Err(e) => {
                let why = e.to_string();
                if why.contains("人机验证")
                    && matches!(done.purpose.as_str(), "login" | "register" | "reset")
                {
                    self.view.human_url = format!(
                        "{}/v1/account/human?purpose={}",
                        self.cfg.origin(),
                        done.purpose
                    )
                }
                if why.contains("已过期") && done.purpose.is_empty() {
                    self.stop("账号已过期");
                    self.cfg.clear();
                    self.view.devices.clear();
                    if self.save().is_err() {
                        self.view.account_message = "登录过期，无法清除已保存的登录信息".into();
                        return;
                    }
                }
                self.view.account_message = why;
                return;
            }
        };
        self.cfg.token = done.cfg.token;
        self.cfg.email = done.cfg.email;
        self.cfg.approvals = done.cfg.approvals;
        if let Some(rows) = done.devices {
            self.cfg
                .approvals
                .retain(|key, x| rows.iter().any(|d| &d.key == key && d.allowed == x.grant));
            self.view.devices = rows;
        }
        self.view.account_message = self.save().err().map(|e| e.to_string()).unwrap_or(message);
    }
    pub(super) fn check_lease(&mut self) -> Result<()> {
        let Some(lease) = &mut self.lease else {
            return Ok(());
        };
        ensure!(
            lease.until > Instant::now() && self.view.online,
            "可信访问已过期或连接已断开"
        );
        let sharing = self.view.sharing;
        let display = if sharing {
            scope(&self.cfg, &self.peer_key, &lease.grant, self.view.control)?
        } else {
            String::new()
        };
        if let Some(rx) = &lease.job {
            let (id, end) = match rx.try_recv() {
                Ok(v) => v?,
                Err(mpsc::TryRecvError::Empty) => return Ok(()),
                Err(_) => bail!("可信服务已退出"),
            };
            let initial = self.view.phase == "validating";
            lease.job = None;
            lease.id = id;
            lease.until = end;
            if initial {
                if sharing {
                    self.approve(display)?
                } else {
                    self.send_request("")?
                }
            }
            return Ok(());
        }
        if self.view.phase != "validating" && lease.checked.elapsed() < Duration::from_secs(5) {
            return Ok(());
        }
        let cfg = self.cfg.clone();
        let sid = self.view.session.clone();
        let grant = lease.grant.clone();
        let id = lease.id.clone();
        let key = self.peer_key.clone();
        let permission = permission(self.view.control);
        let wake = self.wake.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("support-lease".into())
            .spawn(move || {
                let start = Instant::now();
                let result = (|| {
                    if id.is_empty() {
                        ensure!(!sharing, "缺少授权标识");
                        let v = cfg.call(
                            "leases",
                            Some(json!({"grantId":grant,"sessionId":sid,"permission":permission})),
                            true,
                        )?;
                        return Ok((field(&v, "leaseId")?, deadline(&v, start)?));
                    }
                    let v = cfg.call(
                        "leases/check",
                        Some(json!({"leaseId":id,"sessionId":sid})),
                        true,
                    )?;
                    let (target, controller) = if sharing {
                        (cfg.public(), key)
                    } else {
                        (key, cfg.public())
                    };
                    ensure!(
                        v["targetKey"] == target
                            && v["controllerKey"] == controller
                            && v["permission"] == permission
                            && v["grantId"] == grant
                            && v["sessionId"] == sid,
                        "可信授权与本次会话不符"
                    );
                    Ok((id, deadline(&v, start)?))
                })();
                match tx.send(result) {
                    Ok(()) => (wake)(),
                    Err(mpsc::SendError(Ok((id, _)))) => {
                        let _ = cfg.call("leases/end", Some(json!({"leaseId":id})), true);
                    }
                    Err(_) => {}
                }
            })?;
        lease.job = Some(rx);
        lease.checked = Instant::now();
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn expired_or_wrong_scope_fails_closed() {
        let mut cfg = Config {
            token: "example".into(),
            ..Default::default()
        };
        cfg.approvals.insert(
            "a".into(),
            account::Consent {
                grant: "g".into(),
                display: "one".into(),
                control: false,
            },
        );
        assert!(scope(&cfg, "a", "g", false).is_ok());
        assert!(scope(&cfg, "a", "g", true).is_err());
        assert!(scope(&cfg, "a", "other", false).is_err());
        cfg.paused = true;
        assert!(scope(&cfg, "a", "g", false).is_err());
        assert!(deadline(&json!({"expiresAt":now_ms()-1}), Instant::now()).is_err());
        assert!(deadline(
            &json!({"expiresAt":now_ms()+900000}),
            Instant::now() - Duration::from_secs(31)
        )
        .is_err());
    }
}
