//! Only the trusted core applies the saved proxy. Cross-origin redirects
//! would invalidate an approval for a specific service and are never followed.
use anyhow::Result;
use std::time::Duration;

pub fn agent(proxy: Option<&str>, timeout_secs: u64) -> Result<ureq::Agent> {
    let clamped = timeout_secs.clamp(1, 3600);
    let mut config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(clamped.min(20))))
        .timeout_global(Some(Duration::from_secs(clamped)));
    if let Some(address) = proxy {
        config = config.proxy(if address.is_empty() {
            None
        } else {
            Some(ureq::Proxy::new(address).map_err(|_| anyhow::anyhow!("代理地址不正确"))?)
        });
    }
    Ok(config.build().into())
}

pub fn download_agent(proxy: Option<&str>, timeout_secs: u64) -> Result<ureq::Agent> {
    let clamped = timeout_secs.clamp(1, 3600);
    let mut config = ureq::Agent::config_builder()
        .max_redirects(0)
        .timeout_connect(Some(Duration::from_secs(clamped.min(20))))
        .timeout_per_read(Some(Duration::from_secs(clamped.min(30))))
        .timeout_global(Some(Duration::from_secs(clamped)));
    if let Some(address) = proxy {
        config = config.proxy(if address.is_empty() {
            None
        } else {
            Some(ureq::Proxy::new(address).map_err(|_| anyhow::anyhow!("代理地址不正确"))?)
        });
    }
    Ok(config.build().into())
}
