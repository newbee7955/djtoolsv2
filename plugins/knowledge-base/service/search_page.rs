//! Short-lived search context. Only the controller keeps query vectors and
//! authoritative offsets. The view returns a nonce and a subset of IDs.
use super::*;
use dj_studio::records::Facets;
use std::collections::BTreeSet;

pub(in crate::studio) struct EmbeddingPage {
    pub(super) nonce: u64,
    pub(in crate::studio) created: Instant,
    pub(super) ambiguous: bool,
    home: PathBuf,
    pub(super) key: Option<String>,
    pub(super) query: String,
    pub(super) facets: Facets,
    related: bool,
    pub(super) vector: Option<Vec<f32>>,
    pub(super) items: Vec<(i64, i64)>,
    pub(super) hits: Vec<kb::EvidenceHit>,
    notice: String,
}

impl EmbeddingPage {
    pub(super) fn new(
        home: &Path,
        key: Option<&str>,
        query: &str,
        facets: &Facets,
        related: bool,
    ) -> Self {
        Self {
            nonce: rand::random::<u64>().max(1),
            created: Instant::now(),
            ambiguous: false,
            home: home.into(),
            key: key.map(str::to_owned),
            query: query.to_owned(),
            facets: facets.clone(),
            related,
            vector: None,
            items: Vec::new(),
            hits: Vec::new(),
            notice: String::new(),
        }
    }
    pub(super) fn is_expired(&self) -> bool {
        self.created.elapsed().as_secs() > 900
    }
    fn valid_for(&self, home: &Path) -> bool {
        self.home == home && !self.is_expired()
    }
    pub(super) fn accepts(&self, home: &Path, nonce: u64, items: &[(i64, i64)]) -> bool {
        self.nonce == nonce
            && self.valid_for(home)
            && !items.is_empty()
            && items.len() <= self.items.len()
            && (!self.ambiguous || items.len() == 1)
            && items.iter().copied().collect::<BTreeSet<_>>().len() == items.len()
            && items.iter().all(|item| self.items.contains(item))
    }
    pub(super) fn matches_request(
        &self,
        home: &Path,
        key: Option<&str>,
        query: &str,
        facets: &Facets,
        related: bool,
    ) -> bool {
        self.home == home
            && self.key.as_deref() == key
            && self.query == query
            && &self.facets == facets
            && self.related == related
    }
    pub(super) fn same_search(
        &self,
        home: &Path,
        key: Option<&str>,
        query: &str,
        facets: &Facets,
        related: bool,
    ) -> bool {
        !self.is_expired() && self.matches_request(home, key, query, facets, related)
    }
}

pub(in crate::studio) fn is_index_paused(home: &Path) -> bool {
    rusqlite::Connection::open_with_flags(
        home.join("knowledge.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .ok()
    .and_then(|db| {
        db.query_row("SELECT paused FROM native_settings WHERE id=1", [], |r| {
            r.get::<_, bool>(0)
        })
        .ok()
    })
    .unwrap_or(false)
}

impl Studio {
    pub(in crate::studio) fn search_page(
        &mut self,
        query: &str,
        offset: usize,
        key: Option<&str>,
        facets: &Facets,
        related: bool,
    ) -> Result<kb::View> {
        ensure!(
            !facets.invalid_dates && query.len() <= 4096,
            "日期或检索词无效"
        );
        ensure!(
            kb_home(&self.root)? == self.home,
            "知识库已切换，请重新打开"
        );
        let refreshed_expired = offset > 0
            && self.query_cache.as_ref().is_some_and(|p| {
                p.is_expired() && p.matches_request(&self.home, key, query, facets, related)
            });
        if offset == 0 || refreshed_expired {
            self.query_cache = None;
            let mut page = EmbeddingPage::new(&self.home, key, query, facets, related);
            if let Some(model) = key {
                if !self.kb.exact_issue(query, facets)? {
                    let (vector, msg) = self.approved_embedding(model, query, facets)?;
                    page.vector = vector;
                    page.notice = msg;
                }
            }
            if refreshed_expired {
                page.notice = join_notice(&page.notice, "检索缓存已过期，已自动刷新");
            }
            self.query_cache = Some(page);
        }
        let page = self
            .query_cache
            .as_mut()
            .filter(|p| p.same_search(&self.home, key, query, facets, related))
            .context("检索已过期或范围已变化，请重新检索")?;
        if let Some(k) = key {
            ensure!(
                self.ai.view().embedding_id() == k,
                "向量模型已变化，请重新检索"
            );
        }
        crate::progress::check()?;
        let vectors = key.zip(page.vector.as_deref());
        let mut view = if related {
            self.kb
                .scoped_search_fulltext(query, offset, None, facets)?
        } else {
            self.kb.scoped_search(query, offset, vectors, facets)?
        };
        crate::progress::check()?;
        if offset == 0 {
            page.ambiguous = view.exact && view.total > 1;
            page.items = view
                .cards
                .iter()
                .take(kb::PAGE_SIZE)
                .map(|c| (c.id, c.version))
                .collect();
            page.hits = view.hits.clone();
            for hit in &mut page.hits {
                hit.excerpt = String::new();
            }
        }
        view.page_nonce = page.nonce;
        if !page.notice.is_empty() {
            view.notice = join_notice(&view.notice, &page.notice);
        }
        if is_index_paused(&self.home) {
            view.notice = join_notice(&view.notice, PAUSED_INDEX_NOTICE);
        }
        Ok(view)
    }
}
