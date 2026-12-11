# Online SQLite Backup/Restore & Orphan Cache Garbage Collection Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver `v0.7` Part 1 by adding zero-downtime `VACUUM INTO` SQLite vault snapshots, validated live in-process `rusqlite::backup::Backup` database restores (from vault or browser `.db` upload) with safety pre-restore snapshots and full in-memory state re-hydration, scheduled backup retention, 5-category orphan cache garbage collection (`thumbnails`, `artwork`, `storyboards`, `subtitles`, `subtitles_cache`), and an integrated `<MaintenancePanel />` inside `Administration > Server Config`.

**Architecture:** Enable `rusqlite`'s built-in `"backup"` feature in `kadr-storage` and build pure storage primitives (`backup.rs` + lightweight cache-reference repository queries); implement `kadr-server::maintenance` (`settings.rs`, `backups.rs`, `gc.rs`, `mod.rs`) coordinating serialized backup/restore/GC mutations, live `UserAuthTracker` + `LayoutRegistry` + `AppConfig` + `SubtitleDeliveryService` + `LibraryWatcherRegistry` re-hydration, and a 15-minute background scheduler; expose `/api/v1/admin/maintenance/*`, `/api/v1/admin/backups*`, and `/api/v1/admin/cache/gc` guarded by `RequireAdmin`; and mount `<MaintenancePanel />` inside `AdminDashboard`'s `'config'` tab.

**Tech Stack:** Rust (`kadr-storage`, `kadr-server`, `rusqlite` 0.32.1 with `bundled` + `backup`, `deadpool-sqlite`, `axum` 0.8, `tokio`), React 19 + TypeScript 5 + Tailwind CSS + Vitest + React Testing Library.

## Global Constraints

- **Zero New Cargo or npm Dependencies:** Do NOT add any new crate to `Cargo.toml` / `Cargo.lock` or package to `web/package.json` / `web/package-lock.json`. Only enable the built-in `"backup"` feature flag on existing `rusqlite = "0.32.1"` in `crates/kadr-storage/Cargo.toml`, and use raw binary streaming (`application/octet-stream`) for `.db` uploads instead of adding `multipart`.
- **Zero Database Schema Migrations:** Persist all maintenance settings (`maintenance.backup_schedule`, `maintenance.backup_retention`, `maintenance.last_scheduled_backup_at`, `maintenance.last_gc_at`) in the existing `settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)` SQLite table via `SettingsRepository`.
- **Media Library Non-Destructiveness:** Orphan Cache GC MUST operate exclusively inside `<data_dir>/{thumbnails,artwork,storyboards,subtitles,subtitles_cache}` and NEVER delete or modify any file inside user media library directories (including sidecar posters, backdrops, `.nfo`, or `.srt`/`.vtt`/`.ass` files).
- **Offline Mount Safety & In-Flight `.tmp` Grace Window:** Never delete storyboard/thumbnail/artwork caches for existing `media_items` rows whose media file is temporarily unreachable/unmounted on disk, never delete a storyboard `source_hash` currently in `StoryboardService::in_flight`, and never delete `.tmp` files modified within the last `600` seconds (`10` minutes).
- **Strict Admin RBAC, Path Validation & Unix File Modes:** Guard every maintenance/backup/GC endpoint with `RequireAdmin`; strictly validate vault filenames (`^[A-Za-z0-9][A-Za-z0-9._-]*\.db$`, length `<= 128`, no `..`, `/`, `\`, or leading `.`); enforce `0700` on `<data_dir>/backups/` and `0600` on backup `.db` files on Unix; cap uploaded `.db` restores at `512 MiB` (`512 * 1024 * 1024` bytes); and require `>= 1` `admin` user row in any restored database.
- **Work Directly on `main`:** Commit each completed task directly on `main` (no git worktrees) and ensure `cargo fmt --all -- --check` + `cargo clippy --workspace --all-targets -- -D warnings` pass cleanly before committing.

---

## File Map

- **Modify:** `crates/kadr-storage/Cargo.toml` — Enable `"backup"` feature on `rusqlite`.
- **Modify:** `crates/kadr-storage/src/migrations.rs` — Export `latest_schema_version() -> u32`.
- **Create:** `crates/kadr-storage/src/backup.rs` — `MAX_BACKUP_BYTES` (`512 MiB`), `BackupValidationError`, `ValidatedBackupInfo`, `vacuum_into_file`, `validate_and_prepare_restore_db`, and `restore_database_online`.
- **Modify:** `crates/kadr-storage/src/repos/media_item_repo.rs` — Add `MediaCacheRef`, `MediaItemRepository::list_cache_references`, and `MediaItemRepository::clear_missing_artwork_slots`.
- **Modify:** `crates/kadr-storage/src/repos/subtitle_repo.rs` — Add `SubtitleRepository::list_all`.
- **Modify:** `crates/kadr-storage/src/repos/mod.rs` & `crates/kadr-storage/src/lib.rs` — Re-export `backup` module types/functions and `MediaCacheRef`.
- **Create:** `crates/kadr-storage/tests/backup_restore_test.rs` — Integration tests for `VACUUM INTO`, validation/corruption/future-schema/no-admin rejections, forward schema migration of older backups, online `rusqlite::backup::Backup` hot-swap on an active pool, and cache-reference repo helpers.
- **Modify:** `crates/kadr-server/src/storyboard/service.rs` — Add `cache_root(&self) -> &Path`, `is_source_in_flight(&self, source_hash: &str) -> bool`, and `expected_cache_hashes(&self, file_path: &Path, duration_seconds: i64) -> (HashSet<String>, Option<String>)`.
- **Modify:** `crates/kadr-server/src/subtitles/service.rs` — Add `clear_probed_cache(&self)`.
- **Modify:** `crates/kadr-server/src/layout/registry.rs` — Add `reset_and_reload(&self, config_screens_dir: Option<&Path>, data_screens_dir: Option<&Path>, scoped_entries: Vec<StoredLayoutOverride>, active_libraries: &[Library])`.
- **Create:** `crates/kadr-server/src/maintenance/settings.rs` — `BackupSchedule`, `MaintenanceSettings`, `MaintenanceSettingsUpdate`, UTC timestamp formatter `format_utc_timestamp`, and `SettingsRepository` load/update helpers.
- **Create:** `crates/kadr-server/src/maintenance/backups.rs` — `BackupKind`, `BackupEntry`, `RestoreBackupResponse`, `validate_backup_filename`, vault listing/creation/deletion, scheduled retention pruning (`prune_scheduled_backups`), and `restore_database_and_rehydrate`.
- **Create:** `crates/kadr-server/src/maintenance/gc.rs` — `CategoryStorageUsage`, `StorageBreakdown`, `CacheGcCategoryStats`, `CacheGcReport`, `compute_storage_breakdown`, and `run_orphan_cache_gc` across the 5 managed `<data_dir>` directories.
- **Create:** `crates/kadr-server/src/maintenance/mod.rs` — `MaintenanceError`, `MaintenanceStatusResponse`, `MaintenanceService` (with `try_lock` `MAINTENANCE_BUSY` concurrency guard), and `spawn_maintenance_loop`.
- **Modify:** `crates/kadr-server/src/lib.rs` — Export `pub mod maintenance;`.
- **Create:** `crates/kadr-server/src/api/maintenance_routes.rs` — Handlers & sub-router for `GET /api/v1/admin/maintenance/status`, `PUT /api/v1/admin/maintenance/settings`, `POST /api/v1/admin/backups`, `POST /api/v1/admin/backups/restore-upload` (`512 MiB` streaming body limit), `GET`/`DELETE /api/v1/admin/backups/{filename}`, `POST /api/v1/admin/backups/{filename}/restore`, and `POST /api/v1/admin/cache/gc`.
- **Modify:** `crates/kadr-server/src/api/mod.rs` & `crates/kadr-server/src/main.rs` — Wire default & production `Arc<MaintenanceService>` extension, mount `maintenance_routes()`, spawn `maintenance_handle` (`120s` startup delay, `15m` tick), and abort cleanly on shutdown.
- **Create:** `crates/kadr-server/tests/maintenance_routes_test.rs` — Full integration & E2E tests for Admin RBAC, backup create/list/download/delete, live vault & upload restore with in-memory `UserAuthTracker`/`LayoutRegistry`/`server.name` re-hydration, scheduled retention pruning, and 5-category Orphan Cache GC (`dry_run: true` vs `false` + `.tmp` grace window + offline mount safety).
- **Modify:** `web/src/types/index.ts`, `web/src/api/client.ts`, `web/src/api/client.test.ts` — Add TypeScript maintenance/backup/GC models and `ApiClient` methods (`getMaintenanceStatus`, `updateMaintenanceSettings`, `createBackup`, `downloadBackup`, `deleteBackup`, `restoreBackup`, `restoreBackupUpload`, `runCacheGc`).
- **Create:** `web/src/components/admin/MaintenancePanel.tsx` & `web/src/components/admin/MaintenancePanel.test.tsx` — Database Backups & Restore card + Storage Footprint & Orphan Cache Cleanup card + confirmation modal.
- **Modify:** `web/src/components/admin/AdminDashboard.tsx`, `web/src/components/admin/AdminDashboard.test.tsx`, `web/src/App.tsx` — Render `<MaintenancePanel />` inside `AdminDashboard` (`activeTab === 'config'`) and wire post-restore token rotation / re-login callback.
- **Modify:** `README.md` & `docs/CLIENT_GUIDE.md` — Document `v0.7` Online SQLite Backup/Restore, Scheduled Retention, and Orphan Cache GC endpoints & usage.

---

### Task 1: Online SQLite Backup/Restore Storage Primitives & Cache-Reference Queries (`kadr-storage`)

**Files:**
- Modify: `crates/kadr-storage/Cargo.toml`
- Modify: `crates/kadr-storage/src/migrations.rs`
- Create: `crates/kadr-storage/src/backup.rs`
- Modify: `crates/kadr-storage/src/repos/media_item_repo.rs`
- Modify: `crates/kadr-storage/src/repos/subtitle_repo.rs`
- Modify: `crates/kadr-storage/src/repos/mod.rs`
- Modify: `crates/kadr-storage/src/lib.rs`
- Create: `crates/kadr-storage/tests/backup_restore_test.rs`

**Interfaces:**
- Consumes: `deadpool_sqlite::Pool`, `rusqlite::{Connection, OpenFlags, backup::Backup}`, `crate::migrations::{migrations, run_migrations}`
- Produces:
  - `kadr_storage::migrations::latest_schema_version() -> u32`
  - `kadr_storage::backup::{MAX_BACKUP_BYTES, SQLITE_HEADER_MAGIC, BackupValidationError, ValidatedBackupInfo, vacuum_into_file, validate_and_prepare_restore_db, restore_database_online}`
  - `kadr_storage::repos::{MediaCacheRef, MediaItemRepository::list_cache_references, MediaItemRepository::clear_missing_artwork_slots, SubtitleRepository::list_all}`

- [ ] **Step 1: Enable `rusqlite` `"backup"` feature and export `latest_schema_version()`**

Update line 8 of `crates/kadr-storage/Cargo.toml`:

```toml
rusqlite = { version = "0.32.1", features = ["bundled", "chrono", "backup"] }
```

In `crates/kadr-storage/src/migrations.rs`, add `latest_schema_version()` (there are 19 migrations in `migrations()`):

```rust
pub const LATEST_SCHEMA_VERSION: u32 = 19;

pub fn latest_schema_version() -> u32 {
    LATEST_SCHEMA_VERSION
}
```

- [ ] **Step 2: Write failing integration tests in `crates/kadr-storage/tests/backup_restore_test.rs`**

Create `crates/kadr-storage/tests/backup_restore_test.rs`:

```rust
use std::path::PathBuf;

use kadr_core::models::{Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, UserRole};
use kadr_core::subtitles::{SubtitleFormat, SubtitleSource, SubtitleTrack};
use kadr_storage::backup::{
    restore_database_online, vacuum_into_file, validate_and_prepare_restore_db,
    BackupValidationError, SQLITE_HEADER_MAGIC,
};
use kadr_storage::migrations::latest_schema_version;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, SearchRepository, SettingsRepository,
    SubtitleRepository, UserRepository,
};
use tempfile::TempDir;

