//! Jira identity comes from revision metadata, never from body text.
use super::*;
use std::collections::BTreeSet;

pub fn jira(s: &str) -> bool {
    s == "Jira" || s.starts_with("Jira-")
}
pub fn valid(s: &str) -> bool {
    s.split_once('-').is_some_and(|(p, n)| {
        p.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
            && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
            && !n.is_empty()
            && n.bytes().all(|c| c.is_ascii_digit())
    })
}

pub fn legacy(title: &str, category: &str) -> Option<String> {
    let key = title.split_whitespace().next()?;
    let project = key.split_once('-')?.0;
    let (parent, code) = category.rsplit_once('/')?;
    (valid(key) && parent.rsplit('/').next() == Some("Jira") && code.eq_ignore_ascii_case(project))
        .then(|| key.to_ascii_uppercase())
}

fn ambiguous_prefix(project: &str) -> bool {
    matches!(
        project.to_ascii_uppercase().as_str(),
        "HTTP"
            | "HTTPS"
            | "SHA"
            | "UTF"
            | "ASCII"
            | "ISO"
            | "RFC"
            | "TLS"
            | "SSL"
            | "TCP"
            | "UDP"
            | "IP"
            | "DNS"
            | "URL"
            | "URI"
            | "AES"
            | "RSA"
            | "MD"
            | "MD5"
            | "CRC"
            | "HMAC"
            | "JWT"
            | "OAUTH"
            | "CORS"
            | "CSRF"
            | "XSS"
            | "SQL"
            | "HTML"
            | "CSS"
            | "XML"
            | "JSON"
            | "YAML"
            | "TOML"
            | "PDF"
            | "PNG"
            | "JPEG"
            | "GIF"
            | "SVG"
            | "MPEG"
            | "ERR"
            | "WIN"
            | "MAC"
            | "LNX"
            | "GB"
            | "MB"
            | "KB"
            | "TB"
    )
}

fn compare_phrase(query: &str) -> bool {
    let lower = query.to_ascii_lowercase();
    ["对比", "比较", "差异", "区别"]
        .iter()
        .any(|w| query.contains(w))
        || lower.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w == "vs")
}

fn lookup_phrase(query: &str) -> bool {
    let plain = query
        .trim()
        .trim_end_matches(['?', '？', '。', '!', '！'])
        .trim();
    let request = ["怎么样", "怎样", "如何", "呢", "是什么", "怎么处理", "怎么办"]
        .iter()
        .find_map(|suffix| plain.strip_suffix(suffix))
        .unwrap_or(plain)
        .trim();
    let request = request.strip_prefix("请").unwrap_or(request).trim_start();
    let request = request.strip_prefix("帮我").unwrap_or(request).trim_start();
    valid(request)
        || [
            "问",
            "查一下",
            "查询",
            "查查",
            "查看",
            "看看",
            "刚才",
            "那",
            "刚刚",
            "再看",
            "那再看",
            "还有",
            "刚才的",
        ]
        .iter()
        .any(|prefix| {
            request
                .strip_prefix(prefix)
                .is_some_and(|s| valid(s.trim()))
        })
}

