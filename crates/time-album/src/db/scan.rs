//! A scan owns a connection. Its temporary inventory cannot leak into a cancelled or later scan.
use super::*;

impl AlbumDb {
    pub fn begin_scan(&self) -> Result<()> {
        self.conn.execute_batch(
            "CREATE TEMP TABLE scan_seen(key TEXT PRIMARY KEY, deferred INTEGER NOT NULL DEFAULT 0);"
        )?;
        Ok(())
    }

    /// Only successful reads can be skipped. Old databases have no state and are filled once.
    pub fn scan_seen(
        &self,
        source: &str,
        key: &str,
        bytes: u64,
        seconds: i64,
        nanos: u32,
    ) -> Result<bool> {
        self.conn
            .prepare_cached("INSERT OR IGNORE INTO scan_seen(key) VALUES(?1)")?
            .execute([key])?;
        Ok(self
            .conn
            .prepare_cached(
                "SELECT EXISTS(SELECT 1 FROM photos p JOIN photo_scan_state s ON s.photo=p.id
             WHERE p.source_id=?1 AND p.rel_key=?2 AND p.size_bytes=?3 AND p.modified_at=?4
             AND s.nanos=?5 AND s.ready=1)",
            )?
            .query_row(params![source, key, bytes as i64, seconds, nanos], |r| {
                r.get(0)
            })?)
    }

    pub fn defer_read(&self, key: &str) -> Result<()> {
        self.conn
            .prepare_cached("UPDATE scan_seen SET deferred=1 WHERE key=?1")?
            .execute([key])?;
        Ok(())
    }

    pub fn deferred_reads(&self, source: &str, after: i64) -> Result<Vec<(i64, PhotoMetaRow)>> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT q.rowid,p.rel_key,p.file_name,p.media_type,p.size_bytes,p.modified_at,s.nanos
             FROM scan_seen q JOIN photos p ON p.rel_key=q.key AND p.source_id=?1
             JOIN photo_scan_state s ON s.photo=p.id
             WHERE q.rowid>?2 AND q.deferred=1 AND s.ready=0 ORDER BY q.rowid LIMIT 40",
        )?;
        let rows = stmt
            .query_map(params![source, after], |r| {
                Ok((
                    r.get(0)?,
                    PhotoMetaRow {
                        rel_key: r.get(1)?,
                        file_name: r.get(2)?,
                        media_type: r.get(3)?,
                        size_bytes: r.get(4)?,
                        modified_at: r.get(5)?,
                        modified_nanos: r.get(6)?,
                        metadata_ready: false,
                        exif: PhotoExif::default(),
                        place_name: String::new(),
                    },
                ))
            })?
            .collect::<rusqlite::Result<_>>()?;
        Ok(rows)
    }

    pub fn prune_unseen(&self, source: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM photos WHERE source_id=?1 AND NOT EXISTS
             (SELECT 1 FROM scan_seen WHERE key=photos.rel_key)",
            [source],
        )?;
        Ok(())
    }

    pub fn batch_upsert_photo_metas(&self, source: &str, rows: &[PhotoMetaRow]) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )?;
        for row in rows {
            self.write_photo(source, row)?;
        }
        tx.commit()?;
        Ok(())
    }

    pub(super) fn write_photo(&self, source: &str, row: &PhotoMetaRow) -> Result<i64> {
        let exif = &row.exif;
        let taken = exif.taken_at.unwrap_or(row.modified_at);
        let day = Utc
            .timestamp_opt(taken, 0)
            .single()
            .map(|dt| dt.format("%Y-%m-%d").to_string())
            .unwrap_or_else(|| "未知日期".into());
        let previous = self
            .conn
            .prepare_cached(
                "SELECT p.id, p.size_bytes<>?3 OR p.modified_at<>?4 OR COALESCE(s.nanos<>?5,0)
             FROM photos p LEFT JOIN photo_scan_state s ON s.photo=p.id
             WHERE p.source_id=?1 AND p.rel_key=?2",
            )?
            .query_row(
                params![
                    source,
                    row.rel_key,
                    row.size_bytes as i64,
                    row.modified_at,
                    row.modified_nanos
                ],
                |r| Ok((r.get::<_, i64>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        if let Some((id, false)) = previous {
            if !row.metadata_ready {
                // A failed/deferred backfill is not evidence that the old EXIF is gone.
                self.conn
                    .prepare_cached(
                        "INSERT INTO photo_scan_state(photo,nanos,ready,revision) VALUES(?1,?2,0,0)
                     ON CONFLICT(photo) DO UPDATE SET nanos=?2,ready=0",
                    )?
                    .execute(params![id, row.modified_nanos])?;
                return Ok(id);
            }
        }
        let changed = previous.is_some_and(|(_, changed)| changed);
        if let Some((id, true)) = previous {
            // Clear derived state in this transaction. Manual tags, people, exclusions and
            // trash choices belong to the user and are never replaced by a background read.
            self.conn
                .prepare_cached("DELETE FROM photo_vectors WHERE photo=?1")?
                .execute([id])?;
            self.conn
                .prepare_cached(
                    "DELETE FROM faces WHERE photo_id=?1 AND is_manual=0
                AND NOT EXISTS(SELECT 1 FROM people WHERE people.id=faces.person_id AND
                  (is_manual=1 OR is_family=1 OR birthday<>'' OR cover_photo_id IS NOT NULL))",
                )?
                .execute([id])?;
            self.conn
                .prepare_cached("UPDATE faces SET embedding=X'',x=0,y=0,w=0,h=0 WHERE photo_id=?1")?
                .execute([id])?;
            self.conn
                .prepare_cached(
                    "UPDATE photos SET face_scanned=0, thumb_rel='', dominant_color='',
                visual_indexed=0,color_sig=X'',dhash=0,blur_score=0,is_screenshot=0,
                ai_caption='',ocr_text='',smart_tags_json='[]',lat=NULL,lng=NULL,place_name=''
                WHERE id=?1",
                )?
                .execute([id])?;
        }
        let id:i64 = self.conn.prepare_cached(
            "INSERT INTO photos(source_id,rel_key,file_name,media_type,size_bytes,modified_at,taken_at,date_day,
                width,height,orientation,make,model,lens,f_number,exposure,iso,focal_length,lat,lng,place_name)
             VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21)
             ON CONFLICT(source_id,rel_key) DO UPDATE SET
                file_name=excluded.file_name,media_type=excluded.media_type,size_bytes=excluded.size_bytes,
                modified_at=excluded.modified_at,taken_at=excluded.taken_at,date_day=excluded.date_day,
                width=excluded.width,height=excluded.height,orientation=excluded.orientation,
                make=excluded.make,model=excluded.model,lens=excluded.lens,f_number=excluded.f_number,
                exposure=excluded.exposure,iso=excluded.iso,focal_length=excluded.focal_length,
                lat=COALESCE(excluded.lat,photos.lat),lng=COALESCE(excluded.lng,photos.lng),
                place_name=COALESCE(NULLIF(excluded.place_name,''),photos.place_name)
             RETURNING id"
        )?.query_row(params![source,row.rel_key,row.file_name,row.media_type,row.size_bytes as i64,
            row.modified_at,taken,day,exif.width,exif.height,exif.orientation.max(1),exif.make,
            exif.model,exif.lens,exif.f_number,exif.exposure,exif.iso,exif.focal_length,
            exif.lat,exif.lng,row.place_name], |r|r.get(0))?;
        self.conn
            .prepare_cached(
                "INSERT INTO photo_scan_state(photo,nanos,ready,revision) VALUES(?1,?2,?3,?4)
             ON CONFLICT(photo) DO UPDATE SET nanos=?2,ready=?3,revision=revision+?4",
            )?
            .execute(params![id, row.modified_nanos, row.metadata_ready, changed])?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interrupted_legacy_backfill_preserves_previous_dimensions_and_retries() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let db = AlbumDb::open(tmp.path())?;
        db.upsert_source("source", SourceKind::Local, "test", "test")?;
        db.upsert_photo_meta(
            "source",
            "a.png",
            "a.png",
            "image",
            42,
            15,
            &PhotoExif {
                width: 64,
                height: 32,
                ..Default::default()
            },
            "上海",
            None,
            None,
        )?;
        db.conn.execute("DELETE FROM photo_scan_state", [])?;
        db.begin_scan()?;
        assert!(!db.scan_seen("source", "a.png", 42, 15, 1)?);
        db.defer_read("a.png")?;
        let mut item = PhotoMetaRow {
            rel_key: "a.png".into(),
            file_name: "a.png".into(),
            media_type: "image".into(),
            size_bytes: 42,
            modified_at: 15,
            modified_nanos: 1,
            metadata_ready: false,
            place_name: String::new(),
            exif: PhotoExif::default(),
        };
        db.batch_upsert_photo_metas("source", std::slice::from_ref(&item))?;
        let dimensions = || {
            db.conn
                .query_row("SELECT width,height,place_name FROM photos", [], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })
        };
        assert_eq!(dimensions()?, (64, 32, "上海".into()));
        assert_eq!(db.deferred_reads("source", 0)?.len(), 1);
        drop(db);
        let db = AlbumDb::open(tmp.path())?;
        db.begin_scan()?;
        assert!(!db.scan_seen("source", "a.png", 42, 15, 1)?);
        item.metadata_ready = true;
        item.exif.width = 64;
        item.exif.height = 32;
        db.batch_upsert_photo_metas("source", &[item])?;
        assert!(db.scan_seen("source", "a.png", 42, 15, 1)?);
        Ok(())
    }
}
