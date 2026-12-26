//! People are local to a source. A user's assignment (including an explicit
//! removal) wins over every detector result and every automatic regroup.
use super::*;
use crate::face::{self, DetectedFace};
use anyhow::ensure;
use std::collections::{HashMap, HashSet};

const VERSION: i64 = 3;
type Rect = [f32; 4];

#[derive(PartialEq)]
struct GroupingInput {
    samples: Vec<FaceSample>,
    non_anchors: HashSet<i64>,
    boxes: Vec<(i64, i64, Rect)>,
}

struct RegroupPlan {
    duplicates: HashSet<i64>,
    retired: HashSet<i64>,
    matches: HashMap<i64, i64>,
    groups: Vec<PlannedGroup>,
    review: Vec<(Person, Person, f32)>,
}

impl GroupingInput {
    fn duplicates(&self, stop: &impl Fn() -> bool) -> Result<HashSet<i64>> {
        let samples = &self.samples;
        let by_id = samples.iter().map(|s| (s.id, s)).collect::<HashMap<_, _>>();
        let mut kept = Vec::<(Rect, &FaceSample)>::new();
        let mut current = None;
        let mut duplicates = HashSet::new();
        for &(id, photo, rect) in &self.boxes {
            if current != Some(photo) {
                ensure!(!stop(), "整理已取消");
                current = Some(photo);
                kept.clear();
            }
            let Some(&sample) = by_id.get(&id) else {
                continue;
            };
            if !face::usable(&sample.embedding) {
                continue;
            }
            if !sample.is_manual
                && kept.iter().any(|(r, s)| {
                    same_box(*r, rect)
                        && crate::fingerprint::cosine_similarity(&sample.embedding, &s.embedding)
                            >= 0.75
                })
            {
                duplicates.insert(id);
            } else {
                kept.push((rect, sample));
            }
        }
        Ok(duplicates)
    }

