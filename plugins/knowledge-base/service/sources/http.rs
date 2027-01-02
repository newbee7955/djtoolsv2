//! GET-only Atlassian Server/DC + Cloud transport. Pagination tokens are
//! copied into local URLs, never followed as links from a remote response.
use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::Value;
use std::{cell::Cell, collections::VecDeque};
use zeroize::Zeroizing;

pub(super) fn archived_image(home: &Path, bytes: &[u8]) -> Result<String> {
    use sha2::{Digest, Sha256};
    let kind = image::guess_format(bytes)?;
    let ext = match kind {
        image::ImageFormat::Png => "png",
        image::ImageFormat::Jpeg => "jpg",
        image::ImageFormat::Gif => "gif",
        image::ImageFormat::WebP => "webp",
        image::ImageFormat::Bmp => "bmp",
        _ => bail!("仅允许静态图片附件"),
    };
    let (width, height) =
        image::ImageReader::with_format(std::io::Cursor::new(bytes), kind).into_dimensions()?;
    ensure!(
        width > 0 && height > 0 && width <= 12000 && height <= 12000,
        "附件尺寸无效"
    );
    let hash = hex::encode(Sha256::digest(bytes));
    crate::studio::capture::archive(home, &hash, ext, bytes)?;
    Ok(format!("assets/{hash}.{ext}"))
}

impl Client<'_> {
    pub(super) fn asset_url(&self, raw: &str) -> Option<Url> {
        if raw.is_empty() || raw.starts_with("//") || raw.contains('\\') {
            return None;
        }
        let base = Url::parse(&self.c.base).ok()?;
        let prefix = base.path().trim_end_matches('/');
        let url = if raw.starts_with("/download/attachments/")
            || raw.starts_with("/secure/attachment/")
        {
            Url::parse(&format!("{}{}", self.c.base, raw)).ok()?
        } else {
            base.join(raw).ok()?
        };
        let path = url.path().strip_prefix(prefix)?;
        let path_lower = path.to_ascii_lowercase();
        if base.origin() != url.origin()
            || !url.username().is_empty()
            || url.password().is_some()
            || ["%2f", "%5c", "%2e", "%25"]
                .iter()
                .any(|s| path_lower.contains(s))
        {
            return None;
        }
        (path.starts_with("/download/attachments/")
            || path.starts_with("/secure/attachment/")
            || path.starts_with("/rest/api/2/attachment/content/")
            || path.starts_with("/rest/api/3/attachment/content/"))
        .then_some(url)
    }
    fn archive_attachment(&self, raw: &str) -> Option<String> {
        let (home, max) = self.assets?;
        let url = self.asset_url(raw)?;
        let data = self.request(&url, "image/*", max).ok()?;
        archived_image(home, &data).ok()
    }
}

