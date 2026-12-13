use crate::error::Result;
use crate::repos::widget_queries::WidgetQueries;
use deadpool_sqlite::Pool;
use kadr_core::ast::WidgetFilterConfig;
use kadr_core::filter_ast::CatalogFacets;
use kadr_core::models::{
    has_real_poster, has_real_poster_metadata, is_thumbnail_poster_path, AudioStreamInfo,
    AutoEnrichmentPatch, LibraryAccessEnvelope, MediaItem, MediaMetadata, MediaType,
    MetadataUpdate, TechnicalInfo,
};
use rusqlite::{params, OptionalExtension};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn is_empty_opt_str(val: &Option<String>) -> bool {
    val.as_deref().map(str::trim).unwrap_or("").is_empty()
}

fn norm_opt_str(val: &Option<String>) -> Option<String> {
    val.as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
}

fn norm_vec(vals: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for v in vals {
        let trimmed = v.trim();
        if !trimmed.is_empty() && !out.iter().any(|existing: &String| existing == trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn sync_poster_extra_from(meta: &mut MediaMetadata, ex_meta: &MediaMetadata) {
    match ex_meta.extra.get("poster_source") {
        Some(ps) => {
            meta.extra.insert("poster_source".to_string(), ps.clone());
        }
        None => {
            meta.extra.remove("poster_source");
        }
    }
    match ex_meta.extra.get("poster_rev") {
        Some(pr) => {
            meta.extra.insert("poster_rev".to_string(), pr.clone());
        }
        None => {
            meta.extra.remove("poster_rev");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaCacheRef {
    pub id: i64,
    pub library_id: String,
    pub item_type: MediaType,
    pub file_path: PathBuf,
    pub duration_seconds: i64,
    pub video_codec: Option<String>,
    pub container: Option<String>,
    pub poster_path: Option<String>,
    pub backdrop_path: Option<String>,
}

#[derive(Clone)]
pub struct MediaItemRepository {
    pool: Pool,
}

pub type MediaItemRepo = MediaItemRepository;

impl MediaItemRepository {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub fn pool(&self) -> &Pool {
        &self.pool
    }

    pub fn widget_queries(&self) -> WidgetQueries {
        WidgetQueries::new(self.pool.clone())
    }

    pub async fn batch_upsert(&self, items: &[MediaItem]) -> Result<usize> {
        self.upsert_batch(items).await
    }

    pub async fn upsert_batch(&self, items: &[MediaItem]) -> Result<usize> {
        if items.is_empty() {
            return Ok(0);
        }
        let items = items.to_vec();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let tx = c.transaction()?;
            let mut count = 0;
            {
                let mut existing_stmt = tx.prepare(
                    "SELECT title, original_title, release_year, metadata, locked_fields
                     FROM media_items
                     WHERE file_path = ?1",
                )?;
                let mut stmt = tx.prepare(
                    "INSERT INTO media_items (
                        library_id, item_type, title, original_title, release_year,
                        duration_seconds, added_at, file_path, file_name, file_size,
                        resolution, video_codec, audio_codec, audio_channels, container, metadata,
                        locked_fields, audio_tracks_json
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)
                     ON CONFLICT(file_path) DO UPDATE SET
                        library_id = excluded.library_id,
                        item_type = excluded.item_type,
                        title = excluded.title,
                        original_title = excluded.original_title,
                        release_year = excluded.release_year,
                        duration_seconds = excluded.duration_seconds,
                        file_name = excluded.file_name,
                        file_size = excluded.file_size,
                        resolution = excluded.resolution,
                        video_codec = excluded.video_codec,
                        audio_codec = excluded.audio_codec,
                        audio_channels = excluded.audio_channels,
                        container = excluded.container,
                        metadata = excluded.metadata,
                        locked_fields = excluded.locked_fields,
                        audio_tracks_json = COALESCE(excluded.audio_tracks_json, media_items.audio_tracks_json)",
                )?;

                struct ExistingMetadataRow {
                    title: String,
                    original_title: Option<String>,
                    release_year: Option<i32>,
                    meta_json: String,
                    locks_json: String,
                }

                for item in &items {
                    let path_str = item.file_path.to_string_lossy().into_owned();
                    let existing_row: Option<ExistingMetadataRow> = existing_stmt
                        .query_row(params![&path_str], |row| {
                            Ok(ExistingMetadataRow {
                                title: row.get(0)?,
                                original_title: row.get(1)?,
                                release_year: row.get(2)?,
                                meta_json: row.get(3)?,
                                locks_json: row.get(4)?,
                            })
                        })
                        .optional()?;

                    let (final_title, final_orig_title, final_year, final_meta, final_locks) =
                        if let Some(ex) = existing_row {
                            let ex_title = ex.title;
                            let ex_orig_title = ex.original_title;
                            let ex_year = ex.release_year;
                            let ex_meta_str = ex.meta_json;
                            let ex_locks_str = ex.locks_json;
                            let ex_meta: MediaMetadata =
                                serde_json::from_str(&ex_meta_str).unwrap_or_default();
                            let mut locks: Vec<String> =
                                serde_json::from_str(&ex_locks_str).unwrap_or_default();
                            for lf in &item.locked_fields {
                                if !locks.contains(lf) {
                                    locks.push(lf.clone());
                                }
                            }
                            let lock_set: HashSet<&str> =
                                locks.iter().map(String::as_str).collect();

                            let title = if lock_set.contains("title") {
                                ex_title
                            } else {
                                item.title.clone()
                            };
                            let orig_title = if lock_set.contains("original_title") {
                                ex_orig_title
                            } else {
                                item.original_title.clone()
                            };
                            let year = if lock_set.contains("release_year") {
                                ex_year
                            } else {
                                item.release_year.or(ex_year)
                            };

                            let mut meta = item.metadata.clone();
                            if lock_set.contains("overview") || is_empty_opt_str(&meta.overview) {
                                meta.overview = ex_meta.overview.clone();
                            }
                            if lock_set.contains("director") || is_empty_opt_str(&meta.director) {
                                meta.director = ex_meta.director.clone();
                            }
                            if lock_set.contains("writers") {
                                meta.writers = ex_meta.writers.clone();
                            }
                            if lock_set.contains("actors")
                                || meta.actors.iter().all(|s| s.trim().is_empty())
                            {
                                meta.actors = ex_meta.actors.clone();
                            }
                            if lock_set.contains("genres")
                                || meta.genres.iter().all(|s| s.trim().is_empty())
                            {
                                meta.genres = ex_meta.genres.clone();
                            }
                            if lock_set.contains("tags") {
                                meta.tags = ex_meta.tags.clone();
                            }
                            if lock_set.contains("studio") || is_empty_opt_str(&meta.studio) {
                                meta.studio = ex_meta.studio.clone();
                            }
                            if lock_set.contains("country") {
                                meta.country = ex_meta.country.clone();
                            }
                            if lock_set.contains("language") {
                                meta.language = ex_meta.language.clone();
                            }
                            if lock_set.contains("rating") || meta.rating.is_none() {
                                meta.rating = ex_meta.rating;
                            }
                            if lock_set.contains("poster_path") {
                                meta.poster_path = ex_meta.poster_path.clone();
                                sync_poster_extra_from(&mut meta, &ex_meta);
                            } else {
                                let incoming_real = has_real_poster_metadata(&meta);
                                let existing_real = has_real_poster_metadata(&ex_meta);
                                if !incoming_real && existing_real {
                                    meta.poster_path = ex_meta.poster_path.clone();
                                    sync_poster_extra_from(&mut meta, &ex_meta);
                                } else if incoming_real {
                                    let now_ts = SystemTime::now()
                                        .duration_since(UNIX_EPOCH)
                                        .map(|d| d.as_secs() as i64)
                                        .unwrap_or(1);
                                    let prev_rev = ex_meta
                                        .extra
                                        .get("poster_rev")
                                        .and_then(|v| v.as_i64())
                                        .unwrap_or(0);
                                    let next_rev = now_ts.max(prev_rev.saturating_add(1));
                                    meta.extra.insert(
                                        "poster_rev".to_string(),
                                        serde_json::json!(next_rev),
                                    );
                                }
                            }
                            if lock_set.contains("backdrop_path") {
                                meta.backdrop_path = ex_meta.backdrop_path;
                            }
                            if lock_set.contains("series_title") {
                                meta.series_title = ex_meta.series_title;
                            }
                            if lock_set.contains("season") {
                                meta.season = ex_meta.season;
                            }
                            if lock_set.contains("episode") {
                                meta.episode = ex_meta.episode;
                            }
                            for preserved_key in [
                                "tmdb_id",
                                "tmdb_media_type",
                                "imdb_id",
                                "tvmaze_id",
                                "auto_enrich_attempted_at",
                                "auto_enrich_status",
                            ] {
                                if !meta.extra.contains_key(preserved_key) {
                                    if let Some(val) = ex_meta.extra.get(preserved_key) {
                                        meta.extra
                                            .insert(preserved_key.to_string(), val.clone());
                                    }
                                }
                            }
                            (title, orig_title, year, meta, locks)
                        } else {
                            let mut locks = Vec::new();
                            for lf in &item.locked_fields {
                                if !locks.contains(lf) {
                                    locks.push(lf.clone());
                                }
                            }
                            (
                                item.title.clone(),
                                item.original_title.clone(),
                                item.release_year,
                                item.metadata.clone(),
                                locks,
                            )
                        };

                    let type_str = serde_json::to_string(&item.item_type)
                        .unwrap_or_default()
                        .trim_matches('"')
                        .to_string();
                    let meta_json =
                        serde_json::to_string(&final_meta).unwrap_or_else(|_| "{}".to_string());
                    let locks_json =
                        serde_json::to_string(&final_locks).unwrap_or_else(|_| "[]".to_string());
                    let audio_tracks_json: Option<String> =
                        if item.technical.audio_tracks.is_empty() {
                            None
                        } else {
                            serde_json::to_string(&item.technical.audio_tracks).ok()
                        };

                    stmt.execute(params![
                        item.library_id,
                        type_str,
                        final_title,
                        final_orig_title,
                        final_year,
                        item.technical.duration_seconds,
                        item.added_at,
                        path_str,
                        item.file_name,
                        item.file_size as i64,
                        item.technical.resolution,
                        item.technical.video_codec,
                        item.technical.audio_codec,
                        item.technical.audio_channels,
                        item.technical.container,
                        meta_json,
                        locks_json,
                        audio_tracks_json,
                    ])?;
                    count += 1;
                }
            }
            tx.commit()?;
            Ok(count)
        })
        .await?
    }

    pub async fn update_audio_tracks(
        &self,
        item_id: i64,
        tracks: &[AudioStreamInfo],
    ) -> Result<()> {
        let tracks_json: Option<String> = if tracks.is_empty() {
            None
        } else {
            Some(serde_json::to_string(tracks)?)
        };
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            c.execute(
                "UPDATE media_items SET audio_tracks_json = ?1 WHERE id = ?2",
                params![tracks_json, item_id],
            )?;
            Ok(())
        })
        .await?
    }

    pub async fn update_metadata(
        &self,
        id: i64,
        patch: &MetadataUpdate,
    ) -> Result<Option<MediaItem>> {
        let patch = patch.clone();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let tx = c.transaction()?;
            let sql = format!("SELECT {SELECT_COLUMNS} FROM media_items WHERE id = ?1");
            let maybe_item = {
                let mut stmt = tx.prepare(&sql)?;
                let mut rows = stmt.query(params![id])?;
                if let Some(row) = rows.next()? {
                    Some(map_media_item_row(row)?)
                } else {
                    None
                }
            };

            let Some(mut item) = maybe_item else {
                return Ok(None);
            };

            let mut locks: Vec<String> = if patch.reset_locks {
                Vec::new()
            } else {
                item.locked_fields.clone()
            };

            fn add_lock(locks: &mut Vec<String>, field: &str) {
                if !locks.iter().any(|f| f == field) {
                    locks.push(field.to_string());
                }
            }

            if let Some(ref t) = patch.title {
                let trimmed = t.trim();
                if !trimmed.is_empty() {
                    item.title = trimmed.to_string();
                    add_lock(&mut locks, "title");
                }
            }
            if let Some(ref v) = patch.original_title {
                item.original_title = norm_opt_str(v);
                add_lock(&mut locks, "original_title");
            }
            if let Some(v) = patch.release_year {
                item.release_year = v;
                add_lock(&mut locks, "release_year");
            }
            if let Some(ref v) = patch.overview {
                item.metadata.overview = norm_opt_str(v);
                add_lock(&mut locks, "overview");
            }
            if let Some(ref v) = patch.director {
                item.metadata.director = norm_opt_str(v);
                add_lock(&mut locks, "director");
            }
            if let Some(ref v) = patch.writers {
                item.metadata.writers = norm_vec(v);
                add_lock(&mut locks, "writers");
            }
            if let Some(ref v) = patch.actors {
                item.metadata.actors = norm_vec(v);
                add_lock(&mut locks, "actors");
            }
            if let Some(ref v) = patch.genres {
                item.metadata.genres = norm_vec(v);
                add_lock(&mut locks, "genres");
            }
            if let Some(ref v) = patch.tags {
                item.metadata.tags = norm_vec(v);
                add_lock(&mut locks, "tags");
            }
            if let Some(ref v) = patch.studio {
                item.metadata.studio = norm_opt_str(v);
                add_lock(&mut locks, "studio");
            }
            if let Some(ref v) = patch.country {
                item.metadata.country = norm_opt_str(v);
                add_lock(&mut locks, "country");
            }
            if let Some(ref v) = patch.language {
                item.metadata.language = norm_opt_str(v);
                add_lock(&mut locks, "language");
            }
            if let Some(v) = patch.rating {
                item.metadata.rating = v;
                add_lock(&mut locks, "rating");
            }
            if let Some(ref v) = patch.poster_path {
                let cleaned = norm_opt_str(v);
                if cleaned.is_some() {
                    item.metadata
                        .extra
                        .insert("poster_source".to_string(), serde_json::json!("manual"));
                    let now_ts = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .map(|d| d.as_secs() as i64)
                        .unwrap_or(1);
                    let prev_rev = item
                        .metadata
                        .extra
                        .get("poster_rev")
                        .and_then(|val| {
                            val.as_i64()
                                .or_else(|| val.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
                        })
                        .unwrap_or(0);
                    let next_rev = now_ts.max(prev_rev.saturating_add(1));
                    item.metadata
                        .extra
                        .insert("poster_rev".to_string(), serde_json::json!(next_rev));
                } else {
                    item.metadata.extra.remove("poster_source");
                    item.metadata.extra.remove("poster_rev");
                }
                item.metadata.poster_path = cleaned;
                add_lock(&mut locks, "poster_path");
            }
            if let Some(ref v) = patch.backdrop_path {
                item.metadata.backdrop_path = norm_opt_str(v);
                add_lock(&mut locks, "backdrop_path");
            }
            if let Some(ref v) = patch.series_title {
                item.metadata.series_title = norm_opt_str(v);
                add_lock(&mut locks, "series_title");
            }
            if let Some(v) = patch.season {
                item.metadata.season = v;
                add_lock(&mut locks, "season");
            }
            if let Some(v) = patch.episode {
                item.metadata.episode = v;
                add_lock(&mut locks, "episode");
            }
            if let Some(v) = patch.tmdb_id {
                match v {
                    Some(tid) => {
                        item.metadata
                            .extra
                            .insert("tmdb_id".to_string(), serde_json::json!(tid));
                    }
                    None => {
                        item.metadata.extra.remove("tmdb_id");
                    }
                }
            }
            if let Some(ref v) = patch.tmdb_media_type {
                match norm_opt_str(v) {
                    Some(mt) => {
                        item.metadata
                            .extra
                            .insert("tmdb_media_type".to_string(), serde_json::json!(mt));
                    }
                    None => {
                        item.metadata.extra.remove("tmdb_media_type");
                    }
                }
            }

            item.locked_fields = locks;
            let meta_json =
                serde_json::to_string(&item.metadata).unwrap_or_else(|_| "{}".to_string());
            let locks_json =
                serde_json::to_string(&item.locked_fields).unwrap_or_else(|_| "[]".to_string());

            tx.execute(
                "UPDATE media_items
                 SET title = ?1, original_title = ?2, release_year = ?3, metadata = ?4, locked_fields = ?5
                 WHERE id = ?6",
                params![
                    &item.title,
                    &item.original_title,
                    item.release_year,
                    meta_json,
                    locks_json,
                    id,
                ],
            )?;

            tx.commit()?;
            Ok(Some(item))
        })
        .await?
    }

    pub async fn apply_auto_enrichment(
        &self,
        id: i64,
        patch: &AutoEnrichmentPatch,
    ) -> Result<Option<(MediaItem, bool)>> {
        let patch = patch.clone();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let tx = c.transaction()?;
            let sql = format!("SELECT {SELECT_COLUMNS} FROM media_items WHERE id = ?1");
            let maybe_item = {
                let mut stmt = tx.prepare(&sql)?;
                let mut rows = stmt.query(params![id])?;
                if let Some(row) = rows.next()? {
                    Some(map_media_item_row(row)?)
                } else {
                    None
                }
            };

            let Some(mut item) = maybe_item else {
                return Ok(None);
            };

            let lock_set: HashSet<String> = item.locked_fields.iter().cloned().collect();
            let mut changed = false;

            if !lock_set.contains("overview") && is_empty_opt_str(&item.metadata.overview) {
                if let Some(ov) = norm_opt_str(&patch.overview) {
                    item.metadata.overview = Some(ov);
                    changed = true;
                }
            }

            if !lock_set.contains("poster_path") && !has_real_poster(&item) {
                if let Some(pp) = norm_opt_str(&patch.poster_path) {
                    if !is_thumbnail_poster_path(&pp) {
                        item.metadata.poster_path = Some(pp);
                        item.metadata
                            .extra
                            .insert("poster_source".to_string(), serde_json::json!("downloaded"));
                        if let Some(rev) = patch.poster_rev {
                            item.metadata
                                .extra
                                .insert("poster_rev".to_string(), serde_json::json!(rev));
                        } else if patch.attempted_at > 0 {
                            item.metadata.extra.insert(
                                "poster_rev".to_string(),
                                serde_json::json!(patch.attempted_at),
                            );
                        }
                        changed = true;
                    }
                }
            }

            if !lock_set.contains("release_year") && item.release_year.is_none() {
                if let Some(yr) = patch.release_year.filter(|&y| y > 0) {
                    item.release_year = Some(yr);
                    changed = true;
                }
            }

            if !lock_set.contains("director") && is_empty_opt_str(&item.metadata.director) {
                if let Some(dir) = norm_opt_str(&patch.director) {
                    item.metadata.director = Some(dir);
                    changed = true;
                }
            }

            if !lock_set.contains("actors")
                && item.metadata.actors.iter().all(|s| s.trim().is_empty())
            {
                let cleaned = norm_vec(&patch.actors);
                if !cleaned.is_empty() {
                    item.metadata.actors = cleaned;
                    changed = true;
                }
            }

            if !lock_set.contains("genres")
                && item.metadata.genres.iter().all(|s| s.trim().is_empty())
            {
                let cleaned = norm_vec(&patch.genres);
                if !cleaned.is_empty() {
                    item.metadata.genres = cleaned;
                    changed = true;
                }
            }

            if !lock_set.contains("studio") && is_empty_opt_str(&item.metadata.studio) {
                if let Some(st) = norm_opt_str(&patch.studio) {
                    item.metadata.studio = Some(st);
                    changed = true;
                }
            }

            if !lock_set.contains("rating") && item.metadata.rating.is_none() {
                if let Some(r) = patch.rating.filter(|r| r.is_finite() && *r >= 0.0) {
                    item.metadata.rating = Some(r);
                    changed = true;
                }
            }

            item.metadata.extra.insert(
                "auto_enrich_attempted_at".to_string(),
                serde_json::json!(patch.attempted_at),
            );
            item.metadata.extra.insert(
                "auto_enrich_status".to_string(),
                serde_json::json!(if patch.matched {
                    "matched"
                } else {
                    "unmatched"
                }),
            );
            if let Some(imdb_id) = norm_opt_str(&patch.imdb_id) {
                item.metadata
                    .extra
                    .insert("imdb_id".to_string(), serde_json::json!(imdb_id));
            }
            if let Some(tvmaze_id) = patch.tvmaze_id {
                item.metadata
                    .extra
                    .insert("tvmaze_id".to_string(), serde_json::json!(tvmaze_id));
            }

            let meta_json =
                serde_json::to_string(&item.metadata).unwrap_or_else(|_| "{}".to_string());
            tx.execute(
                "UPDATE media_items SET release_year = ?1, metadata = ?2 WHERE id = ?3",
                params![item.release_year, meta_json, id],
            )?;

            tx.commit()?;
            Ok(Some((item, changed)))
        })
        .await?
    }

    /// Sets `metadata.extra.poster_rev` so clients re-fetch artwork whose file content changed
    /// in place (poster URLs carry `?v=<poster_rev>` for cache-busting). Returns `false` when
    /// the item does not exist.
    pub async fn set_poster_rev(&self, id: i64, rev: i64) -> Result<bool> {
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let tx = c.transaction()?;
            let current: Option<String> = tx
                .query_row(
                    "SELECT metadata FROM media_items WHERE id = ?1",
                    params![id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(raw) = current else {
                return Ok(false);
            };
            let mut meta: MediaMetadata = serde_json::from_str(&raw).unwrap_or_default();
            meta.extra
                .insert("poster_rev".to_string(), serde_json::json!(rev));
            let meta_json = serde_json::to_string(&meta).unwrap_or_else(|_| "{}".to_string());
            tx.execute(
                "UPDATE media_items SET metadata = ?1 WHERE id = ?2",
                params![meta_json, id],
            )?;
            tx.commit()?;
            Ok(true)
        })
        .await?
    }

    pub async fn delete_by_path<P: AsRef<Path>>(&self, path: P) -> Result<bool> {
        let p = path.as_ref();
        if kadr_core::plugin::is_plugin_path(p) {
            let path_str = p.to_string_lossy().into_owned();
            let conn = self.pool.get().await?;
            return conn
                .interact(move |c| {
                    let rows = c.execute(
                        "DELETE FROM media_items WHERE file_path = ?1",
                        params![path_str],
                    )?;
                    Ok(rows > 0)
                })
                .await?;
        }
        let removed = self.delete_by_path_or_prefix(p).await?;
        Ok(!removed.is_empty())
    }

    pub async fn delete_by_path_or_prefix<P: AsRef<Path>>(
        &self,
        path: P,
    ) -> Result<Vec<(String, PathBuf)>> {
        let raw_path = path.as_ref().to_path_buf();
        if kadr_core::plugin::is_plugin_path(&raw_path) {
            return Ok(Vec::new());
        }
        let resolved_path = resolve_canonical_or_ancestor(&raw_path);
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let mut candidates = Vec::new();
            for p in [&raw_path, &resolved_path] {
                let s = trim_trailing_sep(&p.to_string_lossy());
                if !s.is_empty() && s != "/" && !candidates.contains(&s) {
                    candidates.push(s);
                }
            }
            if candidates.is_empty() {
                return Ok(Vec::new());
            }

            let tx = c.transaction()?;
            let mut matched: Vec<(i64, String, PathBuf)> = Vec::new();
            let mut seen_ids = std::collections::HashSet::new();

            for cand in &candidates {
                let like_prefix = format!("{}/%", escape_sql_like(cand));
                let mut stmt = tx.prepare(
                    "SELECT id, library_id, file_path FROM media_items \
                     WHERE file_path NOT LIKE 'plugin://%' \
                       AND (file_path = ?1 OR file_path LIKE ?2 ESCAPE '\\')",
                )?;
                let rows = stmt.query_map(params![cand, like_prefix], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        PathBuf::from(r.get::<_, String>(2)?),
                    ))
                })?;
                for row in rows {
                    let entry = row?;
                    if seen_ids.insert(entry.0) {
                        matched.push(entry);
                    }
                }
            }

            if matched.is_empty() {
                return Ok(Vec::new());
            }

            let ids: Vec<i64> = matched.iter().map(|(id, _, _)| *id).collect();
            let affected_playlists = collect_playlists_for_items(&tx, &ids)?;
            let mut affected_libs = std::collections::BTreeSet::new();
            let mut deleted_pairs = Vec::with_capacity(matched.len());

            for (id, lib_id, fpath) in matched {
                tx.execute("DELETE FROM media_items WHERE id = ?1", params![id])?;
                affected_libs.insert(lib_id.clone());
                deleted_pairs.push((lib_id, fpath));
            }

            for lib_id in &affected_libs {
                prune_orphaned_shows_in_tx(&tx, lib_id)?;
            }
            recompact_playlists_in_tx(&tx, &affected_playlists)?;

            tx.commit()?;
            Ok(deleted_pairs)
        })
        .await?
    }

    pub async fn prune_missing_for_library(
        &self,
        library_id: &str,
        configured_roots: &[PathBuf],
    ) -> Result<Vec<PathBuf>> {
        if configured_roots
            .iter()
            .any(|p| kadr_core::plugin::is_plugin_path(p))
        {
            return Ok(Vec::new());
        }

        let mut existing_roots = Vec::new();
        let mut missing_roots = Vec::new();
        for root in configured_roots {
            if root.as_os_str().is_empty() {
                continue;
            }
            if root.exists() {
                if !existing_roots.contains(root) {
                    existing_roots.push(root.clone());
                }
                if let Ok(canon) = std::fs::canonicalize(root) {
                    if !existing_roots.contains(&canon) {
                        existing_roots.push(canon);
                    }
                }
            } else {
                if !missing_roots.contains(root) {
                    missing_roots.push(root.clone());
                }
                let resolved = resolve_canonical_or_ancestor(root);
                if !missing_roots.contains(&resolved) {
                    missing_roots.push(resolved);
                }
            }
        }

        let lib_id = library_id.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let tx = c.transaction()?;
            let mut to_delete: Vec<(i64, PathBuf)> = Vec::new();

            {
                let mut stmt = tx.prepare(
                    "SELECT id, item_type, file_name, file_path FROM media_items WHERE library_id = ?1",
                )?;
                let rows = stmt.query_map(params![&lib_id], |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                })?;

                for row in rows {
                    let (id, item_type, file_name, path_str) = row?;
                    if path_str.starts_with("plugin://") {
                        continue;
                    }
                    // Synthetic parent Show containers are reconciled based on remaining episodes below.
                    if item_type == "show" && file_name.is_empty() {
                        continue;
                    }

                    let item_path = Path::new(&path_str);
                    // Safety guard: never wipe items under a root folder that is currently unmounted / missing.
                    if missing_roots.iter().any(|mr| item_path.starts_with(mr)) {
                        continue;
                    }

                    let has_configured_roots =
                        !existing_roots.is_empty() || !missing_roots.is_empty();
                    let outside_configured_roots = has_configured_roots
                        && !existing_roots.iter().any(|er| item_path.starts_with(er))
                        && !missing_roots.iter().any(|mr| item_path.starts_with(mr));

                    if !item_path.exists() || outside_configured_roots {
                        to_delete.push((id, item_path.to_path_buf()));
                    }
                }
            }

            let ids: Vec<i64> = to_delete.iter().map(|(id, _)| *id).collect();
            let affected_playlists = if ids.is_empty() {
                std::collections::BTreeSet::new()
            } else {
                collect_playlists_for_items(&tx, &ids)?
            };

            let mut removed_paths = Vec::with_capacity(to_delete.len());
            for (id, p) in to_delete {
                tx.execute("DELETE FROM media_items WHERE id = ?1", params![id])?;
                removed_paths.push(p);
            }

            let orphan_shows_removed = prune_orphaned_shows_in_tx(&tx, &lib_id)?;
            if !affected_playlists.is_empty() {
                recompact_playlists_in_tx(&tx, &affected_playlists)?;
            }

            if !removed_paths.is_empty() || orphan_shows_removed > 0 {
                tx.commit()?;
            }
            Ok(removed_paths)
        })
        .await?
    }

    pub async fn find_by_path<P: AsRef<Path>>(&self, path: P) -> Result<Option<MediaItem>> {
        let path_str = path.as_ref().to_string_lossy().into_owned();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let sql = format!("SELECT {SELECT_COLUMNS} FROM media_items WHERE file_path = ?1");
            let mut stmt = c.prepare(&sql)?;
            let mut rows = stmt.query(params![path_str])?;
            if let Some(row) = rows.next()? {
                Ok(Some(map_media_item_row(row)?))
            } else {
                Ok(None)
            }
        })
        .await?
    }

    pub async fn find_by_paths(
        &self,
        paths: &[&std::path::Path],
    ) -> Result<std::collections::HashMap<std::path::PathBuf, MediaItem>> {
        if paths.is_empty() {
            return Ok(std::collections::HashMap::new());
        }

        let path_strings: Vec<String> = paths
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();

        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let placeholders = path_strings
                .iter()
                .map(|_| "?")
                .collect::<Vec<_>>()
                .join(", ");
            let sql = format!(
                "SELECT {SELECT_COLUMNS} FROM media_items WHERE file_path IN ({placeholders})"
            );
            let mut stmt = c.prepare(&sql)?;
            let rows =
                stmt.query_map(rusqlite::params_from_iter(path_strings), map_media_item_row)?;
            let mut map = std::collections::HashMap::new();
            for row in rows {
                let item = row?;
                map.insert(item.file_path.clone(), item);
            }
            Ok(map)
        })
        .await?
    }

    pub async fn find_by_id(&self, id: i64) -> Result<Option<MediaItem>> {
        self.get_by_id(id).await
    }

    pub async fn get_by_id(&self, id: i64) -> Result<Option<MediaItem>> {
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let sql = format!("SELECT {SELECT_COLUMNS} FROM media_items WHERE id = ?1");
            let mut stmt = c.prepare(&sql)?;
            let mut rows = stmt.query(params![id])?;
            if let Some(row) = rows.next()? {
                Ok(Some(map_media_item_row(row)?))
            } else {
                Ok(None)
            }
        })
        .await?
    }

    pub async fn get_by_ids(&self, item_ids: &[i64]) -> Result<HashMap<i64, MediaItem>> {
        if item_ids.is_empty() {
            return Ok(HashMap::new());
        }

        let item_ids = item_ids.to_vec();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let placeholders = item_ids.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let sql =
                format!("SELECT {SELECT_COLUMNS} FROM media_items WHERE id IN ({placeholders})");
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(item_ids), map_media_item_row)?;
            let mut map = HashMap::new();
            for row in rows {
                let item = row?;
                if let Some(id) = item.id {
                    map.insert(id, item);
                }
            }
            Ok(map)
        })
        .await?
    }

    pub async fn list_by_library(
        &self,
        library_id: &str,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<MediaItem>> {
        let lib_id = library_id.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let sql = format!(
                "SELECT {SELECT_COLUMNS}
                 FROM media_items
                 WHERE library_id = ?1
                 ORDER BY title ASC
                 LIMIT ?2 OFFSET ?3"
            );
            let mut stmt = c.prepare(&sql)?;

            let rows = stmt.query_map(
                params![lib_id, limit as i64, offset as i64],
                map_media_item_row,
            )?;

            let mut result = Vec::new();
            for row in rows {
                result.push(row?);
            }
            Ok(result)
        })
        .await?
    }

    pub async fn list_all_by_library(&self, library_id: &str) -> Result<Vec<MediaItem>> {
        let lib_id = library_id.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let sql = format!(
                "SELECT {SELECT_COLUMNS}
                 FROM media_items
                 WHERE library_id = ?1
                 ORDER BY id ASC"
            );
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(params![lib_id], map_media_item_row)?;
            let mut result = Vec::new();
            for row in rows {
                result.push(row?);
            }
            Ok(result)
        })
        .await?
    }

    pub async fn count_by_library(&self, library_id: &str) -> Result<usize> {
        let lib_id = library_id.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let count: i64 = c.query_row(
                "SELECT COUNT(*) FROM media_items WHERE library_id = ?1",
                params![lib_id],
                |row| row.get(0),
            )?;
            Ok(count as usize)
        })
        .await?
    }

    pub async fn find_recently_added(
        &self,
        limit: u32,
        unlocked_ids: &[String],
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_recently_added(limit, unlocked_ids)
            .await
    }

    pub async fn find_recently_added_paginated(
        &self,
        library_id: Option<&str>,
        limit: u32,
        offset: u32,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_recently_added_paginated(library_id, limit, offset, unlocked_ids, filters)
            .await
    }

    pub async fn find_recently_added_paginated_for_user(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_recently_added_paginated_for_user(
                library_id,
                user_id,
                limit,
                offset,
                unlocked_ids,
                filters,
            )
            .await
    }

    pub async fn find_recently_added_paginated_for_user_with_access(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_recently_added_paginated_for_user_with_access(
                library_id, user_id, limit, offset, access, filters,
            )
            .await
    }

    pub async fn find_recently_added_paginated_with_count_for_user_with_access(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_recently_added_paginated_with_count_for_user_with_access(
                library_id, user_id, limit, offset, access, filters,
            )
            .await
    }

    pub async fn find_top_rated(
        &self,
        limit: u32,
        unlocked_ids: &[String],
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_top_rated(limit, unlocked_ids)
            .await
    }

    pub async fn find_top_rated_paginated(
        &self,
        library_id: Option<&str>,
        limit: u32,
        offset: u32,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_top_rated_paginated(library_id, limit, offset, unlocked_ids, filters)
            .await
    }

    pub async fn find_top_rated_paginated_for_user(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_top_rated_paginated_for_user(
                library_id,
                user_id,
                limit,
                offset,
                unlocked_ids,
                filters,
            )
            .await
    }

    pub async fn find_top_rated_paginated_for_user_with_access(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_top_rated_paginated_for_user_with_access(
                library_id, user_id, limit, offset, access, filters,
            )
            .await
    }

    pub async fn find_top_rated_paginated_with_count_for_user_with_access(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_top_rated_paginated_with_count_for_user_with_access(
                library_id, user_id, limit, offset, access, filters,
            )
            .await
    }

    pub async fn find_by_genre(
        &self,
        genre: &str,
        limit: u32,
        unlocked_ids: &[String],
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_by_genre(genre, limit, unlocked_ids)
            .await
    }

    pub async fn find_by_genre_paginated(
        &self,
        genre: &str,
        library_id: Option<&str>,
        limit: u32,
        offset: u32,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_by_genre_paginated(genre, library_id, limit, offset, unlocked_ids, filters)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_by_genre_paginated_for_user(
        &self,
        genre: &str,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_by_genre_paginated_for_user(
                genre,
                library_id,
                user_id,
                limit,
                offset,
                unlocked_ids,
                filters,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_by_genre_paginated_for_user_with_access(
        &self,
        genre: &str,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Vec<MediaItem>> {
        self.widget_queries()
            .find_by_genre_paginated_for_user_with_access(
                genre, library_id, user_id, limit, offset, access, filters,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_by_genre_paginated_with_count_for_user_with_access(
        &self,
        genre: &str,
        library_id: Option<&str>,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_by_genre_paginated_with_count_for_user_with_access(
                genre, library_id, user_id, limit, offset, access, filters,
            )
            .await
    }

    pub async fn find_by_library_paginated(
        &self,
        library_id: &str,
        limit: u32,
        offset: u32,
        sort_by: Option<&str>,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_by_library_paginated(library_id, limit, offset, sort_by, unlocked_ids, filters)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_by_library_paginated_for_user(
        &self,
        library_id: &str,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        sort_by: Option<&str>,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_by_library_paginated_for_user(
                library_id,
                user_id,
                limit,
                offset,
                sort_by,
                unlocked_ids,
                filters,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_by_library_paginated_for_user_with_access(
        &self,
        library_id: &str,
        user_id: Option<&str>,
        limit: u32,
        offset: u32,
        sort_by: Option<&str>,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_by_library_paginated_for_user_with_access(
                library_id, user_id, limit, offset, sort_by, access, filters,
            )
            .await
    }

    pub async fn find_by_library(
        &self,
        library_id: &str,
        page: u32,
        page_size: u32,
        unlocked_ids: &[String],
    ) -> Result<(Vec<MediaItem>, u64)> {
        let offset = page.saturating_sub(1) * page_size;
        self.find_by_library_paginated(library_id, page_size, offset, None, unlocked_ids, None)
            .await
    }

    pub async fn find_spotlight_candidate(
        &self,
        library_id: Option<&str>,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Option<MediaItem>> {
        self.widget_queries()
            .find_spotlight_candidate(library_id, unlocked_ids, filters)
            .await
    }

    pub async fn find_spotlight_candidate_for_user(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Option<MediaItem>> {
        self.widget_queries()
            .find_spotlight_candidate_for_user(library_id, user_id, unlocked_ids, filters)
            .await
    }

    pub async fn find_spotlight_candidate_for_user_with_access(
        &self,
        library_id: Option<&str>,
        user_id: Option<&str>,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<Option<MediaItem>> {
        self.widget_queries()
            .find_spotlight_candidate_for_user_with_access(library_id, user_id, access, filters)
            .await
    }

    pub async fn find_spotlight_candidate_default(&self) -> Result<Option<MediaItem>> {
        self.find_spotlight_candidate(None, &[], None).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_custom_paginated(
        &self,
        library_id: Option<&str>,
        user_id: &str,
        limit: u32,
        offset: u32,
        sort: Option<&str>,
        unlocked_ids: &[String],
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_custom_paginated(
                library_id,
                user_id,
                limit,
                offset,
                sort,
                unlocked_ids,
                filters,
            )
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn find_custom_paginated_with_access(
        &self,
        library_id: Option<&str>,
        user_id: &str,
        limit: u32,
        offset: u32,
        sort: Option<&str>,
        access: &LibraryAccessEnvelope,
        filters: Option<&WidgetFilterConfig>,
    ) -> Result<(Vec<MediaItem>, u64)> {
        self.widget_queries()
            .find_custom_paginated_with_access(
                library_id, user_id, limit, offset, sort, access, filters,
            )
            .await
    }

    pub async fn get_catalog_facets(
        &self,
        library_id: Option<&str>,
        unlocked_ids: &[String],
    ) -> Result<CatalogFacets> {
        self.widget_queries()
            .get_catalog_facets(library_id, unlocked_ids)
            .await
    }

    pub async fn get_catalog_facets_with_access(
        &self,
        library_id: Option<&str>,
        access: &LibraryAccessEnvelope,
    ) -> Result<CatalogFacets> {
        self.widget_queries()
            .get_catalog_facets_with_access(library_id, access)
            .await
    }

    pub async fn find_episodes_by_series(&self, series_title: &str) -> Result<Vec<MediaItem>> {
        let title_param = series_title.to_string();
        let prefix_param = format!("{series_title}%");
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let sql = format!(
                "SELECT {SELECT_COLUMNS} FROM media_items \
                 WHERE ( \
                    (json_extract(metadata, '$.series_title') IS NOT NULL AND LOWER(json_extract(metadata, '$.series_title')) = LOWER(?1)) \
                    OR (item_type = 'episode' AND LOWER(title) LIKE LOWER(?2)) \
                 ) \
                 ORDER BY \
                    CAST(COALESCE(json_extract(metadata, '$.season'), json_extract(metadata, '$.season_number'), 0) AS INTEGER) ASC, \
                    CAST(COALESCE(json_extract(metadata, '$.episode'), json_extract(metadata, '$.episode_number'), 0) AS INTEGER) ASC, \
                    title ASC, \
                    id ASC"
            );
            let mut stmt = c.prepare(&sql)?;
            let rows = stmt.query_map(params![title_param, prefix_param], map_media_item_row)?;
            let mut result = Vec::new();
            for row in rows {
                result.push(row?);
            }
            Ok(result)
        }).await?
    }

    pub async fn find_episodes_by_series_with_access(
        &self,
        series_title: &str,
        access: &LibraryAccessEnvelope,
    ) -> Result<Vec<MediaItem>> {
        let title_param = series_title.to_string();
        let prefix_param = format!("{series_title}%");
        let access_owned = access.clone();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let (access_sql, access_params) =
                crate::repos::widget_queries::library_access_clause(&access_owned, false);
            let mut sql_params = Vec::with_capacity(2 + access_params.len());
            sql_params.push(rusqlite::types::Value::Text(title_param));
            sql_params.push(rusqlite::types::Value::Text(prefix_param));
            sql_params.extend(access_params);

            let sql = format!(
                "SELECT {} FROM media_items m \
                 JOIN libraries l ON m.library_id = l.id \
                 WHERE ( \
                    (json_extract(m.metadata, '$.series_title') IS NOT NULL AND LOWER(json_extract(m.metadata, '$.series_title')) = LOWER(?)) \
                    OR (m.item_type = 'episode' AND LOWER(m.title) LIKE LOWER(?)) \
                 ) AND {access_sql} \
                 ORDER BY \
                    CAST(COALESCE(json_extract(m.metadata, '$.season'), json_extract(m.metadata, '$.season_number'), 0) AS INTEGER) ASC, \
                    CAST(COALESCE(json_extract(m.metadata, '$.episode'), json_extract(m.metadata, '$.episode_number'), 0) AS INTEGER) ASC, \
                    m.title ASC, \
                    m.id ASC",
                crate::repos::widget_queries::SELECT_JOINED_COLUMNS
            );
            let mut stmt = c.prepare(&sql)?;
            let rows =
                stmt.query_map(rusqlite::params_from_iter(sql_params), map_media_item_row)?;
            let mut result = Vec::new();
            for row in rows {
                result.push(row?);
            }
            Ok(result)
        })
        .await?
    }

    pub async fn find_show_by_title(
        &self,
        library_id: &str,
        title: &str,
    ) -> Result<Option<MediaItem>> {
        let library_id = library_id.to_string();
        let title = title.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let sql = format!(
                "SELECT {SELECT_COLUMNS} FROM media_items \
                 WHERE library_id = ?1 AND item_type = 'show' AND LOWER(title) = LOWER(?2) \
                 LIMIT 1"
            );
            let mut stmt = c.prepare(&sql)?;
            let mut rows = stmt.query(params![library_id, title])?;
            if let Some(row) = rows.next()? {
                Ok(Some(map_media_item_row(row)?))
            } else {
                Ok(None)
            }
        })
        .await?
    }

    pub async fn list_cache_references(&self) -> Result<Vec<MediaCacheRef>> {
        let conn = self.pool.get().await?;
        conn.interact(|c| {
            let mut stmt = c.prepare(
                "SELECT id, library_id, item_type, file_path, duration_seconds,
                        video_codec, container,
                        json_extract(metadata, '$.poster_path'),
                        json_extract(metadata, '$.backdrop_path')
                 FROM media_items
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map([], |row| {
                let item_type_str: String = row.get(2)?;
                let item_type: MediaType = serde_json::from_str(&format!("\"{item_type_str}\""))
                    .unwrap_or(MediaType::Unknown);
                let file_path_str: String = row.get(3)?;
                Ok(MediaCacheRef {
                    id: row.get(0)?,
                    library_id: row.get(1)?,
                    item_type,
                    file_path: PathBuf::from(file_path_str),
                    duration_seconds: row.get(4)?,
                    video_codec: row.get(5)?,
                    container: row.get(6)?,
                    poster_path: row.get(7)?,
                    backdrop_path: row.get(8)?,
                })
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?
    }

    pub async fn clear_missing_artwork_slots(
        &self,
        item_id: i64,
        clear_poster: bool,
        clear_backdrop: bool,
    ) -> Result<bool> {
        if !clear_poster && !clear_backdrop {
            return Ok(false);
        }
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let existing_raw: Option<String> = c
                .query_row(
                    "SELECT metadata FROM media_items WHERE id = ?1",
                    params![item_id],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(raw) = existing_raw else {
                return Ok(false);
            };
            let mut meta: MediaMetadata = serde_json::from_str(&raw).unwrap_or_default();
            let mut changed = false;
            if clear_poster && meta.poster_path.is_some() {
                meta.poster_path = None;
                meta.extra.remove("poster_source");
                meta.extra.remove("poster_rev");
                changed = true;
            }
            if clear_backdrop && meta.backdrop_path.is_some() {
                meta.backdrop_path = None;
                changed = true;
            }
            if !changed {
                return Ok(false);
            }
            let json_str = serde_json::to_string(&meta)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            let rows = c.execute(
                "UPDATE media_items SET metadata = ?1 WHERE id = ?2",
                params![json_str, item_id],
            )?;
            Ok(rows > 0)
        })
        .await?
    }

    /// Deduplicates media items in storage that point to the same physical file on disk (via symlinks, hardlinks, or alias paths).
    /// Preserves user playback states, playlist items, and user favorites by migrating them to the canonical item.
    pub async fn deduplicate_media_items(&self) -> Result<usize> {
        let conn = self.pool.get().await?;
        conn.interact(|c| {
            let (duplicates_to_delete, updates) = {
                let mut stmt = c.prepare("SELECT id, library_id, file_path FROM media_items ORDER BY id ASC")?;
                let rows = stmt.query_map([], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })?;

                let mut seen_canonical: std::collections::HashMap<std::path::PathBuf, i64> =
                    std::collections::HashMap::new();
                let mut duplicates: Vec<(i64, i64)> = Vec::new();
                let mut updates: Vec<(i64, String)> = Vec::new();

                for r in rows {
                    let (id, _lib_id, path_str) = r?;
                    let path = std::path::Path::new(&path_str);
                    let canon = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                    let canon_str = canon.to_string_lossy().to_string();

                    if let Some(&keep_id) = seen_canonical.get(&canon) {
                        duplicates.push((id, keep_id));
                    } else {
                        seen_canonical.insert(canon, id);
                        if canon_str != path_str {
                            updates.push((id, canon_str));
                        }
                    }
                }
                (duplicates, updates)
            };

            if duplicates_to_delete.is_empty() && updates.is_empty() {
                return Ok(0);
            }

            let tx = c.transaction()?;
            let mut affected_playlists = std::collections::BTreeSet::new();
            for (del_id, keep_id) in &duplicates_to_delete {
                {
                    let mut pl_stmt = tx.prepare(
                        "SELECT playlist_id FROM playlist_items WHERE media_item_id = ?1",
                    )?;
                    let pl_rows = pl_stmt.query_map(rusqlite::params![del_id], |r| {
                        r.get::<_, String>(0)
                    })?;
                    for pl_id in pl_rows {
                        affected_playlists.insert(pl_id?);
                    }
                }
                tx.execute(
                    "UPDATE OR IGNORE playlist_items SET media_item_id = ?1 WHERE media_item_id = ?2",
                    rusqlite::params![keep_id, del_id],
                )?;
                tx.execute(
                    "DELETE FROM playlist_items WHERE media_item_id = ?1",
                    rusqlite::params![del_id],
                )?;

                let _ = tx.execute(
                    "UPDATE OR IGNORE user_playback_states SET media_item_id = ?1 WHERE media_item_id = ?2",
                    rusqlite::params![keep_id, del_id],
                );
                let _ = tx.execute(
                    "DELETE FROM user_playback_states WHERE media_item_id = ?1",
                    rusqlite::params![del_id],
                );
                tx.execute(
                    "UPDATE user_favorites \
                     SET favorited_at = MIN(favorited_at, ( \
                         SELECT del_uf.favorited_at FROM user_favorites del_uf \
                         WHERE del_uf.user_id = user_favorites.user_id AND del_uf.media_item_id = ?2 \
                     )) \
                     WHERE media_item_id = ?1 \
                       AND EXISTS ( \
                           SELECT 1 FROM user_favorites del_uf \
                           WHERE del_uf.user_id = user_favorites.user_id AND del_uf.media_item_id = ?2 \
                       )",
                    rusqlite::params![keep_id, del_id],
                )?;
                tx.execute(
                    "UPDATE OR IGNORE user_favorites SET media_item_id = ?1 WHERE media_item_id = ?2",
                    rusqlite::params![keep_id, del_id],
                )?;
                tx.execute(
                    "DELETE FROM user_favorites WHERE media_item_id = ?1",
                    rusqlite::params![del_id],
                )?;
                let _ = tx.execute(
                    "DELETE FROM media_subtitles WHERE media_item_id = ?1",
                    rusqlite::params![del_id],
                );
                tx.execute(
                    "DELETE FROM media_items WHERE id = ?1",
                    rusqlite::params![del_id],
                )?;
            }

            for pl_id in affected_playlists {
                let ordered_ids: Vec<i64> = {
                    let mut stmt = tx.prepare(
                        "SELECT media_item_id FROM playlist_items \
                         WHERE playlist_id = ?1 ORDER BY position ASC, added_at ASC",
                    )?;
                    let rows = stmt.query_map(rusqlite::params![&pl_id], |r| r.get::<_, i64>(0))?;
                    let mut ids = Vec::new();
                    for r in rows {
                        ids.push(r?);
                    }
                    ids
                };
                for (idx, media_id) in ordered_ids.into_iter().enumerate() {
                    tx.execute(
                        "UPDATE playlist_items SET position = ?1 WHERE playlist_id = ?2 AND media_item_id = ?3",
                        rusqlite::params![idx as i64, &pl_id, media_id],
                    )?;
                }
            }

            for (id, canon_str) in updates {
                let _ = tx.execute(
                    "UPDATE OR IGNORE media_items SET file_path = ?1 WHERE id = ?2",
                    rusqlite::params![canon_str, id],
                );
            }

            tx.commit()?;
            Ok(duplicates_to_delete.len())
        })
        .await?
    }
}

pub(crate) const SELECT_COLUMNS: &str =
    "id, library_id, item_type, title, original_title, release_year, \
 duration_seconds, added_at, file_path, file_name, file_size, \
 resolution, video_codec, audio_codec, audio_channels, container, metadata, locked_fields, audio_tracks_json";

pub(crate) fn map_media_item_row(row: &rusqlite::Row) -> rusqlite::Result<MediaItem> {
    let id: i64 = row.get(0)?;
    let library_id: String = row.get(1)?;
    let item_type_str: String = row.get(2)?;
    let title: String = row.get(3)?;
    let original_title: Option<String> = row.get(4)?;
    let release_year: Option<i32> = row.get(5)?;
    let duration_seconds: i64 = row.get(6)?;
    let added_at: i64 = row.get(7)?;
    let file_path: String = row.get(8)?;
    let file_name: String = row.get(9)?;
    let file_size: i64 = row.get(10)?;
    let resolution: Option<String> = row.get(11)?;
    let video_codec: Option<String> = row.get(12)?;
    let audio_codec: Option<String> = row.get(13)?;
    let audio_channels: Option<u8> = row.get(14)?;
    let container: Option<String> = row.get(15)?;
    let metadata_str: String = row.get(16)?;
    let locked_fields: Vec<String> = row
        .get::<_, String>("locked_fields")
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
        .unwrap_or_default();
    let audio_tracks: Vec<AudioStreamInfo> = row
        .get::<_, Option<String>>("audio_tracks_json")
        .ok()
        .flatten()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();

    let item_type: MediaType =
        serde_json::from_str(&format!("\"{}\"", item_type_str)).unwrap_or(MediaType::Unknown);
    let metadata: MediaMetadata = serde_json::from_str(&metadata_str).unwrap_or_default();

    Ok(MediaItem {
        id: Some(id),
        library_id,
        item_type,
        title,
        original_title,
        release_year,
        added_at,
        file_path: PathBuf::from(file_path),
        file_name,
        file_size: file_size as u64,
        technical: TechnicalInfo {
            duration_seconds,
            resolution,
            video_codec,
            audio_codec,
            audio_channels,
            container,
            audio_tracks,
        },
        metadata,
        locked_fields,
    })
}

fn trim_trailing_sep(s: &str) -> String {
    if s == "/" {
        return "/".to_string();
    }
    s.trim_end_matches(['/', '\\']).to_string()
}

fn escape_sql_like(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

pub fn resolve_canonical_or_ancestor(path: &Path) -> PathBuf {
    if let Ok(canon) = std::fs::canonicalize(path) {
        return canon;
    }
    for ancestor in path.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() {
            break;
        }
        if let Ok(canon_anc) = std::fs::canonicalize(ancestor) {
            if let Ok(rel) = path.strip_prefix(ancestor) {
                return canon_anc.join(rel);
            }
        }
    }
    path.to_path_buf()
}

fn collect_playlists_for_items(
    tx: &rusqlite::Transaction<'_>,
    media_ids: &[i64],
) -> rusqlite::Result<std::collections::BTreeSet<String>> {
    let mut affected = std::collections::BTreeSet::new();
    let mut stmt =
        tx.prepare("SELECT DISTINCT playlist_id FROM playlist_items WHERE media_item_id = ?1")?;
    for &id in media_ids {
        let rows = stmt.query_map(params![id], |r| r.get::<_, String>(0))?;
        for r in rows {
            affected.insert(r?);
        }
    }
    Ok(affected)
}

fn recompact_playlists_in_tx(
    tx: &rusqlite::Transaction<'_>,
    playlist_ids: &std::collections::BTreeSet<String>,
) -> rusqlite::Result<()> {
    for pl_id in playlist_ids {
        let ordered_ids: Vec<i64> = {
            let mut stmt = tx.prepare(
                "SELECT media_item_id FROM playlist_items \
                 WHERE playlist_id = ?1 ORDER BY position ASC, added_at ASC",
            )?;
            let rows = stmt.query_map(params![pl_id], |r| r.get::<_, i64>(0))?;
            let mut ids = Vec::new();
            for r in rows {
                ids.push(r?);
            }
            ids
        };
        for (idx, media_id) in ordered_ids.into_iter().enumerate() {
            tx.execute(
                "UPDATE playlist_items SET position = ?1 WHERE playlist_id = ?2 AND media_item_id = ?3",
                params![idx as i64, pl_id, media_id],
            )?;
        }
    }
    Ok(())
}

fn prune_orphaned_shows_in_tx(
    tx: &rusqlite::Transaction<'_>,
    library_id: &str,
) -> rusqlite::Result<usize> {
    let orphan_show_ids: Vec<i64> = {
        let mut stmt = tx.prepare(
            "SELECT s.id FROM media_items s \
             WHERE s.library_id = ?1 \
               AND s.item_type = 'show' \
               AND s.file_name = '' \
               AND s.file_path NOT LIKE 'plugin://%' \
               AND NOT EXISTS ( \
                   SELECT 1 FROM media_items ep \
                   WHERE ep.library_id = s.library_id \
                     AND ep.id != s.id \
                     AND ( \
                         (json_extract(ep.metadata, '$.series_title') IS NOT NULL \
                          AND LOWER(json_extract(ep.metadata, '$.series_title')) = LOWER(s.title)) \
                         OR (ep.item_type = 'episode' AND LOWER(ep.title) LIKE LOWER(s.title) || '%') \
                     ) \
               )",
        )?;
        let rows = stmt.query_map(params![library_id], |r| r.get::<_, i64>(0))?;
        let mut ids = Vec::new();
        for r in rows {
            ids.push(r?);
        }
        ids
    };

    if orphan_show_ids.is_empty() {
        return Ok(0);
    }

    let affected_playlists = collect_playlists_for_items(tx, &orphan_show_ids)?;
    let count = orphan_show_ids.len();
    for id in orphan_show_ids {
        tx.execute("DELETE FROM media_items WHERE id = ?1", params![id])?;
    }
    if !affected_playlists.is_empty() {
        recompact_playlists_in_tx(tx, &affected_playlists)?;
    }
    Ok(count)
}
