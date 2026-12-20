//! Read/search queries across timeline, people, duplicates, scenes, OCR,
//! visual similarity, photo map, trips, and family growth milestones.
use crate::{
    db::AlbumDb,
    fingerprint::{cosine_similarity, decode_sig, hamming_distance},
    geo,
};
use anyhow::Result;
use chrono::{Datelike, NaiveDate, TimeZone, Utc};
use dj_studio::album::{
    DatePreset, DuplicateGroup, GrowthMilestone, MapPin, PhotoCard, PhotoFilter, SceneBucket,
    TimelineSection, TripGroup, VideoHit,
};
use rusqlite::params;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

impl AlbumDb {
    /// Continuations reuse the filtered and ordered ID snapshot already owned by the window.
    pub fn timeline_cards(&self, sid: &str, ids: &[i64]) -> Result<Vec<PhotoCard>> {
        anyhow::ensure!(ids.len() <= 60, "一次最多读取 60 张照片");
        let mut stmt=self.conn.prepare_cached("SELECT id, source_id, rel_key, file_name, media_type, taken_at, date_day, width, height, orientation, dominant_color, place_name, smart_tags_json, custom_tags_json, ocr_text, ai_caption, blur_score, is_screenshot, thumb_rel, deleted_at FROM photos WHERE source_id=?1 AND id=?2")?;
        ids.iter()
            .map(|id| Ok(stmt.query_row(params![sid, id], Self::row_to_card)?))
            .collect()
    }
    pub fn query_photos(&self, source_id: &str, filter: &PhotoFilter) -> Result<Vec<PhotoCard>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_id, rel_key, file_name, media_type, taken_at, date_day, width, height, orientation, dominant_color, place_name, smart_tags_json, custom_tags_json, ocr_text, ai_caption, blur_score, is_screenshot, thumb_rel, deleted_at
             FROM photos WHERE source_id=?1 ORDER BY taken_at DESC, id DESC",
        )?;
        let all = stmt
            .query_map([source_id], Self::row_to_card)?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let person_photos: Option<std::collections::HashSet<i64>> = if !filter.person_ids.is_empty()
        {
            let mut valid: Option<std::collections::HashSet<i64>> = None;
            for &pid in &filter.person_ids {
                let mut ps = self.conn.prepare(
                    "SELECT DISTINCT photo_id FROM faces WHERE source_id=?1 AND person_id=?2",
                )?;
                let ids: std::collections::HashSet<i64> = ps
                    .query_map(params![source_id, pid], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                valid = Some(match valid {
                    None => ids,
                    Some(prev) => prev.intersection(&ids).copied().collect(),
                });
            }
            valid
        } else {
            None
        };

        let now = Utc::now();
        let this_year = now.year().to_string();
        let last_year = (now.year() - 1).to_string();
        let q = filter.query.trim().to_ascii_lowercase();

        let subset: std::collections::HashSet<_> = filter.photo_ids.iter().copied().collect();
        let filtered = all
            .into_iter()
            .filter(|c| {
                if !subset.is_empty() && !subset.contains(&c.id) {
                    return false;
                }
                if !filter.include_deleted && c.deleted_at.is_some() {
                    return false;
                }
                if filter.include_deleted && c.deleted_at.is_none() {
                    return false;
                }
                if filter.only_screenshots && !c.is_screenshot {
                    return false;
                }
                if !filter.color.is_empty() && c.dominant_color != filter.color {
                    return false;
                }
                if !filter.smart_tag.is_empty()
                    && !c.smart_tags.iter().any(|t| t == &filter.smart_tag)
                {
                    return false;
                }
                if !filter.custom_tag.is_empty()
                    && !c.custom_tags.iter().any(|t| t == &filter.custom_tag)
                {
                    return false;
                }
                if !filter.place_name.is_empty() && c.place_name != filter.place_name {
                    return false;
                }
                if let Some(ref set) = person_photos {
                    if !set.contains(&c.id) {
                        return false;
                    }
                }
                match filter.date_preset {
                    DatePreset::ThisYear => {
                        if !c.date_day.starts_with(&this_year) {
                            return false;
                        }
                    }
                    DatePreset::LastYear => {
                        if !c.date_day.starts_with(&last_year) {
                            return false;
                        }
                    }
                    DatePreset::Custom => {
                        if !filter.date_from.is_empty() && c.date_day < filter.date_from {
                            return false;
                        }
                        if !filter.date_to.is_empty() && c.date_day > filter.date_to {
                            return false;
                        }
                    }
                    DatePreset::All => {}
                }
                if !q.is_empty() {
                    let hit = c.file_name.to_ascii_lowercase().contains(&q)
                        || c.place_name.to_ascii_lowercase().contains(&q)
                        || c.ocr_text.to_ascii_lowercase().contains(&q)
                        || c.ai_caption.to_ascii_lowercase().contains(&q)
                        || c.dominant_color.to_ascii_lowercase().contains(&q)
                        || c.smart_tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&q))
                        || c.custom_tags
                            .iter()
                            .any(|t| t.to_ascii_lowercase().contains(&q));
                    if !hit {
                        return false;
                    }
                }
                true
            })
            .collect();
        Ok(filtered)
    }

    pub fn group_timeline(photos: Vec<PhotoCard>) -> Vec<TimelineSection> {
        let mut by_day: BTreeMap<String, Vec<PhotoCard>> = BTreeMap::new();
        for p in photos {
            by_day.entry(p.date_day.clone()).or_default().push(p);
        }
        let mut sections: Vec<TimelineSection> = by_day
            .into_iter()
            .map(|(date_day, list)| TimelineSection {
                label: date_day.clone(),
                count: list.len(),
                date_day,
                photos: list,
            })
            .collect();
        sections.reverse();
        sections
    }

    pub fn on_this_day(&self, source_id: &str) -> Result<Vec<PhotoCard>> {
        self.memories_for_day(source_id, chrono::Local::now().date_naive())
    }

    pub(crate) fn memories_for_day(
        &self,
        source_id: &str,
        day: NaiveDate,
    ) -> Result<Vec<PhotoCard>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_id, rel_key, file_name, media_type, taken_at, date_day, width, height, orientation, dominant_color, place_name, smart_tags_json, custom_tags_json, ocr_text, ai_caption, blur_score, is_screenshot, thumb_rel, deleted_at
             FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND media_type='image'
              AND date_day < ?2 AND date_day LIKE ?3
             ORDER BY date_day DESC, taken_at DESC, id DESC LIMIT 6",
        )?;
        let rows = stmt.query_map(
            params![
                source_id,
                format!("{:04}-01-01", day.year()),
                format!("____-{:02}-{:02}", day.month(), day.day())
            ],
            Self::row_to_card,
        )?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn find_duplicates(&self, source_id: &str) -> Result<Vec<DuplicateGroup>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.source_id, p.rel_key, p.file_name, p.media_type, p.taken_at, p.date_day, p.width, p.height, p.orientation, p.dominant_color, p.place_name, p.smart_tags_json, p.custom_tags_json, p.ocr_text, p.ai_caption, p.blur_score, p.is_screenshot, p.thumb_rel, p.deleted_at, p.dhash
             FROM photos p WHERE p.source_id=?1 AND p.deleted_at IS NULL AND p.visual_indexed=1 ORDER BY p.taken_at DESC LIMIT 800",
        )?;
        let rows: Vec<(PhotoCard, u64)> = stmt
            .query_map([source_id], |r| {
                Ok((Self::row_to_card(r)?, r.get::<_, i64>(20)? as u64))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut used = vec![false; rows.len()];
        let mut groups = Vec::new();
        for i in 0..rows.len() {
            if used[i] {
                continue;
            }
            let mut cluster = vec![rows[i].0.clone()];
            used[i] = true;
            for j in (i + 1)..rows.len() {
                if used[j] {
                    continue;
                }
                let dist = hamming_distance(rows[i].1, rows[j].1);
                let dt = (rows[i].0.taken_at - rows[j].0.taken_at).abs();
                if dist <= 6 || (dist <= 10 && dt <= 3) {
                    used[j] = true;
                    cluster.push(rows[j].0.clone());
                }
            }
            if cluster.len() >= 2 {
                let best_photo_id = cluster
                    .iter()
                    .max_by(|a, b| {
                        let sa = a.blur_score + ((a.width * a.height) as f32) * 1e-5;
                        let sb = b.blur_score + ((b.width * b.height) as f32) * 1e-5;
                        sa.total_cmp(&sb)
                    })
                    .map(|p| p.id)
                    .unwrap_or(cluster[0].id);
                groups.push(DuplicateGroup {
                    group_id: groups.len() + 1,
                    best_photo_id,
                    photos: cluster,
                });
            }
        }
        Ok(groups)
    }

    pub fn scene_buckets(&self, source_id: &str) -> Result<Vec<SceneBucket>> {
        let mut counts: HashMap<String, (usize, Option<i64>)> = HashMap::new();
        let mut stmt = self.conn.prepare(
            "SELECT id, smart_tags_json FROM photos WHERE source_id=?1 AND deleted_at IS NULL",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        for (pid, json) in rows {
            let tags: Vec<String> = serde_json::from_str(&json).unwrap_or_default();
            for tag in tags {
                let e = counts.entry(tag).or_insert((0, Some(pid)));
                e.0 += 1;
            }
        }
        let mut list: Vec<SceneBucket> = counts
            .into_iter()
            .map(|(tag, (count, cover_photo_id))| SceneBucket {
                tag,
                count,
                cover_photo_id,
            })
            .collect();
        list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.tag.cmp(&b.tag)));
        Ok(list)
    }

    pub fn search_by_signature(
        &self,
        source_id: &str,
        target_sig: &[f32],
        exclude_photo_id: Option<i64>,
    ) -> Result<Vec<PhotoCard>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_id, rel_key, file_name, media_type, taken_at, date_day, width, height, orientation, dominant_color, place_name, smart_tags_json, custom_tags_json, ocr_text, ai_caption, blur_score, is_screenshot, thumb_rel, deleted_at, color_sig
             FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND visual_indexed=1",
        )?;
        let rows: Vec<(PhotoCard, Vec<u8>)> = stmt
            .query_map([source_id], |r| {
                Ok((Self::row_to_card(r)?, r.get::<_, Vec<u8>>(20)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut scored: Vec<PhotoCard> = rows
            .into_iter()
            .filter(|(c, _)| Some(c.id) != exclude_photo_id)
            .map(|(mut card, blob)| {
                let sig = decode_sig(&blob);
                let sim = cosine_similarity(target_sig, &sig);
                card.similarity = Some(sim);
                card
            })
            .collect();
        scored.sort_by(|a, b| {
            b.similarity
                .unwrap_or(0.0)
                .total_cmp(&a.similarity.unwrap_or(0.0))
        });
        scored.truncate(60);
        Ok(scored)
    }

    pub fn search_visual_text(
        &self,
        source_id: &str,
        query: &str,
        person_ids: &[i64],
        year: &str,
    ) -> Result<Vec<PhotoCard>> {
        let mut q=crate::semantic::Query{text:query.to_string(),people:person_ids.to_vec(),year:year.into(),..Default::default()};
        self.parse_query(source_id,&mut q)?;
        self.ranked(source_id,&q,||false)
    }

    pub fn geo_rows(&self, source_id: &str) -> Result<Vec<(PhotoCard, f64, f64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, source_id, rel_key, file_name, media_type, taken_at, date_day, width, height, orientation, dominant_color, place_name, smart_tags_json, custom_tags_json, ocr_text, ai_caption, blur_score, is_screenshot, thumb_rel, deleted_at, lat, lng
             FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND lat IS NOT NULL AND lng IS NOT NULL",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok((
                    Self::row_to_card(r)?,
                    r.get::<_, f64>(20)?,
                    r.get::<_, f64>(21)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn map_and_trips(&self, source_id: &str) -> Result<(Vec<MapPin>, Vec<TripGroup>, usize)> {
        let geo_photos = self.geo_rows(source_id)?;
        let pins = geo::build_map_pins(&geo_photos);
        let trips = geo::group_trips(&geo_photos);
        let missing: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND (lat IS NULL OR lng IS NULL)",
            [source_id],
            |r| r.get(0),
        )?;
        Ok((pins, trips, missing as usize))
    }

    pub fn growth_milestones(&self, source_id: &str) -> Result<Vec<GrowthMilestone>> {
        let people = self.list_people(source_id)?;
        let mut out = Vec::new();
        for p in people {
            if !p.is_family && p.birthday.is_empty() {
                continue;
            }
            let bday = NaiveDate::parse_from_str(p.birthday.trim(), "%Y-%m-%d").ok();
            let mut stmt = self.conn.prepare(
                "SELECT DISTINCT ph.id, ph.taken_at FROM photos ph JOIN faces f ON f.photo_id=ph.id
                 WHERE ph.source_id=?1 AND ph.deleted_at IS NULL AND f.person_id=?2 ORDER BY ph.taken_at ASC",
            )?;
            let pairs: Vec<(i64, i64)> = stmt
                .query_map(params![source_id, p.id], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            if let Some(born) = bday {
                let mut buckets: BTreeMap<i32, Vec<i64>> = BTreeMap::new();
                for (pid, ts) in pairs {
                    let shot_date = Utc
                        .timestamp_opt(ts, 0)
                        .single()
                        .map(|d| d.date_naive())
                        .unwrap_or(born);
                    let years = shot_date.years_since(born).unwrap_or(0) as i32;
                    buckets.entry(years).or_default().push(pid);
                }
                for (age, ids) in buckets {
                    out.push(GrowthMilestone {
                        person_id: p.id,
                        person_name: p.name.clone(),
                        birthday: p.birthday.clone(),
                        age_label: if age == 0 {
                            "0 岁（出生当年）".into()
                        } else {
                            format!("{age} 岁成长轨迹")
                        },
                        count: ids.len(),
                        cover_photo_id: ids.first().copied(),
                        photo_ids: ids,
                    });
                }
            } else {
                let ids: Vec<i64> = pairs.into_iter().map(|(id, _)| id).collect();
                out.push(GrowthMilestone {
                    person_id: p.id,
                    person_name: p.name,
                    birthday: String::new(),
                    age_label: "全部记录".into(),
                    count: ids.len(),
                    cover_photo_id: p.cover_photo_id.or_else(|| ids.first().copied()),
                    photo_ids: ids,
                });
            }
        }
        Ok(out)
    }

    pub fn search_video_frames(
        &self,
        source_id: &str,
        query: &str,
        root: &Path,
    ) -> Result<Vec<VideoHit>> {
        let q = query.trim().to_ascii_lowercase();
        let mut stmt = self.conn.prepare(
            "SELECT vf.id, vf.video_id, vs.title, vf.timestamp_secs, vf.thumb_rel, vf.caption, vf.ocr_text
             FROM video_frames vf
             JOIN video_sources vs ON vs.id = vf.video_id
             WHERE vs.source_id=?1
             ORDER BY vf.video_id DESC, vf.timestamp_secs ASC LIMIT 200",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;

        let mut hits = Vec::new();
        for (frame_id, video_id, video_title, timestamp_secs, thumb_rel, caption, ocr_text) in rows
        {
            if !q.is_empty()
                && !video_title.to_ascii_lowercase().contains(&q)
                && !caption.to_ascii_lowercase().contains(&q)
                && !ocr_text.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let thumb_b64 = if !thumb_rel.is_empty() {
                std::fs::read(root.join("time-album").join(&thumb_rel))
                    .map(|b| crate::fingerprint::encode_b64(&b))
                    .unwrap_or_default()
            } else {
                String::new()
            };
            hits.push(VideoHit {
                frame_id,
                video_id,
                video_title,
                timestamp_secs,
                similarity: if q.is_empty() { 1.0 } else { 0.88 },
                caption,
                ocr_text,
                thumb_b64,
            });
            if hits.len() >= 48 {
                break;
            }
        }
        Ok(hits)
    }

    pub fn counts_summary(&self, source_id: &str) -> Result<(usize, usize, usize, usize)> {
        let unindexed: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND visual_indexed=0",
            [source_id],
            |r| r.get(0),
        )?;
        let unscanned_faces: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND media_type='image' AND face_scanned=0",
            [source_id],
            |r| r.get(0),
        )?;
        let missing_faces: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM photos p WHERE p.source_id=?1 AND p.deleted_at IS NULL AND p.media_type='image' AND NOT EXISTS (SELECT 1 FROM faces f WHERE f.photo_id=p.id)",
            [source_id],
            |r| r.get(0),
        )?;
        let un_ocred: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND media_type='image' AND ocr_text=''",
            [source_id],
            |r| r.get(0),
        )?;
        Ok((
            unindexed as usize,
            unscanned_faces as usize,
            missing_faces as usize,
            un_ocred as usize,
        ))
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;
    use crate::exif::PhotoExif;
    use dj_studio::album::SourceKind;

    #[test]
    fn memories_are_six_prior_year_images_from_this_source_only() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = AlbumDb::open(tmp.path())?;
        for sid in ["a", "b"] {
            db.upsert_source(sid, SourceKind::Local, sid, &format!("C:/{sid}"))?;
            for (i, date) in [
                "2026-12-20",
                "2028-12-20",
                "2024-12-21",
                "2024-12-20",
                "2024-12-20",
                "2023-12-20",
                "2022-12-20",
                "2021-12-20",
                "2020-12-20",
                "2019-12-20",
                "2018-12-20",
                "2017-12-20",
            ]
            .iter()
            .enumerate()
            {
                let key = format!("{i}.jpg");
                let id = db.upsert_photo_meta(
                    sid,
                    &key,
                    &key,
                    if i == 3 { "video" } else { "image" },
                    100,
                    1,
                    &PhotoExif::default(),
                    "",
                    None,
                    None,
                )?;
                db.conn.execute(
                    "UPDATE photos SET date_day=?1, deleted_at=?2 WHERE id=?3",
                    params![date, (i == 4).then_some(1), id],
                )?;
            }
        }
        let rows = db.memories_for_day("a", NaiveDate::from_ymd_opt(2026, 12, 20).unwrap())?;
        assert_eq!(rows.len(), 6);
        assert!(rows
            .iter()
            .all(|c| c.source_id == "a" && c.media_type == "image"));
        assert_eq!(rows[0].date_day, "2023-12-20");
        assert_eq!(rows[5].date_day, "2018-12-20");
        assert!(db
            .memories_for_day("a", NaiveDate::from_ymd_opt(2024, 2, 29).unwrap())?
            .is_empty());
        Ok(())
    }
}
