//! Worker SDK. No direct access to profiles, file paths, clipboard or UI.
use anyhow::{bail, ensure, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use dj_contract::*;
use std::io::{self, Read};

struct Chunks<'a, R> {
    reader: &'a mut R,
    index: &'a mut u64,
    bytes: io::Cursor<Vec<u8>>,
    done: bool,
}
impl<R: Read> Read for Chunks<'_, R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() || self.done {
            return Ok(0);
        }
        let n = self.bytes.read(out)?;
        if n != 0 {
            return Ok(n);
        }
        *self.index += 1;
        match receive(self.reader, *self.index).map_err(io::Error::other)? {
            Message::EndFile => {
                self.done = true;
                Ok(0)
            }
            Message::FileChunk { data } if !data.is_empty() && data.len() <= 200_000 => {
                self.bytes = io::Cursor::new(STANDARD.decode(data).map_err(io::Error::other)?);
                self.bytes.read(out)
            }
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid file stream",
            )),
        }
    }
}
pub fn serve(
    id: &str,
    version: &str,
    actions: Vec<String>,
    run: impl Fn(&str, &str, &str, Option<&[u8]>) -> Result<String, String>,
    hash: impl Fn(&str, &mut dyn Read) -> Result<String, String>,
) -> Result<()> {
    let (mut r, mut w) = (io::stdin().lock(), io::stdout().lock());
    let Message::Hello {
        nonce,
        major: 1,
        minor: 0,
    } = receive(&mut r, 1)?
    else {
        bail!("handshake")
    };
    send(
        &mut w,
        1,
        Message::Ready {
            nonce,
            major: 1,
            minor: 0,
            plugin: id.into(),
            version: version.into(),
            surface: 1,
        },
    )?;
    let Message::Activate { generation } = receive(&mut r, 2)? else {
        bail!("activation")
    };
    send(
        &mut w,
        2,
        Message::Snapshot {
            generation,
            actions: actions.clone(),
        },
    )?;
    let (mut nth, mut answer) = (2, 2);
    loop {
        nth += 1;
        answer += 1;
        let result = match receive(&mut r, nth)? {
            Message::Shutdown => return send(&mut w, answer, Message::Stopped),
            Message::Action {
                generation: g,
                action,
                input,
                extra,
                file,
            } if g == generation && actions.contains(&action) => {
                let data = file.map(|s| STANDARD.decode(s)).transpose()?;
                ensure!(
                    input.len() + extra.len() <= INPUT_LIMIT
                        && data.as_ref().is_none_or(|d| d.len() <= INPUT_LIMIT),
                    "oversize"
                );
                run(&action, &input, &extra, data.as_deref())
            }
            Message::BeginHash {
                generation: g,
                action,
            } if g == generation && actions.contains(&action) && is_stream_hash(&action) => {
                let mut data = Chunks {
                    reader: &mut r,
                    index: &mut nth,
                    bytes: io::Cursor::default(),
                    done: false,
                };
                let answer = hash(&action, &mut data);
                ensure!(data.done, "file stream truncated");
                answer
            }
            Message::BeginExtract {
                generation: g,
                extension,
            } if g == generation
                && id == "knowledge-base"
                && actions.iter().any(|s| s == "extract")
                && extension.len() <= 12 =>
            {
                let mut chunks = Chunks {
                    reader: &mut r,
                    index: &mut nth,
                    bytes: io::Cursor::default(),
                    done: false,
                };
                let mut bytes = vec![];
                (&mut chunks)
                    .take((100 << 20) + 1)
                    .read_to_end(&mut bytes)?;
                ensure!(chunks.done, "文件超过 100 MiB 或未传输完成");
                hash(&extension, &mut io::Cursor::new(bytes))
            }
            _ => bail!("invalid operation"),
        };
        let response = match result {
            Ok(output) if output.len() <= OUTPUT_LIMIT => Message::Result { generation, output },
            Err(reason) => Message::Error {
                generation,
                reason: reason.chars().take(900).collect(),
            },
            _ => Message::Error {
                generation,
                reason: "结果过长，请缩小输入范围".into(),
            },
        };
        let mut frame = Vec::new();
        if send(&mut frame, answer, response).is_err() {
            send(
                &mut w,
                answer,
                Message::Error {
                    generation,
                    reason: "结果编码超出可显示范围".into(),
                },
            )?;
        } else {
            use std::io::Write;
            w.write_all(&frame)?;
            w.flush()?;
        }
    }
}