pub fn exact(
    db: &Connection,
    q: &str,
    scope: &Facets,
    filtered: bool,
) -> Result<Option<Vec<(i64, i64)>>> {
    if !scope.source.is_empty() && scope.source != "jira" {
        return Ok(None);
    }
    let words = q.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-')));
    let keys: BTreeSet<_> = words
        .clone()
        .filter(|s| valid(s))
        .map(str::to_ascii_uppercase)
        .collect();
    if keys.is_empty() {
        return Ok(None);
    }
    let explicit = scope.source == "jira"
        || q.contains("工单")
        || words.into_iter().any(|s| s.eq_ignore_ascii_case("jira"));
    let property = lookup_phrase(q)
        || compare_phrase(q)
        || keys.len() > 1
        || [
            "状态",
            "负责人",
            "指派",
            "经办",
            "进度",
            "优先级",
            "截止",
            "解决人",
            "创建人",
            "报告人",
            "提交人",
            "描述",
            "评论",
            "解决时间",
            "创建时间",
            "更新时间",
            "需求编号",
            "方案",
            "原因",
            "怎么",
            "是什么",
            "结论",
            "报错",
            "影响",
        ]
        .iter()
        .any(|s| q.contains(s));
    if !explicit && !property {
        return Ok(None);
    }
    let all_ambiguous = keys
        .iter()
        .all(|k| k.split_once('-').is_some_and(|(p, _)| ambiguous_prefix(p)));
    let join = scope::join(filtered);
    let mut found = Vec::new();
    let mut seen_ids = BTreeSet::new();
    let mut matched_keys = BTreeSet::new();
    let mut known = false;

    // Fast path: probe the kb_issue_key partial index directly for exact hits.
    {
        let placeholders = (1..=keys.len())
            .map(|i| format!("?{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let mut stmt = db.prepare(&format!(
            "SELECT e.id,e.published,i.issue_key
            FROM kb_revision_info i
            JOIN eligible e ON e.id=i.id AND e.published=i.version {join}
            WHERE i.issue_key IN ({placeholders})
              AND (e.source='Jira' OR e.source GLOB 'Jira-*')
              AND (NOT (SELECT paused FROM native_settings WHERE id=1)
                OR EXISTS(SELECT 1 FROM chunks WHERE entry=e.id AND version=e.published))
            ORDER BY e.id"
        ))?;
        let params: Vec<rusqlite::types::Value> =
            keys.iter().map(|k| k.clone().into()).collect();
        let mut rows = stmt.query(rusqlite::params_from_iter(params.iter()))?;
        while let Some(r) = rows.next()? {
            let (id, ver, key): (i64, i64, String) = (r.get(0)?, r.get(1)?, r.get(2)?);
            if seen_ids.insert(id) {
                matched_keys.insert(key);
                found.push((id, ver));
                known = true;
            }
        }
    }

    // Ambiguous acronyms (e.g. HTTP-404, SHA-256) require either explicit Jira
    // context or an exact indexed ticket match to avoid hijacking tech queries.
    if all_ambiguous && !explicit && found.is_empty() {
        return Ok(None);
    }

    // Check whether any requested project prefix exists (and cover legacy rows
    // whose kb_revision_info.issue_key is NULL).
    if !known || found.len() < keys.len() {
        let mut stmt = db.prepare(&format!(
            "SELECT e.id,e.published,r.title,r.category,i.issue_key
            FROM eligible e {join} JOIN revisions r ON r.id=e.id AND r.version=e.published
            LEFT JOIN kb_revision_info i ON i.id=e.id AND i.version=e.published
            WHERE (e.source='Jira' OR e.source GLOB 'Jira-*')
              AND (NOT (SELECT paused FROM native_settings WHERE id=1)
                OR EXISTS(SELECT 1 FROM chunks WHERE entry=e.id AND version=e.published))
            ORDER BY e.id"
        ))?;
        let mut rows = stmt.query([])?;
        while let Some(r) = rows.next()? {
            let stored_key: Option<String> = r.get(4)?;
            let is_legacy = stored_key.is_none();
            let Some(key) = stored_key.or_else(|| {
                legacy(
                    r.get_ref(2).ok()?.as_str().ok()?,
                    r.get_ref(3).ok()?.as_str().ok()?,
                )
            }) else {
                continue;
            };
            let proj = key.split_once('-').map(|v| v.0);
            if !all_ambiguous || explicit || keys.contains(&key) {
                known |= keys
                    .iter()
                    .any(|s| s.split_once('-').map(|v| v.0) == proj);
            }
            if is_legacy && keys.contains(&key) {
                let id: i64 = r.get(0)?;
                if seen_ids.insert(id) {
                    matched_keys.insert(key);
                    found.push((id, r.get(1)?));
                }
            }
        }
    }

    if !explicit && !known {
        return Ok(None);
    }
    found.sort_by_key(|(id, _)| *id);
    if keys.len() > 1 {
        let allow_multi =
            compare_phrase(q) || (!found.is_empty() && matched_keys.len() == keys.len());
        ensure!(allow_multi, "请逐个查询工单号");
    }
    Ok(Some(found))
}
pub fn exact_request(db: &Connection, query: &str, scope: &Facets) -> Result<bool> {
    if !query.contains('-') {
        return Ok(false);
    }
    let filtered = scope::prepare_scope(db, scope)?;
    let yes = exact(db, query, scope, filtered)?.is_some();
    scope::clear(db, filtered)?;
    Ok(yes)
}
impl Knowledge {
    pub fn exact_issue(&self, query: &str, scope: &Facets) -> Result<bool> {
        ensure!(query.len() <= 4096, "检索词过长");
        let tx = self.db.unchecked_transaction()?;
        let yes = exact_request(&tx, query, scope)?;
        tx.commit()?;
        Ok(yes)
    }
}
