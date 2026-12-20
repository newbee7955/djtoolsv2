//! Boundaries used by core, worker SDK and GPUI. No credentials or OS handles in DTOs.
use anyhow::{ensure, Context, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::io::{Read, Write};

pub const MAX_FRAME: usize = 1 << 20;
pub const INPUT_LIMIT: usize = 256 << 10;
pub const OUTPUT_LIMIT: usize = 768 << 10;
pub const ENTRY: &str = "bin/worker.exe";
pub const PUBLISHER: &str = "doujiao-official";
pub const TOOL_ID: &str = "dev-toys";

pub fn valid_profile(name: &str) -> bool {
    let reserved = ["con", "prn", "aux", "nul", "conin$", "conout$"];
    !name.is_empty()
        && name.len() <= 48
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !reserved.contains(&name)
        && !(name.len() == 4
            && (name.starts_with("com") || name.starts_with("lpt"))
            && name.as_bytes()[3].is_ascii_digit())
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Command {
    pub id: String,
    pub title: String,
    pub group: String,
    pub hint: String,
    pub extra: String,
    pub example: String,
    pub example_extra: String,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Version {
    pub major: u16,
    pub min_minor: u16,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Surface {
    pub mode: String,
    pub key: String,
    pub version: u16,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub id: String,
    pub major: u16,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Permission {
    pub op: String,
    pub scope: String,
    pub required: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Manifest {
    pub format: String,
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub target: String,
    pub entry: String,
    pub host: Version,
    pub wire: Version,
    pub data_version: u16,
    pub surface: Surface,
    pub commands: Vec<Command>,
    pub services: Vec<Service>,
    pub permissions: Vec<Permission>,
}
impl Manifest {
    pub fn allows(&self, op: &str) -> bool {
        self.permissions.iter().any(|p| p.op == op)
    }
    pub fn supports(&self, action: &str) -> bool {
        self.commands
            .iter()
            .any(|cmd| cmd.id == format!("{}.{action}", self.id))
    }
}
pub fn read<T: DeserializeOwned>(r: &mut impl Read) -> Result<T> {
    let mut header = [0; 4];
    r.read_exact(&mut header)?;
    let n = u32::from_le_bytes(header) as usize;
    ensure!((1..=MAX_FRAME).contains(&n), "invalid frame size");
    let mut buf = vec![0; n];
    r.read_exact(&mut buf)?;
    serde_json::from_slice(&buf).context("协议消息无效")
}
pub fn write<T: Serialize>(w: &mut impl Write, m: &T) -> Result<()> {
    let data = serde_json::to_vec(m)?;
    ensure!(
        (1..=MAX_FRAME).contains(&data.len()),
        "frame size exceeds limit"
    );
    w.write_all(&(data.len() as u32).to_le_bytes())?;
    w.write_all(&data)?;
    w.flush()?;
    Ok(())
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Frame {
    v: String,
    id: String,
    message: Message,
}
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(
    deny_unknown_fields,
    tag = "kind",
    content = "body",
    rename_all = "camelCase"
)]
pub enum Message {
    Hello {
        nonce: String,
        major: u16,
        minor: u16,
    },
    Ready {
        nonce: String,
        major: u16,
        minor: u16,
        plugin: String,
        version: String,
        surface: u16,
    },
    Activate {
        generation: u64,
    },
    Snapshot {
        generation: u64,
        actions: Vec<String>,
    },
    Action {
        generation: u64,
        action: String,
        input: String,
        extra: String,
        file: Option<String>,
    },
    BeginHash {
        generation: u64,
        action: String,
    },
    BeginExtract {
        generation: u64,
        extension: String,
    },
    FileChunk {
        data: String,
    },
    EndFile,
    Result {
        generation: u64,
        output: String,
    },
    Error {
        generation: u64,
        reason: String,
    },
    Shutdown,
    Stopped,
}
pub fn send(w: &mut impl Write, id: u64, message: Message) -> Result<()> {
    write(
        w,
        &Frame {
            v: "1.0".to_owned(),
            id: id.to_string(),
            message,
        },
    )
}
pub fn receive(r: &mut impl Read, id: u64) -> Result<Message> {
    let f = read::<Frame>(r)?;
    ensure!(
        f.v == "1.0" && f.id == id.to_string(),
        "无效的通信版本或序列号"
    );
    Ok(f.message)
}
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct Status {
    pub profile: String,
    pub installed: Option<Manifest>,
    pub available: Option<String>,
    pub added: Vec<Permission>,
    pub digest: String,
    pub previous: Option<String>,
    pub enabled: bool,
    pub active: bool,
    pub quarantined: bool,
    pub allow_copy: bool,
    pub allow_files: bool,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "type")]
pub enum Request {
    Status,
    Install {
        version: String,
        digest: String,
        approve: bool,
    },
    Rollback,
    Enable {
        on: bool,
    },
    Uninstall,
    Permissions {
        copy: bool,
        files: bool,
    },
    Stop,
    Open,
    Close,
    Run {
        action: String,
        input: String,
        extra: String,
        file: Option<String>,
    },
    Copy {
        receipt: u64,
    },
    Save {
        receipt: u64,
        path: String,
    },
    Cancel,
    Exit,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields, tag = "type")]
pub enum Reply {
    Status {
        status: Box<Status>,
        info: String,
    },
    Output {
        receipt: u64,
        action: String,
        value: String,
    },
    Error {
        reason: String,
    },
    Notice {
        info: String,
    },
    Clipboard {
        value: String,
    },
    Saved,
    Focus,
    Closed,
}
pub fn is_stream_hash(action: &str) -> bool {
    matches!(action, "hash-all" | "md5" | "sha1" | "sha256" | "sha512")
}
#[cfg(test)]
mod tests;
