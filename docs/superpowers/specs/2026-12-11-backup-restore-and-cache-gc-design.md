# Online SQLite Backup/Restore & Orphan Cache Garbage Collection Design (`v0.7` Part 1)

**Date:** 2026-12-11  
**Status:** Draft (Pending User Spec Review)

---

## 1. Overview & Goals

Deliver **Part 1 of 2** of the **`v0.7.0` Production Operations & Docker Packaging** milestone on the path to `v1.0.0`:

1. **Part 1 (this spec):** Online SQLite Backup/Restore (`VACUUM INTO` vault snapshots, browser `.db` download/upload, safety pre-restore rollback snapshots, live in-process `rusqlite::backup::Backup` hot-swap + in-memory server state re-hydration, and optional `Off` / `Daily` / `Weekly` scheduled backups with retention pruning) + Per-Category Storage Breakdown & Orphan Cache Garbage Collection (`thumbnails/`, `artwork/`, `storyboards/`, `subtitles/`, `subtitles_cache/` dry-run + 1-click clean + automatic 24h background sweep) integrated into `Administration > Server Config`.
2. **Part 2 (next spec):** Official Multi-Arch Docker Image (`linux/amd64` + `linux/arm64` bundling static `kadr`, `web/dist`, and `ffmpeg`/`ffprobe`), `docker-compose.yml`, container healthcheck, and automated GHCR publishing in `.github/workflows/release.yml`.

### 1.1 Primary Goals

