use serde::{Deserialize, Serialize};
pub type XY = (i32, i32);
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Tool {
    Pan,
    Rect,
    Oval,
    Arrow,
    Line,
    Pen,
    Marker,
    Number,
    Text,
    Block,
    Blur,
    Crop,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mark {
    pub tool: Tool,
    pub points: Vec<XY>,
    pub rgb: u32,
    pub size: u32,
    pub fill: bool,
    pub text: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Blank,
    Open(String),
    Paste(String),
    Screen,
    Draw(Mark),
    ResetNumber,
    Crop(XY, XY),
    Flip,
    Rotate,
    Undo,
    Redo,
    ClearMarks,
    Close,
    Copy,
    Save,
    Export(String),
    Gallery(usize),
    Reopen(String),
    Locate(String),
    Delete(String),
    DeleteAll,
}
#[derive(Default, Debug, Clone, Serialize, Deserialize)]
pub struct View {
    pub width: u32,
    pub height: u32,
    pub next: u32,
    pub undo: bool,
    pub redo: bool,
    pub fit: bool,
    pub preview: Option<String>,
    pub items: Vec<(String, String)>,
    pub total: usize,
    pub offset: usize,
    pub message: String,
}
