use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use kadr_core::models::{MediaItem, MediaMetadata, TechnicalInfo};
use kadr_core::subtitles::SubtitleSource;
use kadr_ingest::thumbnail::ThumbnailExtractor;
use serde::{Deserialize, Serialize};

use crate::maintenance::{MaintenanceError, MaintenanceService};
use crate::storyboard::has_video_stream;

/// Grace window protecting in-flight `.tmp` files across `ffmpeg` and HTTP downloads.
pub const TMP_GRACE_DURATION: Duration = Duration::from_secs(600); // 10 minutes

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CategoryStorageUsage {
    pub bytes: u64,
    pub file_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorageBreakdown {
    pub database_bytes: u64,
    pub backups_bytes: u64,
    pub total_cache_bytes: u64,
    pub thumbnails: CategoryStorageUsage,
    pub artwork: CategoryStorageUsage,
    pub storyboards: CategoryStorageUsage,
    pub subtitles: CategoryStorageUsage,
    pub subtitles_cache: CategoryStorageUsage,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheGcCategoryStats {
    pub orphan_files: usize,
    pub reclaimed_bytes: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheGcReport {
    pub dry_run: bool,
    pub total_orphan_files: usize,
    pub total_reclaimed_bytes: u64,
    pub dangling_db_rows_cleaned: usize,
    pub thumbnails: CacheGcCategoryStats,
    pub artwork: CacheGcCategoryStats,
    pub storyboards: CacheGcCategoryStats,
    pub subtitles: CacheGcCategoryStats,
    pub subtitles_cache: CacheGcCategoryStats,
}

fn normalize_path_key(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn is_tmp_filename(name: &str) -> bool {
    name.starts_with(".tmp.")
        || name.starts_with(".tmp-")
        || name.ends_with(".tmp")
        || name.contains(".vtt.tmp.")
        || name.contains(".utf8_input.")
        || name.contains(".jpg.tmp.")
        || name.contains(".json.tmp.")
}

fn is_within_tmp_grace(meta: &std::fs::Metadata, now: SystemTime) -> bool {
    meta.modified()
        .ok()
        .and_then(|mtime| now.duration_since(mtime).ok())
        .map(|age| age < TMP_GRACE_DURATION)
        .unwrap_or(true)
}

fn walk_dir_usage(dir: &Path, skip_hidden_tmp: bool) -> CategoryStorageUsage {
    if !dir.is_dir() {
        return CategoryStorageUsage::default();
    }
    let mut usage = CategoryStorageUsage::default();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if ft.is_dir() {
                stack.push(entry.path());
            } else if ft.is_file() {
                if skip_hidden_tmp && (name.starts_with('.') || is_tmp_filename(&name)) {
                    continue;
                }
                if let Ok(meta) = entry.metadata() {
                    usage.bytes = usage.bytes.saturating_add(meta.len());
                    usage.file_count += 1;
                }
            }
        }
    }
    usage
}

fn collect_all_files_recursive(dir: &Path) -> Vec<(PathBuf, u64)> {
    let mut out = Vec::new();
    if !dir.is_dir() {
        return out;
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&current) else {
            continue;
        };
        for entry in rd.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_symlink() {
                continue;
            }
            let p = entry.path();
            if ft.is_dir() {
                stack.push(p);
            } else if ft.is_file() {
                let len = entry.metadata().map(|m| m.len()).unwrap_or(0);
                out.push((p, len));
            }
        }
    }
    out
}

fn prune_empty_subdirs(root: &Path) {
    if !root.is_dir() {
        return;
    }
    let Ok(rd) = std::fs::read_dir(root) else {
        return;
    };
    for entry in rd.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            let sub = entry.path();
            prune_empty_subdirs(&sub);
            let _ = std::fs::remove_dir(&sub);
        }
    }
}