#[tokio::test]
async fn test_vacuum_into_validate_and_online_restore_roundtrip() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("kadr.db");
    let pool = create_pool(&db_path, 4).unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool.clone());
    let search_repo = SearchRepository::new(pool.clone());

    let (admin, _) = user_repo
        .bootstrap_initial_admin(
            "admin-1",
            "AdminOne",
            "hash-1234",
            "#e11d48",
            Some("Before Backup Server"),
        )
        .await
        .unwrap();
    assert_eq!(admin.role, UserRole::Admin);

    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/media/movies"),
            paths: vec![PathBuf::from("/media/movies")],
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut meta = MediaMetadata::default();
    meta.poster_path = Some("/data/artwork/item_1_poster.jpg".to_string());
    meta.backdrop_path = Some("/data/artwork/item_1_backdrop.jpg".to_string());
    meta.extra
        .insert("poster_source".to_string(), "auto_public".to_string());

    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Arrival".to_string(),
            original_title: None,
            release_year: Some(2016),
            file_path: PathBuf::from("/media/movies/Arrival.2016.mkv"),
            file_name: "Arrival.2016.mkv".to_string(),
            file_size: 1024,
            added_at: 1000,
            technical: TechnicalInfo {
                duration_seconds: 6960,
                video_codec: Some("h264".to_string()),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: meta,
            locked_fields: Vec::new(),
            audio_tracks: Vec::new(),
        }])
        .await
        .unwrap();

    // 1. Snapshot online via VACUUM INTO
    let backup_path = dir.path().join("backups").join("kadr-manual-test.db");
    let size = vacuum_into_file(&pool, &backup_path).await.unwrap();
    assert!(size > 4096);
    let raw_header = std::fs::read(&backup_path).unwrap();
    assert!(raw_header.starts_with(SQLITE_HEADER_MAGIC));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file_mode = std::fs::metadata(&backup_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(file_mode, 0o600);
        let dir_mode = std::fs::metadata(backup_path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }

    // 2. Validate snapshot
    let info = validate_and_prepare_restore_db(&backup_path).unwrap();
    assert_eq!(info.migrated_schema_version, latest_schema_version());
    assert_eq!(info.admin_count, 1);
    assert_eq!(info.library_count, 1);
    assert_eq!(info.media_item_count, 1);

    // 3. Mutate live database heavily (add user, change server.name, insert extra movie)
    settings_repo
        .set("server.name", "Mutated Server")
        .await
        .unwrap();
    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Blade Runner 2049".to_string(),
            original_title: None,
            release_year: Some(2017),
            file_path: PathBuf::from("/media/movies/BR2049.mkv"),
            file_name: "BR2049.mkv".to_string(),
            file_size: 2048,
            added_at: 2000,
            technical: TechnicalInfo::default(),
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
            audio_tracks: Vec::new(),
        }])
        .await
        .unwrap();
    assert_eq!(media_repo.list_cache_references().await.unwrap().len(), 2);

    // 4. Online restore overwrites live WAL DB without recreating pool
    restore_database_online(&pool, &backup_path).await.unwrap();

    assert_eq!(
        settings_repo.get("server.name").await.unwrap().as_deref(),
        Some("Before Backup Server")
    );
    let refs = media_repo.list_cache_references().await.unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(refs[0].file_path, PathBuf::from("/media/movies/Arrival.2016.mkv"));

    // FTS5 search index remains healthy immediately after online restore
    let fts_hits = search_repo
        .search("Arrival", None, None, &Default::default(), 10)
        .await
        .unwrap();
    assert_eq!(fts_hits.items.len(), 1);
    let post_hits = search_repo
        .search("Blade", None, None, &Default::default(), 10)
        .await
        .unwrap();
    assert!(post_hits.items.is_empty());
}

#[tokio::test]
async fn test_validate_rejects_invalid_future_non_kadr_and_adminless_backups_and_upgrades_older_schema() {
    let dir = TempDir::new().unwrap();

    // 1. Non-SQLite file
    let bogus = dir.path().join("bogus.db");
    std::fs::write(&bogus, b"not a sqlite file at all").unwrap();
    assert!(matches!(
        validate_and_prepare_restore_db(&bogus),
        Err(BackupValidationError::NotSqlite)
    ));

    // 2. Non-Kadr SQLite file
    let foreign_db = dir.path().join("foreign.db");
    {
        let conn = rusqlite::Connection::open(&foreign_db).unwrap();
        conn.execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);")
            .unwrap();
    }
    assert!(matches!(
        validate_and_prepare_restore_db(&foreign_db),
        Err(BackupValidationError::NotKadrDatabase)
    ));

    // 3. Future schema version (> latest_schema_version())
    let future_db = dir.path().join("future.db");
    {
        let conn = rusqlite::Connection::open(&future_db).unwrap();
        conn.execute_batch(&format!(
            "PRAGMA user_version = {};",
            latest_schema_version() + 5
        ))
        .unwrap();
    }
    assert!(matches!(
        validate_and_prepare_restore_db(&future_db),
        Err(BackupValidationError::NewerSchema { .. })
    ));

    // 4. Empty Kadr schema with 0 admins -> NoAdminUser
    let no_admin_db = dir.path().join("noadmin.db");
    let pool = create_pool(&no_admin_db, 1).unwrap();
    initialize_database(&pool).await.unwrap();
    let snap_no_admin = dir.path().join("noadmin-snap.db");
    vacuum_into_file(&pool, &snap_no_admin).await.unwrap();
    assert!(matches!(
        validate_and_prepare_restore_db(&snap_no_admin),
        Err(BackupValidationError::NoAdminUser)
    ));

    // 5. Older Kadr schema (e.g. first 15 migrations only) upgrades cleanly via run_migrations
    let older_db = dir.path().join("older_v15.db");
    {
        let mut conn = rusqlite::Connection::open(&older_db).unwrap();
        kadr_storage::migrations::migrations()
            .to_version(&mut conn, 15)
            .unwrap();
        conn.execute(
            "INSERT INTO users (id, username, role, pin_hash, created_at) VALUES ('u1', 'OldAdmin', 'admin', 'hash', 100)",
            [],
        )
        .unwrap();
    }
    let upgraded = validate_and_prepare_restore_db(&older_db).unwrap();
    assert_eq!(upgraded.original_schema_version, 15);
    assert_eq!(upgraded.migrated_schema_version, latest_schema_version());
    assert_eq!(upgraded.admin_count, 1);
}

#[tokio::test]
async fn test_cache_reference_queries_and_clear_missing_artwork_slots() {
    let dir = TempDir::new().unwrap();
    let pool = create_pool(dir.path().join("kadr.db"), 2).unwrap();
    initialize_database(&pool).await.unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let sub_repo = SubtitleRepository::new(pool.clone());

    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/movies"),
            media_type: MediaType::Movie,
            created_at: 1,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut meta = MediaMetadata::default();
    meta.poster_path = Some("/data/artwork/item_1_poster.jpg".to_string());
    meta.backdrop_path = Some("/data/artwork/item_1_backdrop.jpg".to_string());
    meta.extra
        .insert("poster_source".to_string(), "auto_public".to_string());

    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Dune".to_string(),
            original_title: None,
            release_year: Some(2021),
            file_path: PathBuf::from("/movies/Dune.mkv"),
            file_name: "Dune.mkv".to_string(),
            file_size: 500,
            added_at: 1,
            technical: TechnicalInfo {
                duration_seconds: 9000,
                video_codec: Some("hevc".to_string()),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: meta,
            locked_fields: Vec::new(),
            audio_tracks: Vec::new(),
        }])
        .await
        .unwrap();

    let refs = media_repo.list_cache_references().await.unwrap();
    assert_eq!(refs.len(), 1);
    let item_id = refs[0].id;
    assert_eq!(
        refs[0].poster_path.as_deref(),
        Some("/data/artwork/item_1_poster.jpg")
    );
    assert_eq!(
        refs[0].backdrop_path.as_deref(),
        Some("/data/artwork/item_1_backdrop.jpg")
    );

    sub_repo
        .create(&SubtitleTrack {
            id: 0,
            media_item_id: item_id,
            source: SubtitleSource::Downloaded,
            language: "en".to_string(),
            title: Some("English".to_string()),
            format: SubtitleFormat::Srt,
            file_path: Some("/data/subtitles/1/os_100.srt".to_string()),
            stream_index: None,
            is_default: false,
            is_forced: false,
            created_at: 10,
        })
        .await
        .unwrap();
    assert_eq!(sub_repo.list_all().await.unwrap().len(), 1);

    media_repo
        .clear_missing_artwork_slots(item_id, true, false)
        .await
        .unwrap();
    let updated = media_repo.find_by_id(item_id).await.unwrap().unwrap();
    assert!(updated.metadata.poster_path.is_none());
    assert!(!updated.metadata.extra.contains_key("poster_source"));
    assert_eq!(
        updated.metadata.backdrop_path.as_deref(),
        Some("/data/artwork/item_1_backdrop.jpg")
    );
}
```

- [ ] **Step 3: Run test to verify compilation failure before implementing `backup.rs` & repo methods**

Run: `cargo test -p kadr-storage --test backup_restore_test`
Expected: FAIL with unresolved `kadr_storage::backup` and missing repository methods.

- [ ] **Step 4: Implement `crates/kadr-storage/src/backup.rs` and repository helpers**

Create `crates/kadr-storage/src/backup.rs`:

```rust
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use deadpool_sqlite::Pool;
use rusqlite::{Connection, OpenFlags};

use crate::error::{Result, StorageError};
use crate::migrations::{latest_schema_version, run_migrations};

pub const MAX_BACKUP_BYTES: u64 = 512 * 1024 * 1024; // 512 MiB
pub const SQLITE_HEADER_MAGIC: &[u8; 16] = b"SQLite format 3\0";

static BACKUP_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedBackupInfo {
    pub original_schema_version: u32,
    pub migrated_schema_version: u32,
    pub user_count: usize,
    pub admin_count: usize,
    pub library_count: usize,
    pub media_item_count: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum BackupValidationError {
    #[error("Backup file is missing or empty")]
    EmptyOrMissing,
    #[error("Backup file exceeds maximum supported size of 512 MiB")]
    TooLarge,
    #[error("File is not a valid SQLite 3 database")]
    NotSqlite,
    #[error("Backup was created by a newer version of Kadr (schema v{backup_version} > supported v{supported_version})")]
    NewerSchema {
        backup_version: u32,
        supported_version: u32,
    },
    #[error("Database file is not a Kadr catalog database")]
    NotKadrDatabase,
    #[error("SQLite integrity check failed: {0}")]
    CorruptDatabase(String),
    #[error("Backup contains no administrator user account; restoring would lock out administration")]
    NoAdminUser,
    #[error("I/O error reading backup: {0}")]
    Io(#[from] std::io::Error),
}

fn ensure_secure_dir(dir: &Path) -> std::io::Result<()> {
    let existed = dir.exists();
    std::fs::create_dir_all(dir)?;
    #[cfg(unix)]
    if !existed {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    } else {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn set_owner_only_file_permissions(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

/// Creates an online, defragmented standalone SQLite snapshot at `target_path` via `VACUUM INTO`.
pub async fn vacuum_into_file(pool: &Pool, target_path: &Path) -> Result<u64> {
    let parent = target_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    ensure_secure_dir(parent)
        .map_err(|e| StorageError::InvalidInput(format!("Failed to prepare backup dir: {e}")))?;

    let seq = BACKUP_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".tmp-backup-{}-{seq}.db", std::process::id()));
    let _ = std::fs::remove_file(&tmp_path);

    let tmp_for_sql = tmp_path.to_string_lossy().into_owned();
    let conn = pool.get().await?;
    let vacuum_res = conn
        .interact(move |c| c.execute("VACUUM INTO ?1", [tmp_for_sql]))
        .await?;

    if let Err(err) = vacuum_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::Database(err));
    }

    if let Err(e) = set_owner_only_file_permissions(&tmp_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::InvalidInput(format!(
            "Failed to set 0600 permissions on backup snapshot: {e}"
        )));
    }

    if let Err(e) = std::fs::rename(&tmp_path, target_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(StorageError::InvalidInput(format!(
            "Failed to finalize backup file: {e}"
        )));
    }

    let size = std::fs::metadata(target_path)
        .map(|m| m.len())
        .map_err(|e| StorageError::InvalidInput(format!("Failed to stat backup file: {e}")))?;
    Ok(size)
}