- **Zero-Downtime Online SQLite Backups:** Snapshot the live WAL database into compact, defragmented standalone `.db` files inside `<data_dir>/backups/` via `VACUUM INTO` without pausing active video streams or blocking concurrent SQLite readers.
- **Safe Live In-Process Restore with 1-Click Rollback:** Validate candidate `.db` files (either stored in `<data_dir>/backups/` or uploaded from the admin's browser) in isolation (`SQLite format 3\0` header, `PRAGMA integrity_check(1)`, `PRAGMA foreign_key_check`, forward schema migration via `run_migrations`, core Kadr table checks, and $\ge 1$ `admin` user guard), automatically snapshot a `kadr-pre-restore-*.db` rollback file first, atomically copy pages into the live database via SQLite's Online Backup API (`rusqlite::backup::Backup`), and immediately re-hydrate all in-memory server state without restarting the process.
- **Optional Scheduled Backups & Retention Policy:** Allow admins to configure `Off` (default), `Daily`, or `Weekly` automatic backups keeping the last `N` (`1..=30`, default `7`) scheduled snapshots while never auto-deleting manual or pre-restore snapshots.
- **Orphan Cache Garbage Collection & Post-Restore Reconciliation:** Provide live disk-usage visibility across `database`, `backups`, `thumbnails`, `artwork`, `storyboards`, `subtitles`, and `subtitles_cache`, support both **Dry Run** (`dry_run: true`) and **Clean Now** (`dry_run: false`) sweeps plus an automatic 24-hour background sweep, protect active in-flight `.tmp` writes via a 10-minute grace window, and clean dangling `downloaded` subtitle rows or missing `<data_dir>/artwork/` pointers after database restores.
- **Integrated `Server Config` Admin UX:** Render `<MaintenancePanel />` directly inside the existing **`Administration > Server Config`** tab so `AdminDashboard` stays uncluttered.

### 1.2 Architectural Invariants Preserved

- **Zero New Cargo or npm Dependencies:** Enables only the built-in `"backup"` Cargo feature flag on existing `rusqlite = "0.32.1"` in `kadr-storage` and uses raw `application/octet-stream` streaming uploads for browser `.db` restores (avoiding `axum` `multipart` dependencies). `Cargo.lock` and `web/package-lock.json` gain **zero** new packages.
- **Zero Database Schema Migrations:** All maintenance schedule/retention/timestamp settings persist in the existing `settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)` SQLite table (`SettingsRepository`).
- **Media Library Non-Destructiveness:** Orphan Cache GC operates **exclusively** inside Kadr's own `<data_dir>/{thumbnails,artwork,storyboards,subtitles,subtitles_cache}` subdirectories and **never** deletes or modifies any file inside user media library roots (including user sidecar posters, backdrops, `.nfo`, or `.srt`/`.vtt`/`.ass` files).
- **Strict Admin RBAC & File Permissions:** All `/api/v1/admin/maintenance/*`, `/api/v1/admin/backups*`, and `/api/v1/admin/cache/gc` routes require `RequireAdmin`. `<data_dir>/backups/` is created with `0700` permissions and every backup `.db` file is written with `0600` owner-only permissions on Unix because `kadr.db` contains Argon2 PIN hashes and provider API keys.

---

## 2. Backend Storage & Maintenance Architecture (`kadr-storage` & `kadr-server`)

### 2.1 Storage Primitives (`crates/kadr-storage/src/backup.rs` & `migrations.rs`)

Enable `features = ["bundled", "chrono", "backup"]` on `rusqlite` in `crates/kadr-storage/Cargo.toml` and expose `LATEST_SCHEMA_VERSION: u32` (`migrations().len() as u32`, currently `19`) in `crates/kadr-storage/src/migrations.rs`.

Add `crates/kadr-storage/src/backup.rs` with three pure storage primitives:

1. **`pub async fn vacuum_into_file(pool: &Pool, target_path: &Path) -> Result<u64>`**
   - Creates parent directory (`0700` on Unix if newly created).
   - Generates a unique sibling temp path `<parent>/.tmp-backup-<pid>-<counter>.db` (removing any stale file at that exact path).
   - Executes `conn.execute("VACUUM INTO ?1", [tmp_path_str])` inside `conn.interact(...)`.
   - Sets `0600` file permissions on Unix (`std::os::unix::fs::PermissionsExt::from_mode(0o600)`).
   - Atomically renames `tmp_path` $\to$ `target_path` and returns `metadata.len()`.
   - Cleans up `tmp_path` on any error.

2. **`pub fn validate_and_prepare_restore_db(staged_path: &Path) -> std::result::Result<ValidatedBackupInfo, BackupValidationError>`** *(blocking function invoked via `tokio::task::spawn_blocking`)*
   - Rejects missing/empty files or files exceeding `MAX_BACKUP_BYTES` (`512 * 1024 * 1024`, `512 MiB`).
   - Reads the first 16 bytes and verifies exact `b"SQLite format 3\0"` magic header (`BackupValidationError::NotSqlite`).
   - Opens `staged_path` with `rusqlite::Connection::open(staged_path)` (`PRAGMA busy_timeout = 5000; PRAGMA journal_mode = DELETE;` so validation/migration leaves a clean single-file DB).
   - Queries `PRAGMA user_version`: if `user_version as u32 > LATEST_SCHEMA_VERSION`, aborts with `BackupValidationError::NewerSchema { backup_version, supported_version: LATEST_SCHEMA_VERSION }` before touching anything.
   - Runs `PRAGMA integrity_check(1)` and requires `"ok"` (`BackupValidationError::CorruptDatabase`).
   - Verifies core Kadr tables exist in `sqlite_master` (`users`, `libraries`, `media_items`) so an arbitrary non-Kadr SQLite file is rejected cleanly (`BackupValidationError::NotKadrDatabase`) rather than having empty Kadr tables created on top of an unrelated SQLite file.
   - Runs `crate::migrations::run_migrations(&mut conn)` so valid backups from earlier Kadr versions (`v0.4.x`, `v0.5.x`, `v0.6.x`) upgrade cleanly in place on the temporary staged copy.
   - Runs `PRAGMA foreign_key_check` (logging/rejecting on FK corruption if non-empty).
   - Verifies `SELECT COUNT(*) FROM users WHERE LOWER(role) = 'admin'` is $\ge 1$ (`BackupValidationError::NoAdminUser`), preventing accidental self-lockout from restoring an unbootstrapped empty database.
   - Returns `ValidatedBackupInfo { original_schema_version, migrated_schema_version, user_count, admin_count, library_count, media_item_count }`.

3. **`pub async fn restore_database_online(pool: &Pool, validated_source_path: &Path) -> Result<()>`**
   - Acquires a pooled destination connection from `pool.get().await?` and runs `conn.interact(...)`:
     - Opens `src_conn = Connection::open_with_flags(validated_source_path, OpenFlags::SQLITE_OPEN_READ_ONLY)?`.
     - Temporarily sets `PRAGMA foreign_keys = OFF` on `dst_conn` for the page-level overwrite, runs `rusqlite::backup::Backup::new(&src_conn, dst_conn)?.run_to_completion(256, Duration::from_millis(5), None)?`, restores `PRAGMA foreign_keys = ON`, and executes `let _ = dst_conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE);");`.

Add two lightweight helper queries on existing repositories for GC & post-restore reconciliation:
- **`MediaItemRepository::list_cache_references(&self) -> Result<Vec<MediaCacheRef>>`**: single `SELECT id, library_id, item_type, file_path, duration_seconds, video_codec, container, poster_path, backdrop_path FROM media_items` query returning lightweight structs without hydrating full JSON cast/genres/audio_tracks vectors.
- **`MediaItemRepository::clear_missing_artwork_slot(&self, item_id: i64, clear_poster: bool, clear_backdrop: bool) -> Result<()>`**: clears `poster_path = NULL, poster_source = NULL` and/or `backdrop_path = NULL` when a referenced file inside `<data_dir>/artwork/` no longer exists on disk.
- **`SubtitleRepository::list_all(&self) -> Result<Vec<SubtitleTrack>>`**: `SELECT ... FROM subtitles ORDER BY id ASC` for subtitle cache & downloaded file reconciliation.

---

### 2.2 Backup Vault & Live Re-Hydration (`crates/kadr-server/src/maintenance/`)

Organize server maintenance logic under `crates/kadr-server/src/maintenance/`:
- `mod.rs` — `MaintenanceService`, operation mutex (`try_lock` / `lock`), background loop runner, and public types.
- `settings.rs` — `BackupSchedule` (`Off`, `Daily`, `Weekly`), `MaintenanceSettings`, `MaintenanceSettingsUpdate`, load/save via `SettingsRepository`.
- `backups.rs` — Vault filename naming/parsing/validation, listing, manual/scheduled/pre-restore snapshot creation, scheduled retention pruning, and live restore + in-memory state re-hydration.
- `gc.rs` — `StorageBreakdown`, `CacheGcCategoryStats`, `CacheGcReport`, and the 5-category orphan cache scanner/cleaner.

#### 2.2.1 Vault Naming & Validation Rules

- Vault directory: `<data_dir>/backups/`.
- Canonical generated filenames:
  - Manual: `kadr-manual-YYYYMMDD-HHMMSS.db` (if a file with the same second exists, append `-2`, `-3`, ... before `.db`)
  - Scheduled: `kadr-scheduled-YYYYMMDD-HHMMSS.db`
  - Pre-restore safety snapshot: `kadr-pre-restore-YYYYMMDD-HHMMSS.db`
- Strict filename validator `validate_backup_filename(name: &str) -> Result<&str, &'static str>`:
  - Non-empty, length $\le 128$, ends with `.db`, does not start with `.` (blocks hidden `.tmp-*` / `.upload-*` files), and contains only `[A-Za-z0-9._-]` (blocks `/`, `\`, `..`, NUL, and shell/header metacharacters).
- `BackupKind` is inferred from filename prefix (`kadr-scheduled-` $\to$ `scheduled`, `kadr-pre-restore-` $\to$ `pre_restore`, everything else valid `*.db` $\to$ `manual`).
- `BackupEntry`:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
  pub struct BackupEntry {
      pub filename: String,
      pub kind: BackupKind, // "manual" | "scheduled" | "pre_restore"
      pub size_bytes: u64,
      pub created_at: i64,  // Unix epoch seconds from file mtime
  }
  ```

#### 2.2.2 Concurrency Control

- `MaintenanceService` holds `op_lock: Arc<tokio::sync::Mutex<()>>`:
  - User-triggered HTTP mutations (`create_backup`, `delete_backup`, `restore_from_vault`, `restore_from_upload`, `run_cache_gc`) use `try_lock()` and return `409 Conflict` (`{"code": "MAINTENANCE_BUSY", "error": "Another backup, restore, or cache cleanup operation is currently in progress"}`) if busy, so HTTP requests never pile up waiting behind a slow disk operation.
  - Background scheduled ticks also use `try_lock()` and quietly skip/retry on the next tick if an admin operation is running.

#### 2.2.3 Live Restore Execution & In-Memory State Re-Hydration

When restoring from either a vault file (`POST /api/v1/admin/backups/{filename}/restore`) or an uploaded `.db` stream (`POST /api/v1/admin/backups/restore-upload`):

1. **Stage & Isolate:** Copy vault file (or stream upload body capped at `512 MiB`) into `<data_dir>/backups/.stage-restore-<uuid>.db` (`0600`). Always delete `.stage-restore-<uuid>.db` on drop/exit.
2. **Validate & Migrate Staged Copy:** Run `validate_and_prepare_restore_db(&staged_path)` via `spawn_blocking`. If invalid, return `400 Bad Request` (`INVALID_BACKUP`, `BACKUP_NEWER_SCHEMA`, or `BACKUP_NO_ADMIN`) before touching live state or creating a redundant pre-restore file.
3. **Create Pre-Restore Safety Snapshot:** Run `vacuum_into_file(&pool, &pre_restore_path)` producing `kadr-pre-restore-YYYYMMDD-HHMMSS.db`. If snapshotting fails, abort restore before touching `kadr.db`.
4. **Online Atomic Database Overwrite:** Run `restore_database_online(&pool, &staged_path)`.
5. **Re-Hydrate Live Server State:**
   - **Users & Auth (`UserAuthTracker` + Admin Session Continuity):** Load `users = user_repo.list_all().await?`, call `auth_tracker.seed_from_users(&users)`. Look up the restoring admin (`acting_admin_id`, or fallback by case-insensitive `acting_admin_username` if still ` UserRole::Admin`):
     - If found with `role == UserRole::Admin`, mint a fresh JWT via `JwtService::generate_token(&restored_admin)` (carrying the restored `token_version`) and return `session_token: Some(token), requires_relogin: false`.
     - Otherwise return `session_token: None, requires_relogin: true`.
   - **Layouts (`LayoutRegistry`):** Add `LayoutRegistry::reset_and_reload(config_screens_dir, data_screens_dir, scoped_entries, &active_libraries)` which resets the registry back to built-in `Home` / `Movies` / `Shows`, reloads optional disk JSON overrides, reloads `layout_overrides` rows from SQLite, and registers default screens for active libraries.
   - **Runtime Config (`AppConfig`):** Reload `server.name` (falling back to config default if unset in restored `settings`) and `PluginSettings` (`load_plugin_settings`) into `Arc<RwLock<AppConfig>>`.
   - **Subtitles & Filesystem Watchers:** Add `SubtitleDeliveryService::clear_probed_cache()` to clear `probed_embedded_items`. If `LibraryWatcherRegistry`, `IngestPipeline`, and `ingest_tx` are wired (production server), reconcile active filesystem watchers against `lib_repo.get_all().await?` (aborting watchers for libraries removed by the restore and starting watchers for local libraries present in the restored DB whose paths exist on disk).
   - **Post-Restore Filesystem Reconciliation:**
     - Delete `subtitles` rows where `source == SubtitleSource::Downloaded` and `!Path::new(&track.file_path).exists()` (`reconciled_dangling_subtitles`).
     - Clear `poster_path` / `backdrop_path` on `media_items` rows where the stored path is inside `<data_dir>/artwork/` or `<data_dir>/thumbnails/` and the file does not exist on disk (`reconciled_dangling_artwork`), so items fall back cleanly to on-demand thumbnail generation / next metadata backfill instead of serving broken `404` poster URLs.
   - **Broadcast Refresh Events:** Publish `SystemEvent::LayoutChanged` (`"home"`) and `SystemEvent::LibraryUpdated` for each active library on `EventBus` so connected clients refresh shelves immediately.

---

### 2.3 Storage Breakdown & Orphan Cache GC (`crates/kadr-server/src/maintenance/gc.rs`)

Add `StoryboardService::cache_root(&self) -> &Path`, `StoryboardService::is_source_in_flight(&self, source_hash: &str) -> bool`, and `StoryboardService::compute_expected_hashes_for_item(&self, file_path: &Path, duration_seconds: i64) -> (HashSet<String>, Option<String>)` (returning valid `path_hash` values for raw + canonical path and, if the file exists on disk, its current `source_hash`) so `gc.rs` reuses the exact hash functions from `storyboard/service.rs` with zero hash drift.

#### 2.3.1 GC Rules Across the 5 Managed Directories

`TMP_GRACE_WINDOW = Duration::from_secs(600)` (10 minutes): any temporary file (`.tmp*`, `*.tmp`, `*.vtt.tmp.*`) whose `mtime` is within the last 10 minutes is **never** flagged or deleted.

| Category | Directory | Kept (Referenced) Files | Flagged / Deleted as Orphan |
| :--- | :--- | :--- | :--- |
| `thumbnails` | `<data_dir>/thumbnails/` | Any file matching an existing `media_items.poster_path`, OR `<sha256(item.file_path)>.jpg` (raw or canonical `file_path`) for any existing `media_items` row; fresh `.tmp.*` files (`< 10m`). | Unreferenced `*.jpg` files and stale `.tmp.*` files (`>= 10m`). |
| `artwork` | `<data_dir>/artwork/` | Any file matching an existing `media_items.poster_path` or `media_items.backdrop_path` (compared both raw and canonicalized); fresh `.*.tmp` files (`< 10m`). | Unreferenced `item_*` image files and stale `.*.tmp` files (`>= 10m`). On `!dry_run`, also clears dangling `<data_dir>/artwork/*` or `<data_dir>/thumbnails/*` DB pointers whose target file is missing. |
| `storyboards` | `<data_dir>/storyboards/` | `items/<path_hash>/<source_hash>/**` where `path_hash` belongs to an active video `MediaItem` (`has_video_stream(item)`) AND (`source_hash == current_source_hash` OR `storyboard_service.is_source_in_flight(&source_hash)`, or all `<source_hash>` subdirs for that `path_hash` if the media file is temporarily unmounted/unreachable so offline NAS mounts never wipe valid storyboards!); `frames/<path_hash>/**` where `path_hash` belongs to an active video `MediaItem` (excluding stale `.tmp.*` `>= 10m`). | `items/<path_hash>/` and `frames/<path_hash>/` for deleted items, superseded `<source_hash>/` directories when an existing local video file's `mtime`/`size` changed and is not in-flight, and stale `.tmp.*` files (`>= 10m`). |
| `subtitles` | `<data_dir>/subtitles/` | Any file referenced by `subtitles.file_path` (`source = 'downloaded'`). | Unreferenced files under `<data_dir>/subtitles/**` (plus pruning empty `<item_id>/` subdirectories on `!dry_run`, and pruning dangling `downloaded` DB rows whose file under `<data_dir>/subtitles/` is missing). |
| `subtitles_cache` | `<data_dir>/subtitles_cache/` | `.charset_v2` stamp file, `<subtitle_id>.vtt` for every existing `subtitles.id`, and fresh `*.vtt.tmp.*` files (`< 10m`). | `<stale_id>.vtt` files whose `subtitle_id` is no longer in `subtitles`, and stale `*.vtt.tmp.*` files (`>= 10m`). |

> **Offline Mount Safety Note:** If a library sits on an external USB drive or NFS/SMB share that is temporarily disconnected, `media_items` rows still exist in SQLite:
> - `thumbnails/` keeps `<sha256(item.file_path)>.jpg` even while `item.file_path` is unreachable;
> - `artwork/` keeps `poster_path` / `backdrop_path`;
> - `storyboards/` keeps `items/<path_hash>/*` and `frames/<path_hash>/*` whenever `item.file_path` does not currently exist on disk (only pruning superseded `<source_hash>` siblings when the media file *is* present with a newer fingerprint);
> - `subtitles/` and `subtitles_cache/` are keyed by `<data_dir>` local paths and `subtitles.id`, unaffected by media mount availability.

---

### 2.4 Persisted Maintenance Settings & Background Scheduler

Persisted keys in `settings` (`SettingsRepository`):
- `maintenance.backup_schedule`: `"off"` (default) | `"daily"` | `"weekly"`
- `maintenance.backup_retention`: integer string `"1"`..=`"30"` (default `"7"`)
- `maintenance.last_scheduled_backup_at`: Unix epoch seconds string (optional)
- `maintenance.last_gc_at`: Unix epoch seconds string (optional)

Background maintenance task spawned in `crates/kadr-server/src/main.rs` (aborted cleanly on graceful shutdown alongside `backfill_handle` and `prune_handle`):
- Initial delay: `120s` after server startup.
- Check interval: every `15 minutes` (`900s`):
  1. **Scheduled Backup Check:** Reloads `MaintenanceSettings` from `SettingsRepository`. If `backup_schedule` is `Daily` (`86_400s`) or `Weekly` (`604_800s`) and `last_scheduled_backup_at` is `None` or `now - last >= period_secs`, creates `kadr-scheduled-YYYYMMDD-HHMMSS.db`, updates `maintenance.last_scheduled_backup_at`, and deletes oldest `kadr-scheduled-*.db` files beyond `backup_retention`.
  2. **24h Orphan Cache GC Check:** If `last_gc_at` is `None` or `now - last_gc >= 86_400`, runs `run_cache_gc(false)` (`dry_run = false`) and updates `maintenance.last_gc_at`.

---

## 3. REST API Specification (`crates/kadr-server/src/api/maintenance_routes.rs`)

All endpoints require `RequireAdmin` (returning `401` when unauthenticated and `403` for `Standard` users). `GET /api/v1/admin/backups/{filename}` additionally accepts `?token=<admin_jwt>` (using the same query-token fallback pattern as media download routes, failing closed with `401`/`403` on invalid or non-admin tokens) so browsers can stream large `.db` downloads natively if desired, while `api.downloadBackup(filename)` in the Web SPA uses authenticated `fetch` + Blob download.

### 3.1 `GET /api/v1/admin/maintenance/status`
Returns `200 OK`:
```json
{
  "settings": {
    "backup_schedule": "daily",
    "backup_retention": 7,
    "last_scheduled_backup_at": 1797010000,
    "last_gc_at": 1797005000
  },
  "storage": {
    "database_bytes": 4194304,
    "backups_bytes": 8126464,
    "total_cache_bytes": 54525952,
    "thumbnails": { "bytes": 12582912, "file_count": 310 },
    "artwork": { "bytes": 18874368, "file_count": 240 },
    "storyboards": { "bytes": 20971520, "file_count": 95 },
    "subtitles": { "bytes": 1048576, "file_count": 18 },
    "subtitles_cache": { "bytes": 1048576, "file_count": 22 }
  },
  "backups": [
    {
      "filename": "kadr-manual-20261211-201500.db",
      "kind": "manual",
      "size_bytes": 4063232,
      "created_at": 1797012900
    }
  ]
}
```

### 3.2 `PUT /api/v1/admin/maintenance/settings`
Request body:
```json
{
  "backup_schedule": "weekly",
  "backup_retention": 10
}
```
Validates `backup_retention` in `1..=30` (`400 INVALID_SETTINGS` otherwise), persists to `settings`, prunes excess `kadr-scheduled-*.db` files immediately if retention was lowered, and returns `200 OK` with updated `MaintenanceSettings`.

### 3.3 `POST /api/v1/admin/backups`
Creates a manual snapshot via `VACUUM INTO` and returns `201 Created`:
```json
{
  "backup": {
    "filename": "kadr-manual-20261211-201500.db",
    "kind": "manual",
    "size_bytes": 4063232,
    "created_at": 1797012900
  }
}
```

### 3.4 `GET /api/v1/admin/backups/{filename}` & `DELETE /api/v1/admin/backups/{filename}`
- `GET`: Validates `filename`, opens `<data_dir>/backups/<filename>`, streams via `64 KiB` `ReaderStream` with `Content-Type: application/vnd.sqlite3`, `Content-Length`, and `Content-Disposition: attachment; filename="<filename>"`.
- `DELETE`: Validates `filename`, deletes `<data_dir>/backups/<filename>` (`404` if absent, `409 MAINTENANCE_BUSY` if locked), returns `204 No Content`.

### 3.5 `POST /api/v1/admin/backups/{filename}/restore` & `POST /api/v1/admin/backups/restore-upload`
- `POST /api/v1/admin/backups/{filename}/restore`: Restores from `<data_dir>/backups/<filename>`.
- **POST /api/v1/admin/backups/restore-upload** (mounted BEFORE `/api/v1/admin/backups/{filename}` or on a non-overlapping literal path so Axum cleanly matches it, configured with `.layer(DefaultBodyLimit::max(512 * 1024 * 1024))`, optional `?filename=my-backup.db` label for display): Streams request body chunks into `<data_dir>/backups/.upload-<uuid>.db` enforcing the `512 MiB` cap (`413 Payload Too Large` if exceeded), then runs the exact same validation $\to$ pre-restore snapshot $\to$ online restore $\to$ live re-hydration pipeline.
- Both return `200 OK` (`RestoreBackupResponse`):
  ```json
  {
    "restored_from": "kadr-manual-20261211-201500.db",
    "safety_backup": {
      "filename": "kadr-pre-restore-20261211-201600.db",
      "kind": "pre_restore",
      "size_bytes": 4063232,
      "created_at": 1797012960
    },
    "reconciled_dangling_subtitles": 0,
    "reconciled_dangling_artwork": 0,
    "session_token": "eyJ...",
    "requires_relogin": false
  }
  ```

### 3.6 `POST /api/v1/admin/cache/gc`
Request body: `{ "dry_run": true }` (defaults to `false` if omitted).  
Returns `200 OK` (`CacheGcReport`):
```json
{
  "dry_run": true,
  "total_orphan_files": 5,
  "total_reclaimed_bytes": 1843200,
  "dangling_db_rows_cleaned": 1,
  "thumbnails": { "orphan_files": 2, "reclaimed_bytes": 204800 },
  "artwork": { "orphan_files": 1, "reclaimed_bytes": 409600 },
  "storyboards": { "orphan_files": 1, "reclaimed_bytes": 1024000 },
  "subtitles": { "orphan_files": 0, "reclaimed_bytes": 0 },
  "subtitles_cache": { "orphan_files": 1, "reclaimed_bytes": 204800 }
}
```

---

## 4. Frontend Admin UX (`web/src/components/admin/MaintenancePanel.tsx`)

Render `<MaintenancePanel onRestored={handleDatabaseRestored} onRequiresRelogin={onSessionExpired} />` inside `AdminDashboard.tsx` when `activeTab === 'config'`, right below the `Server & Pipeline Configuration` `<form>`.

1. **Card 1 — Database Backups & Live Restore:**
   - Header actions: **Create Backup** (`POST /api/v1/admin/backups`) and **Restore from File...** (`<input type="file" accept=".db,.sqlite,.sqlite3" />` $\to$ confirmation modal $\to$ `POST /api/v1/admin/backups/restore-upload`).
   - **Automatic Backup Schedule** row: segmented button group (`Off`, `Daily`, `Weekly`), numeric `Keep last` (`1–30`) scheduled backups input, `Last scheduled backup` timestamp badge, and **Save Schedule** button (`PUT /api/v1/admin/maintenance/settings`).
   - **Saved Backups Table / List:** displays each `BackupEntry` with filename, kind pill (`Manual` / `Scheduled` / `Pre-Restore`), formatted timestamp, formatted byte size, and **Download**, **Restore**, and **Delete** buttons.
   - **Confirmation Modal before Restore:** clearly explains that live users, watch progress, layouts, and settings will be replaced by the selected snapshot, notes that an automatic `Pre-Restore` safety backup will be created first, and requires explicit **Restore Database Now** confirmation.
   - **Post-Restore Client Handling:**
     - If `resp.session_token` is present: calls `api.setToken(resp.session_token)` so `localStorage` and future requests use the restored `token_version` seamlessly, refreshes `MaintenancePanel` + `AdminDashboard` (`loadData()` + `onLibrariesChange?.()`), and displays a success banner naming the `safety_backup.filename`.
     - If `resp.requires_relogin` is `true`: clears the stale token (`api.setToken(null)`) and reloads/returns to auth onboarding cleanly.

2. **Card 2 — Storage Footprint & Orphan Cache Cleanup:**
   - Displays byte sizes and file counts for **SQLite Database**, **Saved Backups**, **Thumbnails**, **Cached Artwork**, **Storyboards & Frames**, **Downloaded Subtitles**, and **Subtitle WebVTT Cache**.
   - Action buttons: **Scan Orphans (Dry Run)** (`dry_run: true`) and **Clean Orphans Now** (`dry_run: false`).
   - Displays a clear result callout showing total orphaned files, reclaimable/reclaimed disk space, per-category counts when non-zero, and last automatic GC timestamp.

---

## 5. Testing & Verification Strategy

1. **`kadr-storage` Integration Tests (`crates/kadr-storage/tests/backup_restore_test.rs`):**
   - `vacuum_into_file` produces a valid standalone SQLite database with `0600` permissions on Unix while concurrent pool readers are active.
   - `validate_and_prepare_restore_db` rejects non-SQLite files, truncated/corrupt SQLite files, non-Kadr SQLite files missing core tables, backups with `user_version > LATEST_SCHEMA_VERSION`, and backups with `0` admin users.
   - `validate_and_prepare_restore_db` upgrades an older schema SQLite DB (e.g. `user_version = 15`) up to `LATEST_SCHEMA_VERSION` via `run_migrations`.
   - `restore_database_online` atomically overwrites a live WAL pool's tables and FTS5 index, and subsequent pooled repository queries immediately read the restored state cleanly.

2. **`kadr-server` Integration & E2E Tests (`crates/kadr-server/tests/maintenance_routes_test.rs`):**
   - Admin RBAC enforcement (`401` unauthenticated, `403` `Standard` user across all maintenance/backup/GC endpoints, including `?token=` on backup download).
   - Full backup $\to$ mutate (delete user, add library, change layout & `server.name`) $\to$ live vault restore journey: verifies `kadr-pre-restore-*.db` creation, rotated `session_token` validity, immediate `UserAuthTracker` revocation of post-backup users, `LayoutRegistry` & `server.name` rollback without restart, and binary `.db` download + `restore-upload` round-trip.
   - Orphan Cache GC E2E: seeds active + orphaned files across `thumbnails/`, `artwork/`, `storyboards/{items,frames}/`, `subtitles/`, and `subtitles_cache/` plus a fresh `.tmp` file (`< 10m`) and an old `.tmp` file (`> 10m`, backdated mtime) and a dangling `downloaded` subtitle row; verifies `dry_run: true` reports exact counts without deleting anything, and `dry_run: false` deletes only the orphans + old `.tmp` + dangling DB row while preserving active files, `.charset_v2`, and the fresh `.tmp` file.
   - Scheduled backup retention test: verifies `prune_scheduled_backups` deletes only excess `kadr-scheduled-*.db` files while leaving `kadr-manual-*.db` and `kadr-pre-restore-*.db` untouched.

3. **Frontend Vitest Suites (`MaintenancePanel.test.tsx`, `AdminDashboard.test.tsx`, `client.test.ts`):**
   - `api` client unit tests for all 7 maintenance/backup/GC methods (including binary Blob download and `File` body `restoreBackupUpload`).
   - `MaintenancePanel` component tests covering status rendering, schedule save, manual backup creation, restore confirmation modal + `session_token` rotation, file-upload restore, backup deletion, and dry-run $\to$ clean-now orphan GC.
   - `AdminDashboard` `'config'` tab integration test verifying `<MaintenancePanel />` renders alongside `Server & Pipeline Configuration`.

4. **Documentation Updates:**
   - Update `README.md` and `docs/CLIENT_GUIDE.md` documenting Online SQLite Backups, Live Restore, Scheduled Retention, and Orphan Cache GC endpoints & behavior.
