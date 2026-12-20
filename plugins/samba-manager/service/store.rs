use anyhow::{ensure, Context, Result};
use dj_smb2::{
    guard::{
        account_fields, clean_share_name, resolve_editor_password, samba_relative_path,
        SambaIdentity,
    },
    SmbConfig,
};
use dj_studio::samba::{SambaConfigPublic, SambaProfileDraft, SambaProfileView};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const PROFILES_FILE: &str = "samba-profiles.dat";

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileRecord {
    pub id: String,
    pub name: String,
    pub host: String,
    pub port: u16,
    pub share: String,
    pub base_path: String,
    pub username: String,
    pub password: String,
    pub domain: String,
    pub created_at: i64,
    pub last_connected: Option<i64>,
}

impl ProfileRecord {
    pub fn identity(&self) -> SambaIdentity {
        SambaIdentity::from_fields(
            &self.host,
            self.port,
            &self.share,
            &self.domain,
            &self.username,
        )
    }

    pub fn to_public(&self) -> SambaProfileView {
        SambaProfileView {
            id: self.id.clone(),
            name: self.name.clone(),
            config: SambaConfigPublic {
                host: self.host.clone(),
                port: self.port,
                share: self.share.clone(),
                base_path: self.base_path.clone(),
                username: self.username.clone(),
                domain: self.domain.clone(),
                has_password: !self.password.is_empty(),
            },
            created_at: self.created_at,
            last_connected: self.last_connected,
        }
    }

    pub fn to_smb_config(&self) -> SmbConfig {
        SmbConfig {
            host: self.host.clone(),
            port: if self.port == 0 { 445 } else { self.port },
            share: self.share.clone(),
            base_path: self.base_path.clone(),
            username: self.username.clone(),
            password: self.password.clone(),
            domain: self.domain.clone(),
            timeout_secs: 15,
        }
    }
}

pub fn profiles_path(root: &Path) -> PathBuf {
    root.join(PROFILES_FILE)
}

pub fn load_profiles(root: &Path) -> Result<Vec<ProfileRecord>> {
    crate::vault::load::<Vec<ProfileRecord>>(&profiles_path(root))
}

pub fn save_profiles(root: &Path, list: &[ProfileRecord]) -> Result<()> {
    crate::vault::save(&profiles_path(root), &list)
}

pub fn normalize_draft(
    draft: &SambaProfileDraft,
) -> Result<(String, u16, String, String, String, String)> {
    let host = draft.host.trim().to_string();
    ensure!(!host.is_empty(), "请输入 Samba 服务器主机 IP 或域名");
    let port = if draft.port == 0 { 445 } else { draft.port };
    let share = clean_share_name(&draft.share)?;
    let base_path = dj_smb2::guard::to_display_path(&samba_relative_path(&draft.base_path)?);
    let (username, domain) = account_fields(&draft.username, &draft.domain)?;
    ensure!(
        !username.is_empty() || draft.password.as_deref().unwrap_or_default().is_empty(),
        "已填写密码，请同时填写用户名"
    );
    Ok((
        host,
        port,
        share,
        base_path,
        username.to_owned(),
        domain.to_owned(),
    ))
}

pub fn resolve_draft_config(
    profiles: &[ProfileRecord],
    id: Option<&str>,
    draft: &SambaProfileDraft,
) -> Result<SmbConfig> {
    let (host, port, share, base_path, username, domain) = normalize_draft(draft)?;
    let ident = SambaIdentity::from_fields(&host, port, &share, &domain, &username);
    if let Some(existing_id) = id.filter(|s| !s.is_empty()) {
        let old = profiles
            .iter()
            .find(|p| p.id == existing_id)
            .context("原连接已删除，请重新创建连接")?;
        if old.identity() != ident && !old.password.is_empty() && !username.is_empty() {
            ensure!(
                draft.password.as_deref().is_some_and(|pw| !pw.is_empty()),
                "主机、端口、共享名、域或用户名已更改，请重新输入密码。原连接及密码未变更。"
            );
        }
    }
    let password = resolve_editor_password(
        id,
        &ident,
        draft.password.as_deref(),
        profiles
            .iter()
            .map(|p| (p.id.as_str(), p.identity(), p.password.as_str())),
    );
    Ok(SmbConfig {
        host,
        port,
        share,
        base_path,
        username,
        password,
        domain,
        timeout_secs: 15,
    })
}

pub fn upsert_profile(
    root: &Path,
    id: Option<String>,
    name: String,
    draft: SambaProfileDraft,
) -> Result<(Vec<ProfileRecord>, ProfileRecord)> {
    let mut list = load_profiles(root)?;
    let cfg = resolve_draft_config(&list, id.as_deref(), &draft)?;
    let display_name = if name.trim().is_empty() {
        format!("{}/{}", cfg.host, cfg.share)
    } else {
        name.trim().to_string()
    };
    let now = dj_catalog::now() as i64;
    let saved = if let Some(existing_id) = id.filter(|s| !s.is_empty()) {
        ensure!(existing_id.len() <= 128, "连接 ID 无效");
        let record = list
            .iter_mut()
            .find(|p| p.id == existing_id)
            .context("原连接已删除，请重新创建连接")?;
        record.name = display_name;
        record.host = cfg.host;
        record.port = cfg.port;
        record.share = cfg.share;
        record.base_path = cfg.base_path;
        record.username = cfg.username;
        record.password = cfg.password;
        record.domain = cfg.domain;
        record.clone()
    } else {
        let new_id = format!("samba_{}_{:06x}", now, rand::random::<u32>() & 0xff_ffff);
        let rec = ProfileRecord {
            id: new_id,
            name: display_name,
            host: cfg.host,
            port: cfg.port,
            share: cfg.share,
            base_path: cfg.base_path,
            username: cfg.username,
            password: cfg.password,
            domain: cfg.domain,
            created_at: now,
            last_connected: None,
        };
        list.push(rec.clone());
        rec
    };
    save_profiles(root, &list)?;
    Ok((list, saved))
}

pub fn delete_profile(root: &Path, id: &str) -> Result<Vec<ProfileRecord>> {
    let mut list = load_profiles(root)?;
    let before = list.len();
    list.retain(|p| p.id != id);
    ensure!(list.len() < before, "未找到要删除的连接档案");
    save_profiles(root, &list)?;
    Ok(list)
}

pub fn mark_connected(root: &Path, id: &str) -> Result<Vec<ProfileRecord>> {
    let mut list = load_profiles(root)?;
    let rec = list
        .iter_mut()
        .find(|p| p.id == id)
        .context("未找到连接档案")?;
    rec.last_connected = Some(dj_catalog::now() as i64);
    save_profiles(root, &list)?;
    Ok(list)
}