/// Validates a staged SQLite backup file in isolation and upgrades older Kadr schemas to latest.
///
/// NOTE: Mutates `staged_path` in place when applying forward migrations, so callers MUST pass a
/// temporary staged copy rather than a user's stored vault file.
pub fn validate_and_prepare_restore_db(
    staged_path: &Path,
) -> std::result::Result<ValidatedBackupInfo, BackupValidationError> {
    let meta = match std::fs::metadata(staged_path) {
        Ok(m) if m.is_file() && m.len() >= 100 => m,
        Ok(m) if m.len() == 0 => return Err(BackupValidationError::EmptyOrMissing),
        Ok(_) => return Err(BackupValidationError::NotSqlite),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(BackupValidationError::EmptyOrMissing)
        }
        Err(e) => return Err(BackupValidationError::Io(e)),
    };

    if meta.len() > MAX_BACKUP_BYTES {
        return Err(BackupValidationError::TooLarge);
    }

    let mut header = [0u8; 16];
    {
        let mut f = std::fs::File::open(staged_path)?;
        f.read_exact(&mut header)
            .map_err(|_| BackupValidationError::NotSqlite)?;
    }
    if &header != SQLITE_HEADER_MAGIC {
        return Err(BackupValidationError::NotSqlite);
    }

    let mut conn = Connection::open(staged_path)
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    conn.execute_batch("PRAGMA busy_timeout = 5000; PRAGMA journal_mode = DELETE;")
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    let raw_version: i64 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    if raw_version < 0 {
        return Err(BackupValidationError::CorruptDatabase(
            "Negative SQLite user_version".to_string(),
        ));
    }
    let original_schema_version = raw_version as u32;
    let supported_version = latest_schema_version();
    if original_schema_version > supported_version {
        return Err(BackupValidationError::NewerSchema {
            backup_version: original_schema_version,
            supported_version,
        });
    }

    let integrity: String = conn
        .query_row("PRAGMA integrity_check(1);", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    if !integrity.eq_ignore_ascii_case("ok") {
        return Err(BackupValidationError::CorruptDatabase(integrity));
    }

    // Verify core Kadr tables already exist BEFORE running migrations so arbitrary non-Kadr
    // SQLite databases (user_version == 0) are rejected cleanly.
    for required_table in ["users", "libraries", "media_items"] {
        let exists: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [required_table],
                |r| r.get(0),
            )
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
        if exists == 0 {
            return Err(BackupValidationError::NotKadrDatabase);
        }
    }

    run_migrations(&mut conn).map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    let fk_violations: i64 = {
        let mut stmt = conn
            .prepare("PRAGMA foreign_key_check;")
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
        let mut count = 0i64;
        while rows
            .next()
            .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?
            .is_some()
        {
            count += 1;
        }
        count
    };
    if fk_violations > 0 {
        return Err(BackupValidationError::CorruptDatabase(format!(
            "{fk_violations} foreign key constraint violation(s)"
        )));
    }

    let migrated_version: i64 = conn
        .query_row("PRAGMA user_version;", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    let user_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    let admin_count: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM users WHERE LOWER(role) = 'admin'",
            [],
            |r| r.get(0),
        )
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    if admin_count < 1 {
        return Err(BackupValidationError::NoAdminUser);
    }

    let library_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM libraries", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;
    let media_item_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM media_items", [], |r| r.get(0))
        .map_err(|e| BackupValidationError::CorruptDatabase(e.to_string()))?;

    Ok(ValidatedBackupInfo {
        original_schema_version,
        migrated_schema_version: migrated_version as u32,
        user_count: user_count.max(0) as usize,
        admin_count: admin_count.max(0) as usize,
        library_count: library_count.max(0) as usize,
        media_item_count: media_item_count.max(0) as usize,
    })
}

/// Atomically overwrites the live pooled SQLite database from `validated_source_path` using
/// SQLite's native Online Backup API (`rusqlite::backup::Backup`), preserving pooled connections.
pub async fn restore_database_online(pool: &Pool, validated_source_path: &Path) -> Result<()> {
    let source_path = validated_source_path.to_path_buf();
    let dst_conn = pool.get().await?;
    dst_conn
        .interact(move |dst| -> rusqlite::Result<()> {
            let src = Connection::open_with_flags(&source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            src.execute_batch("PRAGMA busy_timeout = 5000;")?;
            dst.execute_batch("PRAGMA foreign_keys = OFF;")?;
            let copy_res = (|| -> rusqlite::Result<()> {
                let backup = rusqlite::backup::Backup::new(&src, dst)?;
                backup.run_to_completion(256, Duration::from_millis(5), None)
            })();
            let _ = dst.execute_batch("PRAGMA foreign_keys = ON;");
            copy_res?;
            let _ = dst.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");
            Ok(())
        })
        .await??;
    Ok(())
}
```

In `crates/kadr-storage/src/repos/media_item_repo.rs`, add `MediaCacheRef` and the two lightweight methods on `MediaItemRepository`:

```rust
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
```

And inside `impl MediaItemRepository`:

```rust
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
                let item_type = item_type_str
                    .parse::<MediaType>()
                    .unwrap_or(MediaType::Movie);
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
```

In `crates/kadr-storage/src/repos/subtitle_repo.rs`, add `list_all` to `SubtitleRepository`:

```rust
    pub async fn list_all(&self) -> Result<Vec<SubtitleTrack>> {
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let mut stmt = c.prepare(
                "SELECT id, media_item_id, source, language, title, format, file_path,
                        stream_index, is_default, is_forced, created_at
                 FROM media_subtitles
                 ORDER BY id ASC",
            )?;
            let rows = stmt.query_map([], map_subtitle_row)?;
            let mut list = Vec::new();
            for r in rows {
                list.push(r?);
            }
            Ok(list)
        })
        .await?
    }
```

Export `MediaCacheRef` in `crates/kadr-storage/src/repos/mod.rs` and `pub mod backup;` + `MediaCacheRef` in `crates/kadr-storage/src/lib.rs`.

- [ ] **Step 5: Run `kadr-storage` tests, format check, and clippy**

Run:
```bash
cargo test -p kadr-storage
cargo fmt --all -- --check
cargo clippy -p kadr-storage --all-targets -- -D warnings
```
Expected: All `kadr-storage` unit + integration tests pass (`0` failures, `0` warnings).

- [ ] **Step 6: Commit Task 1**

```bash
git add crates/kadr-storage/ Cargo.lock
git commit -m "feat(storage): add online SQLite backup/restore primitives and cache reference queries"
```

---

### Task 2: `MaintenanceService` — Backup Vault, Live Re-Hydration, Orphan Cache GC & Background Loop (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/storyboard/service.rs`
- Modify: `crates/kadr-server/src/subtitles/service.rs`
- Modify: `crates/kadr-server/src/layout/registry.rs`
- Create: `crates/kadr-server/src/maintenance/settings.rs`
- Create: `crates/kadr-server/src/maintenance/backups.rs`
- Create: `crates/kadr-server/src/maintenance/gc.rs`
- Create: `crates/kadr-server/src/maintenance/mod.rs`
- Modify: `crates/kadr-server/src/lib.rs`

**Interfaces:**
- Consumes: Task 1 `kadr_storage::backup::*`, `MediaItemRepository::{list_cache_references, clear_missing_artwork_slots}`, `SubtitleRepository::{list_all, delete}`, `UserAuthTracker::seed_from_users`, `JwtService::generate_token`, `EventBus::publish`
- Produces:
  - `StoryboardService::{cache_root, is_source_in_flight, expected_cache_hashes}`
  - `SubtitleDeliveryService::clear_probed_cache`
  - `LayoutRegistry::reset_and_reload`
  - `kadr_server::maintenance::{BackupSchedule, MaintenanceSettings, MaintenanceSettingsUpdate, BackupKind, BackupEntry, RestoreBackupResponse, CategoryStorageUsage, StorageBreakdown, CacheGcCategoryStats, CacheGcReport, MaintenanceStatusResponse, MaintenanceError, MaintenanceService, validate_backup_filename}`

- [ ] **Step 1: Add helper methods on `StoryboardService`, `SubtitleDeliveryService`, and `LayoutRegistry`**

In `crates/kadr-server/src/storyboard/service.rs` inside `impl StoryboardService`:

```rust
    pub fn cache_root(&self) -> &Path {
        &self.inner.cache_root
    }

    pub fn is_source_in_flight(&self, source_hash: &str) -> bool {
        let guard = match self.inner.in_flight.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        guard.contains(source_hash)
    }

    /// Computes valid `path_hash` keys (raw + canonical) for an item and, when the media file is
    /// currently accessible on disk and has a valid storyboard plan, its current `source_hash`.
    /// When the media file is temporarily unmounted/unreachable, returns `None` for `source_hash`
    /// so callers preserve existing `<source_hash>` directories for those `path_hash` keys.
    pub async fn expected_cache_hashes(
        &self,
        file_path: &Path,
        duration_seconds: i64,
    ) -> (HashSet<String>, Option<String>) {
        let mut path_hashes = HashSet::new();
        path_hashes.insert(Self::path_hash_from_canonical(file_path));
        if let Ok(canon) = tokio::fs::canonicalize(file_path).await {
            path_hashes.insert(Self::path_hash_from_canonical(&canon));
        }

        let current_source_hash = match (
            compute_storyboard_plan(
                duration_seconds,
                self.inner.settings.interval_secs,
                self.inner.settings.tile_width,
            ),
            Self::file_fingerprint(file_path).await,
        ) {
            (Some(plan), Ok((canonical, mtime_secs, mtime_nanos, file_size))) => {
                path_hashes.insert(Self::path_hash_from_canonical(&canonical));
                Some(Self::compute_source_hash(
                    &canonical,
                    mtime_secs,
                    mtime_nanos,
                    file_size,
                    plan.tile_width,
                    plan.interval_ms,
                ))
            }
            _ => None,
        };

        (path_hashes, current_source_hash)
    }
```

In `crates/kadr-server/src/subtitles/service.rs` inside `impl SubtitleDeliveryService`:

```rust
    /// Clears the in-memory set of items whose embedded subtitle streams have been lazily probed.
    pub fn clear_probed_cache(&self) {
        self.probed_embedded_items.lock().unwrap().clear();
    }
```

In `crates/kadr-server/src/layout/registry.rs` inside `impl LayoutRegistry`:

```rust
    /// Resets the registry to factory built-in screens (`Home`, `Movies`, `Shows`), reloads
    /// optional disk overrides, reloads SQLite `scoped_entries`, and ensures default screens are
    /// registered for all `active_libraries`.
    pub fn reset_and_reload(
        &self,
        config_screens_dir: Option<&Path>,
        data_screens_dir: Option<&Path>,
        scoped_entries: Vec<StoredLayoutOverride>,
        active_libraries: &[kadr_core::models::Library],
    ) {
        {
            let mut inner = self.inner.write().expect("layout registry lock poisoned");
            inner.order.clear();
            inner.screens.clear();
            inner.scoped_overrides.clear();
            inner.disk_overridden.clear();
        }
        self.register_screen(default_home_layout());
        self.register_screen(default_movies_layout());
        self.register_screen(default_shows_layout());

        if let Some(dir) = config_screens_dir.filter(|d| d.exists()) {
            let _ = self.load_overrides_from_dir(dir);
        }
        if let Some(dir) = data_screens_dir.filter(|d| d.exists()) {
            let _ = self.load_overrides_from_dir(dir);
        }

        self.load_scoped_overrides(scoped_entries);

        for lib in active_libraries {
            if self.find_screen_for_library(&lib.id, &lib.name).is_none() {
                self.register_screen(default_library_layout(&lib.id, &lib.name));
            }
        }
    }
```

- [ ] **Step 2: Create `crates/kadr-server/src/maintenance/settings.rs` (with unit tests for UTC formatting & settings persistence)**

Create `crates/kadr-server/src/maintenance/settings.rs`:

