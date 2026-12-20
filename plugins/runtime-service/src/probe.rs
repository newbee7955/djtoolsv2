//! Launch the package's real window against a private temporary profile.
//! A handshake comes from the GPUI event loop only after startup requests finish.
use super::*;
use std::time::{Duration, Instant};
pub(super) fn window(root: &Path, dir: &Path, key: VerifyingKey) -> Result<()> {
    #[cfg(feature = "tools")]
    session::prepare(root, "health", &dir.join("bundled"), key)?;
    studio::Studio::prepare(root, &dir.join("bundled"), &key)?;
    let (tx, rx) = mpsc::channel();
    let mut window = Window::launch(root, "health", dir, key, tx)?;
    let end = Instant::now() + Duration::from_secs(30);
    let mut requests = 0;
    loop {
        match rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .context("窗口初始化超时")?
        {
            Event::User(_, Client::Quit) => {
                ensure!(requests > 0, "没有收到初始化请求");
                return Ok(());
            }
            Event::User(_, Client::Studio(op)) => {
                let v = window.docs.apply(*op)?;
                window.respond(Server::Studio(Box::new(v)))?;
                requests += 1;
            }
            #[cfg(feature = "tools")]
            Event::User(_, Client::Tools(req)) => {
                let v = window.session.dispatch(*req)?;
                window.send(v)?;
                requests += 1;
            }
            Event::Gone(_) => bail!("插件窗口在准备就绪前退出"),
            _ => bail!("未知的窗口初始消息"),
        }
    }
}
