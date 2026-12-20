use super::*;
use std::time::Instant;

const BAD_ADDRESS: &str = "代理地址须为 HTTP、HTTPS 或 SOCKS5 地址，不能包含账号、密码、路径或参数";

/// Do not silently normalize away a path or accept embedded user information.
fn address(value: &str) -> Result<String> {
    let value = value.trim().trim_end_matches('/');
    let (_, authority) = value.split_once("://").context(BAD_ADDRESS)?;
    ensure!(
        value.len() <= 512
            && !authority.is_empty()
            && !authority.contains(['@', '/', '\\', '?', '#', '%'])
            && !authority.ends_with(':')
            && !value.chars().any(|c| c.is_control() || c.is_whitespace()),
        BAD_ADDRESS
    );
    let url = url::Url::parse(value).map_err(|_| anyhow::anyhow!(BAD_ADDRESS))?;
    ensure!(
        matches!(url.scheme(), "http" | "https" | "socks5" | "socks5h")
            && url.port() != Some(0)
            && url.has_host(),
        BAD_ADDRESS
    );
    let canonical = url.as_str().trim_end_matches('/').to_string();
    ureq::Proxy::new(&canonical).map_err(|_| anyhow::anyhow!(BAD_ADDRESS))?;
    Ok(canonical)
}

fn encoded(s: &str) -> String {
    use std::fmt::Write;
    let mut result = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
            result.push(b as char);
        } else {
            let _ = write!(&mut result, "%{b:02X}");
        }
    }
    result
}

impl Settings {
    pub(super) fn manual(&mut self, input: &str, user: String, password: String) -> Result<()> {
        let address = address(input)?;
        if self.address != address || !user.is_empty() || !password.is_empty() {
            self.user = user;
            self.password = password;
        }
        self.address = address;
        self.mode = Mode::Manual;
        self.validate_network()
    }
    pub(super) fn validate_network(&self) -> Result<()> {
        ensure!(
            self.user.len() <= 255
                && self.password.len() <= 255
                && !self.user.contains(':')
                && !self
                    .user
                    .chars()
                    .chain(self.password.chars())
                    .any(char::is_control)
                && (self.password.is_empty() || !self.user.is_empty()),
            "请检查代理账号和密码，单项最多 255 字节，填写密码时需提供账号"
        );
        if self.address.is_empty() {
            ensure!(
                self.user.is_empty() && self.mode != Mode::Manual,
                "请先填写并保存代理地址"
            );
        } else {
            ensure!(address(&self.address)? == self.address, BAD_ADDRESS);
        }
        Ok(())
    }
    pub(super) fn proxy(&self) -> Result<Option<String>> {
        self.validate_network()?;
        Ok(match self.mode {
            Mode::System => None,
            Mode::Direct => Some(String::new()),
            Mode::Manual if self.user.is_empty() => Some(self.address.clone()),
            Mode::Manual => {
                let (scheme, server) = self.address.split_once("://").context(BAD_ADDRESS)?;
                let proxy = format!(
                    "{scheme}://{}:{}@{server}",
                    encoded(&self.user),
                    encoded(&self.password)
                );
                ureq::Proxy::new(&proxy).map_err(|_| anyhow::anyhow!("代理认证格式有误"))?;
                Some(proxy)
            }
        })
    }
}

/// Only called after an explicit user action. Avoid returning the error chain or raw URI.
pub(super) fn test(proxy: Option<&str>) -> Result<String> {
    let agent = crate::net::agent(proxy, 10).map_err(|_| anyhow::anyhow!("无法准备网络连接"))?;
    let route = match proxy {
        Some("") => "直接连接",
        Some(_) => "手动代理",
        None if ureq::Proxy::try_from_env().is_some() => "系统代理规则",
        None => "系统直连",
    };
    let start = Instant::now();
    let result = agent
        .head("https://github.com/")
        .call()
        .map_err(|e| match e {
            ureq::Error::StatusCode(code) => anyhow::anyhow!("{route} · GitHub 返回 HTTP {code}"),
            _ => anyhow::anyhow!("{route} · GitHub 连接失败，请检查代理、证书或网络"),
        })?;
    ensure!(
        result.status().is_success(),
        "{route} · GitHub 返回异常响应"
    );
    Ok(format!(
        "GitHub 可访问 · {route} · {} ms",
        start.elapsed().as_millis()
    ))
}