pub fn compute_storage_breakdown_sync(data_dir: &Path, db_path: &Path) -> StorageBreakdown {
    let mut database_bytes = 0u64;
    for candidate in [
        db_path.to_path_buf(),
        PathBuf::from(format!("{}-wal", db_path.display())),
        PathBuf::from(format!("{}-shm", db_path.display())),
    ] {
        if let Ok(meta) = std::fs::metadata(&candidate) {
            if meta.is_file() {
                database_bytes = database_bytes.saturating_add(meta.len());
            }
        }
    }

    let backups_usage = walk_dir_usage(&data_dir.join("backups"), true);
    let thumbnails = walk_dir_usage(&data_dir.join("thumbnails"), true);
    let artwork = walk_dir_usage(&data_dir.join("artwork"), true);
    let storyboards = walk_dir_usage(&data_dir.join("storyboards"), true);
    let subtitles = walk_dir_usage(&data_dir.join("subtitles"), true);
    let subtitles_cache = walk_dir_usage(&data_dir.join("subtitles_cache"), true);

    let total_cache_bytes = thumbnails
        .bytes
        .saturating_add(artwork.bytes)
        .saturating_add(storyboards.bytes)
        .saturating_add(subtitles.bytes)
        .saturating_add(subtitles_cache.bytes);

    StorageBreakdown {
        database_bytes,
        backups_bytes: backups_usage.bytes,
        total_cache_bytes,
        thumbnails,
        artwork,
        storyboards,
        subtitles,
        subtitles_cache,
    }
}

impl MaintenanceService {
    pub async fn storage_breakdown(&self) -> StorageBreakdown {
        let (data_dir, db_path) = {
            let cfg = self.config.read().await;
            (
                cfg.server.data_dir.clone(),
                cfg.storage.database_path.clone(),
            )
        };
        tokio::task::spawn_blocking(move || compute_storage_breakdown_sync(&data_dir, &db_path))
            .await
            .unwrap_or_default()
    }