```rust
use kadr_storage::repos::SettingsRepository;
use serde::{Deserialize, Serialize};

pub const KEY_BACKUP_SCHEDULE: &str = "maintenance.backup_schedule";
pub const KEY_BACKUP_RETENTION: &str = "maintenance.backup_retention";
pub const KEY_LAST_SCHEDULED_BACKUP_AT: &str = "maintenance.last_scheduled_backup_at";
pub const KEY_LAST_GC_AT: &str = "maintenance.last_gc_at";

pub const DEFAULT_BACKUP_RETENTION: usize = 7;
pub const MIN_BACKUP_RETENTION: usize = 1;
pub const MAX_BACKUP_RETENTION: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum BackupSchedule {
    #[default]
    Off,
    Daily,
    Weekly,
}

impl BackupSchedule {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
        }
    }

    pub fn from_setting(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "daily" => Self::Daily,
            "weekly" => Self::Weekly,
            _ => Self::Off,
        }
    }

    pub fn interval_secs(&self) -> Option<i64> {
        match self {
            Self::Off => None,
            Self::Daily => Some(86_400),
            Self::Weekly => Some(7 * 86_400),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceSettings {
    pub backup_schedule: BackupSchedule,
    pub backup_retention: usize,
    pub last_scheduled_backup_at: Option<i64>,
    pub last_gc_at: Option<i64>,
}

impl Default for MaintenanceSettings {
    fn default() -> Self {
        Self {
            backup_schedule: BackupSchedule::Off,
            backup_retention: DEFAULT_BACKUP_RETENTION,
            last_scheduled_backup_at: None,
            last_gc_at: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MaintenanceSettingsUpdate {
    pub backup_schedule: Option<BackupSchedule>,
    pub backup_retention: Option<usize>,
}

pub async fn load_maintenance_settings(repo: &SettingsRepository) -> MaintenanceSettings {
    let all = repo.get_all().await.unwrap_or_default();
    let backup_schedule = all
        .get(KEY_BACKUP_SCHEDULE)
        .map(|s| BackupSchedule::from_setting(s))
        .unwrap_or_default();
    let backup_retention = all
        .get(KEY_BACKUP_RETENTION)
        .and_then(|s| s.trim().parse::<usize>().ok())
        .map(|n| n.clamp(MIN_BACKUP_RETENTION, MAX_BACKUP_RETENTION))
        .unwrap_or(DEFAULT_BACKUP_RETENTION);
    let last_scheduled_backup_at = all
        .get(KEY_LAST_SCHEDULED_BACKUP_AT)
        .and_then(|s| s.trim().parse::<i64>().ok());
    let last_gc_at = all
        .get(KEY_LAST_GC_AT)
        .and_then(|s| s.trim().parse::<i64>().ok());

    MaintenanceSettings {
        backup_schedule,
        backup_retention,
        last_scheduled_backup_at,
        last_gc_at,
    }
}

pub async fn update_maintenance_settings(
    repo: &SettingsRepository,
    update: MaintenanceSettingsUpdate,
) -> Result<MaintenanceSettings, String> {
    if let Some(ret) = update.backup_retention {
        if !(MIN_BACKUP_RETENTION..=MAX_BACKUP_RETENTION).contains(&ret) {
            return Err(format!(
                "backup_retention must be between {MIN_BACKUP_RETENTION} and {MAX_BACKUP_RETENTION}"
            ));
        }
    }

    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(sched) = update.backup_schedule {
        pairs.push((KEY_BACKUP_SCHEDULE.to_string(), sched.as_str().to_string()));
    }
    if let Some(ret) = update.backup_retention {
        pairs.push((KEY_BACKUP_RETENTION.to_string(), ret.to_string()));
    }

    if !pairs.is_empty() {
        let refs: Vec<(&str, &str)> = pairs
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        repo.set_many(&refs)
            .await
            .map_err(|e| format!("Failed to persist maintenance settings: {e}"))?;
    }

    Ok(load_maintenance_settings(repo).await)
}

pub async fn record_last_scheduled_backup_at(repo: &SettingsRepository, epoch_secs: i64) {
    let _ = repo
        .set(KEY_LAST_SCHEDULED_BACKUP_AT, &epoch_secs.to_string())
        .await;
}

pub async fn record_last_gc_at(repo: &SettingsRepository, epoch_secs: i64) {
    let _ = repo.set(KEY_LAST_GC_AT, &epoch_secs.to_string()).await;
}

/// Pure-Rust Howard Hinnant civil-from-days UTC formatter producing `"YYYYMMDD-HHMMSS"`.
pub fn format_utc_timestamp(epoch_secs: u64) -> String {
    let days = (epoch_secs / 86_400) as i64;
    let rem = epoch_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64; // [0, 146096]
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365; // [0, 399]
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100); // [0, 365]
    let mp = (5 * doy + 2) / 153; // [0, 11]
    let d = doy - (153 * mp + 2) / 5 + 1; // [1, 31]
    let m = if mp < 10 { mp + 3 } else { mp - 9 }; // [1, 12]
    let year = if m <= 2 { y + 1 } else { y };

    format!("{year:04}{m:02}{d:02}-{hour:02}{minute:02}{second:02}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};

    #[test]
    fn test_format_utc_timestamp_known_dates() {
        assert_eq!(format_utc_timestamp(0), "19700101-000000");
        // 2026-12-11T20:15:30Z = 1797020130
        assert_eq!(format_utc_timestamp(1_797_020_130), "20261211-201530");
    }

    #[tokio::test]
    async fn test_maintenance_settings_roundtrip_and_validation() {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();
        let repo = SettingsRepository::new(pool);

        let defaults = load_maintenance_settings(&repo).await;
        assert_eq!(defaults.backup_schedule, BackupSchedule::Off);
        assert_eq!(defaults.backup_retention, 7);

        assert!(update_maintenance_settings(
            &repo,
            MaintenanceSettingsUpdate {
                backup_schedule: None,
                backup_retention: Some(0),
            }
        )
        .await
        .is_err());

        let updated = update_maintenance_settings(
            &repo,
            MaintenanceSettingsUpdate {
                backup_schedule: Some(BackupSchedule::Daily),
                backup_retention: Some(14),
            },
        )
        .await
        .unwrap();
        assert_eq!(updated.backup_schedule, BackupSchedule::Daily);
        assert_eq!(updated.backup_retention, 14);
    }
}
```

- [ ] **Step 3: Create `crates/kadr-server/src/maintenance/backups.rs` (vault CRUD, retention pruning & live restore + re-hydration)**

Create `crates/kadr-server/src/maintenance/backups.rs`:

```rust
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kadr_core::events::SystemEvent;
use kadr_core::models::{
    validate_server_name, UserRole, SERVER_NAME_SETTING_KEY,
};
use kadr_core::subtitles::SubtitleSource;
use kadr_ingest::watcher::start_library_watcher;
use kadr_storage::backup::{
    restore_database_online, vacuum_into_file, validate_and_prepare_restore_db,
    BackupValidationError,
};
use serde::{Deserialize, Serialize};
use tracing::{info, warn};

use crate::maintenance::settings::format_utc_timestamp;
use crate::maintenance::{MaintenanceError, MaintenanceService};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackupKind {
    Manual,
    Scheduled,
    PreRestore,
}

impl BackupKind {
    pub fn file_prefix(&self) -> &'static str {
        match self {
            Self::Manual => "kadr-manual",
            Self::Scheduled => "kadr-scheduled",
            Self::PreRestore => "kadr-pre-restore",
        }
    }

    pub fn from_filename(filename: &str) -> Self {
        if filename.starts_with("kadr-scheduled-") {
            Self::Scheduled
        } else if filename.starts_with("kadr-pre-restore-") {
            Self::PreRestore
        } else {
            Self::Manual
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupEntry {
    pub filename: String,
    pub kind: BackupKind,
    pub size_bytes: u64,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestoreBackupResponse {
    pub restored_from: String,
    pub safety_backup: BackupEntry,
    pub reconciled_dangling_subtitles: usize,
    pub reconciled_dangling_artwork: usize,
    pub session_token: Option<String>,
    pub requires_relogin: bool,
}

/// Validates a backup filename in `<data_dir>/backups/` against traversal or hidden temp files.
pub fn validate_backup_filename(raw: &str) -> Result<&str, &'static str> {
    let name = raw.trim();
    if name.is_empty() || name.len() > 128 {
        return Err("Invalid backup filename length");
    }
    if name.starts_with('.') {
        return Err("Backup filename must not start with '.'");
    }
    if !name.ends_with(".db") || name.len() <= 3 {
        return Err("Backup filename must end with '.db'");
    }
    if name.contains("..") {
        return Err("Backup filename must not contain '..'");
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("Backup filename contains invalid characters");
    }
    Ok(name)
}

pub fn next_unique_backup_path(backups_dir: &Path, kind: BackupKind, now_secs: u64) -> PathBuf {
    let ts = format_utc_timestamp(now_secs);
    let prefix = kind.file_prefix();
    let base_candidate = backups_dir.join(format!("{prefix}-{ts}.db"));
    if !base_candidate.exists() {
        return base_candidate;
    }
    for suffix in 2..=999u32 {
        let candidate = backups_dir.join(format!("{prefix}-{ts}-{suffix}.db"));
        if !candidate.exists() {
            return candidate;
        }
    }
    backups_dir.join(format!("{prefix}-{ts}-{}.db", uuid::Uuid::new_v4().simple()))
}

pub fn list_vault_backups_sync(backups_dir: &Path) -> Vec<BackupEntry> {
    let Ok(rd) = std::fs::read_dir(backups_dir) else {
        return Vec::new();
    };
    let mut entries = Vec::new();
    for entry in rd.flatten() {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if validate_backup_filename(&file_name).is_err() {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let created_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        entries.push(BackupEntry {
            kind: BackupKind::from_filename(&file_name),
            filename: file_name,
            size_bytes: meta.len(),
            created_at,
        });
    }
    entries.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.filename.cmp(&a.filename))
    });
    entries
}

/// Deletes oldest `kadr-scheduled-*.db` snapshots exceeding `keep_count`, preserving all
/// `Manual` and `PreRestore` snapshots.
pub fn prune_scheduled_backups(backups_dir: &Path, keep_count: usize) -> usize {
    let keep = keep_count.max(1);
    let all = list_vault_backups_sync(backups_dir);
    let scheduled: Vec<BackupEntry> = all
        .into_iter()
        .filter(|b| b.kind == BackupKind::Scheduled)
        .collect();
    if scheduled.len() <= keep {
        return 0;
    }
    let mut removed = 0usize;
    for stale in scheduled.into_iter().skip(keep) {
        if std::fs::remove_file(backups_dir.join(&stale.filename)).is_ok() {
            removed += 1;
        }
    }
    removed
}

struct TempFileCleanup(PathBuf);

impl Drop for TempFileCleanup {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

impl MaintenanceService {
    pub async fn backups_dir(&self) -> PathBuf {
        self.data_dir().await.join("backups")
    }

    pub async fn list_backups(&self) -> Vec<BackupEntry> {
        let dir = self.backups_dir().await;
        tokio::task::spawn_blocking(move || list_vault_backups_sync(&dir))
            .await
            .unwrap_or_default()
    }

    pub(crate) async fn create_snapshot_unlocked(
        &self,
        kind: BackupKind,
    ) -> Result<BackupEntry, MaintenanceError> {
        let backups_dir = self.backups_dir().await;
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let target_path = next_unique_backup_path(&backups_dir, kind, now_secs);
        let size_bytes = vacuum_into_file(&self.pool, &target_path).await?;
        let filename = target_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("kadr-backup.db")
            .to_string();
        let created_at = std::fs::metadata(&target_path)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(now_secs as i64);

        Ok(BackupEntry {
            filename,
            kind,
            size_bytes,
            created_at,
        })
    }

    pub(crate) async fn restore_staged_file_unlocked(
        &self,
        staged_path: PathBuf,
        restored_from_label: String,
        acting_admin_id: &str,
        acting_admin_username: &str,
    ) -> Result<RestoreBackupResponse, MaintenanceError> {
        let _cleanup = TempFileCleanup(staged_path.clone());

        // 1. Validate & upgrade staged SQLite copy before touching live state
        let staged_for_validate = staged_path.clone();
        let validated_info =
            tokio::task::spawn_blocking(move || validate_and_prepare_restore_db(&staged_for_validate))
                .await
                .map_err(|e| MaintenanceError::Internal(format!("Validation task panicked: {e}")))?
                .map_err(MaintenanceError::from)?;

        info!(
            source = %restored_from_label,
            original_schema = validated_info.original_schema_version,
            migrated_schema = validated_info.migrated_schema_version,
            users = validated_info.user_count,
            libraries = validated_info.library_count,
            items = validated_info.media_item_count,
            "Validated staged SQLite backup for online restore"
        );

        // 2. Create automatic pre-restore safety snapshot of current live database
        let safety_backup = self.create_snapshot_unlocked(BackupKind::PreRestore).await?;

        // 3. Copy pages atomically into the live database via rusqlite::backup::Backup
        restore_database_online(&self.pool, &staged_path).await?;

        // 4. Re-hydrate all in-memory server state from restored SQLite tables
        let users = self.user_repo.list_all().await?;
        self.auth_tracker.seed_from_users(&users);

        let restored_admin = users
            .iter()
            .find(|u| u.id == acting_admin_id && u.role == UserRole::Admin)
            .or_else(|| {
                users.iter().find(|u| {
                    u.role == UserRole::Admin
                        && u.username.eq_ignore_ascii_case(acting_admin_username)
                })
            });

        let (session_token, requires_relogin) = match restored_admin {
            Some(admin_user) => match self.jwt_svc.generate_token(admin_user) {
                Ok(tok) => (Some(tok), false),
                Err(_) => (None, true),
            },
            None => (None, true),
        };

        // Reload AppConfig server.name & plugin settings
        let saved_server_name = self
            .settings_repo
            .get(SERVER_NAME_SETTING_KEY)
            .await
            .ok()
            .flatten()
            .and_then(|raw| validate_server_name(&raw).ok());
        let base_plugins = { self.config.read().await.plugins.clone() };
        let reloaded_plugins =
            crate::plugins::settings::load_plugin_settings(&self.settings_repo, base_plugins).await;
        let (data_dir, debounce_millis) = {
            let mut cfg = self.config.write().await;
            cfg.server.name =
                saved_server_name.unwrap_or_else(|| "Kadr Media Server".to_string());
            cfg.plugins = reloaded_plugins;
            (cfg.server.data_dir.clone(), cfg.scanner.debounce_millis)
        };

        // Reload LayoutRegistry
        let active_libraries = self.lib_repo.get_all().await?;
        let scoped_overrides = self.layout_override_repo.list_all().await.unwrap_or_default();
        let screens_dir = data_dir.join("screens");
        self.layout_registry.reset_and_reload(
            Some(Path::new("config/screens")),
            Some(&screens_dir),
            scoped_overrides,
            &active_libraries,
        );

        // Clear SubtitleDeliveryService lazy-probed item cache
        self.subtitle_service.clear_probed_cache();

        // Reconcile LibraryWatcherRegistry if wired
        if let (Some(ref registry), Some(ref pipeline), Some(ref tx)) =
            (&self.watcher_registry, &self.pipeline, &self.ingest_tx)
        {
            registry.clear().await;
            for lib in &active_libraries {
                if kadr_core::plugin::is_plugin_path(&lib.path) {
                    continue;
                }
                let has_existing_path =
                    lib.paths.iter().any(|p| p.exists()) || lib.path.exists();
                if has_existing_path {
                    match start_library_watcher(
                        lib.clone(),
                        pipeline.clone(),
                        tx.clone(),
                        Duration::from_millis(debounce_millis),
                    )
                    .await
                    {
                        Ok(watcher) => {
                            registry.insert(lib.id.clone(), watcher).await;
                        }
                        Err(e) => {
                            warn!(
                                library = %lib.id,
                                error = %e,
                                "Failed to restart filesystem watcher after restore"
                            );
                        }
                    }
                }
            }
        }

        // 5. Reconcile dangling downloaded subtitle rows & missing managed artwork/thumbnail slots
        let (reconciled_dangling_subtitles, reconciled_dangling_artwork) =
            self.reconcile_dangling_db_files(&data_dir).await;

        // 6. Broadcast SSE events so connected UIs refresh immediately
        self.event_bus.publish(SystemEvent::LayoutChanged {
            screen_id: "home".to_string(),
            user_id: None,
            target_device: None,
        });
        for lib in &active_libraries {
            self.event_bus.publish(SystemEvent::LibraryUpdated {
                library_id: lib.id.clone(),
                added_count: 0,
            });
        }

        Ok(RestoreBackupResponse {
            restored_from: restored_from_label,
            safety_backup,
            reconciled_dangling_subtitles,
            reconciled_dangling_artwork,
            session_token,
            requires_relogin,
        })
    }

    pub(crate) async fn reconcile_dangling_db_files(&self, data_dir: &Path) -> (usize, usize) {
        let mut dangling_subs = 0usize;
        if let Ok(tracks) = self.subtitle_repo.list_all().await {
            for track in tracks {
                if track.source == SubtitleSource::Downloaded {
                    let exists = track
                        .file_path
                        .as_deref()
                        .map(|p| Path::new(p).is_file())
                        .unwrap_or(false);
                    if !exists {
                        if self.subtitle_repo.delete(track.id).await.unwrap_or(false) {
                            dangling_subs += 1;
                        }
                    }
                }
            }
        }

        let artwork_dir = data_dir.join("artwork");
        let thumbs_dir = data_dir.join("thumbnails");
        let canon_artwork =
            std::fs::canonicalize(&artwork_dir).unwrap_or_else(|_| artwork_dir.clone());
        let canon_thumbs =
            std::fs::canonicalize(&thumbs_dir).unwrap_or_else(|_| thumbs_dir.clone());

        let is_managed_missing = |raw_path: &str| -> bool {
            let p = Path::new(raw_path);
            let under_managed = p.starts_with(&artwork_dir)
                || p.starts_with(&canon_artwork)
                || p.starts_with(&thumbs_dir)
                || p.starts_with(&canon_thumbs);
            under_managed && !p.is_file()
        };

        let mut dangling_art = 0usize;
        if let Ok(items) = self.media_repo.list_cache_references().await {
            for item in items {
                let clear_poster = item
                    .poster_path
                    .as_deref()
                    .map(is_managed_missing)
                    .unwrap_or(false);
                let clear_backdrop = item
                    .backdrop_path
                    .as_deref()
                    .map(is_managed_missing)
                    .unwrap_or(false);
                if (clear_poster || clear_backdrop)
                    && self
                        .media_repo
                        .clear_missing_artwork_slots(item.id, clear_poster, clear_backdrop)
                        .await
                        .unwrap_or(false)
                {
                    dangling_art += 1;
                }
            }
        }

        (dangling_subs, dangling_art)
    }
}

impl From<BackupValidationError> for MaintenanceError {
    fn from(err: BackupValidationError) -> Self {
        match err {
            BackupValidationError::NewerSchema { .. } => {
                MaintenanceError::BadRequest("BACKUP_NEWER_SCHEMA", err.to_string())
            }
            BackupValidationError::NoAdminUser => {
                MaintenanceError::BadRequest("BACKUP_NO_ADMIN", err.to_string())
            }
            BackupValidationError::TooLarge => {
                MaintenanceError::PayloadTooLarge(err.to_string())
            }
            _ => MaintenanceError::BadRequest("INVALID_BACKUP", err.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_validate_backup_filename_blocks_traversal_and_hidden_files() {
        assert_eq!(
            validate_backup_filename("kadr-manual-20261211-201500.db"),
            Ok("kadr-manual-20261211-201500.db")
        );
        assert!(validate_backup_filename(".tmp-backup-1.db").is_err());
        assert!(validate_backup_filename("../kadr.db").is_err());
        assert!(validate_backup_filename("sub/kadr.db").is_err());
        assert!(validate_backup_filename("kadr.sqlite").is_err());
        assert!(validate_backup_filename("").is_err());
    }
}
```

