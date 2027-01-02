use super::*;
use dj_studio::records::Facets;

pub(in crate::studio) struct FillGrant {
    home: PathBuf,
    key: String,
    facets: Facets,
    missing: usize,
    stamp: [u8; 32],
    pub(super) created: Instant,
    pub(super) nonce: u64,
}
impl FillGrant {
    pub(super) fn new(
        home: &Path,
        key: &str,
        facets: &Facets,
        missing: usize,
        stamp: [u8; 32],
    ) -> Self {
        Self {
            home: home.into(),
            key: key.into(),
            facets: facets.clone(),
            missing,
            stamp,
            created: Instant::now(),
            nonce: rand::random::<u64>().max(1),
        }
    }
    pub(super) fn matches(&self, home: &Path, key: &str, nonce: u64, missing: usize) -> bool {
        self.home == home
            && self.key == key
            && self.nonce == nonce
            && self.missing > 0
            && self.missing == missing
            && self.created.elapsed().as_secs() <= 300
    }
}

impl Studio {
    pub(super) fn coverage(
        &mut self,
        key: &str,
        facets: &Facets,
        notice: String,
    ) -> Result<Update> {
        self.fill_grant = None;
        self.vector_key(key)?;
        ensure!(
            !facets.invalid_dates && self.home == kb_home(&self.root)?,
            "筛选条件无效或知识库已变化"
        );
        let status = self.kb.vector_coverage(key, facets)?;
        let grant = FillGrant::new(&self.home, key, facets, status.missing, status.stamp);
        let cov_note = coverage_notice(&status);
        let notice = if notice.is_empty() {
            cov_note
        } else {
            join_notice(&notice, &cov_note)
        };
        let plan = VectorPlan {
            key: key.to_owned(),
            facets: facets.clone(),
            nonce: grant.nonce,
            valid: status.valid,
            expected: status.expected,
            missing: status.missing,
            reason: status.reason.clone(),
            total_valid: self.count()?,
            notice,
            coverage_ratio: status.ratio(),
            is_partial: status.is_partial(),
            semantic_weight: status.semantic_weight(),
        };
        self.fill_grant = Some(grant);
        Ok(Update::VectorPlan(Box::new(plan)))
    }
    pub(super) fn fill_missing(&mut self, key: &str, nonce: u64) -> Result<Update> {
        let grant = self
            .fill_grant
            .take()
            .context("请先检查当前范围的覆盖情况")?;
        self.vector_key(key)?;
        let status = self.kb.vector_coverage(key, &grant.facets)?;
        ensure!(
            grant.matches(&self.home, key, nonce, status.missing) && status.stamp == grant.stamp,
            "资料、范围或模型已变化，请重新检查覆盖情况"
        );
        let home = &self.home;
        let root = &self.root;
        let mut sent = 0;
        let check = || check_embedding(root, home, key);
        check()?;
        let count = self.kb.fill_vectors_checked(
            key,
            &grant.facets,
            grant.stamp,
            |texts| {
                check()?;
                ensure!(sent + texts.len() <= grant.missing, "补建范围已变化");
                let vectors = self.ai.embed(texts)?;
                sent += texts.len();
                crate::progress::report(&format!(
                    "正在补建语义索引 · 已处理 {sent}/{} 段",
                    grant.missing
                ));
                check()?;
                Ok(vectors)
            },
            check,
        )?;
        self.coverage(
            key,
            &grant.facets,
            format!("本次已补建 {count} 个语义片段，全文索引未变更"),
        )
    }
}
