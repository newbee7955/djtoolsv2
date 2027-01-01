//! User-initiated assistance. Nothing opens a socket or starts a capture
//! until a local action. Each lifecycle owns its own queues and grants.
use anyhow::{bail, ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_assist_video::Codec;
use dj_studio::assist::{Device, Input, Op, Transfer, VideoMode, View};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
mod account;
mod desktop;
mod h264;
mod input;
mod lease;
mod mobile;
mod mobile_rtc;
#[cfg(test)]
mod mobile_tests;
mod phone_video;
mod rtc;
mod screen;
mod session;
mod stream;
mod surface;
#[cfg(test)]
mod tests;
mod timer;
mod transfer;
mod video_rtc;
mod wire;
pub(super) type Wake = Arc<dyn Fn() + Send + Sync>;
use account::{field, permission, Config};
use lease::{AccountResult, Lease};
use stream::{Control, Meter};
use wire::{Command, Event};
// The HTTP and WebRTC dependency graphs may enable different providers.
// Pick the same provider before opening WSS, HTTPS or a DTLS peer.
fn configure_tls() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}
fn now_ms() -> u64 {
    chrono::Utc::now().timestamp_millis() as u64
}
fn pairing() -> String {
    format!("{:06}", rand::random::<u32>() % 1_000_000)
}
const VERSION: &str = "dj2-channel-1";
fn rates(fps: u8, q: u8) -> bool {
    matches!(fps, 5 | 10 | 15 | 24 | 30 | 45 | 60) && q <= 4
}

