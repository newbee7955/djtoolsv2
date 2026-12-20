//! Narrow native view bridge. Share the existing typed navigation contract.
use anyhow::{ensure, Context, Result};
use std::{
    path::{Path, PathBuf},
    process::Command,
};
#[path = "../../runtime-service/src/vault.rs"]
mod vault;
include!("../../runtime-service/src/id.rs");
mod links {
    include!("../../runtime-service/src/links.rs");
}
pub use links::{apps, open, receive, route, Link};
pub fn profile_root() -> Result<PathBuf> {
    dj_native::profile_dir(&links::profile()?)
}
pub fn title() -> String {
    let mut title = apps()
        .into_iter()
        .find(|a| a.id == ID)
        .map(|a| a.title)
        .unwrap_or_else(|| ID.into());
    if cfg!(feature = "sample") {
        if let Ok(version) = std::env::var("DOUJIAO_VIEW_VERSION") {
            title.push_str(&format!(" · {version}"));
        }
    }
    title
}
