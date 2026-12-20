//! Screen recording sends commands and small state snapshots only. Media stays local.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Start(Settings),
    Poll,
    Stop,
    Cancel,
    Mute { system: bool, muted: bool },
    Open,
    Locate,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// A display from the latest discovery, or None to ask for a rectangle.
    pub monitor: Option<usize>,
    pub gif: bool,
    pub gif_width: Option<u32>,
    pub compact: bool,
    pub fps: u32,
    pub seconds: Option<u32>,
    pub pointer: bool,
    pub system: bool,
    pub mic: bool,
    pub device: Option<String>,
    pub folder: Option<String>,
}
impl Settings {
    pub fn width(&self) -> u32 {
        self.gif_width.unwrap_or(960)
    }
    pub fn rates(&self) -> &'static [u32] {
        if self.gif {
            &[10, 15, 20, 24, 30]
        } else {
            &[15, 24, 30, 60]
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Stage {
    #[default]
    Idle,
    Preparing,
    Selecting,
    Recording,
    Saving,
    Done,
    Cancelled,
    Failed,
}
impl Stage {
    pub fn busy(self) -> bool {
        matches!(
            self,
            Self::Preparing | Self::Selecting | Self::Recording | Self::Saving
        )
    }
}
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct View {
    pub stage: Stage,
    pub engine: String,
    pub monitors: Vec<String>,
    pub devices: Vec<(String, String)>,
    pub audio_note: String,
    pub folder: String,
    pub elapsed: u64,
    pub system_muted: bool,
    pub mic_muted: bool,
    pub message: String,
    pub output: String,
    pub bytes: u64,
}