pub(crate) struct Service {
    cfg: Config,
    path: PathBuf,
    view: View,
    link: Option<wire::Link>,
    account: Option<mpsc::Receiver<AccountResult>>,
    lease: Option<Lease>,
    peer_key: String,
    since: Instant,
    visible: Option<Instant>,
    answered: bool,
    extended: bool,
    video: Option<Codec>,
    adaptation: desktop::Rate,
    mobile: mobile::State,
    // A late UI reply must never match a reused session id.
    recent: std::collections::VecDeque<(String, Instant)>,
    camera: Option<screen::Camera>,
    held: Option<input::Held>,
    transfers: transfer::Transfers,
    meter: Meter,
    attempts: std::collections::VecDeque<Instant>,
    wake: Wake,
    timer: Option<timer::TimerGuard>,
    display_checked: Instant,
    pushed: Option<View>,
}
impl Service {
    pub fn new(root: &Path) -> Result<Self> {
        configure_tls();
        let path = root.join("remote-assist").join("device.dat");
        let cfg: Config = crate::vault::load(&path)?;
        ensure!(
            account::normalize(&cfg.url)? == cfg.url
                && cfg.quality <= 2
                && cfg.fps <= 30
                && rates(cfg.fps, cfg.quality)
                && rates(cfg.preferred_fps(), cfg.preferred_quality()),
            "本地协助配置无效"
        );
        let view = View {
            pairing: pairing(),
            phase: "idle".into(),
            device: account::pretty(&cfg.id()),
            status: "离线 · 点击上线后才接受请求".into(),
            folder: cfg.folder.clone(),
            fps: cfg.initial_fps(),
            codec: cfg.codec,
            quality: cfg.preferred_quality(),
            fast: cfg.fast,
            relay: cfg.relay,
            ..View::default()
        };
        let mut s = Self {
            cfg,
            path,
            view,
            link: None,
            account: None,
            lease: None,
            peer_key: String::new(),
            since: Instant::now(),
            visible: None,
            answered: false,
            extended: false,
            video: None,
            adaptation: Default::default(),
            mobile: Default::default(),
            recent: Default::default(),
            camera: None,
            held: None,
            transfers: Default::default(),
            meter: Meter::new(),
            attempts: Default::default(),
            wake: Arc::new(|| {}),
            timer: None,
            display_checked: Instant::now() - Duration::from_secs(1),
            pushed: None,
        };
        s.displays();
        s.describe();
        Ok(s)
    }
    pub(crate) fn attach_wake(&mut self, wake: Wake) {
        self.wake = wake;
    }
    fn displays(&mut self) {
        self.view.displays = screen::displays()
            .iter()
            .map(|a| (a.id(), a.id()))
            .collect();
    }
    fn describe(&mut self) {
        self.view.address = self.cfg.public_url();
        self.view.token_saved = self.cfg.url.contains('?');
        self.view.email = self.cfg.email.clone();
        self.view.paused = self.cfg.paused;
        self.view.account_busy = self.account.is_some();
    }
    fn save(&self) -> Result<()> {
        crate::vault::save(&self.path, &self.cfg)
    }
    fn send(&self, cmd: Command) -> Result<()> {
        self.link
            .as_ref()
            .context("尚未上线")?
            .tx
            .try_send(cmd)
            .map_err(|_| anyhow::anyhow!("连接繁忙，请稍后重试"))
    }
    fn offline(&mut self, why: &str) {
        self.stop(why);
        self.link = None;
        self.view.online = false;
        self.view.connecting = false;
        self.view.status = why.into();
    }
    fn stop(&mut self, why: &str) {
        self.camera = None;
        self.timer = None;
        self.pushed = None;
        if let Some(mut held) = self.held.take() {
            held.release()
        }
        let sid = std::mem::take(&mut self.view.session);
        if !sid.is_empty() {
            let _ = self.send(Command::Close(sid.clone()));
            let _ = self.send(Command::Signal(
                "disconnect",
                self.view.peer.clone(),
                json!({"sessionId":sid}),
            ));
        }
        if let Some(lease) = self.lease.take() {
            lease.end(&self.cfg)
        }
        self.transfers = Default::default();
        for x in &mut self.view.transfers {
            if !x.terminal {
                x.terminal = true;
                x.ask = false;
                x.status = "已断开".into()
            }
        }
        let v = &mut self.view;
        v.chat.clear();
        v.phase = "idle".into();
        v.peer.clear();
        v.display.clear();
        v.stats.clear();
        v.files = false;
        v.paths = false;
        v.images = false;
        v.text = false;
        v.sync.clear();
        v.fps = self.cfg.initial_fps();
        v.media.clear();
        v.stream_id = 0;
        self.video = None;
        self.adaptation = Default::default();
        v.quality = self.cfg.preferred_quality();
        v.fast = self.cfg.fast;
        v.width = 0;
        v.height = 0;
        v.frame = None;
        v.cursor.clear();
        v.pointer = (0, 0);
        v.control = false;
        v.sharing = false;
        v.route.clear();
        v.message = why.into();
        self.peer_key.clear();
        v.mobile = false;
        v.paired = false;
        v.remaining = 0;
        v.requester.clear();
        self.mobile = Default::default();
        self.answered = false;
        self.extended = false;
        self.visible = None;
    }
    pub fn handle(&mut self, op: Op) -> Result<View> {
        let account_op = matches!(
            &op,
            Op::Login { .. }
                | Op::Account
                | Op::Unbind(_)
                | Op::Bind
                | Op::Pause(_)
                | Op::Trust { .. }
                | Op::Logout
                | Op::Revoke(_)
        );
        if let Err(e) = self.action(op) {
            if account_op {
                self.view.account_message = e.to_string()
            } else {
                self.view.message = e.to_string()
            }
        }
        self.poll_account();
        if let Err(e) = self.pump() {
            self.stop(&e.to_string())
        }
        self.describe();
        let frame = self.view.frame.take();
        let mut out = self.view.clone();
        out.frame = frame;
        if !out.session.is_empty()
            && self.view.sharing
            && self.view.phase == "connected"
            && self.visible.is_none()
        {
            self.stop("共享提示不可见");
            out = self.view.clone();
        }
        self.pushed = Some(self.view.clone());
        Ok(out)
    }
    fn action(&mut self, op: Op) -> Result<()> {
        match op {
            Op::Refresh => {}
            Op::Online { address, clear } => {
                ensure!(
                    self.link.is_none() && self.account.is_none(),
                    "请先断开原连接或等待账号操作完成"
                );
                let url = account::normalize(&address)?;
                if url.split('?').next() != Some(self.cfg.public_url().as_str()) {
                    self.cfg.clear();
                    self.view.devices.clear();
                    self.view.human_url.clear();
                }
                if clear || url.contains('?') || url != self.cfg.public_url() {
                    self.cfg.url = if clear {
                        url.split('?').next().unwrap_or_default().into()
                    } else {
                        url
                    };
                }
                self.save()?;
                self.displays();
                self.link = Some(wire::Link::start(self.cfg.clone(), self.wake.clone())?);
                self.view.connecting = true;
                self.view.status = "正在连接信令服务…".into();
                self.view.message.clear();
            }
            Op::Offline => self.offline("已下线"),
            Op::Logout => {
                self.account = None;
                self.stop("已退出登录");
                self.view.account_message.clear();
                self.view.devices.clear();
                self.view.human_url.clear();
                let cfg = self.cfg.clone();
                self.cfg.clear();
                self.save()?;
                if !cfg.token.is_empty() {
                    std::thread::spawn(move || {
                        let _ = cfg.call("logout", Some(json!({})), true);
                    });
                }
            }
            Op::Pause(p) => {
                if p && self.lease.is_some() {
                    self.stop("已暂停可信访问")
                }
                self.cfg.paused = p;
                self.save()?;
                self.view.account_message = if p {
                    "已暂停可信访问"
                } else {
                    "已恢复可信访问"
                }
                .into();
            }
            Op::Login { .. }
            | Op::Account
            | Op::Bind
            | Op::Unbind(_)
            | Op::Trust { .. }
            | Op::Revoke(_) => self.account_action(op)?,
            Op::Rotate => {
                self.view.pairing = pairing();
                if self.view.phase == "consent" {
                    self.stop("已更换临时安全码")
                }
            }
            Op::Request {
                peer,
                code,
                control,
                grant,
                key,
            } => self.request(peer, code, control, grant, key)?,
            Op::AllowView { session, display } => {
                ensure!(
                    self.view.mobile
                        && self.view.phase == "consent"
                        && self.view.session == session
                        && self.since.elapsed() < self.consent_wait(),
                    "请求已过期"
                );
                self.approve(display)?;
                self.view.control = false;
            }
            Op::Respond {
                session,
                accept,
                display,
            } => {
                ensure!(
                    self.view.phase == "consent"
                        && self.view.session == session
                        && self.since.elapsed() < self.consent_wait(),
                    "请求已过期"
                );
                if accept {
                    self.approve(display)?
                } else {
                    self.decline();
                    self.stop("已拒绝协助请求")
                }
            }
            Op::Visible(sid) => self.heartbeat(&sid)?,
            Op::Disconnect => self.stop("本次协助已结束"),
            Op::Codec(mode) => {
                ensure!(self.view.session.is_empty(), "请在连接前选择编码");
                self.cfg.codec = mode;
                self.save()?;
                self.view.codec = mode;
                self.view.fps = self.cfg.initial_fps();
            }
            Op::Quality {
                fps,
                quality,
                fast,
                relay,
            } => {
                let effective = fps.unwrap_or(self.view.fps);
                ensure!(rates(effective, quality), "无效画质或帧率");
                if let Some(fps) = fps {
                    self.cfg.fps = fps.min(30);
                    self.cfg.desktop_fps = Some(fps);
                }
                self.cfg.quality = quality.min(2);
                self.cfg.desktop_quality = Some(quality);
                self.cfg.fast = fast;
                self.cfg.relay = relay;
                self.save()?;
                self.stream_quality(effective, quality, fast);
                self.view.relay = relay;
                if self.view.phase == "connected" && !self.view.mobile {
                    self.control(Control::Quality(self.view.fps, self.view.quality, fast))?
                }
            }
            Op::OpenFolder => {
                let dir = PathBuf::from(&self.cfg.folder);
                ensure!(
                    dir.is_absolute() && dir.is_dir() && !self.cfg.folder.starts_with('\\'),
                    "请先选择本地接收目录"
                );
                std::process::Command::new("explorer.exe")
                    .arg(dir)
                    .spawn()?;
            }
            Op::Events {
                session,
                stream_id,
                events,
            } => {
                ensure!(
                    self.active_control()
                        && !self.view.sharing
                        && session == self.view.session
                        && stream_id == self.view.stream_id
                        && (!self.video_expired() && self.view.width != 0 && self.view.height != 0
                            || matches!(events.as_slice(), [Input::Release]))
                        && events.len() <= 64,
                    "当前没有控制权限"
                );
                self.control(Control::Input(events))?;
            }
            Op::Chat(text) => {
                let text = text.trim();
                ensure!(
                    self.active_control() && !text.is_empty() && text.len() <= 4096,
                    "请在控制会话内发送 1–4096 字节的消息"
                );
                self.control(Control::Chat(text.into()))?;
                self.chat("我", text);
            }
            Op::Options { .. }
            | Op::Send(_)
            | Op::Decide(..)
            | Op::Cancel(_)
            | Op::ClearTransfers
            | Op::SendClipboard => {
                ensure!(self.active_control(), "仅在已授权控制会话中可传输");
                self.transfers.command(op, &mut self.view)?;
                if self.cfg.folder != self.view.folder {
                    self.cfg.folder = self.view.folder.clone();
                    self.save()?
                }
            }
        }
        Ok(())
    }
    fn active_control(&self) -> bool {
        self.view.phase == "connected"
            && self.view.control
            && !self.view.mobile
            && !self.view.session.is_empty()
    }
}
impl Drop for Service {
    fn drop(&mut self) {
        self.stop("协助已关闭")
    }
}
