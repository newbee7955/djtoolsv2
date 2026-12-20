pub const ID: &str = if cfg!(feature = "knowledge") {
    "knowledge-base"
} else if cfg!(feature = "settings") {
    "settings"
} else if cfg!(feature = "downloader") {
    "video-downloader"
} else if cfg!(feature = "samba") {
    "samba-manager"
} else if cfg!(feature = "album") {
    "time-album"
} else if cfg!(feature = "clips") {
    "clipboard-history"
} else if cfg!(feature = "lan") {
    "lan-transfer"
} else if cfg!(feature = "picture") {
    "image-editor"
} else if cfg!(feature = "stash") {
    "drop-shelf"
} else if cfg!(feature = "assist") {
    "remote-assist"
} else if cfg!(feature = "analyzer") {
    "video-analyzer"
} else if cfg!(feature = "storage") {
    "object-storage"
} else if cfg!(feature = "recorder") {
    "screen-recorder"
} else if cfg!(feature = "tools") {
    "dev-toys"
} else if cfg!(feature = "files") {
    "file-workspace"
} else {
    "markdown-editor"
};