- [ ] **Step 4: Create `crates/kadr-server/src/maintenance/gc.rs` (5-category storage breakdown & orphan cache GC)**

Create `crates/kadr-server/src/maintenance/gc.rs`:

```rust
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
                referenced_thumb_paths
                    .insert(normalize_path_key(&thumb_extractor.cache_path(&canon_media)));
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
                audio_tracks: Vec::new(),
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
            if let Ok(rd) = std::fs::read_dir(&thumbs_dir) {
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
            if let Ok(rd) = std::fs::read_dir(&artwork_dir) {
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
                    let Ok(ft) = ph_entry.file_type() else { continue };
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
                                    let Ok(sh_ft) = sh_entry.file_type() else { continue };
                                    if sh_ft.is_symlink() {
                                        continue;
                                    }
                                    let sh_name =
                                        sh_entry.file_name().to_string_lossy().into_owned();
                                    let sh_path = sh_entry.path();
                                    if sh_ft.is_dir() {
                                        if &sh_name == expected_source_hash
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
                    let Ok(ft) = ph_entry.file_type() else { continue };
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
```

- [ ] **Step 5: Create `crates/kadr-server/src/maintenance/mod.rs` and export in `crates/kadr-server/src/lib.rs`**

Create `crates/kadr-server/src/maintenance/mod.rs`:

