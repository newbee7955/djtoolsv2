//! Video frames have immutable, non-reused IDs. Re-extraction replaces their
//! rows, so an in-flight embedding cannot attach to a different frame.
use crate::{fingerprint, semantic, AlbumDb};
use anyhow::{ensure, Result};
use dj_studio::album::VideoHit;
use rusqlite::params;
use std::{io::Read, path::Path};

const LIMIT: usize = 48;
const JPEG_LIMIT: usize = 512 * 1024;

pub struct Frame {
    pub id: i64,
    video: i64,
    relative: String,
}

impl Frame {
    pub fn jpeg(&self, root: &Path) -> Result<Vec<u8>> {
        let dir = root.join("time-album/vframes").join(self.video.to_string());
        let name = self
            .relative
            .strip_prefix(&format!("vframes/{}/", self.video))
            .and_then(|s| s.strip_prefix("f_"))
            .and_then(|s| s.strip_suffix(".jpg"))
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
        let Some(name) = name else {
            anyhow::bail!("关键帧缓存路径无效")
        };
        let mut data = Vec::new();
        std::fs::File::open(dir.join(format!("f_{name}.jpg")))?
            .take((JPEG_LIMIT + 1) as u64)
            .read_to_end(&mut data)?;
        ensure!(
            data.len() <= JPEG_LIMIT && data.starts_with(&[0xff, 0xd8]),
            "关键帧缓存无效"
        );
        Ok(data)
    }
}

