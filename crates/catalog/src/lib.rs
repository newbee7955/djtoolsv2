//! The offline repository pins one host-side Ed25519 key. Never load code from the archive.
mod package;
use anyhow::{ensure, Context, Result};
use dj_contract::*;
use ed25519_dalek::VerifyingKey;
pub use package::{inspect, now, pack};
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

/// The fixture repository is ordered from the first eligible release, then upgrades.
/// A file name alone is never sufficient to offer a package.
pub fn candidate(
    dir: &Path,
    key: &VerifyingKey,
    current: Option<&str>,
) -> Option<(String, PathBuf, String, Vec<Permission>)> {
    candidate_for(dir, key, current, TOOL_ID)
}
pub fn candidate_for(
    dir: &Path,
    key: &VerifyingKey,
    current: Option<&str>,
    id: &str,
) -> Option<(String, PathBuf, String, Vec<Permission>)> {
    let prefix = format!("{id}-");
    let lower = match current {
        Some(v) => Some(semver::Version::parse(v).ok()?),
        None => None,
    };
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).ok()?.flatten() {
        let name = entry.file_name();
        let Some(raw) = name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix))
            .and_then(|n| n.strip_suffix(".djp"))
        else {
            continue;
        };
        let Ok(v) = semver::Version::parse(raw) else {
            continue;
        };
        if v.major == 2
            && lower.as_ref().is_none_or(|b| &v > b)
            && entry.file_type().is_ok_and(|t| t.is_file())
        {
            found.push((v, entry.path()));
        }
    }
    found.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    found.into_iter().find_map(|(v, p)| {
        let (signed, _) = package::open(&p, key).ok()?;
        let m = signed.target.manifest;
        (m.id == id && m.version == v.to_string()).then_some((
            m.version,
            p,
            signed.target.archive,
            m.permissions,
        ))
    })
}

