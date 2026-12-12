use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kadr_core::events::SystemEvent;
use kadr_core::models::{validate_server_name, UserRole, SERVER_NAME_SETTING_KEY};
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
    backups_dir.join(format!(
        "{prefix}-{ts}-{}.db",
        uuid::Uuid::new_v4().simple()
    ))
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
        for suffix in ["-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", self.0.display()));
        }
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
        let validated_info = tokio::task::spawn_blocking(move || {
            validate_and_prepare_restore_db(&staged_for_validate)
        })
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
        let safety_backup = self
            .create_snapshot_unlocked(BackupKind::PreRestore)
            .await?;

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

        // Reload AppConfig server.name & plugin settings against startup baselines
        let saved_server_name = self
            .settings_repo
            .get(SERVER_NAME_SETTING_KEY)
            .await
            .ok()
            .flatten()
            .and_then(|raw| validate_server_name(&raw).ok());
        let base_plugins = self.base_plugin_settings.clone();
        let reloaded_plugins =
            crate::plugins::settings::load_plugin_settings(&self.settings_repo, base_plugins).await;
        let (data_dir, debounce_millis) = {
            let mut cfg = self.config.write().await;
            cfg.server.name = saved_server_name.unwrap_or_else(|| self.base_server_name.clone());
            cfg.plugins = reloaded_plugins;
            (cfg.server.data_dir.clone(), cfg.scanner.debounce_millis)
        };

        // Reload LayoutRegistry
        let active_libraries = self.lib_repo.get_all().await?;
        let scoped_overrides = self
            .layout_override_repo
            .list_all()
            .await
            .unwrap_or_default();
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
                let has_existing_path = lib.paths.iter().any(|p| p.exists()) || lib.path.exists();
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
        let now_ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        self.event_bus.publish(SystemEvent::LayoutChanged {
            screen_id: "home".to_string(),
            user_id: None,
            target_device: None,
            timestamp: now_ts,
        });
        for lib in &active_libraries {
            self.event_bus.publish(SystemEvent::LibraryUpdated {
                library_id: lib.id.clone(),
                item_count: 0,
                timestamp: now_ts,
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
                    if !exists && self.subtitle_repo.delete(track.id).await.unwrap_or(false) {
                        dangling_subs += 1;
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
            BackupValidationError::TooLarge => MaintenanceError::PayloadTooLarge(err.to_string()),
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
        assert!(validate_backup_filename(".db").is_err());
        assert!(validate_backup_filename("bad..name.db").is_err());
    }

    #[test]
    fn test_next_unique_backup_path_and_prune_scheduled_preserves_manual_and_pre_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();

        let p1 = next_unique_backup_path(dir, BackupKind::Manual, 1_797_020_130);
        assert_eq!(
            p1.file_name().unwrap().to_str().unwrap(),
            "kadr-manual-20261211-201530.db"
        );
        std::fs::write(&p1, b"x").unwrap();

        let p2 = next_unique_backup_path(dir, BackupKind::Manual, 1_797_020_130);
        assert_eq!(
            p2.file_name().unwrap().to_str().unwrap(),
            "kadr-manual-20261211-201530-2.db"
        );

        // Create 4 scheduled backups and 1 pre-restore backup + 1 hidden temp file
        for name in [
            "kadr-scheduled-20261201-010000.db",
            "kadr-scheduled-20261202-010000.db",
            "kadr-scheduled-20261203-010000.db",
            "kadr-scheduled-20261204-010000.db",
            "kadr-pre-restore-20261205-010000.db",
            ".tmp-backup-99-0.db",
        ] {
            std::fs::write(dir.join(name), b"sqlite-stub").unwrap();
        }

        let listed = list_vault_backups_sync(dir);
        assert_eq!(listed.len(), 6); // 1 manual + 4 scheduled + 1 pre-restore (hidden ignored)

        let pruned = prune_scheduled_backups(dir, 2);
        assert_eq!(pruned, 2);

        let remaining = list_vault_backups_sync(dir);
        assert_eq!(remaining.len(), 4);
        assert_eq!(
            remaining
                .iter()
                .filter(|b| b.kind == BackupKind::Scheduled)
                .count(),
            2
        );
        assert!(remaining.iter().any(|b| b.kind == BackupKind::Manual));
        assert!(remaining.iter().any(|b| b.kind == BackupKind::PreRestore));
    }

    #[test]
    fn test_temp_file_cleanup_removes_sqlite_wal_shm_and_journal_sidecars() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join(".stage-restore-test.db");
        let wal = tmp.path().join(".stage-restore-test.db-wal");
        let shm = tmp.path().join(".stage-restore-test.db-shm");
        let journal = tmp.path().join(".stage-restore-test.db-journal");

        for p in [&db, &wal, &shm, &journal] {
            std::fs::write(p, b"sidecar").unwrap();
        }
        {
            let _guard = TempFileCleanup(db.clone());
        }
        for p in [&db, &wal, &shm, &journal] {
            assert!(!p.exists(), "expected {:?} to be cleaned up", p);
        }
    }
}
