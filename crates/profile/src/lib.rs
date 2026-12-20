//! Per-profile configuration API. Consumers request projections rather than
//! decoding another application's complete (and possibly newer) document.
pub mod vault;
use anyhow::Result;
use dj_studio::Options;
use serde::Deserialize;
use std::path::Path;

#[derive(Default, Deserialize)]
pub struct Paths {
    pub workspace: Option<String>,
    pub downloads: Option<String>,
}
#[derive(Default, Deserialize)]
pub struct Media {
    pub downloads: Option<String>,
    #[serde(default)]
    pub media_path: String,
    #[serde(default)]
    pub media_hash: String,
}
#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Network {
    pub mode: dj_studio::prefs::Mode,
    pub address: String,
    pub user: String,
    pub password: String,
}
pub const PREFERENCES: &str = "preferences.dat";
pub const GENERAL: &str = "general.dat";
pub const MODELS: &str = "ai-v2.dat";
pub const USAGE: &str = "ai-usage-v2.dat";
pub const AUTH: &str = "douyin-auth.dat";
pub fn paths(root: &Path) -> Result<Paths> {
    vault::load(&root.join(PREFERENCES))
}
pub fn media(root: &Path) -> Result<Media> {
    vault::load(&root.join(PREFERENCES))
}
pub fn network(root: &Path) -> Result<Network> {
    vault::load(&root.join(PREFERENCES))
}
pub fn options(root: &Path) -> Result<Options> {
    vault::load(&root.join(GENERAL))
}
pub fn set_options(root: &Path, options: &Options) -> Result<()> {
    vault::save(&root.join(GENERAL), options)
}
pub fn shortcut(root: &Path) -> dj_studio::Shortcut {
    options(root).unwrap_or_default().shortcut
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preferences_are_projected_and_profiles_are_isolated() -> Result<()> {
        let a = tempfile::tempdir()?;
        let b = tempfile::tempdir()?;
        vault::save(
            &a.path().join(PREFERENCES),
            &serde_json::json!({"workspace":"demo", "mode":"future-proxy", "unknown_v3":true,"media_path":"ffmpeg.exe"}),
        )?;
        std::fs::write(a.path().join(MODELS), b"unreadable")?;
        assert_eq!(paths(a.path())?.workspace.as_deref(), Some("demo"));
        assert_eq!(media(a.path())?.media_path, "ffmpeg.exe");
        assert!(network(a.path()).is_err());
        assert!(paths(b.path())?.workspace.is_none());
        Ok(())
    }

    #[test]
    fn legacy_theme_is_a_fallback_and_never_overwrites_a_saved_palette() -> Result<()> {
        use dj_studio::Appearance;
        let profile = tempfile::tempdir()?;
        let root = profile.path();
        let mut watch = ThemeWatch::default();
        set_options(
            root,
            &Options {
                appearance: Appearance::Blue,
                ..Default::default()
            },
        )?;
        assert!(watch.poll(root).unwrap().blue);
        assert!(dj_visual::load(root).blue);
        let mut library = dj_visual::Library::default();
        library.active.font_size = 17;
        dj_visual::save(root, &library).unwrap();
        assert_eq!(watch.poll(root).unwrap().font_size, 17);
        set_options(
            root,
            &Options {
                appearance: Appearance::Dark,
                ..Default::default()
            },
        )?;
        assert_eq!(watch.poll(root), None);
        std::fs::write(root.join(GENERAL), b"invalid")?;
        assert_eq!(watch.poll(root), None);
        assert_eq!(dj_visual::load(root), library.active.tokens());
        Ok(())
    }
}

pub fn lan(root: &Path) -> Result<dj_studio::prefs::LanPreferences> {
    vault::load(&root.join("lan-transfer.dat"))
}
pub fn set_lan(root: &Path, lan: &dj_studio::prefs::LanPreferences) -> Result<()> {
    vault::save(&root.join("lan-transfer.dat"), lan)
}

/// Poll file metadata only. A window never decrypts unrelated preferences
/// or replaces the user's in-progress edits to refresh the palette.
#[derive(Default)]
pub struct AppearanceWatch(Option<std::time::SystemTime>);
impl AppearanceWatch {
    pub fn poll(&mut self, root: &Path) -> Option<dj_studio::Appearance> {
        let stamp = root
            .join(GENERAL)
            .symlink_metadata()
            .ok()?
            .modified()
            .ok()?;
        if self.0 == Some(stamp) {
            return None;
        }
        #[derive(Default, Deserialize)]
        struct Choice {
            appearance: dj_studio::Appearance,
        }
        // Do not keep retrying DPAPI on an unchanged, corrupt older document.
        self.0 = Some(stamp);
        Some(vault::load::<Choice>(&root.join(GENERAL)).ok()?.appearance)
    }
}

/// Bridge earlier encrypted appearance choices without exposing any other
/// field to the host. Only the per-profile background service writes this
/// fallback. Settings and all renderers use the independent visual library.
#[derive(Default)]
pub struct ThemeWatch {
    previous: AppearanceWatch,
    current: dj_visual::Watcher,
}
impl ThemeWatch {
    pub fn poll(&mut self, root: &Path) -> Option<dj_visual::Tokens> {
        use dj_studio::Appearance;
        use dj_visual::Base;
        if let Some(choice) = self.previous.poll(root) {
            let base = match choice {
                Appearance::Light => Base::Light,
                Appearance::Dark => Base::Dark,
                Appearance::Blue => Base::Blue,
            };
            if dj_visual::set_legacy(root, base).is_err() {
                self.previous = AppearanceWatch::default();
            }
        }
        self.current.poll(root)
    }
}