pub fn developer_manifest(ver: &str, commands: Vec<Command>) -> Manifest {
    Manifest {
        format: "dj.plugin/1".into(),
        id: TOOL_ID.into(),
        publisher: PUBLISHER.into(),
        name: "开发者工具".into(),
        version: ver.into(),
        target: "x86_64-pc-windows-msvc".into(),
        entry: ENTRY.into(),
        host: Version {
            major: 2,
            min_minor: 0,
        },
        wire: Version {
            major: 1,
            min_minor: 0,
        },
        data_version: 1,
        surface: Surface {
            mode: "template".into(),
            key: "text-workbench".into(),
            version: 1,
        },
        commands,
        services: ["clipboard", "workspace"]
            .into_iter()
            .map(|id| Service {
                id: id.into(),
                major: 1,
            })
            .collect(),
        permissions: [
            ("clipboard.write", "user-action"),
            ("workspace.read", "selected-file"),
            ("workspace.write", "selected-file"),
        ]
        .into_iter()
        .map(|(op, scope)| Permission {
            op: op.into(),
            scope: scope.into(),
            required: false,
        })
        .collect(),
    }
}
pub fn panel_manifest(id: &str) -> Result<Manifest> {
    let mut m = developer_manifest(
        if id == "knowledge-base" {
            "2.0.2"
        } else {
            "2.0.0"
        },
        vec![],
    );
    type PanelSpec<'a> = (
        &'a str,
        &'a str,
        &'a [&'a str],
        &'a [(&'a str, &'a str, bool)],
    );
    let (name, surface, actions, ops): PanelSpec<'_> = match id {
        "markdown-editor" => (
            "Markdown 编辑器",
            "document-editor",
            &["check"],
            &[
                ("workspace.pick", "user-action", true),
                ("workspace.read", "selected-file", true),
                ("workspace.write", "selected-file", false),
                ("history.read", "selected-file", false),
                ("kb.propose", "user-action", false),
            ],
        ),
        "knowledge-base" => (
            "知识库",
            "knowledge-library",
            &["summarize", "extract"],
            &[
                ("kb.read", "profile", true),
                ("kb.review", "user-action", true),
                ("kb.publish", "user-action", true),
                ("kb.sync", "user-action", false),
                ("workspace.read", "selected-file", false),
            ],
        ),
        _ => anyhow::bail!("未登记的原生面板"),
    };
    m.id = id.into();
    m.name = name.into();
    m.surface.mode = "panel".into();
    m.surface.key = surface.into();
    m.commands = actions
        .iter()
        .map(|a| Command {
            id: format!("{id}.{a}"),
            title: a.to_string(),
            group: name.into(),
            hint: String::new(),
            extra: String::new(),
            example: String::new(),
            example_extra: String::new(),
        })
        .collect();
    m.services.clear();
    m.permissions = ops
        .iter()
        .map(|&(op, scope, required)| {
            let service = op.split('.').next().unwrap();
            if !m.services.iter().any(|s| s.id == service) {
                m.services.push(Service {
                    id: service.into(),
                    major: 1,
                });
            }
            Permission {
                op: op.into(),
                scope: scope.into(),
                required,
            }
        })
        .collect();
    Ok(m)
}
pub fn validate(m: &Manifest) -> Result<()> {
    let expected = developer_manifest(&m.version, vec![]);
    let ver = semver::Version::parse(&m.version)?;
    ensure!(
        ver.major == 2 && ver.pre.is_empty() && ver.build.is_empty(),
        "版本不兼容"
    );
    if m.id != TOOL_ID {
        let mut panel = panel_manifest(&m.id)?;
        panel.version.clone_from(&m.version);
        ensure!(&panel == m, "原生面板声明与宿主不一致");
        return Ok(());
    }
    ensure!(
        m.format == expected.format
            && m.id == TOOL_ID
            && m.publisher == PUBLISHER
            && m.name == expected.name
            && m.entry == ENTRY
            && m.target == expected.target,
        "拒绝未知来源或非原生插件"
    );
    ensure!(
        m.surface == expected.surface
            && m.host == expected.host
            && m.wire == expected.wire
            && m.data_version == 1,
        "不支持的宿主、协议、数据或视图版本"
    );
    let mut ids = HashSet::new();
    ensure!((1..=128).contains(&m.commands.len()), "无效的命令数");
    for c in &m.commands {
        let action = c.id.strip_prefix("dev-toys.").context("无效命令前缀")?;
        ensure!(
            ids.insert(action) && valid_profile(action) && action.len() <= 32,
            "无效或重复命令"
        );
        ensure!(
            !c.group.is_empty()
                && !c.title.is_empty()
                && c.group.len() <= 60
                && c.title.len() <= 120
                && c.hint.len() + c.extra.len() <= 1024
                && c.example.len() + c.example_extra.len() <= 8192,
            "工具描述过长或缺失"
        );
    }
    let mut services = HashSet::new();
    for s in &m.services {
        ensure!(
            expected.services.contains(s) && services.insert(s.id.as_str()),
            "无效服务"
        )
    }
    let mut ops = HashSet::new();
    for p in &m.permissions {
        ensure!(
            expected.permissions.contains(p)
                && ops.insert(&p.op)
                && services.contains(p.op.split('.').next().unwrap_or_default()),
            "无效授权"
        )
    }
    ensure!(serde_json::to_vec(m)?.len() <= 128 * 1024, "清单过大");
    Ok(())
}