    pub(crate) async fn run_cache_gc_unlocked(
        &self,
        dry_run: bool,
    ) -> Result<CacheGcReport, MaintenanceError> {
        let data_dir = self.data_dir().await;
        let media_refs = self.media_repo.list_cache_references().await?;
        let subtitle_tracks = self.subtitle_repo.list_all().await?;

        let thumbs_dir = data_dir.join("thumbnails");
        let artwork_dir = data_dir.join("artwork");
        let storyboards_dir = self.storyboard_service.cache_root().to_path_buf();
        let subtitles_dir = self.subtitle_service.data_dir().join("subtitles");
        let subtitles_cache_dir = self.subtitle_service.cache_dir().to_path_buf();

        let thumb_extractor = ThumbnailExtractor::new(thumbs_dir.clone());
        let mut referenced_thumb_paths: HashSet<PathBuf> = HashSet::new();
        let mut referenced_artwork_paths: HashSet<PathBuf> = HashSet::new();
        // path_hash -> Option<current_source_hash> (None means media file offline: keep all source_hashes!)
        let mut active_storyboard_items: HashMap<String, Option<String>> = HashMap::new();

        for item in &media_refs {
            // Expected thumbnail path from raw and canonical media file_path
            referenced_thumb_paths.insert(normalize_path_key(
                &thumb_extractor.cache_path(&item.file_path),
            ));
            if let Ok(canon_media) = tokio::fs::canonicalize(&item.file_path).await {
                referenced_thumb_paths.insert(normalize_path_key(
                    &thumb_extractor.cache_path(&canon_media),
                ));
            }

            if let Some(ref poster) = item.poster_path {
                let p = Path::new(poster);
                referenced_thumb_paths.insert(normalize_path_key(p));
                referenced_artwork_paths.insert(normalize_path_key(p));
            }
            if let Some(ref backdrop) = item.backdrop_path {
                referenced_artwork_paths.insert(normalize_path_key(Path::new(backdrop)));
            }

            // Storyboard eligibility using the exact same `has_video_stream` check
            let probe_stub = MediaItem {
                id: Some(item.id),
                library_id: item.library_id.clone(),
                item_type: item.item_type,
                title: String::new(),
                original_title: None,
                release_year: None,
                file_path: item.file_path.clone(),
                file_name: String::new(),
                file_size: 0,
                added_at: 0,
                technical: TechnicalInfo {
                    duration_seconds: item.duration_seconds,
                    video_codec: item.video_codec.clone(),
                    container: item.container.clone(),
                    ..Default::default()
                },
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            };
            if has_video_stream(&probe_stub) {
                let (path_hashes, current_source_hash) = self
                    .storyboard_service
                    .expected_cache_hashes(&item.file_path, item.duration_seconds)
                    .await;
                for ph in path_hashes {
                    active_storyboard_items
                        .entry(ph)
                        .and_modify(|existing| {
                            // If any item variant is offline (None), stay conservative (None)
                            if current_source_hash.is_none() {
                                *existing = None;
                            }
                        })
                        .or_insert_with(|| current_source_hash.clone());
                }
            }
        }

        let mut referenced_downloaded_sub_paths: HashSet<PathBuf> = HashSet::new();
        let mut active_subtitle_ids: HashSet<i64> = HashSet::new();
        for track in &subtitle_tracks {
            active_subtitle_ids.insert(track.id);
            if track.source == SubtitleSource::Downloaded {
                if let Some(ref fp) = track.file_path {
                    referenced_downloaded_sub_paths.insert(normalize_path_key(Path::new(fp)));
                }
            }
        }

        let sb_svc = self.storyboard_service.clone();
        let thumbs_dir_worker = thumbs_dir.clone();
        let artwork_dir_worker = artwork_dir.clone();
        let mut report = tokio::task::spawn_blocking(move || -> CacheGcReport {
            let now = SystemTime::now();
            let mut rep = CacheGcReport {
                dry_run,
                ..Default::default()
            };

            let maybe_delete_file = |path: &Path, len: u64, stats: &mut CacheGcCategoryStats| {
                if dry_run || std::fs::remove_file(path).is_ok() {
                    stats.orphan_files += 1;
                    stats.reclaimed_bytes = stats.reclaimed_bytes.saturating_add(len);
                }
            };

            // 1. Thumbnails (<data_dir>/thumbnails/)
            if let Ok(rd) = std::fs::read_dir(&thumbs_dir_worker) {
                for entry in rd.flatten() {
                    let Ok(ft) = entry.file_type() else { continue };
                    if !ft.is_file() || ft.is_symlink() {
                        continue;
                    }
                    let Ok(meta) = entry.metadata() else { continue };
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let path = entry.path();
                    if is_tmp_filename(&name) {
                        if !is_within_tmp_grace(&meta, now) {
                            maybe_delete_file(&path, meta.len(), &mut rep.thumbnails);
                        }
                        continue;
                    }
                    if !referenced_thumb_paths.contains(&normalize_path_key(&path)) {
                        maybe_delete_file(&path, meta.len(), &mut rep.thumbnails);
                    }
                }
            }

            // 2. Artwork (<data_dir>/artwork/)
            if let Ok(rd) = std::fs::read_dir(&artwork_dir_worker) {
                for entry in rd.flatten() {
                    let Ok(ft) = entry.file_type() else { continue };
                    if !ft.is_file() || ft.is_symlink() {
                        continue;
                    }
                    let Ok(meta) = entry.metadata() else { continue };
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let path = entry.path();
                    if is_tmp_filename(&name) || name.starts_with('.') {
                        if is_tmp_filename(&name) && !is_within_tmp_grace(&meta, now) {
                            maybe_delete_file(&path, meta.len(), &mut rep.artwork);
                        }
                        continue;
                    }
                    if !referenced_artwork_paths.contains(&normalize_path_key(&path)) {
                        maybe_delete_file(&path, meta.len(), &mut rep.artwork);
                    }
                }
            }

            // 3. Storyboards (<data_dir>/storyboards/{items,frames}/)
            let items_root = storyboards_dir.join("items");
            if let Ok(rd) = std::fs::read_dir(&items_root) {
                for ph_entry in rd.flatten() {
                    let Ok(ft) = ph_entry.file_type() else {
                        continue;
                    };
                    if !ft.is_dir() || ft.is_symlink() {
                        continue;
                    }
                    let path_hash = ph_entry.file_name().to_string_lossy().into_owned();
                    let ph_dir = ph_entry.path();
                    match active_storyboard_items.get(&path_hash) {
                        None => {
                            // Media item no longer exists -> every file in items/<path_hash> is orphaned
                            for (f_path, len) in collect_all_files_recursive(&ph_dir) {
                                maybe_delete_file(&f_path, len, &mut rep.storyboards);
                            }
                            if !dry_run {
                                let _ = std::fs::remove_dir_all(&ph_dir);
                            }
                        }
                        Some(None) => {
                            // Media file temporarily offline/unmounted -> preserve all source_hashes!
                        }
                        Some(Some(expected_source_hash)) => {
                            if let Ok(sh_rd) = std::fs::read_dir(&ph_dir) {
                                for sh_entry in sh_rd.flatten() {
                                    let Ok(sh_ft) = sh_entry.file_type() else {
                                        continue;
                                    };
                                    if sh_ft.is_symlink() {
                                        continue;
                                    }
                                    let sh_name =
                                        sh_entry.file_name().to_string_lossy().into_owned();
                                    let sh_path = sh_entry.path();
                                    if sh_ft.is_dir() {
                                        if sh_name.starts_with(".tmp.") {
                                            let in_flight = sh_name
                                                .rsplit('.')
                                                .next()
                                                .is_some_and(|sh| sb_svc.is_source_in_flight(sh));
                                            if let Ok(m) = sh_entry.metadata() {
                                                if !in_flight && !is_within_tmp_grace(&m, now) {
                                                    for (f_path, len) in
                                                        collect_all_files_recursive(&sh_path)
                                                    {
                                                        maybe_delete_file(
                                                            &f_path,
                                                            len,
                                                            &mut rep.storyboards,
                                                        );
                                                    }
                                                    if !dry_run {
                                                        let _ = std::fs::remove_dir_all(&sh_path);
                                                    }
                                                }
                                            }
                                        } else if &sh_name == expected_source_hash
                                            || sb_svc.is_source_in_flight(&sh_name)
                                        {
                                            // Keep active source_hash dir, clean only expired .tmp files inside
                                            if let Ok(inner_rd) = std::fs::read_dir(&sh_path) {
                                                for inner in inner_rd.flatten() {
                                                    let inner_name = inner
                                                        .file_name()
                                                        .to_string_lossy()
                                                        .into_owned();
                                                    if is_tmp_filename(&inner_name) {
                                                        if let Ok(m) = inner.metadata() {
                                                            if m.is_file()
                                                                && !is_within_tmp_grace(&m, now)
                                                            {
                                                                maybe_delete_file(
                                                                    &inner.path(),
                                                                    m.len(),
                                                                    &mut rep.storyboards,
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        } else {
                                            // Superseded source_hash from prior mtime/size
                                            for (f_path, len) in
                                                collect_all_files_recursive(&sh_path)
                                            {
                                                maybe_delete_file(
                                                    &f_path,
                                                    len,
                                                    &mut rep.storyboards,
                                                );
                                            }
                                            if !dry_run {
                                                let _ = std::fs::remove_dir_all(&sh_path);
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }

            let frames_root = storyboards_dir.join("frames");
            if let Ok(rd) = std::fs::read_dir(&frames_root) {
                for ph_entry in rd.flatten() {
                    let Ok(ft) = ph_entry.file_type() else {
                        continue;
                    };
                    if !ft.is_dir() || ft.is_symlink() {
                        continue;
                    }
                    let path_hash = ph_entry.file_name().to_string_lossy().into_owned();
                    let ph_dir = ph_entry.path();
                    if !active_storyboard_items.contains_key(&path_hash) {
                        for (f_path, len) in collect_all_files_recursive(&ph_dir) {
                            maybe_delete_file(&f_path, len, &mut rep.storyboards);
                        }
                        if !dry_run {
                            let _ = std::fs::remove_dir_all(&ph_dir);
                        }
                    } else if let Ok(inner_rd) = std::fs::read_dir(&ph_dir) {
                        for inner in inner_rd.flatten() {
                            let inner_name = inner.file_name().to_string_lossy().into_owned();
                            if is_tmp_filename(&inner_name) {
                                if let Ok(m) = inner.metadata() {
                                    if m.is_file() && !is_within_tmp_grace(&m, now) {
                                        maybe_delete_file(
                                            &inner.path(),
                                            m.len(),
                                            &mut rep.storyboards,
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }

            // 4. Downloaded Subtitles (<data_dir>/subtitles/<item_id>/*)
            for (f_path, len) in collect_all_files_recursive(&subtitles_dir) {
                let name = f_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                if is_tmp_filename(name) {
                    if let Ok(m) = std::fs::metadata(&f_path) {
                        if !is_within_tmp_grace(&m, now) {
                            maybe_delete_file(&f_path, len, &mut rep.subtitles);
                        }
                    }
                    continue;
                }
                if !referenced_downloaded_sub_paths.contains(&normalize_path_key(&f_path)) {
                    maybe_delete_file(&f_path, len, &mut rep.subtitles);
                }
            }
            if !dry_run {
                prune_empty_subdirs(&subtitles_dir);
            }

            // 5. Subtitle WebVTT Cache (<data_dir>/subtitles_cache/)
            if let Ok(rd) = std::fs::read_dir(&subtitles_cache_dir) {
                for entry in rd.flatten() {
                    let Ok(ft) = entry.file_type() else { continue };
                    if !ft.is_file() || ft.is_symlink() {
                        continue;
                    }
                    let Ok(meta) = entry.metadata() else { continue };
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name == ".charset_v2" {
                        continue;
                    }
                    let path = entry.path();
                    if is_tmp_filename(&name) {
                        if !is_within_tmp_grace(&meta, now) {
                            maybe_delete_file(&path, meta.len(), &mut rep.subtitles_cache);
                        }
                        continue;
                    }
                    let keep = name
                        .strip_suffix(".vtt")
                        .and_then(|id_str| id_str.parse::<i64>().ok())
                        .is_some_and(|sub_id| active_subtitle_ids.contains(&sub_id));
                    if !keep {
                        maybe_delete_file(&path, meta.len(), &mut rep.subtitles_cache);
                    }
                }
            }

            rep.total_orphan_files = rep.thumbnails.orphan_files
                + rep.artwork.orphan_files
                + rep.storyboards.orphan_files
                + rep.subtitles.orphan_files
                + rep.subtitles_cache.orphan_files;
            rep.total_reclaimed_bytes = rep
                .thumbnails
                .reclaimed_bytes
                .saturating_add(rep.artwork.reclaimed_bytes)
                .saturating_add(rep.storyboards.reclaimed_bytes)
                .saturating_add(rep.subtitles.reclaimed_bytes)
                .saturating_add(rep.subtitles_cache.reclaimed_bytes);

            rep
        })
        .await
        .map_err(|e| MaintenanceError::Internal(format!("Cache GC worker panicked: {e}")))?;

        // Count or clean dangling DB pointers to missing managed files
        if dry_run {
            let mut dangling = 0usize;
            for track in &subtitle_tracks {
                if track.source == SubtitleSource::Downloaded {
                    let exists = track
                        .file_path
                        .as_deref()
                        .map(|p| Path::new(p).is_file())
                        .unwrap_or(false);
                    if !exists {
                        dangling += 1;
                    }
                }
            }
            let canon_artwork = normalize_path_key(&artwork_dir);
            let canon_thumbs = normalize_path_key(&thumbs_dir);
            for item in &media_refs {
                let missing_poster = item.poster_path.as_deref().is_some_and(|raw| {
                    let p = Path::new(raw);
                    (p.starts_with(&artwork_dir)
                        || p.starts_with(&canon_artwork)
                        || p.starts_with(&thumbs_dir)
                        || p.starts_with(&canon_thumbs))
                        && !p.is_file()
                });
                let missing_backdrop = item.backdrop_path.as_deref().is_some_and(|raw| {
                    let p = Path::new(raw);
                    (p.starts_with(&artwork_dir)
                        || p.starts_with(&canon_artwork)
                        || p.starts_with(&thumbs_dir)
                        || p.starts_with(&canon_thumbs))
                        && !p.is_file()
                });
                if missing_poster || missing_backdrop {
                    dangling += 1;
                }
            }
            report.dangling_db_rows_cleaned = dangling;
        } else {
            let (subs, art) = self.reconcile_dangling_db_files(&data_dir).await;
            report.dangling_db_rows_cleaned = subs + art;
        }

        Ok(report)
    }
}