fn compact(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

fn terms(s: &str) -> Vec<&str> {
    // Legacy fingerprints store single Chinese color names, e.g. 蓝 · 天空/风景.
    // Keep the object in "红色汽车" mandatory even when there is no model.
    let mut words = Vec::new();
    for token in s
        .split(|c: char| c.is_whitespace() || "的与和、，,".contains(c))
        .filter(|s| !s.is_empty())
    {
        if let Some((color, rest)) = token
            .split_once('色')
            .filter(|(c, _)| c.chars().count() == 1 && "红橙黄绿青蓝紫粉白灰黑".contains(c))
        {
            words.push(color);
            if !rest.is_empty() {
                words.push(rest);
            }
        } else {
            words.push(token);
        }
    }
    words
}

fn best(hits: &mut Vec<(VideoHit, String)>) {
    hits.sort_unstable_by(|(a, _), (b, _)| {
        b.similarity
            .total_cmp(&a.similarity)
            .then_with(|| b.video_id.cmp(&a.video_id))
            .then_with(|| a.timestamp_secs.total_cmp(&b.timestamp_secs))
            .then_with(|| a.frame_id.cmp(&b.frame_id))
    });
    hits.truncate(LIMIT);
}

impl AlbumDb {
    pub fn video_frame_count(&self, sid: &str) -> Result<usize> {
        Ok(self.conn.query_row(
            "SELECT COUNT(*) FROM video_frames f JOIN video_sources s ON s.id=f.video_id WHERE s.source_id=?1",
            [sid], |row| row.get(0))?)
    }

    pub fn pending_video_frames(&self, sid: &str, after: i64) -> Result<Vec<Frame>> {
        let mut st = self.conn.prepare(
            "SELECT f.id,f.video_id,f.thumb_rel FROM video_frames f
             JOIN video_sources s ON s.id=f.video_id
             LEFT JOIN video_frame_vectors v ON v.frame=f.id AND v.revision=?2 AND length(v.vector)=768
             WHERE s.source_id=?1 AND f.id>?3 AND v.frame IS NULL ORDER BY f.id LIMIT 24")?;
        let rows = st
            .query_map(params![sid, semantic::REV, after], |r| {
                Ok(Frame {
                    id: r.get(0)?,
                    video: r.get(1)?,
                    relative: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn save_video_vector(&self, sid: &str, id: i64, vector: &[f32]) -> Result<bool> {
        let data = semantic::encode(vector)?;
        Ok(self.conn.execute(
            "INSERT OR REPLACE INTO video_frame_vectors(frame,revision,vector)
             SELECT f.id,?3,?4 FROM video_frames f JOIN video_sources s ON s.id=f.video_id
             WHERE f.id=?1 AND s.source_id=?2 AND
                EXISTS(SELECT 1 FROM album_kv WHERE key='ai_consent_enabled' AND value='1')",
            params![id, sid, semantic::REV, data],
        )? == 1)
    }

    pub fn search_video_frames(
        &self,
        sid: &str,
        query: &str,
        root: &Path,
    ) -> Result<Vec<VideoHit>> {
        self.ranked_video_frames(sid, query, root, None, || false)
    }

    pub fn ranked_video_frames(
        &self,
        sid: &str,
        query: &str,
        root: &Path,
        vector: Option<&[f32]>,
        stop: impl Fn() -> bool,
    ) -> Result<Vec<VideoHit>> {
        ensure!(query.len() <= 2048, "搜索内容过长");
        let q = compact(query);
        let lower = query.to_lowercase();
        let terms = terms(&lower);
        let vector = vector.filter(|_| !q.is_empty() && self.get_bool("ai_consent_enabled", false));
        let mut stmt = self.conn.prepare(
            "SELECT f.id,f.video_id,s.title,f.timestamp_secs,f.thumb_rel,f.caption,f.ocr_text,v.vector
             FROM video_sources s JOIN video_frames f ON s.id=f.video_id
             LEFT JOIN video_frame_vectors v ON v.frame=f.id AND v.revision=?2
             WHERE s.source_id=?1 ORDER BY s.id DESC,f.timestamp_secs")?;
        let mut rows = stmt.query(params![sid, vector.map(|_| semantic::REV)])?;
        let mut hits = Vec::new();
        while let Some(row) = rows.next()? {
            ensure!(!stop(), "视频检索已取消");
            let title = row.get_ref(2)?.as_str()?;
            let caption = row.get_ref(5)?.as_str()?;
            let ocr = row.get_ref(6)?.as_str()?;
            let score = if q.is_empty() {
                1.
            } else {
                let label = compact(caption);
                let text = compact(ocr);
                let name = compact(title);
                let sim = match (vector, row.get_ref(7)?.as_blob()) {
                    (Some(v), Ok(bytes)) => semantic::similarity(v, bytes),
                    _ => 0.,
                };
                if text.contains(&q) || label.contains(&q) {
                    1.1 + sim * 0.05
                } else if !terms.is_empty()
                    && terms.iter().all(|t| label.contains(t) || text.contains(t))
                {
                    1. + sim * 0.05
                } else if name.contains(&q)
                    || (!terms.is_empty()
                        && terms
                            .iter()
                            .all(|t| label.contains(t) || text.contains(t) || name.contains(t)))
                {
                    0.9 + sim * 0.08
                } else if sim >= 0.648 {
                    sim
                } else {
                    continue;
                }
            };
            hits.push((
                VideoHit {
                    frame_id: row.get(0)?,
                    video_id: row.get(1)?,
                    video_title: title.into(),
                    timestamp_secs: row.get(3)?,
                    similarity: score,
                    caption: caption.into(),
                    ocr_text: ocr.into(),
                    thumb_b64: String::new(),
                },
                row.get(4)?,
            ));
            if q.is_empty() && hits.len() == LIMIT {
                break;
            }
            if hits.len() == 2 * LIMIT {
                best(&mut hits)
            }
        }
        best(&mut hits);
        // Only open the final candidates. Keep the IPC reply bounded on noisy frames.
        let mut budget = 2 * 1024 * 1024;
        let mut results = Vec::with_capacity(hits.len());
        for (mut hit, relative) in hits {
            ensure!(!stop(), "视频检索已取消");
            hit.similarity = hit.similarity.min(1.);
            let frame = Frame {
                id: hit.frame_id,
                video: hit.video_id,
                relative,
            };
            if let Ok(bytes) = frame.jpeg(root) {
                if bytes.len() <= budget {
                    budget -= bytes.len();
                    hit.thumb_b64 = fingerprint::encode_b64(&bytes);
                }
            }
            results.push(hit);
        }
        Ok(results)
    }
}
