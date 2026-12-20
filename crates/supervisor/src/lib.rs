//! Restricted, time-bounded workers. Each process owns a fresh AppContainer.
mod windows;
use anyhow::{bail, ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_contract::*;
use std::{fs::File, io::Read, path::Path, sync::mpsc, time::Duration};
pub use windows::Kill;
use windows::Sandbox;

pub struct Worker {
    sandbox: Sandbox,
    generation: u64,
    out: u64,
    inbound: u64,
}
impl Worker {
    pub fn start(
        path: &Path,
        id: &str,
        version: &str,
        generation: u64,
        actions: &[String],
    ) -> Result<Self> {
        let image = std::fs::read(path)?;
        Self::verified(&image, id, version, generation, actions)
    }
    pub fn verified(
        image: &[u8],
        id: &str,
        version: &str,
        generation: u64,
        actions: &[String],
    ) -> Result<Self> {
        let mut s = Self {
            sandbox: Sandbox::launch(image)?,
            generation,
            out: 0,
            inbound: 0,
        };
        s.timed(6, |s| {
            let nonce = hex::encode(rand::random::<[u8; 16]>());
            s.post(Message::Hello {
                nonce: nonce.clone(),
                major: 1,
                minor: 0,
            })?;
            ensure!(
                s.next()?
                    == Message::Ready {
                        nonce,
                        major: 1,
                        minor: 0,
                        plugin: id.to_owned(),
                        version: version.to_owned(),
                        surface: 1
                    },
                "插件握手不匹配"
            );
            s.post(Message::Activate { generation })?;
            ensure!(
                s.next()?
                    == Message::Snapshot {
                        generation,
                        actions: actions.to_vec()
                    },
                "插件命令与已签名清单不一致"
            );
            Ok(())
        })?;
        Ok(s)
    }
    fn post(&mut self, m: Message) -> Result<()> {
        self.out += 1;
        send(&mut self.sandbox.stdin, self.out, m)
    }
    fn next(&mut self) -> Result<Message> {
        self.inbound += 1;
        receive(&mut self.sandbox.stdout, self.inbound)
    }
    fn timed<T>(&mut self, seconds: u64, action: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let kill = self.kill();
        let (tx, rx) = mpsc::channel::<()>();
        std::thread::spawn(move || {
            if let Err(mpsc::RecvTimeoutError::Timeout) =
                rx.recv_timeout(Duration::from_secs(seconds))
            {
                kill.stop()
            }
        });
        let result = action(self);
        drop(tx);
        if result.is_err() {
            self.kill().stop();
        }
        result
    }
    pub fn kill(&self) -> Kill {
        self.sandbox.kill.clone()
    }
    pub fn alive(&self) -> bool {
        self.sandbox.alive()
    }
    pub fn run(
        &mut self,
        action: &str,
        input: &str,
        extra: &str,
        file: Option<File>,
    ) -> Result<Result<String, String>> {
        ensure!(
            input.len() + extra.len() <= INPUT_LIMIT,
            "文本总长度不能超过 256 KiB"
        );
        let generation = self.generation;
        self.timed(if file.is_some() { 120 } else { 12 }, |s| {
            match file {
                Some(mut reader) if is_stream_hash(action) || action == "extract" => {
                    let limit = if action == "extract" {
                        100 << 20
                    } else {
                        1 << 30
                    };
                    ensure!(reader.metadata()?.len() <= limit, "文件过大");
                    s.post(if action == "extract" {
                        Message::BeginExtract {
                            generation,
                            extension: extra.into(),
                        }
                    } else {
                        Message::BeginHash {
                            generation,
                            action: action.into(),
                        }
                    })?;
                    let mut buf = vec![0; 128 * 1024];
                    let mut total = 0;
                    loop {
                        let n = reader.read(&mut buf)?;
                        if n == 0 {
                            break;
                        }
                        total += n;
                        ensure!(total as u64 <= limit, "文件超限");
                        s.post(Message::FileChunk {
                            data: STANDARD.encode(&buf[..n]),
                        })?;
                    }
                    s.post(Message::EndFile)?;
                }
                other => {
                    let file = if let Some(f) = other {
                        ensure!(action == "base64-encode", "该工具不接受文件");
                        let mut data = vec![];
                        f.take((INPUT_LIMIT + 1) as u64).read_to_end(&mut data)?;
                        ensure!(data.len() <= INPUT_LIMIT, "Base64 文件上限 256 KiB");
                        Some(STANDARD.encode(data))
                    } else {
                        None
                    };
                    s.post(Message::Action {
                        generation,
                        action: action.into(),
                        input: input.into(),
                        extra: extra.into(),
                        file,
                    })?;
                }
            }
            match s.next()? {
                Message::Result {
                    generation: g,
                    output,
                } if g == generation && output.len() <= OUTPUT_LIMIT => Ok(Ok(output)),
                Message::Error {
                    generation: g,
                    reason,
                } if g == generation && reason.len() <= 4096 => Ok(Err(reason)),
                _ => bail!("拒绝越界、过期或异常的插件响应"),
            }
        })
    }
    pub fn close(mut self) {
        let _ = self.timed(1, |s| {
            s.post(Message::Shutdown)?;
            ensure!(s.next()? == Message::Stopped, "未正常退出");
            Ok(())
        });
    }
}