```rust
pub mod backups;
pub mod gc;
pub mod settings;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use deadpool_sqlite::Pool;
use kadr_ingest::watcher::{IngestMessage, IngestPipeline, LibraryWatcherRegistry};
use kadr_storage::error::StorageError;
use kadr_storage::repos::{
    LayoutOverrideRepository, LibraryRepository, MediaItemRepository, SettingsRepository,
    SubtitleRepository, UserRepository,
};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, Mutex, RwLock};
use tracing::{info, warn};

pub use backups::{
    list_vault_backups_sync, prune_scheduled_backups, validate_backup_filename, BackupEntry,
    BackupKind, RestoreBackupResponse,
};
pub use gc::{
    CacheGcCategoryStats, CacheGcReport, CategoryStorageUsage, StorageBreakdown, TMP_GRACE_DURATION,
};
pub use settings::{
    load_maintenance_settings, update_maintenance_settings, BackupSchedule, MaintenanceSettings,
    MaintenanceSettingsUpdate,
};

use crate::auth::jwt::JwtService;
use crate::auth::UserAuthTracker;
use crate::config::AppConfig;
use crate::events::EventBus;
use crate::layout::LayoutRegistry;
use crate::maintenance::settings::{record_last_gc_at, record_last_scheduled_backup_at};
use crate::storyboard::StoryboardService;
use crate::subtitles::SubtitleDeliveryService;

pub const MAINTENANCE_STARTUP_DELAY: Duration = Duration::from_secs(120);
pub const MAINTENANCE_TICK_INTERVAL: Duration = Duration::from_secs(15 * 60);
pub const AUTO_GC_INTERVAL_SECS: i64 = 86_400; // 24 hours

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MaintenanceStatusResponse {
    pub settings: MaintenanceSettings,
    pub storage: StorageBreakdown,
    pub backups: Vec<BackupEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum MaintenanceError {
    #[error("Another backup, restore, or cache cleanup operation is currently in progress")]
    Busy,
    #[error("{1}")]
    BadRequest(&'static str, String),
    #[error("{0}")]
    NotFound(String),
    #[error("{0}")]
    PayloadTooLarge(String),
    #[error("Storage error: {0}")]
    Storage(#[from] StorageError),
    #[error("{0}")]
    Internal(String),
}

#[derive(Clone)]
pub struct MaintenanceService {
    pub(crate) pool: Pool,
    pub(crate) config: Arc<RwLock<AppConfig>>,
    pub(crate) settings_repo: SettingsRepository,
    pub(crate) user_repo: UserRepository,
    pub(crate) lib_repo: LibraryRepository,
    pub(crate) media_repo: MediaItemRepository,
    pub(crate) subtitle_repo: SubtitleRepository,
    pub(crate) layout_override_repo: LayoutOverrideRepository,
    pub(crate) jwt_svc: JwtService,
    pub(crate) auth_tracker: UserAuthTracker,
    pub(crate) layout_registry: LayoutRegistry,
    pub(crate) storyboard_service: Arc<StoryboardService>,
    pub(crate) subtitle_service: Arc<SubtitleDeliveryService>,
    pub(crate) event_bus: Arc<EventBus>,
    pub(crate) watcher_registry: Option<LibraryWatcherRegistry>,
    pub(crate) pipeline: Option<Arc<IngestPipeline>>,
    pub(crate) ingest_tx: Option<mpsc::Sender<IngestMessage>>,
    op_lock: Arc<Mutex<()>>,
}

impl MaintenanceService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        pool: Pool,
        config: Arc<RwLock<AppConfig>>,
        jwt_svc: JwtService,
        auth_tracker: UserAuthTracker,
        layout_registry: LayoutRegistry,
        storyboard_service: Arc<StoryboardService>,
        subtitle_service: Arc<SubtitleDeliveryService>,
        event_bus: Arc<EventBus>,
    ) -> Self {
        Self {
            settings_repo: SettingsRepository::new(pool.clone()),
            user_repo: UserRepository::new(pool.clone()),
            lib_repo: LibraryRepository::new(pool.clone()),
            media_repo: MediaItemRepository::new(pool.clone()),
            subtitle_repo: SubtitleRepository::new(pool.clone()),
            layout_override_repo: LayoutOverrideRepository::new(pool.clone()),
            pool,
            config,
            jwt_svc,
            auth_tracker,
            layout_registry,
            storyboard_service,
            subtitle_service,
            event_bus,
            watcher_registry: None,
            pipeline: None,
            ingest_tx: None,
            op_lock: Arc::new(Mutex::new(())),
        }
    }

    pub fn with_ingest(
        mut self,
        watcher_registry: LibraryWatcherRegistry,
        pipeline: Arc<IngestPipeline>,
        ingest_tx: mpsc::Sender<IngestMessage>,
    ) -> Self {
        self.watcher_registry = Some(watcher_registry);
        self.pipeline = Some(pipeline);
        self.ingest_tx = Some(ingest_tx);
        self
    }

    pub async fn data_dir(&self) -> PathBuf {
        self.config.read().await.server.data_dir.clone()
    }

    pub async fn status(&self) -> MaintenanceStatusResponse {
        let settings = load_maintenance_settings(&self.settings_repo).await;
        let storage = self.storage_breakdown().await;
        let backups = self.list_backups().await;
        MaintenanceStatusResponse {
            settings,
            storage,
            backups,
        }
    }

    pub async fn update_settings(
        &self,
        update: MaintenanceSettingsUpdate,
    ) -> Result<MaintenanceSettings, MaintenanceError> {
        let updated = update_maintenance_settings(&self.settings_repo, update)
            .await
            .map_err(|msg| MaintenanceError::BadRequest("INVALID_SETTINGS", msg))?;
        let backups_dir = self.backups_dir().await;
        let keep = updated.backup_retention;
        let _ = tokio::task::spawn_blocking(move || prune_scheduled_backups(&backups_dir, keep))
            .await;
        Ok(updated)
    }

    pub async fn create_manual_backup(&self) -> Result<BackupEntry, MaintenanceError> {
        let _guard = self
            .op_lock
            .try_lock()
            .map_err(|_| MaintenanceError::Busy)?;
        self.create_snapshot_unlocked(BackupKind::Manual).await
    }

    pub async fn resolve_backup_path(&self, raw_filename: &str) -> Result<PathBuf, MaintenanceError> {
        let clean = validate_backup_filename(raw_filename)
            .map_err(|msg| MaintenanceError::BadRequest("INVALID_FILENAME", msg.to_string()))?;
        let path = self.backups_dir().await.join(clean);
        if !tokio::fs::try_exists(&path).await.unwrap_or(false) {
            return Err(MaintenanceError::NotFound(format!(
                "Backup '{}' not found",
                clean
            )));
        }
        Ok(path)
    }

    pub async fn delete_backup(&self, raw_filename: &str) -> Result<(), MaintenanceError> {
        let _guard = self
            .op_lock
            .try_lock()
            .map_err(|_| MaintenanceError::Busy)?;
        let path = self.resolve_backup_path(raw_filename).await?;
        tokio::fs::remove_file(&path)
            .await
            .map_err(|e| MaintenanceError::Internal(format!("Failed to delete backup: {e}")))?;
        Ok(())
    }

    pub async fn restore_from_vault(
        &self,
        raw_filename: &str,
        acting_admin_id: &str,
        acting_admin_username: &str,
    ) -> Result<RestoreBackupResponse, MaintenanceError> {
        let _guard = self
            .op_lock
            .try_lock()
            .map_err(|_| MaintenanceError::Busy)?;
        let clean_name = validate_backup_filename(raw_filename)
            .map_err(|msg| MaintenanceError::BadRequest("INVALID_FILENAME", msg.to_string()))?
            .to_string();
        let vault_path = self.resolve_backup_path(&clean_name).await?;
        let backups_dir = self.backups_dir().await;
        let staged_path = backups_dir.join(format!(".stage-restore-{}.db", uuid::Uuid::new_v4()));
        tokio::fs::copy(&vault_path, &staged_path)
            .await
            .map_err(|e| MaintenanceError::Internal(format!("Failed to stage backup copy: {e}")))?;

        self.restore_staged_file_unlocked(
            staged_path,
            clean_name,
            acting_admin_id,
            acting_admin_username,
        )
        .await
    }

    pub async fn restore_from_staged_upload(
        &self,
        staged_path: PathBuf,
        upload_label: String,
        acting_admin_id: &str,
        acting_admin_username: &str,
    ) -> Result<RestoreBackupResponse, MaintenanceError> {
        let _guard = match self.op_lock.try_lock() {
            Ok(g) => g,
            Err(_) => {
                let _ = tokio::fs::remove_file(&staged_path).await;
                return Err(MaintenanceError::Busy);
            }
        };
        self.restore_staged_file_unlocked(
            staged_path,
            upload_label,
            acting_admin_id,
            acting_admin_username,
        )
        .await
    }

    pub async fn run_cache_gc(&self, dry_run: bool) -> Result<CacheGcReport, MaintenanceError> {
        let _guard = self
            .op_lock
            .try_lock()
            .map_err(|_| MaintenanceError::Busy)?;
        let report = self.run_cache_gc_unlocked(dry_run).await?;
        if !dry_run {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs() as i64;
            record_last_gc_at(&self.settings_repo, now).await;
        }
        Ok(report)
    }

    /// Runs one scheduled maintenance tick (scheduled backup + 24h orphan cache GC) if due.
    pub async fn run_scheduled_tick(&self) {
        let Ok(_guard) = self.op_lock.try_lock() else {
            return;
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let settings = load_maintenance_settings(&self.settings_repo).await;

        if let Some(period) = settings.backup_schedule.interval_secs() {
            let due = settings
                .last_scheduled_backup_at
                .map(|last| now - last >= period)
                .unwrap_or(true);
            if due {
                match self.create_snapshot_unlocked(BackupKind::Scheduled).await {
                    Ok(entry) => {
                        record_last_scheduled_backup_at(&self.settings_repo, now).await;
                        let backups_dir = self.backups_dir().await;
                        let keep = settings.backup_retention;
                        let pruned = tokio::task::spawn_blocking(move || {
                            prune_scheduled_backups(&backups_dir, keep)
                        })
                        .await
                        .unwrap_or(0);
                        info!(
                            filename = %entry.filename,
                            size_bytes = entry.size_bytes,
                            pruned_old = pruned,
                            "Completed scheduled SQLite backup"
                        );
                    }
                    Err(e) => {
                        warn!(error = %e, "Scheduled SQLite backup failed");
                    }
                }
            }
        }

        let gc_due = settings
            .last_gc_at
            .map(|last| now - last >= AUTO_GC_INTERVAL_SECS)
            .unwrap_or(true);
        if gc_due {
            match self.run_cache_gc_unlocked(false).await {
                Ok(report) => {
                    record_last_gc_at(&self.settings_repo, now).await;
                    if report.total_orphan_files > 0 || report.dangling_db_rows_cleaned > 0 {
                        info!(
                            orphan_files = report.total_orphan_files,
                            reclaimed_bytes = report.total_reclaimed_bytes,
                            dangling_db_rows = report.dangling_db_rows_cleaned,
                            "Automatic 24h orphan cache GC completed"
                        );
                    }
                }
                Err(e) => {
                    warn!(error = %e, "Automatic 24h orphan cache GC failed");
                }
            }
        }
    }

    pub fn spawn_background_loop(self: Arc<Self>) -> tokio::task::JoinHandle<()> {
        tokio::spawn(async move {
            tokio::time::sleep(MAINTENANCE_STARTUP_DELAY).await;
            let mut interval = tokio::time::interval(MAINTENANCE_TICK_INTERVAL);
            loop {
                interval.tick().await;
                self.run_scheduled_tick().await;
            }
        })
    }
}
```

Add `pub mod maintenance;` in `crates/kadr-server/src/lib.rs`.

- [ ] **Step 6: Verify compilation, unit tests, `rustfmt`, and `clippy`**

Run:
```bash
cargo test -p kadr-server --lib maintenance
cargo fmt --all -- --check
cargo clippy -p kadr-server --lib -- -D warnings
```
Expected: All `maintenance` unit tests pass with `0` warnings.

- [ ] **Step 7: Commit Task 2**

```bash
git add crates/kadr-server/src/
git commit -m "feat(maintenance): add backup vault, live restore re-hydration, and orphan cache GC service"
```

---

### Task 3: Admin Maintenance HTTP Routes, `main.rs` Wiring & E2E Tests (`kadr-server`)

**Files:**
- Create: `crates/kadr-server/src/api/maintenance_routes.rs`
- Modify: `crates/kadr-server/src/api/mod.rs`
- Modify: `crates/kadr-server/src/main.rs`
- Create: `crates/kadr-server/tests/maintenance_routes_test.rs`

**Interfaces:**
- Consumes: Task 2 `MaintenanceService`, `RequireAdmin`, `MAX_BACKUP_BYTES` (`512 * 1024 * 1024`)
- Produces:
  - `GET /api/v1/admin/maintenance/status` -> `200 MaintenanceStatusResponse`
  - `PUT /api/v1/admin/maintenance/settings` -> `200 MaintenanceSettings`
  - `POST /api/v1/admin/backups` -> `201 { "backup": BackupEntry }`
  - `POST /api/v1/admin/backups/restore-upload` -> `200 RestoreBackupResponse` (up to `512 MiB` raw binary `.db` upload)
  - `GET /api/v1/admin/backups/{filename}` -> `200 application/vnd.sqlite3` attachment stream
  - `DELETE /api/v1/admin/backups/{filename}` -> `204 No Content`
  - `POST /api/v1/admin/backups/{filename}/restore` -> `200 RestoreBackupResponse`
  - `POST /api/v1/admin/cache/gc` -> `200 CacheGcReport`

- [ ] **Step 1: Create `crates/kadr-server/src/api/maintenance_routes.rs`**

Create `crates/kadr-server/src/api/maintenance_routes.rs`:

```rust
use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use kadr_storage::backup::MAX_BACKUP_BYTES;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::auth::jwt::RequireAdmin;
use crate::maintenance::{
    BackupEntry, CacheGcReport, MaintenanceError, MaintenanceService, MaintenanceSettings,
    MaintenanceSettingsUpdate, MaintenanceStatusResponse, RestoreBackupResponse,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBackupResponse {
    pub backup: BackupEntry,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CacheGcRequest {
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UploadRestoreQuery {
    pub filename: Option<String>,
}

fn map_maintenance_error(err: MaintenanceError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        MaintenanceError::Busy => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "code": "MAINTENANCE_BUSY",
                "error": err.to_string(),
            })),
        ),
        MaintenanceError::BadRequest(code, msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "code": code,
                "error": msg,
            })),
        ),
        MaintenanceError::NotFound(msg) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "code": "NOT_FOUND",
                "error": msg,
            })),
        ),
        MaintenanceError::PayloadTooLarge(msg) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({
                "code": "BACKUP_TOO_LARGE",
                "error": msg,
            })),
        ),
        MaintenanceError::Storage(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "code": "STORAGE_ERROR",
                "error": e.to_string(),
            })),
        ),
        MaintenanceError::Internal(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "code": "INTERNAL_ERROR",
                "error": msg,
            })),
        ),
    }
}

/// `GET /api/v1/admin/maintenance/status`
pub async fn get_maintenance_status(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
) -> Json<MaintenanceStatusResponse> {
    Json(svc.status().await)
}

/// `PUT /api/v1/admin/maintenance/settings`
pub async fn put_maintenance_settings(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Json(payload): Json<MaintenanceSettingsUpdate>,
) -> Result<Json<MaintenanceSettings>, (StatusCode, Json<serde_json::Value>)> {
    let updated = svc
        .update_settings(payload)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(updated))
}

/// `POST /api/v1/admin/backups`
pub async fn create_backup(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
) -> Result<(StatusCode, Json<CreateBackupResponse>), (StatusCode, Json<serde_json::Value>)> {
    let backup = svc
        .create_manual_backup()
        .await
        .map_err(map_maintenance_error)?;
    Ok((StatusCode::CREATED, Json(CreateBackupResponse { backup })))
}

/// `GET /api/v1/admin/backups/{filename}`
pub async fn download_backup(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Path(filename): Path<String>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let path = svc
        .resolve_backup_path(&filename)
        .await
        .map_err(map_maintenance_error)?;
    let clean_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("kadr-backup.db")
        .to_string();

    let file = tokio::fs::File::open(&path).await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to open backup file: {e}"
        )))
    })?;
    let meta = file.metadata().await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to stat backup file: {e}"
        )))
    })?;

    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/vnd.sqlite3"),
    );
    if let Ok(len_val) = header::HeaderValue::from_str(&meta.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, len_val);
    }
    if let Ok(disp) =
        header::HeaderValue::from_str(&format!("attachment; filename=\"{clean_name}\""))
    {
        headers.insert(header::CONTENT_DISPOSITION, disp);
    }

    Ok((StatusCode::OK, headers, Body::from_stream(stream)).into_response())
}

/// `DELETE /api/v1/admin/backups/{filename}`
pub async fn delete_backup(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Path(filename): Path<String>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    svc.delete_backup(&filename)
        .await
        .map_err(map_maintenance_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/admin/backups/{filename}/restore`
