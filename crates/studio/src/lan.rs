use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Start(String),
    Stop,
    Rotate,
    Direct(bool),
    Directory(Option<String>),
    Folder,
    Share(Vec<String>),
    Unshare(String),
    Open(String),
    Locate(String),
    Delete(String),
    Send(String),
    Clear,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub time: String,
    pub sender: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub sender: String,
    pub time: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub ips: Vec<String>,
    pub address: String,
    pub ip: String,
    pub pin: String,
    pub qr: Vec<u8>,
    pub direct: bool,
    pub devices: Vec<String>,
    pub folder: String,
    pub shared: Vec<Item>,
    pub received: Vec<Item>,
    pub messages: Vec<Message>,
    pub uploads: usize,
}
