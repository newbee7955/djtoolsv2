use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Profile {
    pub id: u64,
    pub name: String,
    pub provider: String,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub path_style: bool,
    pub tls: bool,
    pub cdn: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub access: String,
    pub secret: String,
}
impl std::fmt::Debug for Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("[redacted]")
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Op {
    Refresh,
    Poll,
    Test(Profile, Credentials),
    Save(Profile, Credentials),
    Remove(u64),
    Select(u64),
    Connect,
    Browse(String, String),
    More,
    Thumbnails(Vec<String>),
    Upload(Vec<String>),
    Download(Vec<String>, String),
    Delete(Vec<String>),
    Folder(String),
    Rename(String, String),
    CopyLink(String, Option<u32>),
    Preview(String),
    Rotate,
    ClosePreview,
    Play(u32),
    Pause,
    Seek(u64),
    Cancel,
    Clear,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Item {
    pub key: String,
    pub folder: bool,
    pub size: u64,
    pub modified: String,
    pub etag: String,
    pub class: String,
    pub thumbnail: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Job {
    pub key: String,
    pub action: String,
    pub done: u64,
    pub total: u64,
    pub state: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Preview {
    pub key: String,
    pub mime: String,
    pub text: Option<String>,
    pub image: String,
    pub width: u32,
    pub height: u32,
    pub media: bool,
    pub playing: bool,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub rate: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct View {
    #[serde(default)]
    pub progress_only: bool,
    pub profiles: Vec<Profile>,
    pub active: u64,
    pub revision: u64,
    pub buckets: Vec<String>,
    pub bucket: String,
    pub prefix: String,
    // Only the last S3 batch crosses the pipe. Its prefix is already held by the view.
    #[serde(default)]
    pub items_offset: usize,
    #[serde(default)]
    pub thumbnails: Vec<(String, String)>,
    #[serde(default)]
    pub directory_generation: u64,
    pub items: Vec<Item>,
    pub more: bool,
    pub jobs: Vec<Job>,
    pub busy: bool,
    pub message: String,
    pub error: bool,
    pub preview: Option<Preview>,
}
impl View {
    /// While a job is running, keep the existing list, thumbnails and editor.
    pub fn apply_update(&mut self, mut new: Self) {
        if !new.progress_only {
            if new.items_offset != 0 {
                if self.directory_generation != new.directory_generation
                    || self.active != new.active
                    || self.bucket != new.bucket
                    || self.prefix != new.prefix
                    || new.items_offset > self.items.len()
                {
                    self.error = true;
                    self.busy = false;
                    self.message = "目录已更改，请刷新后继续".into();
                    return;
                }
                self.items.truncate(new.items_offset);
                self.items.append(&mut new.items);
                new.items = std::mem::take(&mut self.items);
            }
            *self = new;
            return;
        }
        self.busy = new.busy;
        self.jobs = new.jobs;
        self.message = new.message;
        self.error = new.error;
        if new.preview.is_some() {
            self.preview = new.preview;
        }
    }
}