#[derive(Debug, Clone)]
pub struct State {
    pub active: Option<String>,
    pub previous: Option<String>,
    pub enabled: bool,
}
pub struct Catalog {
    id: String,
    db: Connection,
    dir: PathBuf,
    key: VerifyingKey,
}
impl Catalog {
    pub fn open(root: &Path, key: &VerifyingKey) -> Result<Self> {
        Self::for_plugin(root, key, TOOL_ID)
    }
    pub fn for_plugin(root: &Path, key: &VerifyingKey, id: &str) -> Result<Self> {
        if id != TOOL_ID {
            panel_manifest(id)?;
        }
        let dir = root.join("packages");
        fs::create_dir_all(&dir)?;
        // On Windows tempfile persists with MoveFileExW. Keep the verbatim
        // prefix on both paths when the two pinned digests exceed MAX_PATH.
        #[cfg(windows)]
        let dir = fs::canonicalize(&dir)?;
        let db = Connection::open(root.join("plugins.sqlite"))?;
        db.execute_batch("PRAGMA synchronous=FULL;
   CREATE TABLE IF NOT EXISTS packages(version TEXT PRIMARY KEY, metadata BLOB NOT NULL);
   CREATE TABLE IF NOT EXISTS crashes(version TEXT PRIMARY KEY, count INTEGER NOT NULL);
   CREATE TABLE IF NOT EXISTS state(id INTEGER PRIMARY KEY CHECK(id=1),active TEXT,previous TEXT,enabled INTEGER NOT NULL);
   INSERT OR IGNORE INTO state VALUES(1,NULL,NULL,1);")?;
        Ok(Self {
            db,
            dir,
            key: *key,
            id: id.into(),
        })
    }
    pub fn record_crash(&self) -> Result<()> {
        self.db.execute("INSERT INTO crashes(version,count) SELECT active,1 FROM state WHERE active IS NOT NULL ON CONFLICT(version) DO UPDATE SET count=MIN(count+1,3)",[])?;
        Ok(())
    }
    pub fn clear_crashes(&self) -> Result<()> {
        self.db.execute(
            "DELETE FROM crashes WHERE version=(SELECT active FROM state)",
            [],
        )?;
        Ok(())
    }
    pub fn quarantined(&self) -> Result<bool> {
        Ok(self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM crashes JOIN state ON version=active WHERE count>=3)",
            [],
            |r| r.get(0),
        )?)
    }
    pub fn state(&self) -> Result<State> {
        Ok(self.db.query_row(
            "SELECT active,previous,enabled FROM state WHERE id=1",
            [],
            |r| {
                Ok(State {
                    active: r.get(0)?,
                    previous: r.get(1)?,
                    enabled: r.get(2)?,
                })
            },
        )?)
    }
    fn load(&self, version: &str) -> Result<(Manifest, Vec<u8>, PathBuf)> {
        let meta: Vec<u8> = self.db.query_row(
            "SELECT metadata FROM packages WHERE version=?",
            [version],
            |r| r.get(0),
        )?;
        let signed = package::verify(&meta, &self.key, false)?;
        ensure!(signed.target.manifest.id == self.id, "插件与安装目录不符");
        ensure!(signed.target.manifest.version == version, "版本记录已损坏");
        let path = self.dir.join(&signed.target.digest);
        let data = package::read_bounded(&path, package::IMAGE_LIMIT)?;
        ensure!(
            package::digest(&data) == signed.target.digest,
            "本地插件内容已变更，请重新安装"
        );
        Ok((signed.target.manifest, data, path))
    }
    pub fn verified(&self) -> Result<(Manifest, Vec<u8>)> {
        let (m, data, _) = self.load(&self.state()?.active.context("插件未安装")?)?;
        Ok((m, data))
    }
    pub fn current(&self) -> Result<(Manifest, PathBuf)> {
        let (m, _, p) = self.load(&self.state()?.active.context("插件未安装")?)?;
        Ok((m, p))
    }
    pub fn install(
        &mut self,
        path: &Path,
        approve: bool,
        health: impl FnOnce(&Manifest, &[u8]) -> Result<()>,
    ) -> Result<()> {
        self.install_pinned(path, None, approve, health)
    }
    pub fn install_pinned(
        &mut self,
        path: &Path,
        expected: Option<&str>,
        approve: bool,
        health: impl FnOnce(&Manifest, &[u8]) -> Result<()>,
    ) -> Result<()> {
        let (signed, data) = package::open(path, &self.key)?;
        ensure!(signed.target.manifest.id == self.id, "禁止跨插件安装");
        ensure!(
            expected.is_none_or(|v| v == signed.target.archive),
            "安装包发生变化，请刷新并重新确认"
        );
        let m = &signed.target.manifest;
        let before = self.state()?;
        let old = if let Some(v) = &before.active {
            ensure!(
                semver::Version::parse(&m.version)? > semver::Version::parse(v)?,
                "仅接受更高版本，降级请使用回退"
            );
            Some(self.load(v)?.0)
        } else {
            None
        };
        ensure!(
            approve
                || m.permissions
                    .iter()
                    .all(|p| old.as_ref().is_some_and(|o| o.permissions.contains(p))),
            "请先确认新增权限"
        );
        let known: Option<Vec<u8>> = self
            .db
            .query_row(
                "SELECT metadata FROM packages WHERE version=?",
                [&m.version],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(metadata) = known {
            ensure!(
                package::verify(&metadata, &self.key, false)?.target.archive
                    == signed.target.archive,
                "拒绝相同版本不同内容"
            );
        }
        if before.enabled {
            health(m, &data)?;
        }
        // Bytes are content-addressed. A crash before commit can only leave an unreferenced file.
        let dest = self.dir.join(&signed.target.digest);
        if !dest.exists() || package::read_bounded(&dest, package::IMAGE_LIMIT)? != data {
            use std::io::Write;
            let mut tmp = tempfile::NamedTempFile::new_in(&self.dir)?;
            tmp.write_all(&data)?;
            tmp.as_file().sync_all()?;
            tmp.persist(&dest)?;
        }
        let tx = self.db.transaction()?;
        tx.execute(
            "INSERT OR IGNORE INTO packages VALUES(?,?)",
            params![m.version, serde_json::to_vec(&signed)?],
        )?;
        let prev: Vec<u8> = tx.query_row(
            "SELECT metadata FROM packages WHERE version=?",
            [&m.version],
            |r| r.get(0),
        )?;
        ensure!(
            package::verify(&prev, &self.key, false)?.target.archive == signed.target.archive,
            "拒绝相同版本不同内容"
        );
        tx.execute(
            "UPDATE state SET previous=active,active=? WHERE id=1",
            [&m.version],
        )?;
        tx.commit()?;
        Ok(())
    }
    pub fn rollback(&mut self, health: impl FnOnce(&Manifest, &[u8]) -> Result<()>) -> Result<()> {
        let s = self.state()?;
        let (m, img, _) = self.load(&s.previous.context("没有可回退的版本")?)?;
        if s.enabled {
            health(&m, &img)?;
        }
        self.db.execute(
            "UPDATE state SET previous=active,active=previous WHERE id=1",
            [],
        )?;
        Ok(())
    }
    pub fn enable(&self, on: bool) -> Result<()> {
        ensure!(self.state()?.active.is_some(), "插件未安装");
        if on {
            self.verified()?;
        }
        if on {
            self.clear_crashes()?;
        }
        self.db
            .execute("UPDATE state SET enabled=? WHERE id=1", [on])?;
        Ok(())
    }
    pub fn uninstall(&mut self) -> Result<()> {
        let tx = self.db.transaction()?;
        tx.execute_batch(
            "UPDATE state SET previous=NULL,active=NULL,enabled=1 WHERE id=1;DELETE FROM packages;DELETE FROM crashes;",
        )?;
        tx.commit()?;
        for entry in fs::read_dir(&self.dir)? {
            let f = entry?;
            let name = f.file_name();
            let name = name.to_string_lossy();
            if name.len() == 64
                && name.bytes().all(|c| c.is_ascii_hexdigit())
                && f.file_type()?.is_file()
            {
                fs::remove_file(f.path())?;
            }
        }
        Ok(())
    }
}
