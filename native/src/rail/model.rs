use super::*;
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(super) struct Preferences {
    pub collapsed: bool,
    pub width: i32,
    pub pinned: Vec<String>,
    pub order: Vec<String>,
    pub recent: Vec<String>,
}
impl Preferences {
    pub fn read(path: &Path) -> Self {
        let mut p: Self = std::fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        if !(168..=360).contains(&p.width) {
            p.width = 208
        }
        let mut seen = std::collections::HashSet::new();
        for list in [&mut p.pinned, &mut p.order] {
            list.retain(|id| id != "settings" && seen.insert(id.clone()))
        }
        p
    }
    pub fn write(&self, path: &Path) -> Result<()> {
        let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
        serde_json::to_writer(&mut file, self)?;
        file.persist(path)?;
        Ok(())
    }
    pub fn remember(&mut self, id: &str) {
        self.recent.retain(|s| s != id);
        self.recent.insert(0, id.into());
        self.recent.truncate(12)
    }
    // Keep absent entries in their original slots. Only move the dragged ID.
    pub fn place(&mut self, id: &str, pinned: bool, before: Option<&str>) {
        if before == Some(id) || id == "settings" {
            return;
        }
        self.pinned.retain(|s| s != id);
        self.order.retain(|s| s != id);
        let dst = if pinned {
            &mut self.pinned
        } else {
            &mut self.order
        };
        let at = dst
            .iter()
            .position(|s| Some(s.as_str()) == before)
            .unwrap_or(dst.len());
        dst.insert(at, id.into())
    }
    pub fn ensure_order(&mut self, items: &[Item]) {
        for item in items.iter().filter(|x| x.movable()) {
            if !self.order.contains(&item.id) && !self.pinned.contains(&item.id) {
                self.order.push(item.id.clone())
            }
        }
    }
}
pub(super) fn matches(index: &str, query: &str) -> bool {
    query.split_whitespace().all(|word| index.contains(word))
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Target {
    Home,
    Open(usize),
    Install(usize),
    Action(usize, usize),
}
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Status {
    #[default]
    Closed,
    Open,
    Detached,
    Loading,
    Failed,
    Disabled,
}
#[derive(Clone)]
pub(super) struct Item {
    pub id: String,
    pub title: String,
    pub icon: String,
    pub index: String,
    pub command: Target,
    pub status: Status,
    pub active: bool,
}
impl Item {
    pub fn movable(&self) -> bool {
        matches!(self.command, Target::Open(_)) && self.id != "settings"
    }
    pub fn enabled(&self) -> bool {
        self.status != Status::Disabled
    }
}
pub(super) fn snapshot(ui: &Manager) -> Vec<Item> {
    let mut items = vec![];
    let active = ui.selected.as_ref().or(ui.space.active.as_ref());
    for (i, r) in ui.rows.iter().enumerate() {
        let a = &r.app;
        let status = if !r.installed && r.remote.is_some() {
            Status::Closed
        } else if !r.installed || !r.enabled {
            Status::Disabled
        } else if let Some(op) = ui.opening.iter().find(|op| op.id == a.id) {
            if op.error.is_some() {
                Status::Failed
            } else if op.since.elapsed() >= Duration::from_millis(150) {
                Status::Loading
            } else {
                Status::Closed
            }
        } else if let Some(p) = ui.space.panes.iter().find(|p| p.id == a.id) {
            if p.floating() {
                Status::Detached
            } else {
                Status::Open
            }
        } else {
            Status::Closed
        };
        let index = format!(
            "{} {} {} {}",
            a.title,
            a.id,
            a.keywords.join(" "),
            a.summary
        )
        .to_lowercase();
        let item = Item {
            id: a.id.clone(),
            title: if !r.installed && r.remote.is_some() {
                format!("安装 {}", a.title)
            } else {
                a.title.clone()
            },
            icon: if a.icon.is_empty() {
                "plugin".into()
            } else {
                a.icon.clone()
            },
            command: if !r.installed && r.remote.is_some() {
                Target::Install(i)
            } else {
                Target::Open(i)
            },
            status,
            active: active == Some(&a.id),
            index,
        };
        items.push(item.clone());
        if r.installed && item.enabled() {
            for (j, action) in a.actions.iter().enumerate() {
                items.push(Item {
                    title: format!("{}  ·  {}", a.title, action.title),
                    index: format!(
                        "{} {} {}",
                        item.index,
                        action.title,
                        action.keywords.join(" ")
                    )
                    .to_lowercase(),
                    command: Target::Action(i, j),
                    active: false,
                    ..item.clone()
                });
            }
        }
    }
    items.push(Item {
        id: String::new(),
        title: "插件中心".into(),
        icon: "center".into(),
        index: "插件中心 chajianzhongxin cjzx center 管理 安装".into(),
        status: Status::Closed,
        command: Target::Home,
        active: active.is_none(),
    });
    items
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cross_section_and_reinstall() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("rail.json");
        let mut p = Preferences::read(&file);
        assert_eq!(p.width, 208);
        for id in ["a", "missing", "b"] {
            p.place(id, false, None)
        }
        p.place("b", true, None);
        p.place("settings", true, None);
        assert_eq!(p.pinned, ["b"]);
        p.place("b", false, Some("a"));
        p.place("a", false, Some("a"));
        p.remember("a");
        p.remember("b");
        p.remember("a");
        p.write(&file)?;
        let saved = Preferences::read(&file);
        assert_eq!(saved.order, ["b", "a", "missing"]);
        assert_eq!(saved.recent, ["a", "b"]);
        assert!(Preferences::read(&dir.path().join("other"))
            .order
            .is_empty());
        Ok(())
    }
    #[test]
    fn recover_bad_preferences() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("rail.json");
        std::fs::write(
            &file,
            r#"{"width":9999,"pinned":["a","a"],"order":["settings","a","b"]}"#,
        )?;
        let p = Preferences::read(&file);
        assert_eq!(p.width, 208);
        assert_eq!(p.pinned, ["a"]);
        assert_eq!(p.order, ["b"]);
        std::fs::write(&file, "{")?;
        assert!(Preferences::read(&file).pinned.is_empty());
        Ok(())
    }
    #[test]
    fn match_manifest_aliases() {
        let s = "相册 xiangce xc 地图";
        for q in ["相册", "xiang", "xc 地图", "地图"] {
            assert!(matches(s, q))
        }
        assert!(!matches(s, "xc 文档"));
    }
}