pub async fn restore_vault_backup(
    RequireAdmin(admin): RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Path(filename): Path<String>,
) -> Result<Json<RestoreBackupResponse>, (StatusCode, Json<serde_json::Value>)> {
    let resp = svc
        .restore_from_vault(&filename, &admin.id, &admin.username)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(resp))
}

/// `POST /api/v1/admin/backups/restore-upload`
pub async fn restore_uploaded_backup(
    RequireAdmin(admin): RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Query(query): Query<UploadRestoreQuery>,
    body: Body,
) -> Result<Json<RestoreBackupResponse>, (StatusCode, Json<serde_json::Value>)> {
    let backups_dir = svc.backups_dir().await;
    tokio::fs::create_dir_all(&backups_dir).await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to create backups staging directory: {e}"
        )))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&backups_dir, std::fs::Permissions::from_mode(0o700));
    }

    let staged_path = backups_dir.join(format!(".upload-restore-{}.db", uuid::Uuid::new_v4()));
    let mut file = tokio::fs::File::create(&staged_path).await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to create temporary upload file: {e}"
        )))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged_path, std::fs::Permissions::from_mode(0o600));
    }

    let mut total: u64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&staged_path).await;
                return Err(map_maintenance_error(MaintenanceError::BadRequest(
                    "UPLOAD_READ_ERROR",
                    format!("Failed reading uploaded backup stream: {e}"),
                )));
            }
        };
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_BACKUP_BYTES {
            drop(file);
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(map_maintenance_error(MaintenanceError::PayloadTooLarge(
                "Uploaded backup exceeds 512 MiB limit".to_string(),
            )));
        }
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(map_maintenance_error(MaintenanceError::Internal(format!(
                "Failed writing temporary backup upload: {e}"
            ))));
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&staged_path).await;
        return Err(map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed flushing temporary backup upload: {e}"
        ))));
    }
    drop(file);

    if total == 0 {
        let _ = tokio::fs::remove_file(&staged_path).await;
        return Err(map_maintenance_error(MaintenanceError::BadRequest(
            "INVALID_BACKUP",
            "Uploaded backup body is empty".to_string(),
        )));
    }

    let label = query
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                .take(80)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "uploaded-backup.db".to_string());

    let resp = svc
        .restore_from_staged_upload(staged_path, label, &admin.id, &admin.username)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(resp))
}

/// `POST /api/v1/admin/cache/gc`
pub async fn run_cache_gc(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    body: Option<Json<CacheGcRequest>>,
) -> Result<Json<CacheGcReport>, (StatusCode, Json<serde_json::Value>)> {
    let dry_run = body.map(|Json(b)| b.dry_run).unwrap_or(false);
    let report = svc
        .run_cache_gc(dry_run)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(report))
}

pub fn maintenance_routes() -> Router {
    Router::new()
        .route(
            "/api/v1/admin/maintenance/status",
            get(get_maintenance_status),
        )
        .route(
            "/api/v1/admin/maintenance/settings",
            axum::routing::put(put_maintenance_settings),
        )
        .route("/api/v1/admin/backups", post(create_backup))
        .route(
            "/api/v1/admin/backups/restore-upload",
            post(restore_uploaded_backup)
                .layer(DefaultBodyLimit::max(MAX_BACKUP_BYTES as usize + 1024 * 1024)),
        )
        .route(
            "/api/v1/admin/backups/{filename}",
            get(download_backup).delete(delete_backup),
        )
        .route(
            "/api/v1/admin/backups/{filename}/restore",
            post(restore_vault_backup),
        )
        .route("/api/v1/admin/cache/gc", post(run_cache_gc))
}
```

- [ ] **Step 2: Wire `maintenance_routes` & `Arc<MaintenanceService>` in `crates/kadr-server/src/api/mod.rs` and `crates/kadr-server/src/main.rs`**

In `crates/kadr-server/src/api/mod.rs`:
1. Declare `pub mod maintenance_routes;`.
2. In `create_router_with_ingest`, construct `default_maintenance_service`:
   ```rust
   let default_maintenance_service = Arc::new(crate::maintenance::MaintenanceService::new(
       media_repo.pool().clone(),
       config.clone(),
       jwt_svc.clone(),
       auth_tracker.clone(),
       layout_registry.clone(),
       storyboard_service.clone(),
       subtitle_service.clone(),
       event_bus.clone(),
   ));
   ```
3. Merge `.merge(maintenance_routes::maintenance_routes())` on `Router::new()`.
4. In the fallback extension middleware in `create_router_with_ingest`, insert `default_maintenance_service` when `req.extensions().get::<Arc<crate::maintenance::MaintenanceService>>().is_none()` (matching `OnlineSubtitleService`, `MetadataService`, and `StoryboardService`).

In `crates/kadr-server/src/main.rs`:
1. Construct the production `maintenance_service` (using the outer `auth_tracker`, `storyboard_service`, `subtitle_service`, `watcher_registry`, `pipeline`, and `ingest_tx`):
   ```rust
   let maintenance_service = Arc::new(
       kadr_server::maintenance::MaintenanceService::new(
           pool.clone(),
           shared_config.clone(),
           jwt_svc.clone(),
           auth_tracker.clone(),
           layout_registry.clone(),
           storyboard_service.clone(),
           subtitle_service.clone(),
           event_bus.clone(),
       )
       .with_ingest(
           watcher_registry.clone(),
           pipeline.clone(),
           ingest_tx.clone(),
       ),
   );
   let maintenance_handle = maintenance_service.clone().spawn_background_loop();
   ```
2. Add `.layer(axum::Extension(maintenance_service))` on `app`.
3. On graceful shutdown (right beside `backfill_handle.abort()`), call `maintenance_handle.abort();`.

- [ ] **Step 3: Write comprehensive integration & E2E tests in `crates/kadr-server/tests/maintenance_routes_test.rs`**

Create `crates/kadr-server/tests/maintenance_routes_test.rs` covering:
1. **`test_admin_rbac_and_filename_validation_on_maintenance_routes`**:
   - Verifies unauthenticated (`401`) and `Standard` user (`403`) rejection across `GET /status`, `PUT /settings`, `POST /backups`, `GET /backups/{f}` (including `?token=<standard_jwt>`), `DELETE /backups/{f}`, `POST /backups/{f}/restore`, `POST /backups/restore-upload`, and `POST /cache/gc`.
   - Verifies `GET /api/v1/admin/backups/.hidden.db` and `DELETE /api/v1/admin/backups/bad.txt` return `400 INVALID_FILENAME`.
2. **`test_full_backup_mutate_live_restore_download_and_upload_restore_e2e`**:
   - Seeds Admin + Standard user (`alice`), a `Movies` library with an item, a scoped layout override on `home`, and `server.name = "Original Home Cinema"`.
   - Calls `POST /api/v1/admin/backups` (`201 Created`), downloads the `.db` bytes via `GET /api/v1/admin/backups/{filename}?token=<admin_jwt>` (verifying `SQLite format 3\0` header and `Content-Disposition`).
   - Mutates live server: creates post-backup user `bob` (mints `bob_jwt`, verifies `GET /api/v1/auth/me` returns `200`), rotates `alice`'s PIN (`token_version` bumped), updates `PUT /api/v1/system/config` `name = "Mutated Name"`, saves a new scoped layout title `"Mutated Home"`, and deletes `Movies` library.
   - Calls `POST /api/v1/admin/backups/{filename}/restore`:
     - Asserts `safety_backup.kind == "pre_restore"` exists in vault;
     - Asserts `requires_relogin == false` and returned `session_token` works on subsequent admin calls;
     - Asserts `bob_jwt` immediately fails with `401 Unauthorized` (`UserAuthTracker` re-seeded in memory without restart!);
     - Asserts `GET /api/v1/discovery` immediately reflects `"name": "Original Home Cinema"`;
     - Asserts `GET /api/v1/screens/home` immediately reflects the pre-mutation layout (`LayoutRegistry` reloaded in memory!).
   - Uploads the downloaded `.db` binary via `POST /api/v1/admin/backups/restore-upload?filename=external-copy.db` and verifies `restored_from == "external-copy.db"` and `200 OK`, plus verifies uploading non-SQLite bytes returns `400 INVALID_BACKUP`.
3. **`test_orphan_cache_gc_dry_run_clean_tmp_grace_and_offline_mount_safety`**:
   - Creates real `<data_dir>/{thumbnails,artwork,storyboards,subtitles,subtitles_cache}` directories.
   - Seeds 1 active local video file (`active.mkv`) + 1 offline/unmounted DB item (`/mnt/nas_offline/unmounted.mkv`) + 1 active subtitle + 1 dangling `downloaded` subtitle row (pointing to a missing file under `<data_dir>/subtitles/99/missing.srt`).
   - Seeds:
     - `thumbnails/`: active hash `.jpg`, offline-item hash `.jpg` (must be KEPT!), orphan `deadbeef.jpg` (ORPHAN), fresh `.tmp.1.jpg` (mtime = now, KEPT), expired `.tmp.old.jpg` (backdated mtime by 20 minutes via `std::fs::File::set_modified`, ORPHAN).
     - `artwork/`: referenced `item_1_poster.jpg` (KEPT), unreferenced `item_999_poster.jpg` (ORPHAN).
     - `storyboards/`: active `items/<active_path_hash>/<current_source_hash>/manifest.json` (KEPT), superseded `items/<active_path_hash>/old_source_hash/0.jpg` (ORPHAN), offline-item `items/<offline_path_hash>/any_source_hash/0.jpg` (KEPT — offline mount safety!), deleted-item `items/deleted_path_hash/src/0.jpg` & `frames/deleted_path_hash/f.jpg` (ORPHAN).
     - `subtitles/`: referenced `<data_dir>/subtitles/1/os_1.srt` (KEPT), unreferenced `<data_dir>/subtitles/888/stale.srt` (ORPHAN).
     - `subtitles_cache/`: `.charset_v2` (KEPT), `<active_sub_id>.vtt` (KEPT), `99999.vtt` (ORPHAN), fresh `1.vtt.tmp.abc` (KEPT).
   - Calls `POST /api/v1/admin/cache/gc` with `{"dry_run": true}`: verifies exact per-category `orphan_files` counts and `dangling_db_rows_cleaned == 1`, and confirms all orphan files still exist on disk.
   - Calls `POST /api/v1/admin/cache/gc` with `{"dry_run": false}`: verifies all orphan files, expired `.tmp`, empty `subtitles/888/` dir, and the dangling `downloaded` DB row are removed, while all active files, offline-mount thumbnails/storyboards, `.charset_v2`, and fresh `.tmp` files remain intact.
4. **`test_scheduled_backup_tick_and_retention_preserves_manual_and_pre_restore`**:
   - Sets `backup_schedule = "daily"`, `backup_retention = 2`, creates 1 manual backup + 3 scheduled backups, verifies `prune_scheduled_backups` / `PUT /settings` keeps 2 scheduled backups + the manual backup.

- [ ] **Step 4: Run tests, `rustfmt`, and `clippy`**

Run:
```bash
cargo test -p kadr-server --test maintenance_routes_test
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
```
Expected: All tests pass, `rustfmt` and `clippy` exit `0`.

- [ ] **Step 5: Commit Task 3**

```bash
git add crates/kadr-server/
git commit -m "feat(api): expose admin SQLite backup/restore and orphan cache GC endpoints"
```

---

### Task 4: Frontend `<MaintenancePanel />` in `Server Config`, Vitest Suites & Docs (`web/` & `docs/`)

**Files:**
- Modify: `web/src/types/index.ts`
- Modify: `web/src/api/client.ts`
- Modify: `web/src/api/client.test.ts`
- Create: `web/src/components/admin/MaintenancePanel.tsx`
- Create: `web/src/components/admin/MaintenancePanel.test.tsx`
- Modify: `web/src/components/admin/AdminDashboard.tsx`
- Modify: `web/src/components/admin/AdminDashboard.test.tsx`
- Modify: `web/src/App.tsx`
- Modify: `README.md`
- Modify: `docs/CLIENT_GUIDE.md`

**Interfaces:**
- Consumes: Task 3 REST endpoints (`/api/v1/admin/maintenance/status`, `/api/v1/admin/maintenance/settings`, `/api/v1/admin/backups`, `/api/v1/admin/backups/restore-upload`, `/api/v1/admin/backups/{filename}`, `/api/v1/admin/backups/{filename}/restore`, `/api/v1/admin/cache/gc`)
- Produces:
  - TypeScript types in `web/src/types/index.ts`: `BackupSchedule`, `BackupKind`, `BackupEntry`, `MaintenanceSettings`, `UpdateMaintenanceSettingsPayload`, `CategoryStorageUsage`, `StorageBreakdown`, `MaintenanceStatusResponse`, `RestoreBackupResponse`, `CacheGcCategoryStats`, `CacheGcReport`
  - `ApiClient` methods in `web/src/api/client.ts`: `getMaintenanceStatus()`, `updateMaintenanceSettings(payload)`, `createBackup()`, `downloadBackup(filename)`, `deleteBackup(filename)`, `restoreBackup(filename)`, `restoreBackupUpload(file)`, `runCacheGc(dryRun)`
  - `<MaintenancePanel />` rendered inside `AdminDashboard` (`activeTab === 'config'`)

- [ ] **Step 1: Add TypeScript maintenance types & `ApiClient` methods + `client.test.ts` tests**

In `web/src/types/index.ts`, add:

```typescript
// Maintenance, Backups & Orphan Cache GC
export type BackupSchedule = 'off' | 'daily' | 'weekly';
export type BackupKind = 'manual' | 'scheduled' | 'pre_restore';

