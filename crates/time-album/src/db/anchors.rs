//! Confirmed faces can supply examples. No protected row is ever a candidate
//! for reassignment. Inferred links never become examples (no drift).
use super::*;
use crate::fingerprint::cosine_similarity;
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Default)]
struct Profile<'a> {
    poses: Vec<&'a [f32]>,
    photos: HashSet<i64>,
}
pub(super) fn attach(
    samples: &[FaceSample],
    inferred: &HashSet<i64>,
    threshold: f32,
    stop: &impl Fn() -> bool,
) -> Result<HashMap<i64, i64>> {
    let mut models: BTreeMap<i64, Profile> = BTreeMap::new();
    for face in samples.iter().filter(|s| s.is_manual) {
        let Some(pid) = face.person_id else { continue };
        let profile = models.entry(pid).or_default();
        profile.photos.insert(face.photo_id);
        if !inferred.contains(&face.id)
            && profile.poses.len() < 8
            && crate::face::usable(&face.embedding)
            && profile
                .poses
                .iter()
                .all(|v| cosine_similarity(v, &face.embedding) < 0.88)
        {
            profile.poses.push(&face.embedding);
        }
    }
    let mut matches = HashMap::new();
    if models.is_empty() {
        return Ok(matches);
    }
    for face in samples
        .iter()
        .filter(|s| !s.is_manual && crate::face::usable(&s.embedding))
    {
        anyhow::ensure!(!stop(), "人物整理已取消");
        let (mut best, mut second, mut winner) = (-1., -1., None);
        for (&pid, model) in &models {
            let score = model
                .poses
                .iter()
                .map(|v| cosine_similarity(&face.embedding, v))
                .fold(-1f32, f32::max);
            if score > best {
                second = best;
                best = score;
                winner = Some(pid);
            } else if score > second {
                second = score
            }
        }
        if let Some(pid) = winner {
            if best >= threshold.max(0.59)
                && best - second >= 0.075
                && models.get_mut(&pid).unwrap().photos.insert(face.photo_id)
            {
                matches.insert(face.id, pid);
            }
        }
    }
    Ok(matches)
}

impl AlbumDb {
    pub fn face_threshold(&self, sid: &str) -> f32 {
        self.get_str(&format!("face_threshold:{sid}"))
            .and_then(|s| s.parse::<f32>().ok())
            .filter(|n| (0.30..=0.80).contains(n))
            .unwrap_or(0.38)
    }
    pub fn face_review(&self, sid: &str) -> Result<Vec<(i64, i64)>> {
        let mut q = self.conn.prepare(
            "SELECT r.person,r.other FROM face_review r JOIN people p ON p.id=r.person
               WHERE r.source_id=?1 AND p.is_manual=0 AND p.is_family=0
                 AND NOT EXISTS(SELECT 1 FROM faces a JOIN faces b ON a.photo_id=b.photo_id
                     WHERE a.person_id=r.person AND b.person_id=r.other)
               ORDER BY r.score DESC,r.person",
        )?;
        let out = q
            .query_map([sid], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(out)
    }
    pub(super) fn rebuild_review(
        &self,
        sid: &str,
        samples: &[FaceSample],
        threshold: f32,
        stop: &impl Fn() -> bool,
    ) -> Result<()> {
        self.conn
            .execute("DELETE FROM face_review WHERE source_id=?1", [sid])?;
        let mut people = BTreeMap::<i64, (bool, Vec<f32>, HashSet<i64>)>::new();
        let owners = self
            .conn
            .prepare("SELECT id,person_id FROM faces WHERE source_id=?1 AND person_id IS NOT NULL")?
            .query_map([sid], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        for f in samples {
            let Some(&id) = owners.get(&f.id) else {
                continue;
            };
            let p = people.entry(id).or_default();
            p.0 |= f.is_manual;
            p.2.insert(f.photo_id);
            if !crate::face::usable(&f.embedding) {
                continue;
            }
            if p.1.is_empty() {
                p.1.resize(f.embedding.len(), 0.);
            }
            if p.1.len() == f.embedding.len() {
                for (v, x) in p.1.iter_mut().zip(&f.embedding) {
                    *v += x;
                }
            }
        }
        let mut insert = self
            .conn
            .prepare("INSERT INTO face_review VALUES(?1,?2,?3,?4)")?;
        for (&id, (locked, center, photos)) in &people {
            anyhow::ensure!(!stop(), "人物整理已取消");
            if *locked || center.is_empty() {
                continue;
            }
            let mut best = (threshold.clamp(0.35, 0.44) - 0.055, None);
            for (&other, (manual, v, seen)) in &people {
                if id == other
                    || (!*manual
                        && (seen.len(), std::cmp::Reverse(other))
                            <= (photos.len(), std::cmp::Reverse(id)))
                {
                    continue;
                }
                let score = cosine_similarity(center, v);
                if score > best.0 && photos.is_disjoint(seen) {
                    best = (score, Some(other));
                }
            }
            if let (score, Some(other)) = best {
                insert.execute(params![sid, id, other, score])?;
            }
        }
        Ok(())
    }
}