    fn plan(&self, threshold: f32, stop: &impl Fn() -> bool) -> Result<RegroupPlan> {
        let duplicates = self.duplicates(stop)?;
        let samples = self
            .samples
            .iter()
            .filter(|s| !duplicates.contains(&s.id))
            .collect::<Vec<_>>();
        let matches = super::anchors::attach(&samples, &self.non_anchors, threshold, stop)?;
        let groups = face::cluster_cancellable(
            samples
                .iter()
                .copied()
                .filter(|s| !matches.contains_key(&s.id)),
            threshold,
            stop,
        )?;
        let plan = plan_groups(
            groups,
            samples
                .iter()
                .copied()
                .map(|s| (s.id, s.person_id))
                .collect(),
        );
        let owners = plan
            .iter()
            .flat_map(|g| g.members.iter().map(move |(id, _)| (*id, g.person)))
            .collect::<HashMap<_, _>>();
        let review = super::anchors::review(
            samples.iter().copied().filter_map(|s| {
                let matched = matches.get(&s.id);
                let owner = matched
                    .copied()
                    .map(Person::Existing)
                    .or_else(|| owners.get(&s.id).copied())
                    .or_else(|| s.person_id.map(Person::Existing))?;
                Some((s, owner, s.is_manual || matched.is_some()))
            }),
            threshold,
            stop,
        )?;
        let retired = self
            .samples
            .iter()
            .filter(|s| duplicates.contains(&s.id) || matches.contains_key(&s.id))
            .filter_map(|s| s.person_id)
            .collect();
        Ok(RegroupPlan {
            duplicates,
            retired,
            matches,
            groups: plan,
            review,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum RegroupMode {
    AfterScan,
    Repair,
    Manual,
}

// INTEGER PRIMARY KEY AUTOINCREMENT allocates new people after all
// existing ones, in plan order. Preserve that tie-break in review scoring.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Person {
    Existing(i64),
    New(usize),
}

struct PlannedGroup {
    person: Person,
    members: Vec<(i64, Option<i64>)>,
}

fn plan_groups(
    mut groups: Vec<(usize, Vec<i64>)>,
    mut old: HashMap<i64, Option<i64>>,
) -> Vec<PlannedGroup> {
    let mut used = HashSet::new();
    let mut plan = Vec::new();
    groups.sort_by_key(|(_, ids)| std::cmp::Reverse(ids.len()));
    for (_, ids) in groups {
        let members = ids
            .into_iter()
            .filter_map(|id| old.remove(&id).map(|prev| (id, prev)))
            .collect::<Vec<_>>();
        if members.is_empty() {
            continue;
        }
        let mut votes = HashMap::new();
        for (_, prev) in &members {
            if let Some(pid) = prev.filter(|id| !used.contains(id)) {
                *votes.entry(pid).or_insert(0usize) += 1;
            }
        }
        let person = if let Some((pid, _)) = votes
            .into_iter()
            .max_by_key(|(id, n)| (*n, std::cmp::Reverse(*id)))
        {
            used.insert(pid);
            Person::Existing(pid)
        } else {
            Person::New(plan.len())
        };
        plan.push(PlannedGroup { person, members });
    }
    plan
}

fn same_box(a: Rect, b: Rect) -> bool {
    if !a.iter().chain(&b).all(|x| x.is_finite())
        || a[2] <= 0.
        || a[3] <= 0.
        || b[2] <= 0.
        || b[3] <= 0.
    {
        return false;
    }
    let dx = (a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0]);
    let dy = (a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1]);
    let intersection = dx.max(0.) * dy.max(0.);
    intersection >= 0.60 * (a[2] * a[3] + b[2] * b[3] - intersection)
}
impl AlbumDb {
    pub(super) fn protect_people(&self, sid: &str) -> Result<()> {
        self.conn.execute("UPDATE people SET is_manual=1 WHERE source_id=?1 AND is_manual=0 AND
            (birthday!='' OR is_family=1 OR cover_photo_id IS NOT NULL OR EXISTS(SELECT 1 FROM faces WHERE person_id=people.id AND is_manual=1))",[sid])?;
        self.conn.execute(
            "UPDATE faces SET is_manual=1 WHERE source_id=?1 AND is_manual=0 AND
            person_id IN(SELECT id FROM people WHERE source_id=?1 AND is_manual=1)",
            [sid],
        )?;
        Ok(())
    }
    pub fn split_photos(&self, sid: &str, from: i64, name: &str, photos: &[i64]) -> Result<i64> {
        ensure!(
            !photos.is_empty() && !name.trim().is_empty(),
            "请选择照片并填写新名称"
        );
        let tx = self.conn.unchecked_transaction()?;
        ensure!(
            self.conn.execute(
                "UPDATE people SET is_manual=1 WHERE source_id=?1 AND id=?2",
                params![sid, from]
            )? == 1,
            "人物来源已变更"
        );
        let new = self.create_person(sid, name, "", false, true)?;
        for id in photos.iter().collect::<HashSet<_>>() {
            ensure!(self.conn.execute("UPDATE faces SET is_manual=1,person_id=?1 WHERE source_id=?2 AND photo_id=?3 AND person_id=?4",params![new,sid,id,from])?>0,"待拆分照片已变更");
            self.conn.execute(
                "UPDATE people SET cover_photo_id=NULL WHERE id=?1 AND cover_photo_id=?2",
                params![from, id],
            )?;
        }
        tx.commit()?;
        Ok(new)
    }
    pub fn record_detected_faces(
        &self,
        sid: &str,
        photo: i64,
        faces: &[DetectedFace],
    ) -> Result<()> {
        // A version-checked write already owns the transaction around this entire update.
        let tx = self
            .conn
            .is_autocommit()
            .then(|| self.conn.unchecked_transaction())
            .transpose()?;
        ensure!(
            self.conn.execute(
                "UPDATE photos SET face_scanned=1 WHERE source_id=?1 AND id=?2",
                params![sid, photo]
            )? == 1,
            "照片与来源不匹配"
        );
        let mut existing=self.conn.prepare(
            "SELECT f.id,f.x,f.y,f.w,f.h,
            (f.is_manual OR COALESCE(p.is_manual OR p.is_family OR p.birthday!='' OR p.cover_photo_id IS NOT NULL,0))
            FROM faces f LEFT JOIN people p ON f.person_id=p.id WHERE f.source_id=?1 AND f.photo_id=?2 ORDER BY 6 DESC,f.id"
        )?.query_map(params![sid,photo],|r|Ok((r.get::<_,i64>(0)?,[r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?],r.get::<_,bool>(5)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        let mut detected = faces
            .iter()
            .filter(|f| {
                face::usable(&f.embedding)
                    && f.score.is_finite()
                    && f.w > 0.
                    && f.h > 0.
                    && [f.x, f.y, f.w, f.h].iter().all(|v| v.is_finite())
            })
            .collect::<Vec<_>>();
        detected.sort_by(|a, b| b.score.total_cmp(&a.score));
        let mut seen = Vec::new();
        let single = detected.len() == 1 && existing.len() == 1;
        for f in detected {
            let rect = [f.x, f.y, f.w, f.h];
            if seen.iter().any(|r| same_box(*r, rect)) {
                continue;
            }
            seen.push(rect);
            let emb = encode_sig(&f.embedding);
            if let Some(index) = existing.iter().position(|(_, r, locked)| {
                same_box(*r, rect) || (single && *locked && r[2] == 0. && r[3] == 0.)
            }) {
                let (id, _, locked) = existing[index];
                self.conn.execute(
                    "UPDATE faces SET x=?2,y=?3,w=?4,h=?5,embedding=?6 WHERE id=?1",
                    params![id, f.x, f.y, f.w, f.h, emb],
                )?;
                if !locked {
                    existing.remove(index);
                }
            } else {
                self.conn.execute("INSERT INTO faces(source_id,photo_id,x,y,w,h,embedding) VALUES(?1,?2,?3,?4,?5,?6,?7)",params![sid,photo,f.x,f.y,f.w,f.h,emb])?;
            }
        }
        for (id, _, locked) in existing {
            if !locked {
                self.conn.execute("DELETE FROM faces WHERE id=?1", [id])?;
            }
        }
        if !faces.is_empty() {
            self.set_str(&format!("face_clean:{sid}"), "no")?;
        }
        if let Some(tx) = tx {
            tx.commit()?;
        }
        Ok(())
    }
    pub fn load_face_samples(&self, sid: &str) -> Result<Vec<FaceSample>> {
        let mut stmt=self.conn.prepare("SELECT f.id,f.photo_id,f.person_id,(f.is_manual OR COALESCE(p.is_manual OR p.is_family OR p.birthday!='' OR p.cover_photo_id IS NOT NULL,0)),f.embedding
            FROM faces f LEFT JOIN people p ON p.id=f.person_id WHERE f.source_id=?1 ORDER BY f.photo_id,f.id")?;
        let samples = stmt
            .query_map([sid], |r| {
                let data: Vec<u8> = r.get(4)?;
                Ok(FaceSample {
                    id: r.get(0)?,
                    photo_id: r.get(1)?,
                    person_id: r.get(2)?,
                    is_manual: r.get(3)?,
                    embedding: if data.len() % 4 == 0 {
                        decode_sig(&data)
                    } else {
                        Vec::new()
                    },
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(samples)
    }
    pub fn face_pending(&self, sid: &str, only_missing: bool) -> Result<Vec<(i64, String)>> {
        let mut stmt=self.conn.prepare("SELECT id,rel_key FROM photos p WHERE source_id=?1 AND media_type='image' AND deleted_at IS NULL AND
            ((?2 AND NOT EXISTS(SELECT 1 FROM faces f WHERE f.photo_id=p.id))
              OR (NOT ?2 AND face_scanned=0)) ORDER BY id")?;
        let rows = stmt
            .query_map(params![sid, only_missing], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn needs_face_repair(&self, sid: &str) -> Result<bool> {
        Ok(self.conn.query_row("SELECT NOT EXISTS(SELECT 1 FROM face_group_versions WHERE source_id=?1 AND version>=?2)
            AND EXISTS(SELECT 1 FROM faces WHERE source_id=?1 AND is_manual=0 AND length(embedding)>0)
            OR EXISTS(SELECT 1 FROM faces WHERE source_id=?1 AND person_id IS NULL AND is_manual=0 AND length(embedding)>0 AND length(embedding)%4=0)
            AND NOT EXISTS(SELECT 1 FROM album_kv WHERE key='face_clean:'||?1 AND value='yes')",params![sid,VERSION],|r|r.get(0))?)
    }
    /// Compatibility entry point for explicit regrouping and post-scan jobs.
    pub fn regroup_faces(
        &self,
        sid: &str,
        threshold: f32,
        backup: bool,
        stop: impl Fn() -> bool,
    ) -> Result<usize> {
        let mode = if backup {
            RegroupMode::Manual
        } else {
            RegroupMode::AfterScan
        };
        self.regroup_job(sid, threshold, mode, stop, || false)
    }

    fn grouping_input(&self, sid: &str) -> Result<GroupingInput> {
        let mut samples = self.load_face_samples(sid)?;
        // An old group with unknown or explicitly locked members is one unit.
        // Moving the other members could silently change who an unknown
        // feature belongs to, even if the unknown row were left untouched.
        let non_anchors=self.conn.prepare("SELECT f.id FROM faces f LEFT JOIN people p ON f.person_id=p.id WHERE f.source_id=?1 AND
             (EXISTS(SELECT 1 FROM face_inferred i WHERE i.face=f.id AND i.person=f.person_id) OR (f.is_manual=0 AND p.is_manual=0 AND p.is_family=0 AND p.birthday='' AND p.cover_photo_id IS NULL))")?
            .query_map([sid],|row|row.get(0))?.collect::<rusqlite::Result<HashSet<i64>>>()?;
        let protected = samples
            .iter()
            .filter(|s| s.is_manual || !face::usable(&s.embedding))
            .filter_map(|s| s.person_id)
            .collect::<HashSet<_>>();
        for sample in &mut samples {
            sample.is_manual |= sample.person_id.is_some_and(|id| protected.contains(&id));
            // Invalid legacy vectors are never candidates. Normalize NaNs so
            // unchanged unusable features also compare equal on revalidation.
            if !face::usable(&sample.embedding) {
                sample.embedding.clear();
            }
        }
        let boxes = self.conn.prepare("SELECT f.id,f.photo_id,f.x,f.y,f.w,f.h FROM faces f
            LEFT JOIN people p ON p.id=f.person_id WHERE f.source_id=?1
            ORDER BY f.photo_id,(f.is_manual OR COALESCE(p.is_manual OR p.is_family OR p.birthday!='' OR p.cover_photo_id IS NOT NULL,0)) DESC,f.id")?
            .query_map([sid], |r| Ok((r.get(0)?, r.get(1)?, [r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?])))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(GroupingInput {
            samples,
            non_anchors,
            boxes,
        })
    }

    fn change_stamp(&self) -> rusqlite::Result<(i64, u64)> {
        // data_version only observes other connections.
        Ok((
            self.conn
                .query_row("PRAGMA data_version", [], |r| r.get(0))?,
            self.conn.total_changes(),
        ))
    }

    /// The checkpoint can wait for resume. Only the non-blocking cancellation
    /// check is safe after reserving the writer.
    pub fn regroup_job(
        &self,
        sid: &str,
        threshold: f32,
        mode: RegroupMode,
        checkpoint: impl Fn() -> bool,
        cancelled: impl Fn() -> bool,
    ) -> Result<usize> {
        ensure!(threshold.is_finite(), "阈值无效");
        let threshold = threshold.clamp(0.30, 0.80);
        for _ in 0..4 {
            ensure!(!checkpoint(), "整理已取消");
            let read = self.conn.unchecked_transaction()?;
            if mode == RegroupMode::Repair && !self.needs_face_repair(sid)? {
                return Ok(0);
            }
            let stamp = self.change_stamp()?;
            let input = self.grouping_input(sid)?;
            read.commit()?;

            let plan = input.plan(threshold, &checkpoint)?;
            ensure!(!checkpoint(), "整理已取消");

            // Never promote the old WAL snapshot. BEGIN IMMEDIATE waits for an
            // active writer and prevents edits between validation and commit.
            let tx = self.begin_write()?;
            ensure!(!cancelled(), "整理已取消");
            if mode == RegroupMode::Repair && !self.needs_face_repair(sid)? {
                return Ok(0);
            }
            // A thumbnail, OCR, or another source also changes data_version.
            // Recompute only if this source's actual grouping inputs changed.
            if self.change_stamp()? != stamp && self.grouping_input(sid)? != input {
                continue;
            }
            let n = self.commit_regroup(sid, mode, threshold, plan)?;
            ensure!(!cancelled(), "整理已取消");
            tx.commit()?;
            return Ok(n);
        }
        anyhow::bail!("人物分组持续变化，请稍后重新整理")
    }

    fn commit_regroup(
        &self,
        sid: &str,
        mode: RegroupMode,
        threshold: f32,
        plan: RegroupPlan,
    ) -> Result<usize> {
        let RegroupPlan {
            duplicates,
            retired,
            matches,
            groups,
            review,
        } = plan;
        if mode != RegroupMode::AfterScan || self.conn.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM face_group_versions WHERE source_id=?1 AND version>=?2)",
            params![sid, VERSION], |r| r.get::<_, bool>(0))? {
            self.backup_exact_groups(sid)?;
        }
        self.protect_people(sid)?;
        for id in duplicates {
            self.conn.execute(
                "DELETE FROM faces WHERE source_id=?1 AND id=?2 AND is_manual=0",
                params![sid, id],
            )?;
        }
        for (face, pid) in matches {
            ensure!(
                self.conn.execute(
                    "UPDATE faces SET person_id=?1 WHERE id=?2 AND source_id=?3 AND is_manual=0",
                    params![pid, face, sid]
                )? == 1,
                "人物已变更"
            );
            self.conn.execute(
                "INSERT OR REPLACE INTO face_inferred VALUES(?1,?2)",
                params![face, pid],
            )?;
        }
        let ids = self.write_groups(sid, groups, retired)?;
        let resolve = |person| match person {
            Person::Existing(id) => id,
            Person::New(index) => ids[index],
        };
        self.conn
            .execute("DELETE FROM face_review WHERE source_id=?1", [sid])?;
        let mut insert = self
            .conn
            .prepare("INSERT INTO face_review VALUES(?1,?2,?3,?4)")?;
        for (person, other, score) in review {
            insert.execute(params![sid, resolve(person), resolve(other), score])?;
        }
        self.set_str(&format!("face_clean:{sid}"), "yes")?;
        self.set_str(&format!("face_threshold:{sid}"), &format!("{threshold:.2}"))?;
        self.conn.execute("INSERT INTO face_group_versions(source_id,version) VALUES(?1,?2) ON CONFLICT(source_id) DO UPDATE SET version=excluded.version",params![sid,VERSION])?;
        Ok(ids.len())
    }
    pub fn apply_face_clusters(&self, sid: &str, groups: Vec<(usize, Vec<i64>)>) -> Result<usize> {
        let tx = self.conn.unchecked_transaction()?;
        self.protect_people(sid)?;
        let old = self
            .conn
            .prepare("SELECT id,person_id FROM faces WHERE source_id=?1 AND is_manual=0")?
            .query_map([sid], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<rusqlite::Result<HashMap<_, _>>>()?;
        let ids = self.write_groups(sid, plan_groups(groups, old), HashSet::new())?;
        tx.commit()?;
        Ok(ids.len())
    }

    fn write_groups(
        &self,
        sid: &str,
        plan: Vec<PlannedGroup>,
        mut retired: HashSet<i64>,
    ) -> Result<Vec<i64>> {
        let mut names = self
            .conn
            .prepare("SELECT name FROM people WHERE source_id=?1")?
            .query_map([sid], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<HashSet<_>>>()?;
        let mut people = Vec::with_capacity(plan.len());
        let mut seq = 0;
        let mut update = self.conn.prepare(
            "UPDATE faces SET person_id=?1 WHERE id=?2 AND source_id=?3 AND is_manual=0",
        )?;
        for group in plan {
            let pid = if let Person::Existing(id) = group.person {
                id
            } else {
                let name = loop {
                    seq += 1;
                    let name = format!("人物 {seq}");
                    if names.insert(name.clone()) {
                        break name;
                    }
                };
                self.create_person(sid, &name, "", false, false)?
            };
            people.push(pid);
            for (id, prev) in group.members {
                if prev != Some(pid) {
                    retired.extend(prev);
                    update.execute(params![pid, id, sid])?;
                }
            }
        }
        let mut retire=self.conn.prepare("DELETE FROM people WHERE source_id=?1 AND id=?2 AND is_manual=0 AND NOT EXISTS(SELECT 1 FROM faces WHERE person_id=people.id)")?;
        for id in retired {
            retire.execute(params![sid, id])?;
        }
        Ok(people)
    }
    pub(super) fn backup_exact_groups(&self, sid: &str) -> Result<()> {
        let count: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM faces WHERE source_id=?1 AND person_id IS NOT NULL",
            [sid],
            |r| r.get(0),
        )?;
        if count == 0 {
            return Ok(());
        }
        self.create_cluster_backup(sid)?;
        let id = self.conn.last_insert_rowid();
        self.conn.execute("INSERT INTO cluster_saved_links SELECT ?1,i.face,i.person FROM face_inferred i JOIN faces f ON f.id=i.face WHERE f.source_id=?2 AND f.person_id=i.person",params![id,sid])?;
        self.conn.execute("INSERT INTO cluster_saved_people SELECT ?1,id,name,cover_photo_id,birthday,is_family,is_manual,created_at FROM people WHERE source_id=?2",params![id,sid])?;
        self.conn.execute("INSERT INTO cluster_saved_faces SELECT ?1,id,photo_id,person_id,x,y,w,h,embedding,is_manual FROM faces WHERE source_id=?2",params![id,sid])?;
        Ok(())
    }
    pub(super) fn restore_exact_groups(&self, id: i64, sid: &str) -> Result<Option<String>> {
        if !self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM cluster_saved_people WHERE backup=?1)",
            [id],
            |r| r.get::<_, bool>(0),
        )? {
            return Ok(None);
        }
        // An explicit restore is itself reversible, including edits made since
        // the selected snapshot. Never leave a removed detection marked scanned.
        self.backup_exact_groups(sid)?;
        self.conn.execute("UPDATE photos SET face_scanned=0 WHERE source_id=?1
            AND EXISTS(SELECT 1 FROM faces WHERE photo_id=photos.id)
            AND NOT EXISTS(SELECT 1 FROM cluster_saved_faces WHERE backup=?2 AND photo_id=photos.id)",params![sid,id])?;
        self.conn
            .execute("DELETE FROM faces WHERE source_id=?1", [sid])?;
        self.conn
            .execute("DELETE FROM people WHERE source_id=?1", [sid])?;
        self.conn.execute("INSERT INTO people(id,source_id,name,cover_photo_id,birthday,is_family,is_manual,created_at)
            SELECT id,?1,name,CASE WHEN cover_photo_id IN (SELECT id FROM photos WHERE source_id=?1) THEN cover_photo_id END,birthday,is_family,is_manual,created_at FROM cluster_saved_people WHERE backup=?2",params![sid,id])?;
        let n=self.conn.execute("INSERT INTO faces(id,source_id,photo_id,person_id,x,y,w,h,embedding,is_manual)
            SELECT id,?1,photo_id,person_id,x,y,w,h,embedding,is_manual FROM cluster_saved_faces WHERE backup=?2 AND photo_id IN (SELECT id FROM photos WHERE source_id=?1)",params![sid,id])?;
        self.conn.execute("INSERT INTO face_inferred SELECT l.face,l.person FROM cluster_saved_links l JOIN faces f ON f.id=l.face AND f.person_id=l.person WHERE l.backup=?1 AND f.source_id=?2",params![id,sid])?;
        Ok(Some(format!("已恢复 {n} 条人脸记录、分组与人物信息")))
    }
}