export interface MaintenanceSettings {
  backup_schedule: BackupSchedule;
  backup_retention: number;
  last_scheduled_backup_at: number | null;
  last_gc_at: number | null;
}

export interface UpdateMaintenanceSettingsPayload {
  backup_schedule?: BackupSchedule;
  backup_retention?: number;
}

export interface BackupEntry {
  filename: string;
  kind: BackupKind;
  size_bytes: number;
  created_at: number;
}

export interface CategoryStorageUsage {
  bytes: number;
  file_count: number;
}

export interface StorageBreakdown {
  database_bytes: number;
  backups_bytes: number;
  total_cache_bytes: number;
  thumbnails: CategoryStorageUsage;
  artwork: CategoryStorageUsage;
  storyboards: CategoryStorageUsage;
  subtitles: CategoryStorageUsage;
  subtitles_cache: CategoryStorageUsage;
}

export interface MaintenanceStatusResponse {
  settings: MaintenanceSettings;
  storage: StorageBreakdown;
  backups: BackupEntry[];
}

export interface RestoreBackupResponse {
  restored_from: string;
  safety_backup: BackupEntry;
  reconciled_dangling_subtitles: number;
  reconciled_dangling_artwork: number;
  session_token: string | null;
  requires_relogin: boolean;
}

export interface CacheGcCategoryStats {
  orphan_files: number;
  reclaimed_bytes: number;
}

export interface CacheGcReport {
  dry_run: boolean;
  total_orphan_files: number;
  total_reclaimed_bytes: number;
  dangling_db_rows_cleaned: number;
  thumbnails: CacheGcCategoryStats;
  artwork: CacheGcCategoryStats;
  storyboards: CacheGcCategoryStats;
  subtitles: CacheGcCategoryStats;
  subtitles_cache: CacheGcCategoryStats;
}
```

In `web/src/api/client.ts`, add:

```typescript
  // Database Backups, Live Restore & Orphan Cache GC (Admin)
  public async getMaintenanceStatus(): Promise<MaintenanceStatusResponse> {
    return this.request<MaintenanceStatusResponse>('/api/v1/admin/maintenance/status');
  }

  public async updateMaintenanceSettings(
    payload: UpdateMaintenanceSettingsPayload
  ): Promise<MaintenanceSettings> {
    return this.request<MaintenanceSettings>('/api/v1/admin/maintenance/settings', {
      method: 'PUT',
      body: JSON.stringify(payload),
    });
  }

  public async createBackup(): Promise<{ backup: BackupEntry }> {
    return this.request<{ backup: BackupEntry }>('/api/v1/admin/backups', {
      method: 'POST',
    });
  }

  public async downloadBackup(filename: string): Promise<Blob> {
    const token = this.getToken();
    const headers: Record<string, string> = {};
    if (token) {
      headers['Authorization'] = `Bearer ${token}`;
    }
    const response = await fetch(
      `${this.baseUrl}/api/v1/admin/backups/${encodeURIComponent(filename)}`,
      { method: 'GET', headers }
    );
    if (!response.ok) {
      let msg = `HTTP ${response.status}`;
      try {
        const errJson = await response.json();
        if (errJson?.error) msg = errJson.error;
      } catch {
        // ignore non-json error body
      }
      throw new ApiError(response.status, msg);
    }
    return response.blob();
  }

  public async deleteBackup(filename: string): Promise<void> {
    await this.request<void>(
      `/api/v1/admin/backups/${encodeURIComponent(filename)}`,
      { method: 'DELETE' }
    );
  }

  public async restoreBackup(filename: string): Promise<RestoreBackupResponse> {
    return this.request<RestoreBackupResponse>(
      `/api/v1/admin/backups/${encodeURIComponent(filename)}/restore`,
      { method: 'POST' }
    );
  }

  public async restoreBackupUpload(file: Blob, filename?: string): Promise<RestoreBackupResponse> {
    const token = this.getToken();
    const headers: Record<string, string> = {
      'Content-Type': 'application/octet-stream',
    };
    if (token) {
      headers['Authorization'] = `Bearer ${token}`;
    }
    const query = filename ? `?filename=${encodeURIComponent(filename)}` : '';
    const response = await fetch(
      `${this.baseUrl}/api/v1/admin/backups/restore-upload${query}`,
      {
        method: 'POST',
        headers,
        body: file,
      }
    );
    const data = await response.json().catch(() => null);
    if (!response.ok) {
      throw new ApiError(
        response.status,
        data?.error || `Restore upload failed (HTTP ${response.status})`,
        data,
        data?.code
      );
    }
    return data as RestoreBackupResponse;
  }

  public async runCacheGc(dryRun: boolean): Promise<CacheGcReport> {
    return this.request<CacheGcReport>('/api/v1/admin/cache/gc', {
      method: 'POST',
      body: JSON.stringify({ dry_run: dryRun }),
    });
  }
```

Add unit tests in `web/src/api/client.test.ts` covering `getMaintenanceStatus`, `updateMaintenanceSettings`, `createBackup`, `downloadBackup`, `deleteBackup`, `restoreBackup`, `restoreBackupUpload`, and `runCacheGc`.

- [ ] **Step 2: Build `web/src/components/admin/MaintenancePanel.tsx` & `MaintenancePanel.test.tsx`**

Create `web/src/components/admin/MaintenancePanel.tsx`:
- Props:
  ```typescript
  export interface MaintenancePanelProps {
    onDatabaseRestored?: () => void;
    onRequiresRelogin?: () => void;
  }
  ```
- Loads `api.getMaintenanceStatus()` on mount (gracefully handling mocks where `api.getMaintenanceStatus` might not be stubbed in unrelated older tests by checking `typeof api.getMaintenanceStatus === 'function'`).
- **Database Backups & Restore Card:**
  - **Create Backup** button (`api.createBackup()`), **Restore from File...** button triggering `<input data-testid="backup-upload-input" type="file" accept=".db,.sqlite,.sqlite3" className="hidden" />`.
  - **Automatic Schedule** controls: segmented toggle buttons (`Off`, `Daily`, `Weekly` with `aria-pressed`), `#backup-retention-input` (`min=1`, `max=30`), and **Save Schedule** button (`api.updateMaintenanceSettings(...)`).
  - **Saved Backups** list showing filename, badge (`Manual`, `Scheduled`, `Pre-Restore`), formatted size (`formatBytes`), formatted timestamp, and **Download** (`aria-label="Download backup <filename>"`, triggering browser `<a download>` via `URL.createObjectURL` + `URL.revokeObjectURL`), **Restore** (`aria-label="Restore backup <filename>"`), and **Delete** (`aria-label="Delete backup <filename>"`).
  - **Restore Confirmation Modal** (`role="dialog"`, `aria-modal="true"`): triggered by clicking **Restore** on a vault row or selecting a `.db` file to upload. Warns that live catalog/users/layouts/settings will be replaced and notes that an automatic `Pre-Restore` safety backup will be saved first. Clicking **Restore Database Now**:
    - Calls `api.restoreBackup(filename)` or `api.restoreBackupUpload(file, file.name)`.
    - If `resp.requires_relogin` is `true`: calls `api.clearToken()` and `onRequiresRelogin?.()`.
    - Else if `resp.session_token`: calls `api.setToken(resp.session_token)`, reloads maintenance status, invokes `onDatabaseRestored?.()`, and shows a success alert naming `resp.safety_backup.filename`.
- **Storage Footprint & Orphan Cache Cleanup Card:**
  - Renders 7 compact stat tiles: `SQLite Database`, `Saved Backups`, `Thumbnails`, `Cached Artwork`, `Storyboards`, `Downloaded Subtitles`, and `Subtitle WebVTT Cache`.
  - **Scan Orphans (Dry Run)** (`api.runCacheGc(true)`) and **Clean Orphans Now** (`api.runCacheGc(false)`) buttons.
  - Renders the `CacheGcReport` summary banner (`dry_run: true` preview message vs `dry_run: false` reclaimed summary + `storage` refresh).

Write `web/src/components/admin/MaintenancePanel.test.tsx` testing:
1. Initial status render (storage breakdown tiles, saved backups list, schedule controls) and saving schedule updates (`Daily`, retention `14`).
2. Creating a manual backup, downloading a backup, and deleting a backup.
3. Restoring a vault backup via confirmation dialog: verifies `api.setToken('rotated-jwt')` and `onDatabaseRestored` callback, plus `requires_relogin: true` triggering `api.clearToken()` and `onRequiresRelogin`.
4. Uploading an external `.db` file via `backup-upload-input` $\to$ confirmation modal $\to$ `api.restoreBackupUpload`.
5. Running **Scan Orphans (Dry Run)** followed by **Clean Orphans Now** and verifying reported counts/bytes.

- [ ] **Step 3: Integrate `<MaintenancePanel />` into `AdminDashboard.tsx` & `App.tsx` and update `AdminDashboard.test.tsx`**

In `web/src/components/admin/AdminDashboard.tsx`:
- Add optional `onRequiresRelogin?: () => void;` to `AdminDashboardProps`.
- Inside `{activeTab === 'config' && (...)}` right below `</form>`, render:
  ```tsx
  <MaintenancePanel
    onDatabaseRestored={() => {
      void loadData();
      onLibrariesChange?.();
    }}
    onRequiresRelogin={onRequiresRelogin}
  />
  ```
In `web/src/App.tsx`:
- Pass `onRequiresRelogin={handleSignOut}` (the existing sign-out / session-reset handler in `App.tsx`) to `<AdminDashboard />`.
In `web/src/components/admin/AdminDashboard.test.tsx`:
- Add a test switching to the `Server Config` tab and asserting both `Server & Pipeline Configuration` and `Database Backups & Restore` / `Orphan Cache Cleanup` render cleanly.

- [ ] **Step 4: Update `README.md` and `docs/CLIENT_GUIDE.md`**

- In `README.md` (`Key Features` & `Workspace Structure`), mention Online SQLite Backups & Live In-Process Restore (`VACUUM INTO` + `rusqlite::backup::Backup`, scheduled retention) and 5-category Orphan Cache Garbage Collection under `Administration > Server Config`.
- In `docs/CLIENT_GUIDE.md`, add a concise section documenting the 7 `/api/v1/admin/maintenance/*`, `/api/v1/admin/backups*`, and `/api/v1/admin/cache/gc` endpoints, request/response schemas, `session_token` rotation on live restore, and `409 MAINTENANCE_BUSY` / `400 BACKUP_NO_ADMIN` / `400 BACKUP_NEWER_SCHEMA` error codes.

- [ ] **Step 5: Run Vitest, frontend production build, Cargo format/clippy, and tests**

Run:
```bash
npm --prefix web test -- --run --maxWorkers=2
npm --prefix web run build
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
Expected: 100% pass with `0` warnings and `0` new Cargo/npm dependencies.

- [ ] **Step 6: Commit Task 4**

```bash
git add web/ README.md docs/CLIENT_GUIDE.md
git commit -m "feat(web,docs): add Server Config MaintenancePanel for SQLite backups/restore and cache GC"
```
