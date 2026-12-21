//! Per-profile SQLite WAL database for Time Album (isolated strictly by `source_id`).
use crate::{
    exif::PhotoExif,
    face::FaceSample,
    fingerprint::{decode_sig, encode_sig, ImageFingerprint},
};
use anyhow::{Context, Result};
use chrono::{TimeZone, Utc};
use dj_studio::album::{
    ClusterBackupView, FaceBadge, PersonView, PhotoCard, PhotoDetail, SourceKind, SourceView,
    VideoSourceView,
};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::path::Path;

mod people;
mod anchors;
#[cfg(test)]
mod people_tests;

pub struct AlbumDb {
    pub(crate) conn: Connection,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BackupSnapshotItem {
    pub photo_id: i64,
    pub person_name: String,
    pub is_manual: bool,
}

#[derive(Clone, Debug)]
pub struct PhotoMetaRow {
    pub rel_key: String,
    pub file_name: String,
    pub media_type: String,
    pub size_bytes: u64,
    pub modified_at: i64,
    pub exif: PhotoExif,
    pub place_name: String,
}

impl AlbumDb {
    pub fn open(root: &Path) -> Result<Self> {
        let dir = root.join("time-album");
        std::fs::create_dir_all(&dir)?;
        let conn = Connection::open(dir.join("album.db"))?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "foreign_keys", "ON")?;
        conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS album_kv (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS sources (
                id TEXT PRIMARY KEY,
                kind TEXT NOT NULL,
                name TEXT NOT NULL,
                location TEXT NOT NULL,
                last_scanned INTEGER NOT NULL DEFAULT 0,
                last_error TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS photos (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                rel_key TEXT NOT NULL,
                file_name TEXT NOT NULL,
                media_type TEXT NOT NULL DEFAULT 'image',
                size_bytes INTEGER NOT NULL DEFAULT 0,
                modified_at INTEGER NOT NULL DEFAULT 0,
                taken_at INTEGER NOT NULL DEFAULT 0,
                date_day TEXT NOT NULL,
                width INTEGER NOT NULL DEFAULT 0,
                height INTEGER NOT NULL DEFAULT 0,
                orientation INTEGER NOT NULL DEFAULT 1,
                make TEXT NOT NULL DEFAULT '',
                model TEXT NOT NULL DEFAULT '',
                lens TEXT NOT NULL DEFAULT '',
                f_number TEXT NOT NULL DEFAULT '',
                exposure TEXT NOT NULL DEFAULT '',
                iso TEXT NOT NULL DEFAULT '',
                focal_length TEXT NOT NULL DEFAULT '',
                lat REAL,
                lng REAL,
                place_name TEXT NOT NULL DEFAULT '',
                dominant_color TEXT NOT NULL DEFAULT '',
                dhash INTEGER NOT NULL DEFAULT 0,
                color_sig BLOB NOT NULL DEFAULT X'',
                blur_score REAL NOT NULL DEFAULT 0,
                is_screenshot INTEGER NOT NULL DEFAULT 0,
                ocr_text TEXT NOT NULL DEFAULT '',
                ai_caption TEXT NOT NULL DEFAULT '',
                smart_tags_json TEXT NOT NULL DEFAULT '[]',
                custom_tags_json TEXT NOT NULL DEFAULT '[]',
                visual_indexed INTEGER NOT NULL DEFAULT 0,
                face_scanned INTEGER NOT NULL DEFAULT 0,
                thumb_rel TEXT NOT NULL DEFAULT '',
                deleted_at INTEGER,
                UNIQUE(source_id, rel_key)
            );
            CREATE INDEX IF NOT EXISTS idx_photos_source_day ON photos(source_id, deleted_at, taken_at DESC);
            CREATE TABLE IF NOT EXISTS people (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                name TEXT NOT NULL,
                cover_photo_id INTEGER,
                birthday TEXT NOT NULL DEFAULT '',
                is_family INTEGER NOT NULL DEFAULT 0,
                is_manual INTEGER NOT NULL DEFAULT 0,
                created_at INTEGER NOT NULL DEFAULT 0
            );
            CREATE TABLE IF NOT EXISTS faces (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
                person_id INTEGER REFERENCES people(id) ON DELETE SET NULL,
                x REAL NOT NULL DEFAULT 0,
                y REAL NOT NULL DEFAULT 0,
                w REAL NOT NULL DEFAULT 0,
                h REAL NOT NULL DEFAULT 0,
                embedding BLOB NOT NULL DEFAULT X'',
                is_manual INTEGER NOT NULL DEFAULT 0
            );
            CREATE INDEX IF NOT EXISTS idx_faces_source_photo ON faces(source_id,photo_id);
            CREATE INDEX IF NOT EXISTS idx_faces_photo ON faces(photo_id);
            CREATE INDEX IF NOT EXISTS idx_faces_person_photo ON faces(person_id,photo_id);
            CREATE TABLE IF NOT EXISTS face_inferred (
                face INTEGER PRIMARY KEY REFERENCES faces(id) ON DELETE CASCADE,
                person INTEGER NOT NULL REFERENCES people(id) ON DELETE CASCADE
            );
            CREATE TABLE IF NOT EXISTS face_review (
                source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                person INTEGER PRIMARY KEY REFERENCES people(id) ON DELETE CASCADE,
                other INTEGER NOT NULL REFERENCES people(id) ON DELETE CASCADE,
                score REAL NOT NULL
            );
            CREATE TABLE IF NOT EXISTS photo_vectors (
                photo INTEGER PRIMARY KEY REFERENCES photos(id) ON DELETE CASCADE,
                revision TEXT NOT NULL, bytes INTEGER NOT NULL, modified INTEGER NOT NULL,
                vector BLOB NOT NULL
            );
            CREATE TRIGGER IF NOT EXISTS album_content_changed AFTER UPDATE OF size_bytes,modified_at ON photos
            WHEN NEW.size_bytes<>OLD.size_bytes OR NEW.modified_at<>OLD.modified_at
            BEGIN
                DELETE FROM photo_vectors WHERE photo=NEW.id;
                UPDATE photos SET thumb_rel='',dominant_color='',visual_indexed=0,color_sig=X'',dhash=0 WHERE id=NEW.id AND NEW.thumb_rel=OLD.thumb_rel;
            END;
            CREATE TABLE IF NOT EXISTS face_group_versions (
                source_id TEXT PRIMARY KEY REFERENCES sources(id) ON DELETE CASCADE,
                version INTEGER NOT NULL
            );
            CREATE TABLE IF NOT EXISTS cluster_backups (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                created_at INTEGER NOT NULL,
                summary TEXT NOT NULL,
                snapshot_json TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS cluster_saved_people (
                backup INTEGER NOT NULL REFERENCES cluster_backups(id) ON DELETE CASCADE,
                id INTEGER NOT NULL, name TEXT NOT NULL, cover_photo_id INTEGER,
                birthday TEXT NOT NULL, is_family INTEGER NOT NULL, is_manual INTEGER NOT NULL,
                created_at INTEGER NOT NULL, PRIMARY KEY(backup,id)
            );
            CREATE TABLE IF NOT EXISTS cluster_saved_links (
                backup INTEGER NOT NULL REFERENCES cluster_backups(id) ON DELETE CASCADE,
                face INTEGER NOT NULL, person INTEGER NOT NULL, PRIMARY KEY(backup,face)
            );
            CREATE TABLE IF NOT EXISTS cluster_saved_faces (
                backup INTEGER NOT NULL REFERENCES cluster_backups(id) ON DELETE CASCADE,
                id INTEGER NOT NULL, photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
                person_id INTEGER, x REAL,y REAL,w REAL,h REAL,embedding BLOB,is_manual INTEGER,
                PRIMARY KEY(backup,id)
            );
            CREATE TABLE IF NOT EXISTS video_sources (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                source_id TEXT NOT NULL REFERENCES sources(id) ON DELETE CASCADE,
                title TEXT NOT NULL,
                file_path TEXT NOT NULL,
                duration_secs REAL NOT NULL DEFAULT 0,
                frame_count INTEGER NOT NULL DEFAULT 0,
                indexed_frames INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL DEFAULT 'pending',
                last_error TEXT NOT NULL DEFAULT '',
                UNIQUE(source_id, file_path)
            );
            CREATE TABLE IF NOT EXISTS video_frames (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                video_id INTEGER NOT NULL REFERENCES video_sources(id) ON DELETE CASCADE,
                timestamp_secs REAL NOT NULL,
                thumb_rel TEXT NOT NULL DEFAULT '',
                color_sig BLOB NOT NULL DEFAULT X'',
                dhash INTEGER NOT NULL DEFAULT 0,
                caption TEXT NOT NULL DEFAULT '',
                ocr_text TEXT NOT NULL DEFAULT ''
            );
            CREATE TABLE IF NOT EXISTS map_tiles (
                z INTEGER NOT NULL,
                x INTEGER NOT NULL,
                y INTEGER NOT NULL,
                png_blob BLOB NOT NULL,
                fetched_at INTEGER NOT NULL,
                PRIMARY KEY(z, x, y)
            );
            "#,
        )?;
        Ok(Self { conn })
    }

    pub fn get_bool(&self, key: &str, default: bool) -> bool {
        self.conn
            .query_row("SELECT value FROM album_kv WHERE key=?1", [key], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .ok()
            .flatten()
            .map(|v| v == "1")
            .unwrap_or(default)
    }

    pub fn set_bool(&self, key: &str, val: bool) -> Result<()> {
        self.conn.execute(
            "INSERT INTO album_kv(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, if val { "1" } else { "0" }],
        )?;
        Ok(())
    }

    pub fn get_str(&self, key: &str) -> Option<String> {
        self.conn
            .query_row("SELECT value FROM album_kv WHERE key=?1", [key], |r| {
                r.get(0)
            })
            .optional()
            .ok()
            .flatten()
    }

    pub fn set_str(&self, key: &str, val: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO album_kv(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            params![key, val],
        )?;
        Ok(())
    }

    pub fn upsert_source(
        &self,
        id: &str,
        kind: SourceKind,
        name: &str,
        location: &str,
    ) -> Result<()> {
        let kind_str = match kind {
            SourceKind::Local => "local",
            SourceKind::S3 => "s3",
        };
        self.conn.execute(
            "INSERT INTO sources(id, kind, name, location) VALUES(?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET name=excluded.name, location=excluded.location",
            params![id, kind_str, name, location],
        )?;
        Ok(())
    }

    pub fn remove_source(&self, id: &str) -> Result<()> {
        self.conn.execute("DELETE FROM sources WHERE id=?1", [id])?;
        Ok(())
    }

    pub fn mark_source_scanned(&self, id: &str, error: &str) -> Result<()> {
        let now = Utc::now().timestamp();
        self.conn.execute(
            "UPDATE sources SET last_scanned=?2, last_error=?3 WHERE id=?1",
            params![id, now, error],
        )?;
        Ok(())
    }

    pub fn list_sources(&self) -> Result<Vec<SourceView>> {
        let mut stmt = self.conn.prepare(
            "SELECT s.id, s.kind, s.name, s.location, s.last_scanned, s.last_error,
                    (SELECT COUNT(*) FROM photos p WHERE p.source_id=s.id AND p.deleted_at IS NULL)
             FROM sources s ORDER BY s.rowid ASC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                let kind_str: String = r.get(1)?;
                let kind = if kind_str == "s3" {
                    SourceKind::S3
                } else {
                    SourceKind::Local
                };
                let location: String = r.get(3)?;
                Ok(SourceView {
                    id: r.get(0)?,
                    kind,
                    name: r.get(2)?,
                    location,
                    last_scanned: r.get(4)?,
                    last_error: r.get(5)?,
                    photo_count: r.get::<_, i64>(6)? as usize,
                    offline_cached: false,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn upsert_photo_meta(
        &self,
        source_id: &str,
        rel_key: &str,
        file_name: &str,
        media_type: &str,
        size_bytes: u64,
        modified_at: i64,
        exif: &PhotoExif,
        place_name: &str,
        fp: Option<&ImageFingerprint>,
        thumb_rel: Option<&str>,
    ) -> Result<i64> {
        let taken = exif.taken_at.unwrap_or(modified_at);
        let date_day = Utc
            .timestamp_opt(taken, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "未知日期".into());
        let smart_json = fp
            .map(|f| serde_json::to_string(&f.smart_tags).unwrap_or_else(|_| "[]".into()))
            .unwrap_or_else(|| "[]".into());
        let color_sig = fp.map(|f| encode_sig(&f.color_sig)).unwrap_or_default();
        let dom_color = fp.map(|f| f.dominant_color.as_str()).unwrap_or("");
        let dhash = fp.map(|f| f.dhash as i64).unwrap_or(0);
        let blur = fp.map(|f| f.blur_score).unwrap_or(0.0);
        let is_shot = i64::from(fp.is_some_and(|f| f.is_screenshot));
        let visual_indexed = i64::from(fp.is_some());
        let thumb = thumb_rel.unwrap_or("");

        self.conn.execute(
            r#"
            INSERT INTO photos(
                source_id, rel_key, file_name, media_type, size_bytes, modified_at, taken_at, date_day,
                width, height, orientation, make, model, lens, f_number, exposure, iso, focal_length,
                lat, lng, place_name, dominant_color, dhash, color_sig, blur_score, is_screenshot,
                smart_tags_json, visual_indexed, thumb_rel
            ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)
            ON CONFLICT(source_id, rel_key) DO UPDATE SET
                file_name=excluded.file_name,
                face_scanned=CASE WHEN photos.size_bytes!=excluded.size_bytes OR photos.modified_at!=excluded.modified_at THEN 0 ELSE photos.face_scanned END,
                size_bytes=excluded.size_bytes,
                modified_at=excluded.modified_at,
                taken_at=CASE WHEN excluded.taken_at>0 THEN excluded.taken_at ELSE photos.taken_at END,
                date_day=CASE WHEN excluded.taken_at>0 THEN excluded.date_day ELSE photos.date_day END,
                width=CASE WHEN excluded.width>0 THEN excluded.width ELSE photos.width END,
                height=CASE WHEN excluded.height>0 THEN excluded.height ELSE photos.height END,
                orientation=excluded.orientation,
                make=CASE WHEN excluded.make!='' THEN excluded.make ELSE photos.make END,
                model=CASE WHEN excluded.model!='' THEN excluded.model ELSE photos.model END,
                lat=COALESCE(excluded.lat, photos.lat),
                lng=COALESCE(excluded.lng, photos.lng),
                place_name=CASE WHEN excluded.place_name!='' THEN excluded.place_name ELSE photos.place_name END,
                dominant_color=CASE WHEN excluded.dominant_color!='' THEN excluded.dominant_color ELSE photos.dominant_color END,
                dhash=CASE WHEN excluded.visual_indexed=1 THEN excluded.dhash ELSE photos.dhash END,
                color_sig=CASE WHEN excluded.visual_indexed=1 THEN excluded.color_sig ELSE photos.color_sig END,
                blur_score=CASE WHEN excluded.visual_indexed=1 THEN excluded.blur_score ELSE photos.blur_score END,
                is_screenshot=CASE WHEN excluded.visual_indexed=1 THEN excluded.is_screenshot ELSE photos.is_screenshot END,
                smart_tags_json=CASE WHEN excluded.visual_indexed=1 THEN excluded.smart_tags_json ELSE photos.smart_tags_json END,
                visual_indexed=MAX(photos.visual_indexed, excluded.visual_indexed),
                thumb_rel=CASE WHEN excluded.thumb_rel!='' THEN excluded.thumb_rel ELSE photos.thumb_rel END
            "#,
            params![
                source_id, rel_key, file_name, media_type, size_bytes as i64, modified_at, taken, date_day,
                exif.width, exif.height, exif.orientation, exif.make, exif.model, exif.lens,
                exif.f_number, exif.exposure, exif.iso, exif.focal_length,
                exif.lat, exif.lng, place_name, dom_color, dhash, color_sig, blur, is_shot,
                smart_json, visual_indexed, thumb
            ],
        )?;
        let id: i64 = self.conn.query_row(
            "SELECT id FROM photos WHERE source_id=?1 AND rel_key=?2",
            params![source_id, rel_key],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    pub fn existing_photo_stamps(
        &self,
        source_id: &str,
    ) -> Result<std::collections::HashMap<String, (u64, i64)>> {
        let mut stmt = self.conn.prepare(
            "SELECT rel_key, size_bytes, modified_at FROM photos WHERE source_id=?1",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                let key: String = r.get(0)?;
                let size: i64 = r.get(1)?;
                let mtime: i64 = r.get(2)?;
                Ok((key, (size.max(0) as u64, mtime)))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.into_iter().collect())
    }

    pub fn batch_upsert_photo_metas(
        &self,
        source_id: &str,
        rows: &[PhotoMetaRow],
    ) -> Result<()> {
        if rows.is_empty() {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                r#"
                INSERT INTO photos(
                    source_id, rel_key, file_name, media_type, size_bytes, modified_at, taken_at, date_day,
                    width, height, orientation, make, model, lens, f_number, exposure, iso, focal_length,
                    lat, lng, place_name, dominant_color, dhash, color_sig, blur_score, is_screenshot,
                    smart_tags_json, visual_indexed, thumb_rel
                ) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,'',0,'',0.0,0,'[]',0,'')
                ON CONFLICT(source_id, rel_key) DO UPDATE SET
                    file_name=excluded.file_name,
                    face_scanned=CASE WHEN photos.size_bytes!=excluded.size_bytes OR photos.modified_at!=excluded.modified_at THEN 0 ELSE photos.face_scanned END,
                    size_bytes=excluded.size_bytes,
                    modified_at=excluded.modified_at,
                    taken_at=CASE WHEN excluded.taken_at>0 THEN excluded.taken_at ELSE photos.taken_at END,
                    date_day=CASE WHEN excluded.taken_at>0 THEN excluded.date_day ELSE photos.date_day END,
                    width=CASE WHEN excluded.width>0 THEN excluded.width ELSE photos.width END,
                    height=CASE WHEN excluded.height>0 THEN excluded.height ELSE photos.height END,
                    orientation=CASE WHEN excluded.width>0 OR excluded.height>0 THEN excluded.orientation ELSE photos.orientation END,
                    make=CASE WHEN excluded.make!='' THEN excluded.make ELSE photos.make END,
                    model=CASE WHEN excluded.model!='' THEN excluded.model ELSE photos.model END,
                    lat=COALESCE(excluded.lat, photos.lat),
                    lng=COALESCE(excluded.lng, photos.lng),
                    place_name=CASE WHEN excluded.place_name!='' THEN excluded.place_name ELSE photos.place_name END
                "#,
            )?;
            for row in rows {
                let exif = &row.exif;
                let taken = exif.taken_at.unwrap_or(row.modified_at);
                let date_day = Utc
                    .timestamp_opt(taken, 0)
                    .single()
                    .map(|dt| dt.format("%Y-%m-%d").to_string())
                    .unwrap_or_else(|| "未知日期".into());
                stmt.execute(params![
                    source_id,
                    row.rel_key,
                    row.file_name,
                    row.media_type,
                    row.size_bytes as i64,
                    row.modified_at,
                    taken,
                    date_day,
                    exif.width,
                    exif.height,
                    exif.orientation,
                    exif.make,
                    exif.model,
                    exif.lens,
                    exif.f_number,
                    exif.exposure,
                    exif.iso,
                    exif.focal_length,
                    exif.lat,
                    exif.lng,
                    row.place_name,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn prune_missing_keys(&self, source_id: &str, live_keys: &[String]) -> Result<usize> {
        let existing: Vec<(i64, String)> = self
            .conn
            .prepare("SELECT id, rel_key FROM photos WHERE source_id=?1")?
            .query_map([source_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let set: std::collections::HashSet<&str> = live_keys.iter().map(String::as_str).collect();
        let mut removed = 0usize;
        for (id, key) in existing {
            if !set.contains(key.as_str()) {
                self.conn.execute("DELETE FROM photos WHERE id=?1", [id])?;
                removed += 1;
            }
        }
        Ok(removed)
    }

    pub fn set_photo_thumb_and_fp(
        &self,
        photo_id: i64,
        thumb_rel: &str,
        fp: Option<&ImageFingerprint>,
    ) -> Result<()> {
        if let Some(f) = fp {
            let smart_json = serde_json::to_string(&f.smart_tags).unwrap_or_else(|_| "[]".into());
            let sig = encode_sig(&f.color_sig);
            self.conn.execute(
                "UPDATE photos SET thumb_rel=?2, dominant_color=?3, dhash=?4, color_sig=?5, blur_score=?6, is_screenshot=?7, smart_tags_json=?8, visual_indexed=1 WHERE id=?1",
                params![photo_id, thumb_rel, f.dominant_color, f.dhash as i64, sig, f.blur_score, i64::from(f.is_screenshot), smart_json],
            )?;
        } else {
            self.conn.execute(
                "UPDATE photos SET thumb_rel=?2 WHERE id=?1",
                params![photo_id, thumb_rel],
            )?;
        }
        Ok(())
    }

    pub fn set_photo_ocr(&self, photo_id: i64, text: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE photos SET ocr_text=?2 WHERE id=?1",
            params![photo_id, text],
        )?;
        Ok(())
    }

    pub fn set_photo_caption_tags(
        &self,
        photo_id: i64,
        caption: &str,
        smart_tags: &[String],
    ) -> Result<()> {
        let json = serde_json::to_string(smart_tags)?;
        self.conn.execute(
            "UPDATE photos SET ai_caption=?2, smart_tags_json=?3, visual_indexed=1 WHERE id=?1",
            params![photo_id, caption, json],
        )?;
        Ok(())
    }

    pub fn add_custom_tag(&self, photo_id: i64, tag: &str) -> Result<()> {
        let clean = tag.trim();
        anyhow::ensure!(!clean.is_empty(), "标签不能为空");
        let cur: String = self.conn.query_row(
            "SELECT custom_tags_json FROM photos WHERE id=?1",
            [photo_id],
            |r| r.get(0),
        )?;
        let mut tags: Vec<String> = serde_json::from_str(&cur).unwrap_or_default();
        if !tags.iter().any(|t| t == clean) {
            tags.push(clean.to_string());
            self.conn.execute(
                "UPDATE photos SET custom_tags_json=?2 WHERE id=?1",
                params![photo_id, serde_json::to_string(&tags)?],
            )?;
        }
        Ok(())
    }

    pub fn remove_custom_tag(&self, photo_id: i64, tag: &str) -> Result<()> {
        let cur: String = self.conn.query_row(
            "SELECT custom_tags_json FROM photos WHERE id=?1",
            [photo_id],
            |r| r.get(0),
        )?;
        let mut tags: Vec<String> = serde_json::from_str(&cur).unwrap_or_default();
        tags.retain(|t| t != tag);
        self.conn.execute(
            "UPDATE photos SET custom_tags_json=?2 WHERE id=?1",
            params![photo_id, serde_json::to_string(&tags)?],
        )?;
        Ok(())
    }

    pub fn rename_photo_record(&self, photo_id: i64, new_rel: &str, new_name: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE photos SET rel_key=?2, file_name=?3 WHERE id=?1",
            params![photo_id, new_rel, new_name],
        )?;
        Ok(())
    }

    pub fn trash_photos(&self, ids: &[i64]) -> Result<()> {
        let now = Utc::now().timestamp();
        for &id in ids {
            self.conn.execute(
                "UPDATE photos SET deleted_at=?2 WHERE id=?1",
                params![id, now],
            )?;
        }
        Ok(())
    }

    pub fn restore_photos(&self, ids: &[i64]) -> Result<()> {
        for &id in ids {
            self.conn
                .execute("UPDATE photos SET deleted_at=NULL WHERE id=?1", [id])?;
        }
        Ok(())
    }

    pub fn purge_photos(&self, ids: &[i64]) -> Result<()> {
        for &id in ids {
            self.conn.execute("DELETE FROM photos WHERE id=?1", [id])?;
        }
        Ok(())
    }

    pub fn photo_detail(&self, photo_id: i64) -> Result<Option<PhotoDetail>> {
        let card = self
            .conn
            .query_row(
                "SELECT id, source_id, rel_key, file_name, media_type, taken_at, date_day, width, height, orientation, dominant_color, place_name, smart_tags_json, custom_tags_json, ocr_text, ai_caption, blur_score, is_screenshot, thumb_rel, deleted_at
                 FROM photos WHERE id=?1",
                [photo_id],
                Self::row_to_card,
            )
            .optional()?;
        let Some(card) = card else {
            return Ok(None);
        };
        let (size_bytes, make, model, lens, f_number, exposure, iso, focal_length, lat, lng): (
            i64,
            String,
            String,
            String,
            String,
            String,
            String,
            String,
            Option<f64>,
            Option<f64>,
        ) = self.conn.query_row(
            "SELECT size_bytes, make, model, lens, f_number, exposure, iso, focal_length, lat, lng FROM photos WHERE id=?1",
            [photo_id],
            |r| {
                Ok((
                    r.get(0)?,
                    r.get(1)?,
                    r.get(2)?,
                    r.get(3)?,
                    r.get(4)?,
                    r.get(5)?,
                    r.get(6)?,
                    r.get(7)?,
                    r.get(8)?,
                    r.get(9)?,
                ))
            },
        )?;
        let mut stmt = self.conn.prepare(
            "SELECT f.id, f.person_id, COALESCE(p.name, '未命名人物'), f.is_manual, f.x, f.y, f.w, f.h
             FROM faces f LEFT JOIN people p ON f.person_id = p.id WHERE f.photo_id=?1",
        )?;
        let faces = stmt
            .query_map([photo_id], |r| {
                Ok(FaceBadge {
                    id: r.get(0)?,
                    person_id: r.get(1)?,
                    person_name: r.get(2)?,
                    is_manual: r.get::<_, i64>(3)? != 0,
                    x: r.get(4)?,
                    y: r.get(5)?,
                    w: r.get(6)?,
                    h: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(Some(PhotoDetail {
            card,
            size_bytes: size_bytes.max(0) as u64,
            make,
            model,
            lens,
            f_number,
            exposure,
            iso,
            focal_length,
            lat,
            lng,
            faces,
        }))
    }

    pub(crate) fn row_to_card(r: &rusqlite::Row<'_>) -> rusqlite::Result<PhotoCard> {
        let smart_json: String = r.get(12)?;
        let custom_json: String = r.get(13)?;
        let thumb_rel: String = r.get(18)?;
        Ok(PhotoCard {
            id: r.get(0)?,
            source_id: r.get(1)?,
            rel_key: r.get(2)?,
            file_name: r.get(3)?,
            media_type: r.get(4)?,
            taken_at: r.get(5)?,
            date_day: r.get(6)?,
            width: r.get::<_, i64>(7)? as u32,
            height: r.get::<_, i64>(8)? as u32,
            orientation: r.get::<_, i64>(9)? as u16,
            dominant_color: r.get(10)?,
            place_name: r.get(11)?,
            smart_tags: serde_json::from_str(&smart_json).unwrap_or_default(),
            custom_tags: serde_json::from_str(&custom_json).unwrap_or_default(),
            ocr_text: r.get(14)?,
            ai_caption: r.get(15)?,
            blur_score: r.get(16)?,
            is_screenshot: r.get::<_, i64>(17)? != 0,
            has_thumb: !thumb_rel.is_empty(),
            deleted_at: r.get(19)?,
            similarity: None,
        })
    }

    pub fn photo_thumb_rel(&self, photo_id: i64) -> Result<Option<(String, String, String)>> {
        self.conn
            .query_row(
                "SELECT source_id, rel_key, thumb_rel FROM photos WHERE id=?1",
                [photo_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()
            .map_err(Into::into)
    }

    // People & Faces operations
    pub fn list_people(&self, source_id: &str) -> Result<Vec<PersonView>> {
        let mut stmt = self.conn.prepare(
            "SELECT p.id, p.source_id, p.name,
                    (SELECT COUNT(*) FROM faces f WHERE f.person_id=p.id),
                    (SELECT COUNT(DISTINCT f.photo_id) FROM faces f JOIN photos ph ON ph.id=f.photo_id WHERE f.person_id=p.id AND ph.deleted_at IS NULL),
                    COALESCE(p.cover_photo_id, (SELECT f.photo_id FROM faces f JOIN photos ph ON ph.id=f.photo_id WHERE f.person_id=p.id AND ph.deleted_at IS NULL LIMIT 1)),
                    p.birthday, p.is_family, p.is_manual
             FROM people p WHERE p.source_id=?1 ORDER BY p.is_family DESC, p.is_manual DESC, 5 DESC, p.id ASC",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok(PersonView {
                    id: r.get(0)?,
                    source_id: r.get(1)?,
                    name: r.get(2)?,
                    face_count: r.get::<_, i64>(3)? as usize,
                    photo_count: r.get::<_, i64>(4)? as usize,
                    cover_photo_id: r.get(5)?,
                    birthday: r.get(6)?,
                    is_family: r.get::<_, i64>(7)? != 0,
                    is_manual: r.get::<_, i64>(8)? != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn create_person(
        &self,
        source_id: &str,
        name: &str,
        birthday: &str,
        is_family: bool,
        is_manual: bool,
    ) -> Result<i64> {
        let now = Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO people(source_id, name, birthday, is_family, is_manual, created_at) VALUES(?1,?2,?3,?4,?5,?6)",
            params![source_id, name.trim(), birthday.trim(), i64::from(is_family), i64::from(is_manual), now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn rename_person(&self, person_id: i64, name: &str) -> Result<()> {
        anyhow::ensure!(!name.trim().is_empty(), "人物名称不能为空");
        self.conn.execute(
            "UPDATE people SET name=?2, is_manual=1 WHERE id=?1",
            params![person_id, name.trim()],
        )?;
        Ok(())
    }

    pub fn set_person_birthday(
        &self,
        person_id: i64,
        birthday: &str,
        is_family: bool,
    ) -> Result<()> {
        self.conn.execute(
            "UPDATE people SET birthday=?2, is_family=?3, is_manual=1 WHERE id=?1",
            params![person_id, birthday.trim(), i64::from(is_family)],
        )?;
        Ok(())
    }

    pub fn set_person_cover(&self, person_id: i64, photo_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE people SET cover_photo_id=?2, is_manual=1 WHERE id=?1",
            params![person_id, photo_id],
        )?;
        Ok(())
    }

    pub fn delete_person(&self, person_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE faces SET person_id=NULL,is_manual=1 WHERE person_id=?1",
            [person_id],
        )?;
        self.conn
            .execute("DELETE FROM people WHERE id=?1", [person_id])?;
        Ok(())
    }

    pub fn merge_people(&self, target_id: i64, source_id: i64) -> Result<()> {
        if target_id == source_id {
            return Ok(());
        }
        let tx = self.conn.unchecked_transaction()?;
        anyhow::ensure!(self.conn.execute("UPDATE people SET is_manual=1 WHERE id=?1 AND source_id=(SELECT source_id FROM people WHERE id=?2)",params![target_id,source_id])?==1,"只能合并同一来源的人物");
        self.conn.execute(
            "UPDATE faces SET person_id=?1, is_manual=1 WHERE person_id=?2",
            params![target_id, source_id],
        )?;
        self.conn
            .execute("DELETE FROM people WHERE id=?1", [source_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn assign_photo_to_person(
        &self,
        source_id: &str,
        photo_id: i64,
        person_id: i64,
    ) -> Result<()> {
        anyhow::ensure!(
            self.conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM people p JOIN photos ph ON p.source_id=ph.source_id
              WHERE p.source_id=?1 AND ph.id=?2 AND p.id=?3)",
                params![source_id, photo_id, person_id],
                |r| r.get::<_, bool>(0)
            )?,
            "人物与照片必须属于当前来源"
        );
        let existing: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM faces WHERE photo_id=?1 AND (person_id IS NULL OR person_id=?2) ORDER BY person_id IS NULL,id LIMIT 1",
                params![photo_id, person_id],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(fid) = existing {
            self.conn.execute(
                "UPDATE faces SET person_id=?2, is_manual=1 WHERE id=?1",
                params![fid, person_id],
            )?;
        } else {
            self.conn.execute(
                "INSERT INTO faces(source_id, photo_id, person_id, is_manual) VALUES(?1,?2,?3,1)",
                params![source_id, photo_id, person_id],
            )?;
        }
        Ok(())
    }

    pub fn remove_photo_from_person(&self, photo_id: i64, person_id: i64) -> Result<()> {
        self.conn.execute(
            "UPDATE faces SET person_id=NULL, is_manual=1 WHERE photo_id=?1 AND person_id=?2",
            params![photo_id, person_id],
        )?;
        Ok(())
    }

    pub fn create_cluster_backup(&self, source_id: &str) -> Result<()> {
        let mut stmt = self.conn.prepare(
            "SELECT f.photo_id, p.name, f.is_manual FROM faces f JOIN people p ON f.person_id=p.id WHERE f.source_id=?1",
        )?;
        let items = stmt
            .query_map([source_id], |r| {
                Ok(BackupSnapshotItem {
                    photo_id: r.get(0)?,
                    person_name: r.get(1)?,
                    is_manual: r.get::<_, i64>(2)? != 0,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        if items.is_empty() {
            return Ok(());
        }
        let people_cnt: usize = items
            .iter()
            .map(|i| i.person_name.as_str())
            .collect::<std::collections::HashSet<_>>()
            .len();
        let summary = format!("{} 位人物，{} 条关联记录", people_cnt, items.len());
        let json = serde_json::to_string(&items)?;
        let now = Utc::now().timestamp();
        self.conn.execute(
            "INSERT INTO cluster_backups(source_id, created_at, summary, snapshot_json) VALUES(?1,?2,?3,?4)",
            params![source_id, now, summary, json],
        )?;
        Ok(())
    }

    pub fn list_cluster_backups(&self, source_id: &str) -> Result<Vec<ClusterBackupView>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, created_at, summary FROM cluster_backups WHERE source_id=?1 ORDER BY id DESC LIMIT 10",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok(ClusterBackupView {
                    id: r.get(0)?,
                    created_at: r.get(1)?,
                    summary: r.get(2)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn restore_cluster_backup(&self, backup_id: i64) -> Result<String> {
        let (source_id, json): (String, String) = self
            .conn
            .query_row(
                "SELECT source_id, snapshot_json FROM cluster_backups WHERE id=?1",
                [backup_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .context("备份快照不存在")?;
        if let Some(result) = self.restore_exact_groups(backup_id, &source_id)? {
            return Ok(result);
        }
        let items: Vec<BackupSnapshotItem> = serde_json::from_str(&json)?;
        self.conn.execute(
            "UPDATE faces SET person_id=NULL WHERE source_id=?1",
            [&source_id],
        )?;
        self.conn
            .execute("DELETE FROM people WHERE source_id=?1", [&source_id])?;
        let mut name_to_id: std::collections::HashMap<String, i64> =
            std::collections::HashMap::new();
        for item in &items {
            let pid = if let Some(&id) = name_to_id.get(&item.person_name) {
                id
            } else {
                let id =
                    self.create_person(&source_id, &item.person_name, "", false, item.is_manual)?;
                name_to_id.insert(item.person_name.clone(), id);
                id
            };
            let _ = self.assign_photo_to_person(&source_id, item.photo_id, pid);
        }
        Ok(format!("已从快照恢复 {} 条人物关联", items.len()))
    }

    pub fn reset_auto_faces(&self, source_id: &str) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        self.backup_exact_groups(source_id)?;
        self.protect_people(source_id)?;
        self.conn.execute(
            "DELETE FROM faces WHERE source_id=?1 AND is_manual=0",
            [source_id],
        )?;
        self.conn.execute(
            "UPDATE photos SET face_scanned=0 WHERE source_id=?1",
            [source_id],
        )?;
        self.conn.execute(
            "DELETE FROM people WHERE source_id=?1 AND is_manual=0 AND id NOT IN (SELECT DISTINCT person_id FROM faces WHERE source_id=?1 AND person_id IS NOT NULL)",
            [source_id],
        )?;
        tx.commit()?;
        Ok(())
    }

    // Video sources & frames
    pub fn add_video_source(
        &self,
        source_id: &str,
        title: &str,
        file_path: &str,
        duration_secs: f64,
    ) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO video_sources(source_id, title, file_path, duration_secs, status) VALUES(?1,?2,?3,?4,'ready')
             ON CONFLICT(source_id, file_path) DO UPDATE SET title=excluded.title",
            params![source_id, title, file_path, duration_secs],
        )?;
        let id: i64 = self.conn.query_row(
            "SELECT id FROM video_sources WHERE source_id=?1 AND file_path=?2",
            params![source_id, file_path],
            |r| r.get(0),
        )?;
        Ok(id)
    }

    pub fn list_videos(&self, source_id: &str) -> Result<Vec<VideoSourceView>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, title, file_path, duration_secs, frame_count, indexed_frames, status, last_error
             FROM video_sources WHERE source_id=?1 ORDER BY id DESC",
        )?;
        let rows = stmt
            .query_map([source_id], |r| {
                Ok(VideoSourceView {
                    id: r.get(0)?,
                    title: r.get(1)?,
                    file_path: r.get(2)?,
                    duration_secs: r.get(3)?,
                    frame_count: r.get::<_, i64>(4)? as usize,
                    indexed_frames: r.get::<_, i64>(5)? as usize,
                    status: r.get(6)?,
                    last_error: r.get(7)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_cached_tile(&self, z: u32, x: u32, y: u32) -> Option<Vec<u8>> {
        self.conn
            .query_row(
                "SELECT png_blob FROM map_tiles WHERE z=?1 AND x=?2 AND y=?3",
                params![z, x, y],
                |r| r.get(0),
            )
            .optional()
            .ok()
            .flatten()
    }

    pub fn save_cached_tile(&self, z: u32, x: u32, y: u32, blob: &[u8]) -> Result<()> {
        let now = Utc::now().timestamp();
        self.conn.execute(
            "INSERT OR REPLACE INTO map_tiles(z, x, y, png_blob, fetched_at) VALUES(?1,?2,?3,?4,?5)",
            params![z, x, y, blob, now],
        )?;
        Ok(())
    }

    pub fn photo_color_sig(&self, photo_id: i64) -> Result<Vec<f32>> {
        let blob: Vec<u8> = self.conn.query_row(
            "SELECT color_sig FROM photos WHERE id=?1",
            [photo_id],
            |r| r.get(0),
        )?;
        Ok(decode_sig(&blob))
    }

    pub fn missing_gps_rows(&self, source_id: &str) -> Result<Vec<(i64, String)>> {
        let mut stmt = self.conn.prepare(
            "SELECT id, rel_key FROM photos WHERE source_id=?1 AND deleted_at IS NULL AND media_type='image' AND (lat IS NULL OR place_name='') LIMIT 300",
        )?;
        let rows = stmt
            .query_map([source_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn update_photo_gps(&self, photo_id: i64, lat: f64, lng: f64, place: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE photos SET lat=?2, lng=?3, place_name=?4 WHERE id=?1",
            params![photo_id, lat, lng, place],
        )?;
        Ok(())
    }

    pub fn remove_video(&self, video_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM video_sources WHERE id=?1", [video_id])?;
        Ok(())
    }

    pub fn video_info(&self, video_id: i64) -> Result<(String, String, f64)> {
        self.conn
            .query_row(
                "SELECT file_path, title, duration_secs FROM video_sources WHERE id=?1",
                [video_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(Into::into)
    }

    pub fn set_video_status(
        &self,
        video_id: i64,
        status: &str,
        frame_count: Option<usize>,
        indexed_frames: Option<usize>,
        duration_secs: Option<f64>,
    ) -> Result<()> {
        match (frame_count, indexed_frames, duration_secs) {
            (Some(fc), Some(idx), Some(dur)) => {
                self.conn.execute(
                    "UPDATE video_sources SET status=?2, frame_count=?3, indexed_frames=?4, duration_secs=MAX(duration_secs, ?5), last_error='' WHERE id=?1",
                    params![video_id, status, fc as i64, idx as i64, dur],
                )?;
            }
            (_, Some(idx), _) => {
                self.conn.execute(
                    "UPDATE video_sources SET status=?2, indexed_frames=?3, last_error='' WHERE id=?1",
                    params![video_id, status, idx as i64],
                )?;
            }
            _ => {
                self.conn.execute(
                    "UPDATE video_sources SET status=?2, last_error='' WHERE id=?1",
                    params![video_id, status],
                )?;
            }
        }
        Ok(())
    }

    pub fn clear_video_frames(&self, video_id: i64) -> Result<()> {
        self.conn
            .execute("DELETE FROM video_frames WHERE video_id=?1", [video_id])?;
        Ok(())
    }

    pub fn insert_video_frame(
        &self,
        video_id: i64,
        timestamp_secs: f64,
        thumb_rel: &str,
        color_sig: &[f32],
        dhash: u64,
        caption: &str,
        ocr_text: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO video_frames(video_id, timestamp_secs, thumb_rel, color_sig, dhash, caption, ocr_text) VALUES(?1,?2,?3,?4,?5,?6,?7)",
            params![video_id, timestamp_secs, thumb_rel, encode_sig(color_sig), dhash as i64, caption, ocr_text],
        )?;
        Ok(())
    }

    pub fn photo_has_face(&self, photo_id: i64) -> bool {
        self.conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM faces WHERE photo_id=?1)",
                [photo_id],
                |r| r.get(0),
            )
            .unwrap_or(false)
    }

    pub fn photo_face_scanned(&self, photo_id: i64) -> bool {
        self.conn
            .query_row(
                "SELECT face_scanned FROM photos WHERE id=?1",
                [photo_id],
                |r| Ok(r.get::<_, i64>(0)? != 0),
            )
            .unwrap_or(false)
    }
}
