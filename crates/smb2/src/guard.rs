use anyhow::{ensure, Result};

/// Normalizes and validates a relative path inside an SMB share.
/// Rejects UNC prefixes, `.`/`..` segments, illegal filename characters, and trailing dots/spaces.
/// Returns `\`-joined relative path (or `""` for share root).
pub fn samba_relative_path(value: &str) -> Result<String> {
    ensure!(value.len() <= 4096, "共享路径无效");
    let trimmed = value.trim();
    if trimmed.is_empty() || matches!(trimmed, "/" | "\\" | ".") {
        return Ok(String::new());
    }
    ensure!(
        !trimmed.starts_with("\\\\") && !trimmed.starts_with("//"),
        "共享路径无效"
    );
    let stripped = trimmed.strip_prefix(['/', '\\']).unwrap_or(trimmed);
    let stripped = stripped.strip_suffix(['/', '\\']).unwrap_or(stripped);
    if stripped.is_empty() {
        return Ok(String::new());
    }
    let mut parts = Vec::new();
    for seg in stripped.split(['/', '\\']) {
        ensure!(
            !seg.is_empty()
                && seg != "."
                && seg != ".."
                && !seg
                    .chars()
                    .any(|c| matches!(c, ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control())
                && !seg.ends_with('.') && !seg.ends_with(' '),
            "共享路径无效"
        );
        parts.push(seg);
    }
    Ok(parts.join("\\"))
}

pub fn to_display_path(smb_path: &str) -> String {
    smb_path.replace('\\', "/")
}

pub fn join_display_path(parent: &str, name: &str) -> Result<String> {
    let clean_name = samba_relative_path(name)?;
    ensure!(
        !clean_name.is_empty() && !clean_name.contains('\\'),
        "名称无效，不能包含路径分隔符"
    );
    let clean_parent = samba_relative_path(parent)?;
    let joined = if clean_parent.is_empty() {
        clean_name
    } else {
        format!("{clean_parent}\\{clean_name}")
    };
    Ok(to_display_path(&joined))
}

pub fn clean_share_name(share: &str) -> Result<String> {
    let cleaned = share.trim().trim_matches('\\').replace('/', "");
    ensure!(
        !cleaned.is_empty() && !cleaned.contains('\\'),
        "请输入有效的共享文件夹名称"
    );
    Ok(cleaned)
}

/// Accept an explicitly qualified Windows login or separate fields. Do not
/// infer a domain from a hostname, UPN suffix, workgroup or server challenge.
pub fn account_fields<'a>(username: &'a str, domain: &'a str) -> Result<(&'a str, &'a str)> {
    let username = username.trim();
    let domain = domain.trim();
    let (user, domain) = if let Some((prefix, user)) = username.split_once('\\') {
        let (prefix, user) = (prefix.trim(), user.trim());
        ensure!(
            !prefix.is_empty() && !user.is_empty(),
            "请按 域\\用户名 格式填写账号"
        );
        ensure!(
            domain.is_empty() || domain.eq_ignore_ascii_case(prefix),
            "用户名中的域与单独填写的域不一致"
        );
        (user, if domain.is_empty() { prefix } else { domain })
    } else {
        (username, domain)
    };
    ensure!(
        !user.is_empty() || domain.is_empty(),
        "填写域后还需填写用户名"
    );
    for field in [user, domain] {
        ensure!(
            field.len() <= 1024
                && !field.contains(['\\', '/'])
                && !field.chars().any(char::is_control),
            "用户名或域格式无效，请使用用户名或 域\\用户名"
        );
    }
    Ok((user, domain))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SambaIdentity {
    pub host: String,
    pub port: u16,
    pub share: String,
    pub domain: String,
    pub username: String,
}

impl SambaIdentity {
    pub fn from_fields(host: &str, port: u16, share: &str, domain: &str, username: &str) -> Self {
        let (username, domain) = account_fields(username, domain).unwrap_or((username, domain));
        Self {
            host: host.trim().to_ascii_lowercase(),
            port: if port == 0 { 445 } else { port },
            share: share.trim().trim_matches(['\\', '/']).to_ascii_lowercase(),
            domain: domain.trim().to_ascii_lowercase(),
            username: username.trim().to_string(),
        }
    }
}

/// Blank-password retention / anti-exfiltration guard:
/// If `draft_password` is None or empty, re-attaches the stored password ONLY when
/// the 5-tuple endpoint identity matches uniquely among stored profiles.
pub fn resolve_editor_password<'a>(
    draft_id: Option<&str>,
    draft_identity: &SambaIdentity,
    draft_password: Option<&str>,
    stored: impl IntoIterator<Item = (&'a str, SambaIdentity, &'a str)>,
) -> String {
    if let Some(pw) = draft_password.filter(|s| !s.is_empty()) {
        return pw.to_string();
    }
    let all: Vec<_> = stored.into_iter().collect();
    if let Some(id) = draft_id.filter(|s| !s.is_empty()) {
        if let Some((_, id_identity, pw)) = all.iter().find(|(sid, _, _)| *sid == id) {
            if id_identity == draft_identity {
                return (*pw).to_string();
            }
            return String::new();
        }
        return String::new();
    }
    let matches: Vec<_> = all
        .into_iter()
        .filter(|(_, ident, _)| ident == draft_identity)
        .collect();
    if matches.len() == 1 {
        matches[0].2.to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_guard_rejects_traversal_and_unc() {
        assert_eq!(samba_relative_path("").unwrap(), "");
        assert_eq!(samba_relative_path("/").unwrap(), "");
        assert_eq!(samba_relative_path(".").unwrap(), "");
        assert_eq!(
            samba_relative_path("/docs/2026/a.txt").unwrap(),
            "docs\\2026\\a.txt"
        );
        assert!(samba_relative_path("../secret").is_err());
        assert!(samba_relative_path("a/../b").is_err());
        assert!(samba_relative_path("\\\\server\\share").is_err());
        assert!(samba_relative_path("//server/share").is_err());
        assert!(samba_relative_path("bad:name").is_err());
        assert!(samba_relative_path("bad.").is_err());
    }

    #[test]
    fn blank_password_guard_prevents_endpoint_swap_leak() {
        let orig = SambaIdentity::from_fields("192.168.1.10", 445, "Media", "", "alice");
        let changed_host = SambaIdentity::from_fields("192.168.1.99", 445, "Media", "", "alice");
        let stored = vec![("p1", orig.clone(), "secret123")];
        assert_eq!(
            resolve_editor_password(Some("p1"), &orig, None, stored.clone()),
            "secret123"
        );
        assert_eq!(
            resolve_editor_password(Some("p1"), &changed_host, Some(""), stored),
            ""
        );
    }
}

#[test]
fn account_fields_keep_explicit_domain_and_normalize_port() {
    assert_eq!(account_fields("user", "").unwrap(), ("user", ""));
    assert_eq!(
        account_fields("name@example.invalid", "").unwrap(),
        ("name@example.invalid", "")
    );
    assert_eq!(account_fields(r"LAB\user", "").unwrap(), ("user", "LAB"));
    assert_eq!(account_fields(r"LAB\user", "lab").unwrap(), ("user", "lab"));
    assert!(account_fields(r"LAB\user", "OTHER").is_err());
    assert!(account_fields("", "LAB").is_err());
    assert!(account_fields(r"LAB\more\user", "").is_err());
    let legacy = SambaIdentity::from_fields("NAS", 0, "share", "", r"LAB\user");
    assert_eq!(
        legacy,
        SambaIdentity::from_fields("nas", 445, "share", "LAB", "user")
    );
    assert_ne!(
        legacy,
        SambaIdentity::from_fields("nas", 1445, "share", "LAB", "user")
    );
}
