//! Per-source offline retrieval. A color histogram is never a semantic index.
use crate::{
    fingerprint::{cosine_similarity, decode_sig, hamming_distance},
    AlbumDb,
};
use anyhow::{ensure, Result};
use dj_studio::album::PhotoCard;
use rusqlite::{params, OptionalExtension};
use std::collections::HashSet;

pub(crate) const REV: &str = "92dcbea108899e5d:cpu70:jpeg360:q8/v1";
const DIM: usize = 768;
const LIMIT: usize = 60;
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamp {
    pub id: i64,
    pub bytes: i64,
    pub modified: i64,
    pub revision: i64,
    trashed: bool,
}
#[derive(Default)]
pub struct Query {
    pub text: String,
    pub year: String,
    pub people: Vec<i64>,
    pub omit: Option<i64>,
    pub vector: Option<Vec<f32>>,
    pub example: Option<(u64, Vec<f32>)>,
}
pub(crate) fn encode(v: &[f32]) -> Result<Vec<u8>> {
    ensure!(
        v.len() == DIM && v.iter().all(|f| f.is_finite()),
        "检索向量无效"
    );
    let scale = v.iter().fold(0f32, |m, x| m.max(x.abs()));
    ensure!(scale > 1e-7, "检索向量为空");
    Ok(v.iter()
        .map(|x| (x * 127. / scale).round() as i8 as u8)
        .collect())
}
fn unpack(bytes: &[u8]) -> Vec<f32> {
    bytes.iter().map(|&v| v as i8 as f32).collect()
}
pub(crate) fn similarity(a: &[f32], b: &[u8]) -> f32 {
    if a.len() != DIM || b.len() != DIM {
        return 0.;
    }
    let (mut dot, mut mag, mut base) = (0., 0., 0.);
    for (&x, &byte) in a.iter().zip(b) {
        let y = byte as i8 as f32;
        dot += x * y;
        mag += y * y;
        base += x * x;
    }
    dot / (mag * base).sqrt().max(1e-9)
}
impl AlbumDb {
    pub fn vector_counts(&self, sid: &str) -> Result<(usize, usize)> {
        Ok(self.conn.query_row("SELECT COUNT(p.id),COUNT(v.photo) FROM photos p LEFT JOIN photo_vectors v ON v.photo=p.id AND v.revision=?2 AND v.bytes=p.size_bytes AND v.modified=p.modified_at AND length(v.vector)=768 WHERE p.source_id=?1 AND p.deleted_at IS NULL AND p.media_type='image'",params![sid,REV],|r|Ok((r.get(0)?,r.get(1)?)))?)
    }
    pub fn vector_pending(&self, sid: &str, after: i64) -> Result<Vec<Stamp>> {
        let mut stmt=self.conn.prepare("SELECT p.id,p.size_bytes,p.modified_at,COALESCE(s.revision,0) FROM photos p LEFT JOIN photo_scan_state s ON p.id=s.photo LEFT JOIN photo_vectors v ON v.photo=p.id AND v.revision=?2 AND v.bytes=p.size_bytes AND v.modified=p.modified_at AND length(v.vector)=768 WHERE p.source_id=?1 AND p.media_type='image' AND p.deleted_at IS NULL AND v.photo IS NULL AND p.id>?3 ORDER BY p.id LIMIT 48")?;
        let rows = stmt
            .query_map(params![sid, REV, after], |r| {
                Ok(Stamp {
                    id: r.get(0)?,
                    bytes: r.get(1)?,
                    modified: r.get(2)?,
                    revision: r.get(3)?,
                    trashed: false,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }
    pub fn vector_for(&self, sid: &str, id: i64) -> Result<Option<Vec<f32>>> {
        Ok(self.conn.query_row("SELECT v.vector FROM photo_vectors v JOIN photos p ON p.id=v.photo AND p.size_bytes=v.bytes AND p.modified_at=v.modified WHERE p.source_id=?1 AND p.deleted_at IS NULL AND p.id=?2 AND v.revision=?3 AND length(v.vector)=768",params![sid,id,REV],|r|r.get::<_,Vec<u8>>(0)).optional()?.map(|b|unpack(&b)))
    }
    pub fn save_vector(&self, sid: &str, stamp: &Stamp, v: &[f32]) -> Result<bool> {
        let bytes = encode(v)?;
        Ok(self.conn.execute("INSERT OR REPLACE INTO photo_vectors(photo,revision,bytes,modified,vector)
        SELECT id,?3,size_bytes,modified_at,?4 FROM photos WHERE id=?1 AND source_id=?2 AND size_bytes=?5 AND modified_at=?6 AND deleted_at IS NULL
            AND COALESCE((SELECT revision FROM photo_scan_state WHERE photo=?1),0)=?7",
            params![stamp.id,sid,REV,bytes,stamp.bytes,stamp.modified,stamp.revision])?==1)
    }
    pub fn visual_stamp(&self, sid: &str, id: i64) -> Result<Stamp> {
        let stamp = self.thumbnail_stamp(sid, id)?;
        ensure!(!stamp.trashed, "照片已移入回收站");
        Ok(stamp)
    }

    // The trash grid can preview images. Recognition and search only use live photos.
    pub fn thumbnail_stamp(&self, sid: &str, id: i64) -> Result<Stamp> {
        Ok(self.conn.query_row(
            "SELECT p.size_bytes,p.modified_at,COALESCE(s.revision,0),p.deleted_at IS NOT NULL
            FROM photos p LEFT JOIN photo_scan_state s ON s.photo=p.id
            WHERE p.source_id=?1 AND p.id=?2 AND p.media_type='image'",
            params![sid, id],
            |r| {
                Ok(Stamp {
                    id,
                    bytes: r.get(0)?,
                    modified: r.get(1)?,
                    revision: r.get(2)?,
                    trashed: r.get(3)?,
                })
            },
        )?)
    }

    /// Recheck after slow I/O, without keeping a write lock during inference.
    pub fn save_if_current(
        &self,
        sid: &str,
        stamp: &Stamp,
        save: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        let now = self.thumbnail_stamp(sid, stamp.id)?;
        ensure!(now == *stamp, "照片已更换，已丢弃旧结果");
        save()?;
        tx.commit()?;
        Ok(())
    }
    pub fn image_style(&self, sid: &str, id: i64) -> Result<Option<(u64, Vec<f32>)>> {
        Ok(self.conn.query_row("SELECT dhash,color_sig FROM photos WHERE source_id=?1 AND id=?2 AND deleted_at IS NULL AND length(color_sig)=48",params![sid,id],|r|Ok((r.get::<_,i64>(0)? as u64,decode_sig(&r.get::<_,Vec<u8>>(1)?)))).optional()?)
    }
    /// Extract unambiguous named subjects and a year before embedding the scene.
    pub fn parse_query(&self, sid: &str, q: &mut Query) -> Result<()> {
        ensure!(q.text.len() <= 2048, "搜索内容过长");
        q.year = q.year.trim().trim_end_matches('年').to_string();
        if q.year.is_empty() {
            let s = q.text.trim_start();
            if let Some(y) = s
                .get(..4)
                .filter(|s| s.parse::<u16>().is_ok_and(|n| (1800..=2200).contains(&n)))
            {
                if let Some(rest) = s[4..]
                    .strip_prefix('年')
                    .or_else(|| s[4..].strip_prefix(' '))
                {
                    q.year = y.into();
                    q.text = rest.into();
                }
            }
        }
        ensure!(
            q.year.is_empty() || (q.year.len() == 4 && q.year.bytes().all(|b| b.is_ascii_digit())),
            "请输入四位年份"
        );
        if !q.text.trim().is_empty() {
            let mut names=self.conn.prepare("SELECT name,MIN(id) FROM people WHERE source_id=?1 AND is_manual=1 AND name<>'' GROUP BY name HAVING COUNT(*)=1 ORDER BY length(name) DESC")?;
            for row in
                names.query_map([sid], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?
            {
                let (name, id) = row?;
                if q.text.trim() == name || (name.chars().count() >= 2 && q.text.contains(&name)) {
                    if !q.people.contains(&id) {
                        q.people.push(id);
                    }
                    q.text = q.text.replace(&name, " ");
                }
            }
        }
        q.text = q
            .text
            .trim_matches(|c: char| {
                c.is_whitespace() || matches!(c, '和' | '的' | '在' | '与' | '、')
            })
            .into();
        Ok(())
    }
    pub fn ranked(&self, sid: &str, q: &Query, stop: impl Fn() -> bool) -> Result<Vec<PhotoCard>> {
        let mut allowed: Option<HashSet<i64>> = None;
        let mut by_person = self
            .conn
            .prepare("SELECT photo_id FROM faces WHERE source_id=?1 AND person_id=?2")?;
        for id in &q.people {
            let ids = by_person
                .query_map(params![sid, id], |r| r.get(0))?
                .collect::<rusqlite::Result<HashSet<i64>>>()?;
            if let Some(set) = allowed.as_mut() {
                set.retain(|pid| ids.contains(pid))
            } else {
                allowed = Some(ids)
            }
        }
        let text = q.text.trim().to_lowercase();
        let terms = text
            .split(|ch: char| ch.is_whitespace() || "的和与在，、,。".contains(ch))
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>();
        let mut query=self.conn.prepare("SELECT p.id,p.file_name,p.place_name,p.smart_tags_json,p.custom_tags_json,p.ai_caption,p.ocr_text,p.dominant_color,p.dhash,p.color_sig,v.vector
            FROM photos p LEFT JOIN photo_vectors v ON v.photo=p.id AND v.revision=?2 AND v.bytes=p.size_bytes AND v.modified=p.modified_at
            WHERE p.source_id=?1 AND p.deleted_at IS NULL AND p.media_type='image' AND (?3='' OR substr(p.date_day,1,4)=?3)
            ORDER BY p.id DESC")?;
        let mut rows = query.query(params![sid, REV, q.year])?;
        let mut scored = Vec::<(f32, i64)>::with_capacity(2 * LIMIT);
        let trim = |v: &mut Vec<(f32, i64)>| {
            v.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            v.truncate(LIMIT);
        };
        while let Some(row) = rows.next()? {
            ensure!(!stop(), "检索已取消");
            let id = row.get(0)?;
            if q.omit == Some(id) || allowed.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                continue;
            }
            let mut score = 0f32;
            if !text.is_empty() {
                let mut fields = String::new();
                for col in 1..8 {
                    fields.push_str(row.get_ref(col)?.as_str()?);
                    fields.push('\n');
                }
                let s = fields.to_lowercase();
                if s.contains(&text) {
                    score = 1.05
                } else if !terms.is_empty() && terms.iter().all(|w| s.contains(w)) {
                    score = 1.00
                }
            } else if q.example.is_none() && q.vector.is_none() {
                score = 1.;
            }
            if let (Some(v), Ok(bytes)) = (&q.vector, row.get_ref(10)?.as_blob()) {
                let sim = similarity(v, bytes);
                if sim >= 0.35 {
                    score = if score >= 1. { score + sim * 0.08 } else { sim };
                }
            }
            if let Some((hash, color)) = &q.example {
                let blob = row.get_ref(9)?.as_blob()?;
                if blob.len() == 48 && color.len() == 12 {
                    let col = cosine_similarity(color, &decode_sig(blob));
                    let shape =
                        1. - hamming_distance(*hash, row.get::<_, i64>(8)? as u64) as f32 / 64.;
                    let style = shape * 0.68 + col * 0.32;
                    if q.vector.is_none() {
                        score = style
                    } else if score > 0. {
                        score = score * 0.94 + style * 0.06
                    } else if style > 0.95 {
                        score = style * 0.85
                    }
                }
            }
            if score > 0. {
                scored.push((score, id));
            }
            if scored.len() == LIMIT * 2 {
                trim(&mut scored);
            }
        }
        trim(&mut scored);
        let ids = scored.iter().map(|(_, id)| *id).collect::<Vec<_>>();
        let mut out = self.timeline_cards(sid, &ids)?;
        for (c, (s, _)) in out.iter_mut().zip(scored) {
            c.similarity = Some(s.min(1.));
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{exif::PhotoExif, fingerprint::ImageFingerprint};
    use dj_studio::album::SourceKind;
    #[test]
    fn semantic_version_exact_terms_subject_year_and_invalidation() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let db = AlbumDb::open(dir.path())?;
        for sid in ["album", "other"] {
            db.upsert_source(sid, SourceKind::Local, sid, sid)?;
        }
        let sid = "album";
        let add = |key: &str, ts| {
            db.upsert_photo_meta(
                sid,
                key,
                key,
                "image",
                91,
                ts,
                &PhotoExif::default(),
                "海边",
                None,
                None,
            )
        };
        let p = add("img.jpg", 1738368000)?;
        let q = add("photo.jpeg", 1738368000)?;
        db.add_custom_tag(p, "小狗")?;
        let pid = db.create_person(sid, "团团", "", false, true)?;
        db.assign_photo_to_person(sid, p, pid)?;
        for text in [
            "海边的小狗",
            "海边 小狗",
            "团团",
            "2025年团团在海边",
            "img.jpg",
        ] {
            let result = db.search_visual_text(sid, text, &[], "")?;
            assert_eq!(result.len(), 1, "{text}");
            assert_eq!(result[0].id, p);
        }
        assert!(db.search_visual_text(sid, "小狗", &[], "2024")?.is_empty());
        assert!(db.search_visual_text(sid, "小狗", &[], "2x").is_err());
        let mut v = vec![0f32; DIM];
        v[5] = 1.;
        let mut u = vec![0f32; DIM];
        u[7] = 1.;
        let old = db.visual_stamp(sid, p)?;
        assert!(db.save_vector(sid, &old, &v)?);
        assert!(db.save_vector(sid, &db.visual_stamp(sid, q)?, &u)?);
        assert_eq!(db.vector_counts(sid)?, (2, 2));
        assert!(db.vector_for("other", p)?.is_none());
        let mut query = Query {
            text: "风景".into(),
            vector: Some(v.clone()),
            ..Default::default()
        };
        assert_eq!(db.ranked(sid, &query, || false)?[0].id, p);
        query.vector = Some(u);
        assert_eq!(db.ranked(sid, &query, || false)?[0].id, q);
        query.people = vec![pid];
        assert!(db.ranked(sid, &query, || false)?.is_empty());
        assert!(db.ranked(sid, &query, || true).is_err());
        let stamp = db.visual_stamp(sid, q)?;
        assert!(!db.save_vector("other", &stamp, &v)?);
        assert!(db.save_vector(sid, &stamp, &v[..2]).is_err());
        db.trash_photos(&[q])?;
        assert_eq!(db.vector_counts(sid)?, (1, 1));
        db.restore_photos(&[q])?;
        assert_eq!(db.vector_counts(sid)?, (2, 2));
        assert!(db.vector_pending(sid, 0)?.is_empty());
        add("img.jpg", 1738368100)?;
        assert!(!db.save_vector(sid, &old, &v)?);
        assert_eq!(db.vector_pending(sid, 0)?[0].id, p);
        assert_eq!(db.vector_counts(sid)?, (2, 1));
        Ok(())
    }
    #[test]
    fn bounded_batches_and_different_shapes_with_same_color() -> Result<()> {
        let d = tempfile::tempdir()?;
        let db = AlbumDb::open(d.path())?;
        let sid = "photo";
        db.upsert_source(sid, SourceKind::Local, sid, sid)?;
        let mut color = [0f32; 12];
        color[0] = 1.;
        let mut fp = ImageFingerprint {
            dhash: 0,
            color_sig: color,
            dominant_color: "红".into(),
            blur_score: 35.,
            is_screenshot: false,
            smart_tags: vec![],
        };
        let tx = db.conn.unchecked_transaction()?;
        for i in 0..155 {
            fp.dhash = if i == 0 { u64::MAX } else { 0 };
            db.upsert_photo_meta(
                sid,
                &i.to_string(),
                "p.jpg",
                "image",
                55,
                2000,
                &PhotoExif::default(),
                "",
                Some(&fp),
                None,
            )?;
        }
        tx.commit()?;
        let batch = db.vector_pending(sid, 0)?;
        assert_eq!(batch.len(), 48);
        assert_eq!(db.vector_pending(sid, batch.last().unwrap().id)?[0].id, 49);
        let mut query = Query {
            example: Some((u64::MAX, color.to_vec())),
            ..Default::default()
        };
        let hit = db.ranked(sid, &query, || false)?;
        assert_eq!(hit.len(), 60);
        assert_eq!(hit[0].id, 1);
        query.omit = Some(1);
        assert!(db.ranked(sid, &query, || false)?.iter().all(|p| p.id != 1));
        Ok(())
    }
}
