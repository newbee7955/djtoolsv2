//! Connector settings stay in the profile's Windows vault. Knowledge databases
//! contain only provenance, sync cursors and reviewable document snapshots.
use super::{kb_home, session, Studio};
use crate::{remote, vault};
use anyhow::{bail, ensure, Context, Result};
use chrono::{DateTime, Local};
use dj_knowledge::Knowledge;
use dj_studio::{kb, sources::*, Provider, Update};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, LazyLock, Mutex,
    },
    time::{Duration, Instant},
};
use url::Url;

mod http;
mod jobs;
mod runs;
use super::processing::policy;
use dj_studio::processing::{choose, Policy, Recipe};
mod local;
pub(crate) use jobs::{cancel_all, schedule};
#[cfg(test)]
mod tests;
#[cfg(test)]
use jobs::{can_advance, diff, Saved};
const PAGE: usize = 40;
fn now() -> i64 {
    dj_catalog::now() as i64
}
fn when(time: i64) -> String {
    if time <= 0 {
        return String::new();
    }
    DateTime::from_timestamp(time, 0)
        .map(|t| t.with_timezone(&Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
fn when_utc(time: i64) -> String {
    if time <= 0 {
        return String::new();
    }
    DateTime::from_timestamp(time, 0)
        .map(|t| t.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}
fn sanitize_error(msg: &str, limit: usize) -> String {
    let cleaned = msg
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        return "未知错误".into();
    }
    // Redact common credential/header fragments if an upstream error echoes them.
    let redacted = if cleaned.to_ascii_lowercase().contains("bearer ")
        || cleaned.to_ascii_lowercase().contains("authorization")
        || cleaned.to_ascii_lowercase().contains("token=")
        || cleaned.to_ascii_lowercase().contains("password=")
    {
        "请求失败（详情已脱敏）".to_owned()
    } else {
        cleaned.to_owned()
    };
    redacted.chars().take(limit).collect()
}
fn clip(s: &str, limit: usize) -> String {
    s.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(limit)
        .collect::<String>()
        .trim()
        .to_owned()
}
fn unique(items: &mut Vec<String>, limit: usize, max: usize) -> Result<()> {
    let mut seen = HashSet::new();
    for i in items.iter_mut() {
        *i = i.trim().to_owned();
        ensure!(
            !i.chars().any(char::is_control) && i.chars().count() <= max,
            "筛选条件过长或含有控制字符"
        );
    }
    items.retain(|i| !i.is_empty() && seen.insert(i.clone()));
    ensure!(items.len() <= limit, "筛选范围最多 {limit} 项");
    Ok(())
}
fn numeric(s: &str) -> bool {
    !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_digit())
}
fn safe_key(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}
fn balanced(s: &str) -> bool {
    let mut level = 0;
    let mut quote = None;
    let mut escaped = false;
    for ch in s.chars() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if let Some(q) = quote {
            if q == ch {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => level += 1,
            ')' => {
                level -= 1;
                if level < 0 {
                    return false;
                }
            }
            _ => {}
        }
    }
    level == 0 && quote.is_none() && !escaped
}
fn loopback(u: &Url) -> bool {
    matches!(u.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))
}
fn normalize(c: &mut Config, saving: bool) -> Result<()> {
    ensure!(
        matches!(c.recipe, None | Some(Recipe::Legacy | Recipe::Project)),
        "来源仅支持项目资料或原方式"
    );
    let url = Url::parse(c.base.trim()).context("服务地址无效")?;
    ensure!(
        c.base.len() <= 2048
            && url.host_str().is_some()
            && url.password().is_none()
            && url.username().is_empty()
            && url.query().is_none()
            && url.fragment().is_none()
            && !c.base.contains(['\n', '\r', '\\']),
        "请使用不带凭据、参数或片段的站点地址"
    );
    ensure!(
        url.scheme() == "https" || url.scheme() == "http" && (loopback(&url) || c.allow_http),
        "请使用 HTTPS。可信内网明文 HTTP 需明确勾选风险确认"
    );
    c.base = url.as_str().trim_end_matches('/').to_owned();
    if c.cloud && c.provider == Provider::Confluence && url.path() == "/" {
        c.base.push_str("/wiki")
    }
    c.account = c.account.trim().to_owned();
    if c.basic {
        ensure!(
            !c.account.is_empty()
                && c.account.len() <= 512
                && !c.account.chars().any(char::is_control)
                && !c.account.contains(':'),
            "Basic 认证需要有效用户名"
        )
    } else {
        c.account.clear()
    }
    if !saving {
        return Ok(());
    }
    c.name = c.name.trim().to_owned();
    c.space = c.space.trim().to_owned();
    c.kind = c.kind.trim().to_owned();
    ensure!(
        !c.name.is_empty() && c.name.chars().count() <= 40 && !c.name.chars().any(char::is_control),
        "名称长度为 1 至 40 字"
    );
    ensure!(
        !c.space.is_empty()
            && c.space.chars().count() <= 40
            && !c
                .space
                .contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            && !c.space.starts_with('.')
            && !c.space.chars().any(char::is_control),
        "目标空间无效"
    );
    ensure!(
        !c.kind.is_empty() && c.kind.len() <= 80 && !c.kind.chars().any(char::is_control),
        "条目类型无效"
    );
    ensure!(
        c.category.chars().count() <= 120 && !c.category.chars().any(char::is_control),
        "分类过长或含有控制字符"
    );
    if c.provider == Provider::Jira {
        for k in &mut c.keys {
            k.make_ascii_uppercase()
        }
        c.pages.clear();
    }
    unique(&mut c.keys, 50, 64)?;
    unique(&mut c.pages, 50, 32)?;
    unique(&mut c.labels, 20, 80)?;
    ensure!(
        c.keys.iter().all(|s| safe_key(s)) && c.pages.iter().all(|s| numeric(s)),
        "项目或空间 Key 无效，页面 ID 只能使用数字"
    );
    ensure!(
        c.extra.chars().count() <= 2000
            && balanced(&c.extra)
            && !c.extra.chars().any(char::is_control),
        "JQL 或 CQL 过长、括号或引号不匹配"
    );
    ensure!(
        (5..=1440).contains(&c.minutes) && (1..=50000).contains(&c.limit) && c.delay <= 5000,
        "间隔 5–1440 分钟，条数 1–50000，请求间隔 0–5000 毫秒"
    );
    ensure!(
        !c.enabled || !c.keys.is_empty() || !c.pages.is_empty(),
        "定时同步需要选择范围"
    );
    if c.private {
        c.ai = false;
    }
    Ok(())
}
#[derive(Serialize, Deserialize, Clone)]
struct Connector {
    config: Config,
    secret: String,
    revision: u64,
    #[serde(default)]
    scope: String,
}
impl Connector {
    fn source(&self) -> String {
        format!("{:?}-{:016x}", self.config.provider, self.config.id)
    }
}
#[derive(Serialize, Deserialize, Default)]
struct Store {
    connectors: Vec<Connector>,
}
impl Store {
    fn load(profile: &Path) -> Result<Self> {
        vault::load(&profile.join("sources.dat"))
    }
    fn persist(&self, profile: &Path) -> Result<()> {
        vault::save(&profile.join("sources.dat"), self)
    }
    fn configs(&self) -> Vec<Config> {
        self.connectors.iter().map(|c| c.config.clone()).collect()
    }
    fn get(&self, id: u64) -> Result<&Connector> {
        self.connectors
            .iter()
            .find(|c| c.config.id == id)
            .context("连接器已删除，请刷新")
    }
    // A denial is recorded in the owning library. An empty denial history
    // in a different library cannot authorize reuse of the profile secret.
    fn reused_credentials(&self, db: &Connection, d: &Draft) -> Result<Option<&Connector>> {
        if d.token.is_some() {
            return Ok(None);
        }
        ensure!(d.config.id != 0, "请填写 PAT 或密码");
        let old = self.get(d.config.id)?;
        ensure!(
            old.scope == scope_id(db)? && runs::authorized(db, old)?,
            "请重新填写凭据并核对当前资料库"
        );
        Ok(Some(old))
    }
    fn save_bound(&mut self, db: &Connection, d: Draft) -> Result<Config> {
        self.reused_credentials(db, &d)?;
        let scope = scope_id(db)?;
        let saved = self.save(d)?;
        self.connectors
            .iter_mut()
            .find(|c| c.config.id == saved.id)
            .context("找不到新连接器")?
            .scope = scope;
        Ok(saved)
    }
    fn resolve(&self, d: Draft, saving: bool) -> Result<Connector> {
        let mut config = d.config;
        normalize(&mut config, saving)?;
        let old = if config.id != 0 {
            Some(self.get(config.id)?)
        } else {
            None
        };
        let secret = match d.token {
            Some(token) => token.trim().to_owned(),
            None => {
                let saved = old.context("请填写 PAT 或密码")?;
                let previous = &saved.config;
                ensure!(
                    config.base == previous.base
                        && config.provider == previous.provider
                        && config.account == previous.account
                        && config.basic == previous.basic,
                    "地址或身份变更，请重新输入凭据"
                );
                saved.secret.clone()
            }
        };
        ensure!(
            !secret.is_empty() && secret.len() <= 4096 && !secret.chars().any(char::is_control),
            "请填写有效凭据"
        );
        config.has_secret = true;
        if config.id == 0 {
            config.id = rand::random::<u64>() >> 1;
        }
        Ok(Connector {
            config,
            secret,
            scope: String::new(),
            revision: rand::random::<u64>() >> 1,
        })
    }
    fn save(&mut self, d: Draft) -> Result<Config> {
        let conn = self.resolve(d, true)?;
        let config = conn.config.clone();
        if let Some(old) = self
            .connectors
            .iter_mut()
            .find(|v| v.config.id == config.id)
        {
            ensure!(
                config.provider == old.config.provider && config.base == old.config.base,
                "为避免覆盖其他站点的资料，请为新站点创建独立连接器"
            );
            *old = conn;
        } else {
            ensure!(self.connectors.len() < 100, "连接器最多 100 个");
            self.connectors.push(conn);
        }
        Ok(config)
    }
}
pub(crate) enum Pending {
    Inventory(Vec<Origin>),
    Remote(jobs::Plan),
    Local(local::Remap),
}

fn connection(home: &Path) -> Result<Connection> {
    let db = Connection::open_with_flags(
        home.join("knowledge.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_WRITE,
    )?;
    db.busy_timeout(Duration::from_secs(5))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS connector_runs(
        connector INTEGER PRIMARY KEY,started INTEGER DEFAULT 0,cursor INTEGER DEFAULT 0,full INTEGER DEFAULT 0,revision INTEGER DEFAULT 0,status TEXT DEFAULT '',result TEXT DEFAULT '');
        CREATE TABLE IF NOT EXISTS connector_items(
        connector INTEGER, external TEXT,entry INTEGER, stamp TEXT, revision INTEGER, missing INTEGER DEFAULT 0, skipped INTEGER DEFAULT 0, url TEXT,
        PRIMARY KEY(connector,external));
        CREATE INDEX IF NOT EXISTS connector_entry ON connector_items(entry);
        CREATE TABLE IF NOT EXISTS connector_fields(entry INTEGER PRIMARY KEY,category TEXT,tags TEXT);
        CREATE TABLE IF NOT EXISTS source_hashes(entry INTEGER PRIMARY KEY,bytes INTEGER,digest TEXT,archived INTEGER);
        CREATE TABLE IF NOT EXISTS source_library(id INTEGER PRIMARY KEY CHECK(id=1),scope TEXT NOT NULL);
        INSERT OR IGNORE INTO source_library(id,scope) VALUES(1,lower(hex(randomblob(16))));")?;
    let has_skipped: bool = db
        .prepare("SELECT 1 FROM pragma_table_info('connector_items') WHERE name='skipped'")?
        .exists([])?;
    if !has_skipped {
        db.execute(
            "ALTER TABLE connector_items ADD COLUMN skipped INTEGER DEFAULT 0",
            [],
        )?;
    }
    runs::prepare(&db)?;
    Ok(db)
}

fn scope_id(db: &Connection) -> Result<String> {
    let id: String = db.query_row("SELECT scope FROM source_library WHERE id=1", [], |r| {
        r.get(0)
    })?;
    ensure!(
        id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
        "资料库标识无效"
    );
    Ok(id)
}

fn private_space(db: &Connection, category: &str) -> Result<bool> {
    if !db
        .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name='record_spaces'")?
        .exists([])?
    {
        return Ok(false);
    }
    let name = category.split('/').next().unwrap_or("");
    Ok(db
        .prepare("SELECT 1 FROM record_spaces WHERE private AND name=?")?
        .exists([name])?)
}

impl Studio {
    pub(crate) fn source_action(&mut self, op: Op) -> Result<Update> {
        let ai_enabled = super::capture::prefs(&self.root).is_ok_and(|p| p.ai);
        if let Op::Trial { id, space, recipe } = &op {
            let db = Connection::open_with_flags(
                self.kb_path().join("knowledge.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
            )?;
            let tx = db.unchecked_transaction()?;
            let store = Store::load(&self.root)?;
            let c = store.get(*id)?;
            let p = policy(&tx, space)?;
            let trial = jobs::trial(&tx, c, recipe.or(p.recipe))?;
            let configs = store.configs();
            let states = jobs::statuses(&tx, &configs)?;
            return Ok(Update::Sources(Box::new(View {
                trial: Some(trial),
                ai_enabled,
                configs,
                states,
                ..Default::default()
            })));
        }
        self.library.ensure_ready()?;
        let home = self.kb_path();
        let db = connection(&home)?;
        let scope = scope_id(&db)?;
        let mut store = Store::load(&self.root)?;
        let mut v = View {
            ai_enabled,
            ..Default::default()
        };
        let test_only = matches!(&op, Op::Test(_));
        match op {
            Op::Refresh => {
                self.source_pending = None;
                v.reset = true;
                let library = self.kb.records(Default::default())?.config;
                v.spaces = library
                    .spaces
                    .into_iter()
                    .filter(|(name, _)| name != "收件箱")
                    .collect();
                v.policies = v
                    .spaces
                    .iter()
                    .map(|(name, _)| Ok((name.clone(), policy(&db, name)?)))
                    .collect::<Result<_>>()?;
                v.types = library
                    .templates
                    .into_iter()
                    .map(|t| (t.id, t.label))
                    .collect();
            }
            Op::Save(d) => {
                let id = d.config.id;
                let _lock = jobs::editable(id)?;
                store.save_bound(&db, d)?;
                store.persist(&self.root)?;
                self.source_pending = None;
                v.saved = true;
                v.notice = "连接器已保存，凭据由当前 Windows 用户加密保管".into();
            }
            Op::Delete(id) => {
                let _lock = jobs::editable(id)?;
                store.get(id)?;
                store.connectors.retain(|c| c.config.id != id);
                store.persist(&self.root)?;
                self.source_pending = None;
                runs::remove(&db, id)?;
                db.execute("DELETE FROM connector_runs WHERE connector=?", [id])?;
                db.execute("DELETE FROM connector_fields WHERE entry IN (SELECT entry FROM connector_items WHERE connector=?)",[id])?;
                db.execute("DELETE FROM connector_items WHERE connector=?", [id])?;
                v.notice = "已删除连接器及凭据，保留本地资料".into();
            }
            Op::Test(d) | Op::Discover(d) => {
                let _guard = if d.token.is_none() {
                    Some(jobs::editable(d.config.id)?)
                } else {
                    None
                };
                let saved = store.reused_credentials(&db, &d)?;
                let conn = store.resolve(d, false)?;
                let client = http::Client::new(&conn, self.prefs.proxy()?.as_deref(), None)?;
                let result: Result<()> = (|| {
                    if test_only {
                        v.notice = client.check()?;
                    } else {
                        let list = client.discover()?;
                        v.notice = format!("共读取 {} 个项目或空间，可勾选多个", list.len());
                        v.choices = Some(list);
                    }
                    Ok(())
                })();
                if let (Some(old), Err(error)) = (saved, &result) {
                    if jobs::auth_error(&error.to_string()) {
                        let batch = runs::begin(&db, old, policy(&db, &old.config.space)?.rev)?;
                        runs::finish(&db, old.config.id, batch, true)?;
                    }
                }
                result?;
            }
            Op::Details(run, filter, offset) => {
                let id = runs::owner(&db, run)?;
                ensure!(store.get(id)?.scope == scope, "资料库已切换");
                let _lock = jobs::editable(id)?;
                runs::interrupt(&db, id)?;
                v.details = Some(runs::details(&db, id, run, filter, offset)?);
            }
            Op::DetailsByStatus {
                run,
                step,
                status,
                offset,
            } => {
                let id = runs::owner(&db, run)?;
                ensure!(store.get(id)?.scope == scope, "资料库已切换");
                let _lock = jobs::editable(id)?;
                runs::interrupt(&db, id)?;
                v.details = Some(runs::details_by_status(
                    &db, id, run, step, status, offset,
                )?);
            }
            Op::Retry(run) => {
                let id = runs::owner(&db, run)?;
                let conn = store.get(id)?.clone();
                ensure!(
                    conn.scope == scope && conn.config.has_secret && !conn.secret.is_empty(),
                    "请重新确认来源和凭据"
                );
                let plan = jobs::retry(&db, &home, &conn, run)?;
                jobs::start(
                    &self.root,
                    &home,
                    self.key,
                    conn,
                    jobs::Run::Apply(plan, None),
                    self.options.private_first,
                    self.prefs.proxy()?,
                )?;
                v.notice = "正在重试失败项，不调用模型、不推进游标".into();
            }
            Op::Start(id, mode) => {
                let conn = store.get(id)?.clone();
                ensure!(
                    conn.config.has_secret && !conn.secret.is_empty(),
                    "请先填写凭据"
                );
                self.source_pending = None;
                jobs::start(
                    &self.root,
                    &home,
                    self.key,
                    conn,
                    jobs::Run::List(mode),
                    self.options.private_first,
                    self.prefs.proxy()?,
                )?;
                v.notice = "正在只读拉取来源清单".into();
            }
            Op::Cancel(id) => {
                jobs::cancel(id);
                self.source_pending = None;
                v.notice = "已请求取消，已完成项保留，未完成项不会推进游标".into();
            }
            Op::Poll(id) => {
                if let Some(plan) = jobs::take(id, &home)? {
                    v.preview = Some(plan.page(0));
                    self.source_pending = Some(Pending::Remote(plan));
                }
            }
            Op::Show(n, offset) => {
                let Some(Pending::Remote(p)) = &self.source_pending else {
                    bail!("预览已失效，请刷新")
                };
                p.validate(n, &home)?;
                v.preview = Some(p.page(offset));
            }
            Op::Apply {
                nonce,
                groups,
                exceptions,
                ai,
            } => {
                let Some(Pending::Remote(mut p)) = self.source_pending.take() else {
                    bail!("预览已失效，请刷新")
                };
                p.validate(nonce, &home)?;
                let conn = store.get(p.id)?.clone();
                ensure!(
                    conn.config.has_secret && !conn.secret.is_empty(),
                    "请先填写凭据"
                );
                ensure!(p.revision == conn.revision, "连接器已变更，请重新预览");
                p.select(groups, exceptions)?;
                jobs::start(
                    &self.root,
                    &home,
                    self.key,
                    conn,
                    jobs::Run::Apply(p, ai.filter(|_| ai_enabled)),
                    self.options.private_first,
                    self.prefs.proxy()?,
                )?;
                v.notice = "已开始处理选中资料，完成后请在资料列表审核".into();
            }
            other => self.local_sources(other, &db, &store, &mut v)?,
        }
        v.configs = store.configs();
        for c in &mut v.configs {
            if store.get(c.id)?.scope != scope {
                c.enabled = false;
            }
        }
        v.states = jobs::statuses(&db, &v.configs)?;
        Ok(Update::Sources(Box::new(v)))
    }
}

impl Store {
    fn portable(mut c: Config) -> Config {
        c.enabled = false;
        c.ai = false;
        c.private = true;
        c.direct = false;
        c.allow_http = false;
        c.has_secret = false;
        c
    }
    fn backup(&self) -> Result<serde_json::Value> {
        Ok(serde_json::to_value(
            self.configs()
                .into_iter()
                .map(Self::portable)
                .collect::<Vec<_>>(),
        )?)
    }
    fn merge(&mut self, value: &serde_json::Value) -> Result<()> {
        let items: Vec<Config> = serde_json::from_value(value.clone()).context("连接器备份无效")?;
        ensure!(items.len() <= 100, "连接器备份超过上限");
        for item in items {
            let mut c = Self::portable(item);
            // Loading an intranet address does not authorize a request. The
            // user has to re-approve HTTP and supply credentials before use.
            c.allow_http = true;
            normalize(&mut c, true)?;
            c.allow_http = false;
            if self.connectors.iter().any(|p| {
                p.config.id == c.id && p.config.provider == c.provider && p.config.base == c.base
            }) {
                continue;
            }
            if c.id == 0 || c.id > i64::MAX as u64 || self.get(c.id).is_ok() {
                c.id = rand::random::<u64>() >> 1;
            }
            self.connectors.push(Connector {
                config: c,
                scope: String::new(),
                secret: String::new(),
                revision: rand::random::<u64>() >> 1,
            });
        }
        ensure!(self.connectors.len() <= 100, "合并后的连接器超过 100 个");
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PortableSources {
    connectors: serde_json::Value,
    library: dj_knowledge::records::Library,
}
fn prepare_restore(
    current: &Store,
    value: &serde_json::Value,
    mode: dj_studio::RestoreMode,
) -> Result<(Store, Option<dj_knowledge::records::Library>)> {
    let (connectors, library) = if value.is_array() {
        (value.clone(), None)
    } else {
        let backup: PortableSources =
            serde_json::from_value(value.clone()).context("知识库设置格式无效")?;
        (backup.connectors, Some(backup.library))
    };
    let mut incoming = Store::default();
    incoming.merge(&connectors)?;
    let mut next = if mode == dj_studio::RestoreMode::Merge {
        Store {
            connectors: current.connectors.clone(),
        }
    } else {
        Store::default()
    };
    for mut item in incoming.connectors {
        if let Ok(prior) = current.get(item.config.id) {
            if item.config.provider != prior.config.provider
                || item.config.base != prior.config.base
            {
                // A different site must not inherit an existing source's records.
                while current.get(item.config.id).is_ok()
                    || next.get(item.config.id).is_ok()
                    || item.config.id == 0
                {
                    item.config.id = rand::random::<u64>() >> 1;
                }
            } else if mode == dj_studio::RestoreMode::Merge {
                // Do not replace a working connection or grant an imported
                // scope access to a previously saved credential.
                continue;
            }
        }
        next.connectors.push(item);
    }
    ensure!(next.connectors.len() <= 100, "合并后的连接器超过 100 个");
    Ok((next, library))
}

impl Studio {
    pub(super) fn export_sources(&self) -> Result<serde_json::Value> {
        let store = Store::load(&self.root)?;
        let backup = serde_json::to_value(PortableSources {
            connectors: store.backup()?,
            library: self.kb.portable_library()?,
        })?;
        // Reject credentials copied into names, filters or other free text.
        let encoded = serde_json::to_string(&backup)?;
        for conn in &store.connectors {
            if !conn.secret.is_empty() {
                let escaped = serde_json::to_string(&conn.secret)?;
                ensure!(
                    !encoded.contains(&escaped[1..escaped.len() - 1]),
                    "知识库设置字段可能含凭据，请检查名称、模板与筛选条件"
                );
            }
        }
        Ok(backup)
    }
    pub(super) fn validate_sources(&self, v: &serde_json::Value) -> Result<()> {
        let (_, library) = prepare_restore(
            &Store::load(&self.root)?,
            v,
            dj_studio::RestoreMode::Overwrite,
        )?;
        if let Some(library) = library {
            self.kb.restore_library(&library, false, true, || Ok(()))?;
        }
        Ok(())
    }
    #[allow(dead_code)]
    pub(super) fn import_sources(&mut self, v: serde_json::Value) -> Result<()> {
        self.import_sources_mode(v, dj_studio::RestoreMode::Merge)
    }
    pub(super) fn import_sources_mode(
        &mut self,
        v: serde_json::Value,
        mode: dj_studio::RestoreMode,
    ) -> Result<()> {
        let previous = Store::load(&self.root)?;
        let (next, library) = prepare_restore(&previous, &v, mode)?;
        let db = connection(&self.home)?;
        ensure!(
            !jobs::statuses(&db, &previous.configs())?
                .iter()
                .any(|s| s.running),
            "请等待正在执行的同步结束再恢复"
        );
        let prior_library = self.kb.portable_library()?;
        let mut written = false;
        let result = self.kb.restore_library(
            library.as_ref().unwrap_or(&prior_library),
            mode == dj_studio::RestoreMode::Merge,
            false,
            || {
                vault::save(
                    &self.root.join("sources-before-restore.dat"),
                    &(&previous, &prior_library),
                )?;
                next.persist(&self.root)?;
                written = true;
                Ok(())
            },
        );
        if result.is_err() && written {
            previous
                .persist(&self.root)
                .context("恢复失败，请使用本机加密备份还原来源")?;
        }
        result?;
        self.source_pending = None;
        Ok(())
    }
}
