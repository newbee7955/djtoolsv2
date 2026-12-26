//! Private user-facing remote support protocol. Identity keys and server
//! session tokens never cross the UI pipe.
use serde::{Deserialize, Serialize};

#[derive(Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Visible(String),
    SendClipboard,
    OpenFolder,
    Login {
        purpose: String,
        email: String,
        password: String,
        invite: String,
        code: String,
        proof: String,
    },
    Logout,
    Account,
    Bind,
    Unbind(String),
    Trust {
        key: String,
        control: bool,
        display: String,
    },
    Revoke(String),
    Pause(bool),
    Online {
        address: String,
        clear: bool,
    },
    Offline,
    Rotate,
    Request {
        peer: String,
        code: String,
        control: bool,
        grant: String,
        key: String,
    },
    AllowView {
        session: String,
        display: String,
    },
    Respond {
        session: String,
        accept: bool,
        display: String,
    },
    Disconnect,
    Codec(VideoMode),
    Quality {
        // None keeps the preferred rate even when this session is capped.
        #[serde(default)]
        fps: Option<u8>,
        quality: u8,
        fast: bool,
        relay: bool,
    },
    Chat(String),
    Options {
        files: bool,
        folder: String,
        text: bool,
        images: bool,
        paths: bool,
    },
    Send(Vec<String>),
    Decide(String, bool),
    Cancel(String),
    ClearTransfers,
    Events {
        session: String,
        #[serde(default)]
        stream_id: u64,
        events: Vec<Input>,
    },
}
impl std::fmt::Debug for Op {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Assist({:?})", std::mem::discriminant(self))
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Input {
    Move(u16, u16),
    Button(u16, u16, u8, bool),
    Wheel(u16, u16, i16),
    Key(String, bool),
    Text(String),
    Release,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub key: String,
    pub code: String,
    pub name: String,
    pub online: bool,
    pub mine: bool,
    pub allowed: String,
    pub display: String,
    pub grant: String,
    pub can_control: bool,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Transfer {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub done: u64,
    pub status: String,
    pub incoming: bool,
    pub terminal: bool,
    pub ask: bool,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VideoMode {
    #[default]
    H264,
    H265,
    Jpeg,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct View {
    pub address: String,
    pub status: String,
    pub online: bool,
    pub connecting: bool,
    pub token_saved: bool,
    pub device: String,
    pub pairing: String,
    pub message: String,
    pub account_message: String,
    pub mobile: bool,
    pub paired: bool,
    pub requester: String,
    pub remaining: u32,
    pub devices: Vec<Device>,
    pub email: String,
    pub account_busy: bool,
    pub paused: bool,
    pub human_url: String,
    pub session: String,
    pub peer: String,
    pub phase: String,
    pub sharing: bool,
    pub control: bool,
    pub displays: Vec<(String, String)>,
    pub display: String,
    pub route: String,
    pub fps: u8,
    #[serde(default)]
    pub codec: VideoMode,
    #[serde(default)]
    pub media: String,
    #[serde(default)]
    pub stream_id: u64,
    pub quality: u8,
    pub fast: bool,
    pub relay: bool,
    pub stats: String,
    pub cursor: String,
    pub pointer: (u16, u16),
    pub frame: Option<String>,
    pub width: u32,
    pub height: u32,
    pub chat: Vec<String>,
    pub transfers: Vec<Transfer>,
    pub files: bool,
    pub folder: String,
    pub text: bool,
    pub images: bool,
    pub paths: bool,
    pub sync: String,
}