fn text(v: &Value) -> String {
    match v {
        Value::String(s) => s.to_owned(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}
fn quoted(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}
fn quoted_list(v: &[String]) -> String {
    v.iter().map(|s| quoted(s)).collect::<Vec<_>>().join(",")
}
pub(super) fn query(c: &Config, since: Option<i64>) -> Result<String> {
    let jira = c.provider == Provider::Jira;
    ensure!(
        !c.keys.is_empty() || !jira && !c.pages.is_empty(),
        "请先选择项目、空间或页面范围，单条导入可直接填写来源"
    );
    let mut parts = vec![];
    if jira {
        parts.push(format!("project in ({})", quoted_list(&c.keys)));
    } else {
        parts.push("type = page".to_string());
        let mut scope = vec![];
        if !c.keys.is_empty() {
            scope.push(format!("space in ({})", quoted_list(&c.keys)));
        }
        if !c.pages.is_empty() {
            let ids = c.pages.join(",");
            scope.push(format!("id in ({ids}) or ancestor in ({ids})"));
        }
        parts.push(format!("({})", scope.join(" or ")));
    }
    if !c.labels.is_empty() {
        parts.push(format!(
            "{} in ({})",
            if jira { "labels" } else { "label" },
            quoted_list(&c.labels)
        ));
    }
    if !c.extra.trim().is_empty() {
        parts.push(format!("({})", c.extra.trim()));
    }
    if let Some(time) = since {
        parts.push(format!(
            "{} >= \"{}\"",
            if jira { "updated" } else { "lastmodified" },
            when_utc(time.saturating_sub(600))
        ));
    }
    let mut s = parts.join(" and ");
    if !c.extra.to_ascii_lowercase().contains("order by") {
        if jira {
            s.push_str(" order by updated asc")
        } else {
            s.push_str(" order by lastmodified asc")
        }
    }
    Ok(s)
}
pub(super) struct Client<'a> {
    pub(super) assets: Option<(&'a Path, u64)>,
    c: &'a Config,
    agent: ureq::Agent,
    auth: Zeroizing<String>,
    last: Cell<Option<Instant>>,
    denied: Cell<bool>,
    pub(super) gate: Option<&'a dyn Fn() -> Result<()>>,
    cancel: Option<&'a AtomicBool>,
}
impl<'a> Client<'a> {
    pub(super) fn new(
        conn: &'a Connector,
        proxy: Option<&str>,
        cancel: Option<&'a AtomicBool>,
    ) -> Result<Self> {
        let c = &conn.config;
        let base = Url::parse(&c.base)?;
        let agent = crate::net::agent(
            if c.direct || loopback(&base) {
                Some("")
            } else {
                proxy
            },
            35,
        )?;
        let auth = if c.basic {
            format!(
                "Basic {}",
                STANDARD.encode(format!("{}:{}", c.account, conn.secret))
            )
        } else {
            format!("Bearer {}", conn.secret)
        };
        Ok(Self {
            assets: None,
            c,
            agent,
            auth: Zeroizing::new(auth),
            last: Cell::new(None),
            denied: Cell::new(false),
            gate: None,
            cancel,
        })
    }
    fn jira(&self) -> bool {
        self.c.provider == Provider::Jira
    }
    fn root(&self) -> &'static str {
        if !self.jira() {
            "/rest/api"
        } else if self.c.cloud {
            "/rest/api/3"
        } else {
            "/rest/api/2"
        }
    }
    fn active(&self) -> Result<()> {
        ensure!(!self.denied.get(), "来源授权已变化，请重新授权");
        ensure!(
            !self.cancel.is_some_and(|x| x.load(Ordering::Acquire)),
            "已取消同步"
        );
        Ok(())
    }
    fn wait(&self, d: Duration) -> Result<()> {
        let end = Instant::now() + d;
        while let Some(delta) = end.checked_duration_since(Instant::now()) {
            self.active()?;
            std::thread::sleep(delta.min(Duration::from_millis(100)));
        }
        self.active()
    }
    fn request(&self, url: &Url, accept: &str, limit: u64) -> Result<Vec<u8>> {
        let base = Url::parse(&self.c.base)?;
        let relative = url
            .path()
            .strip_prefix(base.path().trim_end_matches('/'))
            .context("拒绝读取站点之外的地址")?;
        ensure!(
            base.origin() == url.origin()
                && url.username().is_empty()
                && url.password().is_none()
                && (relative.starts_with("/rest/api/")
                    || relative.starts_with("/download/attachments/")
                    || relative.starts_with("/secure/attachment/")),
            "仅允许同源接口或附件"
        );
        for backoff in [1, 5, 15, 0] {
            if let Some(last) = self.last.get() {
                self.wait(
                    Duration::from_millis(self.c.delay.into()).saturating_sub(last.elapsed()),
                )?;
            }
            self.active()?;
            if let Some(check) = self.gate {
                check()?;
            }
            self.last.set(Some(Instant::now()));
            let mut response = match self
                .agent
                .get(url.as_str())
                .header("accept", accept)
                .header("authorization", self.auth.as_str())
                .call()
            {
                Ok(r) => r,
                Err(ureq::Error::StatusCode(401)) => {
                    self.denied.set(true);
                    bail!("认证失败（401），请检查 PAT 或密码")
                }
                Err(ureq::Error::StatusCode(403)) => {
                    self.denied.set(true);
                    bail!("访问被拒绝（403），请核对账号权限")
                }
                Err(ureq::Error::StatusCode(404)) => bail!("远程页面或接口不存在（404）"),
                Err(ureq::Error::StatusCode(429 | 500 | 502 | 503 | 504)) if backoff > 0 => {
                    self.wait(Duration::from_secs(backoff))?;
                    continue;
                }
                Err(ureq::Error::StatusCode(n)) => bail!("远程服务异常，HTTP {n}"),
                Err(_) => bail!("服务不可达，请检查地址、证书、代理或超时"),
            };
            ensure!(
                response.status().is_success(),
                "不跟随远端重定向，请检查服务地址"
            );
            return response
                .body_mut()
                .with_config()
                .limit(limit)
                .read_to_vec()
                .map_err(|_| anyhow::anyhow!("远端响应过大或读取失败"));
        }
        bail!("远程服务重试次数已用尽")
    }
    fn get(&self, path: &str, params: &[(&str, &str)]) -> Result<Value> {
        let mut url = Url::parse(&format!("{}{}{}", self.c.base, self.root(), path))?;
        if !params.is_empty() {
            url.query_pairs_mut().extend_pairs(params);
        }
        let body = self.request(&url, "application/json", 10 << 20)?;
        serde_json::from_slice(&body)
            .map_err(|_| anyhow::anyhow!("服务未返回有效 JSON，请检查站点和认证方式"))
    }
    pub(super) fn check(&self) -> Result<String> {
        let data = self.get(
            if self.jira() {
                "/myself"
            } else {
                "/user/current"
            },
            &[],
        )?;
        let user = [
            "displayName",
            "username",
            "name",
            "accountId",
            "emailAddress",
            "userKey",
        ]
        .into_iter()
        .filter_map(|k| data[k].as_str())
        .find(|s| !s.trim().is_empty())
        .context("未取得当前用户，请检查凭据")?;
        ensure!(
            data["type"] != "anonymous",
            "服务器返回匿名身份，请检查凭据"
        );
        Ok(format!("连接成功 · {}", clip(user, 120)))
    }
    pub(super) fn discover(&self) -> Result<Vec<(String, String)>> {
        let mut result = vec![];
        let mut seen = HashSet::new();
        let mut offset = 0;
        loop {
            let start = offset.to_string();
            let (v, prop) = match (self.jira(), self.c.cloud) {
                (true, false) => (self.get("/project", &[])?, None),
                (true, true) => (
                    self.get(
                        "/project/search",
                        &[("startAt", &start), ("maxResults", "100")],
                    )?,
                    Some("values"),
                ),
                _ => (
                    self.get(
                        "/space",
                        &[("type", "global"), ("limit", "100"), ("start", &start)],
                    )?,
                    Some("results"),
                ),
            };
            let list = prop
                .map_or(&v, |p| &v[p])
                .as_array()
                .context("返回的空间或项目列表无效")?;
            let before = result.len();
            for item in list {
                let key = text(&item["key"]);
                if safe_key(&key) && seen.insert(key.clone()) {
                    result.push((key, clip(&text(&item["name"]), 100)));
                }
            }
            offset += list.len();
            if result.len() == before
                || offset >= 5000
                || prop.is_none()
                || !has_next(&v, offset, list.len(), 100)
            {
                break;
            }
        }
        Ok(result)
    }
    fn summary(&self, v: &Value) -> Result<Summary> {
        let id = text(&v["id"]);
        ensure!(numeric(&id), "远程资料缺少可信数字 ID，已停止核对");
        let (title, version, updated) = if self.jira() {
            let fields = &v["fields"];
            let key = text(&v["key"]);
            ensure!(issue_key(&key), "问题编号无效");
            (
                format!("{} {}", key, text(&fields["summary"])),
                text(&fields["updated"]),
                text(&fields["updated"]),
            )
        } else {
            let date = v["history"]["lastUpdated"]["when"]
                .as_str()
                .or_else(|| v["version"]["when"].as_str())
                .unwrap_or("");
            let base_ver = text(&v["version"]["number"]);
            let space_key = text(&v["space"]["key"]);
            let ancestors: Vec<String> = v["ancestors"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| format!("{}:{}", text(&a["id"]), text(&a["title"])))
                .collect();
            let attachments: Vec<String> = v["children"]["attachment"]["results"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| {
                    format!(
                        "{}:{}:{}",
                        text(&a["id"]),
                        text(&a["title"]),
                        text(&a["version"]["number"])
                    )
                })
                .collect();
            let ver = if !base_ver.is_empty()
                && (!space_key.is_empty() || !ancestors.is_empty() || !attachments.is_empty())
            {
                use sha2::{Digest, Sha256};
                let mut h = Sha256::new();
                h.update(space_key.as_bytes());
                h.update(b"\0");
                for a in &ancestors {
                    h.update(a.as_bytes());
                    h.update(b"\x1f");
                }
                h.update(b"\0");
                for a in &attachments {
                    h.update(a.as_bytes());
                    h.update(b"\x1f");
                }
                let digest = hex::encode(h.finalize());
                format!("{base_ver}+{}", &digest[..8])
            } else {
                base_ver
            };
            (text(&v["title"]), ver, date.into())
        };
        Ok(Summary {
            issue_key: self.jira().then(|| text(&v["key"]).to_ascii_uppercase()),
            id,
            title: clip(&title, 120),
            version: clip(&version, 80),
            updated: clip(&updated, 80),
            ..Default::default()
        })
    }
    fn page(&self, id: &str, body: bool) -> Result<Value> {
        ensure!(safe_key(id), "页面编号无效");
        if self.jira() {
            self.get(&format!("/issue/{id}"),&[("fields",if body{"summary,description,created,updated,project,issuetype,status,priority,assignee,reporter,labels,attachment"}else{"summary,updated"})])
        } else {
            ensure!(numeric(id), "请输入合法页面 ID");
            self.get(
                &format!("/content/{id}"),
                &[(
                    "expand",
                    if body {
                        "body.storage,version,space,ancestors,history.lastUpdated,children.attachment"
                    } else {
                        "version,space,ancestors,children.attachment"
                    },
                )],
            )
        }
    }
    pub(super) fn quick(&self, raw: &str) -> Result<Summary> {
        let id = self.reference(raw)?;
        self.summary(&self.page(&id, false)?)
    }
    pub(super) fn reference(&self, raw: &str) -> Result<String> {
        let raw = raw.trim();
        if numeric(raw) {
            return Ok(raw.to_owned());
        }
        if self.jira() && issue_key(raw) {
            return Ok(raw.to_ascii_uppercase());
        }
        let u = Url::parse(raw).context("请输入页面 ID、问题 Key 或同站点链接")?;
        ensure!(
            u.origin() == Url::parse(&self.c.base)?.origin()
                && u.username().is_empty()
                && u.password().is_none(),
            "来源与连接器站点不一致"
        );
        let segments = u
            .path_segments()
            .context("链接格式无效")?
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        if self.jira() {
            for pair in segments.windows(2) {
                if pair[0].eq_ignore_ascii_case("browse") && issue_key(pair[1]) {
                    return Ok(pair[1].to_ascii_uppercase());
                }
            }
            bail!("请输入 /browse/KEY 链接、问题 Key 或数字 ID")
        }
        if let Some((_, id)) = u
            .query_pairs()
            .find(|(key, id)| key == "pageId" && numeric(id))
        {
            return Ok(id.to_string());
        }
        for (i, pair) in segments.windows(2).enumerate() {
            if pair[0].eq_ignore_ascii_case("pages") && numeric(pair[1]) {
                return Ok(pair[1].into());
            }
            if pair[0].eq_ignore_ascii_case("display")
                && safe_key(pair[1])
                && segments.len() > i + 2
            {
                let encoded = format!("title={}", segments[i + 2..].join("/").replace('&', "%26"));
                let title = url::form_urlencoded::parse(encoded.as_bytes())
                    .next()
                    .context("页面标题无效")?
                    .1
                    .into_owned();
                let v = self.get(
                    "/content",
                    &[("type", "page"), ("spaceKey", pair[1]), ("title", &title)],
                )?;
                let id = text(&v["results"][0]["id"]);
                ensure!(numeric(&id), "找不到此标题的页面");
                return Ok(id);
            }
        }
        if let Some(id) = segments.last().filter(|id| numeric(id)) {
            return Ok((*id).into());
        }
        bail!("请输入页面 ID 或页面链接")
    }
    pub(super) fn list(&self, since: Option<i64>, limit: usize) -> Result<(Vec<Summary>, bool)> {
        let q = query(self.c, since)?;
        let mut rows = vec![];
        let mut seen = HashSet::new();
        let jira = self.jira();
        let plain =
            !jira && since.is_none() && self.c.labels.is_empty() && self.c.extra.trim().is_empty();
        let mut routes = VecDeque::new();
        if plain {
            for key in &self.c.keys {
                routes.push_back(("/content".to_owned(), key.clone()));
            }
            for id in &self.c.pages {
                if rows.len() >= limit {
                    return Ok((rows, true));
                }
                let summary = self.summary(&self.page(id, false)?)?;
                ensure!(id == &summary.id, "页面编号不匹配");
                if seen.insert(id.clone()) {
                    rows.push(summary);
                    routes.push_back((format!("/content/{id}/child/page"), String::new()));
                }
            }
        } else {
            routes.push_back((
                if jira && self.c.cloud {
                    "/search/jql"
                } else if jira {
                    "/search"
                } else {
                    "/content/search"
                }
                .to_owned(),
                String::new(),
            ));
        }
        while let Some((route, space)) = routes.pop_front() {
            let children = route.ends_with("/child/page");
            let mut start = 0;
            let mut token = String::new();
            let mut last_page = vec![];
            loop {
                let off = start.to_string();
                let mut params = if jira {
                    vec![
                        ("jql", q.as_str()),
                        ("fields", "summary,updated"),
                        ("maxResults", "50"),
                    ]
                } else {
                    vec![
                        ("start", off.as_str()),
                        ("limit", "50"),
                        ("expand", "version,space,ancestors,children.attachment"),
                    ]
                };
                if jira {
                    if !self.c.cloud {
                        params.push(("startAt", &off));
                    } else if !token.is_empty() {
                        params.push(("nextPageToken", &token));
                    }
                } else if !plain {
                    params.push(("cql", &q));
                } else if !space.is_empty() {
                    params.extend([("spaceKey", space.as_str()), ("type", "page")]);
                }
                let v = self.get(&route, &params)?;
                let list = v[if jira { "issues" } else { "results" }]
                    .as_array()
                    .context("同步清单格式无效，已停止核对")?;
                let page_ids = list.iter().map(|i| text(&i["id"])).collect::<Vec<_>>();
                if !page_ids.is_empty() && page_ids == last_page {
                    return Ok((rows, true));
                }
                last_page = page_ids;
                for item in list {
                    let summary = self.summary(item)?;
                    if !seen.insert(summary.id.clone()) {
                        continue;
                    }
                    if rows.len() >= limit {
                        return Ok((rows, true));
                    }
                    if children {
                        routes.push_back((
                            format!("/content/{}/child/page", summary.id),
                            String::new(),
                        ));
                    }
                    rows.push(summary)
                }
                start += list.len();
                if !has_next(&v, start, list.len(), 50) {
                    break;
                }
                if list.is_empty() || start > 100_000 || rows.len() >= limit {
                    return Ok((rows, true));
                }
                if jira && self.c.cloud {
                    let next = text(&v["nextPageToken"]);
                    if next.is_empty() || next == token {
                        return Ok((rows, true));
                    }
                    token = next;
                }
            }
        }
        Ok((rows, false))
    }
    fn comments(&self, id: &str) -> Result<String> {
        let mut result = String::new();
        let mut start = 0;
        loop {
            let v = self.get(
                &format!("/issue/{id}/comment"),
                &[("startAt", &start.to_string()), ("maxResults", "50")],
            )?;
            let list = v["comments"].as_array().context("评论列表无效")?;
            for item in list {
                result.push_str(&format!(
                    "\n\n### {} · {}\n{}",
                    person(&item["author"]),
                    text(&item["created"]),
                    remote::jira_markdown(&item["body"])
                ));
                ensure!(
                    result.len() <= kb::MAX_BODY_BYTES,
                    "评论过多，请关闭包含评论"
                );
            }
            start += list.len();
            if !has_next(&v, start, list.len(), 50) {
                break;
            }
            ensure!(!list.is_empty() && start < 50000, "评论列表不完整");
        }
        Ok(result)
    }
    pub(super) fn fetch(&self, id: &str) -> Result<(kb::Draft, Summary, String)> {
        let raw = self.page(id, true)?;
        let mut row = self.summary(&raw)?;
        ensure!(row.id == id, "服务器返回的编号与所选条目不匹配");
        let mut tags = vec![format!("类型:{}", self.c.kind)];
        let (mut body, location, mut category) = if self.jira() {
            let f = &raw["fields"];
            let key = text(&raw["key"]);
            let project = text(&f["project"]["key"]);
            let url = format!("{}/browse/{key}", self.c.base);
            let mut md=format!("- 项目：{project} · 类型：{} · 状态：{} · 优先级：{}\n- 经办人：{} · 报告人：{}\n- 创建：{} · 更新：{}\n- 来源：{url}\n\n## 描述\n{}",
                text(&f["issuetype"]["name"]),text(&f["status"]["name"]),text(&f["priority"]["name"]),person(&f["assignee"]),person(&f["reporter"]),text(&f["created"]),row.updated,remote::jira_markdown(&f["description"]));
            row.boundaries.push((0, "工单字段".into()));
            if let Some(start) = md.find("\n\n## 描述") {
                row.boundaries.push((start, "描述".into()));
            }
            for item in f["labels"].as_array().into_iter().flatten() {
                if tags.len() >= 32 {
                    break;
                }
                let t = clip_bytes(&text(item), 96);
                if !t.is_empty() && !tags.iter().any(|existing| existing == &t) {
                    tags.push(t);
                }
            }
            if self.c.comments {
                let comments = self.comments(id)?;
                if !comments.is_empty() {
                    row.boundaries.push((md.len(), "评论".into()));
                    md.push_str("\n\n## 评论");
                    md.push_str(&comments);
                }
            }
            let mut img_count = 0usize;
            let mut img_overflow = 0usize;
            for (i, file) in f["attachment"].as_array().into_iter().flatten().enumerate() {
                if i == 0 {
                    row.boundaries.push((md.len(), "附件".into()));
                }
                let name = clip(&text(&file["filename"]), 120);
                let ext = name.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
                if matches!(
                    ext.as_str(),
                    "png" | "gif" | "jpg" | "jpeg" | "webp" | "bmp"
                ) {
                    if img_count < 20 {
                        img_count += 1;
                        if let Some(path) = self.archive_attachment(&text(&file["content"])) {
                            let name = name.replace(['[', ']'], " ");
                            md.push_str(&format!("\n\n![{name}]({path})\n"));
                            continue;
                        }
                    } else {
                        img_overflow += 1;
                    }
                }
                let source = Url::parse(&text(&file["content"]))
                    .ok()
                    .filter(|u| {
                        u.origin() == Url::parse(&self.c.base).unwrap().origin()
                            && u.username().is_empty()
                            && u.password().is_none()
                            && u.query().is_none()
                    })
                    .map(|u| u.to_string())
                    .unwrap_or_default();
                md.push_str(&format!("\n- 附件 {name} {source}"));
            }
            if img_overflow > 0 {
                md.push_str(&format!(
                    "\n\n> 注：另有 {img_overflow} 个图片附件超过单条归档上限（20 张），仅保留链接"
                ));
            }
            (md, url, format!("Jira/{project}"))
        } else {
            let storage = raw["body"]["storage"]["value"]
                .as_str()
                .context("页面缺少可读正文")?;
            let space = text(&raw["space"]["key"]);
            let crumbs = raw["ancestors"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| sanitize_segment(&text(&a["title"])))
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("/");
            let url = format!("{}/pages/viewpage.action?pageId={id}", self.c.base);
            let mut cat = if self.c.category.trim().is_empty() {
                format!("Confluence/{}", sanitize_segment(&space))
            } else {
                self.c.category.clone()
            };
            if self.c.mirror && !crumbs.is_empty() {
                cat.push('/');
                cat.push_str(&crumbs);
            }
            let mut md = remote::storage_markdown(storage);
            let mut referenced = HashSet::new();
            if self.assets.is_some() {
                static IMAGE: LazyLock<regex::Regex> =
                    LazyLock::new(|| regex::Regex::new(r"\[图片 ([^\]\r\n]{1,200})\]").unwrap());
                // Preserve deterministic appearance order instead of unordered HashSet iteration.
                let mut names = Vec::new();
                let mut seen = HashSet::new();
                for m in IMAGE.captures_iter(&md) {
                    let name = m[1].to_owned();
                    referenced.insert(name.clone());
                    if seen.insert(name.clone()) {
                        names.push(name);
                    }
                }
                let overflow = names.len().saturating_sub(20);
                for name in names.into_iter().take(20) {
                    self.active()?;
                    let entry = self.get(
                        &format!("/content/{id}/child/attachment"),
                        &[("filename", &name)],
                    );
                    let path = entry.ok().and_then(|v| {
                        self.archive_attachment(v["results"][0]["_links"]["download"].as_str()?)
                    });
                    let fallback = || {
                        let mut u =
                            Url::parse(&format!("{}/download/attachments/{id}/", self.c.base))
                                .ok()?;
                        u.path_segments_mut().ok()?.pop_if_empty().push(&name);
                        Some(u.to_string().replace(')', "%29"))
                    };
                    if let Some(path) = path.or_else(fallback) {
                        let clean = name.replace(['[', ']'], " ");
                        md = md.replace(&format!("[图片 {name}]"), &format!("![{clean}]({path})"));
                    }
                }
                if overflow > 0 {
                    md.push_str(&format!(
                        "\n\n> 注：另有 {overflow} 张图片超过单条归档上限（20 张），保留原占位标记"
                    ));
                }
            }
            static ATTACH_TAG: LazyLock<regex::Regex> =
                LazyLock::new(|| regex::Regex::new(r"\[附件 ([^\]\r\n]{1,200})\]").unwrap());
            for m in ATTACH_TAG.captures_iter(&md) {
                referenced.insert(m[1].to_owned());
            }
            if let Some(att_list) = raw["children"]["attachment"]["results"].as_array() {
                let mut extras = Vec::new();
                for att in att_list {
                    let name = clip(&text(&att["title"]), 120);
                    if name.is_empty() || referenced.contains(&name) {
                        continue;
                    }
                    let dl = att["_links"]["download"].as_str().unwrap_or("");
                    let link = if !dl.is_empty() {
                        self.asset_url(dl).map(|u| u.to_string()).unwrap_or_default()
                    } else {
                        String::new()
                    };
                    extras.push(if link.is_empty() {
                        format!("- 附件 {name}")
                    } else {
                        format!("- 附件 {name} {link}")
                    });
                }
                if !extras.is_empty() {
                    md.push_str("\n\n## 附件\n");
                    md.push_str(&extras.join("\n"));
                }
            }
            let display_ver = row.version.split('+').next().unwrap_or(&row.version);
            (
                format!(
                    "> 空间 {space} / {crumbs} · 版本 {display_ver}\n> 来源 {url}\n\n{}",
                    md
                ),
                url,
                cat,
            )
        };
        // Optional attachment fallbacks must never mask revoked credentials.
        self.active()?;
        if self.jira() && !self.c.category.trim().is_empty() {
            category = self.c.category.clone();
        }
        category = join_category(&self.c.space, &category);
        if body.contains('\0') {
            for (start, _) in &mut row.boundaries {
                *start -= body[..*start].matches('\0').count();
            }
            body.retain(|x| x != '\0');
        }
        ensure!(
            body.len() <= kb::MAX_BODY_BYTES,
            "正文超过 2 MiB，请缩小范围"
        );
        let private = self.c.private
            || dj_knowledge::sensitive(&body)
            || dj_knowledge::sensitive(&row.title)
            || dj_knowledge::sensitive(&category)
            || tags.iter().any(|s| dj_knowledge::sensitive(s));
        Ok((
            kb::Draft {
                reference: row.id.clone(),
                title: row.title.clone(),
                body,
                private,
                category,
                tags,
            },
            row,
            location,
        ))
    }
}
fn clip_bytes(s: &str, max_bytes: usize) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = cleaned.trim();
    let mut end = trimmed.len().min(max_bytes);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim().to_owned()
}
pub(super) fn sanitize_segment(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_start_matches('.').trim();
    let shortened: String = trimmed.chars().take(40).collect();
    shortened.trim().to_owned()
}
fn join_category(space: &str, raw_path: &str) -> String {
    let mut segs = Vec::new();
    let sp = sanitize_segment(space);
    if !sp.is_empty() {
        segs.push(sp);
    }
    for part in raw_path.split('/') {
        let s = sanitize_segment(part);
        if !s.is_empty() {
            segs.push(s);
        }
    }
    let mut out = String::new();
    for seg in segs {
        let needed = if out.is_empty() {
            seg.len()
        } else {
            1 + seg.len()
        };
        if out.len() + needed > 128 {
            break;
        }
        if !out.is_empty() {
            out.push('/');
        }
        out.push_str(&seg);
    }
    out
}
fn issue_key(s: &str) -> bool {
    s.split_once('-')
        .is_some_and(|(k, n)| safe_key(k) && k.as_bytes()[0].is_ascii_alphabetic() && numeric(n))
}
fn person(v: &Value) -> String {
    clip(
        v["displayName"]
            .as_str()
            .or_else(|| v["name"].as_str())
            .unwrap_or("未知"),
        100,
    )
}
fn has_next(v: &Value, offset: usize, len: usize, size: usize) -> bool {
    if v["isLast"] == true {
        return false;
    }
    if v["isLast"] == false
        || v["nextPageToken"].as_str().is_some_and(|s| !s.is_empty())
        || v["_links"]["next"].as_str().is_some_and(|s| !s.is_empty())
    {
        return true;
    }
    if let Some(total) = v["total"].as_u64() {
        return (offset as u64) < total;
    }
    len >= size
}
