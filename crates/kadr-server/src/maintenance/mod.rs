pub mod backups;
pub mod gc;
pub mod settings;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kadr_ingest::watcher::{IngestMessage, IngestPipeline, LibraryWatcherRegistry};
use kadr_storage::error::StorageError;
use kadr_storage::repos::{
    LayoutOverrideRepository, LibraryRepository, MediaItemRepository, SettingsRepository,
    SubtitleRepository, UserRepository,
};
use kadr_storage::StoragePool;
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
use crate::config::{AppConfig, PluginSettings};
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
    pub(crate) pool: StoragePool,
    pub(crate) config: Arc<RwLock<AppConfig>>,
    pub(crate) base_server_name: String,
    pub(crate) base_plugin_settings: PluginSettings,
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
        pool: StoragePool,
        config: Arc<RwLock<AppConfig>>,
        jwt_svc: JwtService,
        auth_tracker: UserAuthTracker,
        layout_registry: LayoutRegistry,
        storyboard_service: Arc<StoryboardService>,
        subtitle_service: Arc<SubtitleDeliveryService>,
        event_bus: Arc<EventBus>,
    ) -> Self {
        let (base_server_name, base_plugin_settings) = match config.try_read() {
            Ok(cfg) => (cfg.server.name.clone(), cfg.plugins.clone()),
            Err(_) => {
                let def = AppConfig::default();
                (def.server.name, def.plugins)
            }
        };
        Self {
            settings_repo: SettingsRepository::new(pool.clone()),
            user_repo: UserRepository::new(pool.clone()),
            lib_repo: LibraryRepository::new(pool.clone()),
            media_repo: MediaItemRepository::new(pool.clone()),
            subtitle_repo: SubtitleRepository::new(pool.clone()),
            layout_override_repo: LayoutOverrideRepository::new(pool.clone()),
            pool,
            config,
            base_server_name,
            base_plugin_settings,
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

    pub fn with_config_baselines(
        mut self,
        base_server_name: String,
        base_plugin_settings: PluginSettings,
    ) -> Self {
        self.base_server_name = base_server_name;
        self.base_plugin_settings = base_plugin_settings;
        self
    }

    pub fn is_busy(&self) -> bool {
        self.op_lock.try_lock().is_err()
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
        let _ =
            tokio::task::spawn_blocking(move || prune_scheduled_backups(&backups_dir, keep)).await;
        Ok(updated)
    }

    pub async fn create_manual_backup(&self) -> Result<BackupEntry, MaintenanceError> {
        let _guard = self
            .op_lock
            .try_lock()
            .map_err(|_| MaintenanceError::Busy)?;
        self.create_snapshot_unlocked(BackupKind::Manual).await
    }

    pub async fn resolve_backup_path(
        &self,
        raw_filename: &str,
    ) -> Result<PathBuf, MaintenanceError> {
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
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&staged_path, std::fs::Permissions::from_mode(0o600));
        }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{AppConfig, StoryboardSettings};
    use filetime_fallback::backdate_mtime;
    use kadr_core::ast::{ScreenId, ScreenLayout, TargetDevice};
    use kadr_core::events::SystemEvent;
    use kadr_core::models::{
        LibraryAccessMode, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
        SERVER_NAME_SETTING_KEY,
    };
    use kadr_core::subtitles::{SubtitleFormat, SubtitleSource, SubtitleTrack};
    use kadr_ingest::thumbnail::ThumbnailExtractor;
    use kadr_storage::pool::{create_pool, initialize_database};

    mod filetime_fallback {
        use std::path::Path;
        use std::time::{Duration, SystemTime, UNIX_EPOCH};

        pub fn backdate_mtime(path: &Path, age: Duration) {
            #[cfg(unix)]
            {
                use std::ffi::CString;
                use std::os::unix::ffi::OsStrExt;

                let target = SystemTime::now()
                    .checked_sub(age)
                    .unwrap_or(UNIX_EPOCH)
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default();
                let ts = [
                    libc::timespec {
                        tv_sec: target.as_secs() as libc::time_t,
                        tv_nsec: 0,
                    },
                    libc::timespec {
                        tv_sec: target.as_secs() as libc::time_t,
                        tv_nsec: 0,
                    },
                ];
                let c_path = CString::new(path.as_os_str().as_bytes()).unwrap();
                unsafe {
                    libc::utimensat(libc::AT_FDCWD, c_path.as_ptr(), ts.as_ptr(), 0);
                }
            }
        }
    }

    async fn build_test_harness(
        tmp: &tempfile::TempDir,
    ) -> (MaintenanceService, User, Arc<EventBus>) {
        let data_dir = tmp.path().join("data");
        std::fs::create_dir_all(&data_dir).unwrap();
        let db_path = data_dir.join("kadr.db");

        let pool = create_pool(&db_path, 4).unwrap();
        initialize_database(&pool).await.unwrap();

        let mut cfg = AppConfig::default();
        cfg.server.data_dir = data_dir.clone();
        cfg.storage.database_path = db_path;
        let config = Arc::new(RwLock::new(cfg));

        let jwt_svc = JwtService::new("unit-test-secret-0123456789abcdef", 3600);
        let auth_tracker = UserAuthTracker::new();
        let layout_registry = LayoutRegistry::new();
        let storyboard_service = Arc::new(StoryboardService::with_availability_override(
            data_dir.join("storyboards"),
            StoryboardSettings::default(),
            "ffmpeg".to_string(),
            false,
        ));
        let subtitle_repo = SubtitleRepository::new(pool.clone());
        let media_repo = MediaItemRepository::new(pool.clone());
        let subtitle_service = Arc::new(SubtitleDeliveryService::with_dirs(
            data_dir.join("subtitles_cache"),
            data_dir.clone(),
            subtitle_repo,
            media_repo,
        ));
        let event_bus = Arc::new(EventBus::default_bus());

        let svc = MaintenanceService::new(
            pool,
            config,
            jwt_svc,
            auth_tracker.clone(),
            layout_registry,
            storyboard_service,
            subtitle_service,
            event_bus.clone(),
        );

        let admin = User {
            id: "admin-1".to_string(),
            username: "boody".to_string(),
            pin_hash: "argon2id-dummy-hash".to_string(),
            role: UserRole::Admin,
            created_at: 1_700_000_000,
            avatar_color: Some("#E50914".to_string()),
            token_version: 1,
            library_access_mode: LibraryAccessMode::All,
            allowed_library_ids: Vec::new(),
        };
        svc.user_repo.create_strict(&admin).await.unwrap();
        auth_tracker.seed_from_users(std::slice::from_ref(&admin));

        (svc, admin, event_bus)
    }

    #[tokio::test]
    async fn test_backup_vault_crud_restore_rehydration_and_dangling_reconcile() {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, admin, event_bus) = build_test_harness(&tmp).await;
        let data_dir = svc.data_dir().await;
        let media_root = tmp.path().join("media_lib");
        std::fs::create_dir_all(&media_root).unwrap();

        // Seed state A (will be backed up)
        svc.settings_repo
            .set(SERVER_NAME_SETTING_KEY, "Cinema One")
            .await
            .unwrap();
        svc.settings_repo
            .set("plugins.enabled", "true")
            .await
            .unwrap();
        svc.lib_repo
            .create(
                "lib-movies",
                "Indie Films",
                &media_root,
                MediaType::Movie,
                false,
                None,
            )
            .await
            .unwrap();

        let custom_home = ScreenLayout::new(ScreenId::Home, "Custom Home From Backup", vec![]);
        svc.layout_override_repo
            .upsert("home", Some(&admin.id), TargetDevice::Tv, &custom_home, 100)
            .await
            .unwrap();

        // Insert a media item pointing to a managed poster & downloaded subtitle that will be missing later
        let missing_poster = data_dir.join("artwork").join("poster-gone.jpg");
        let external_backdrop = media_root.join("fanart-on-nas.jpg");
        let item = MediaItem {
            id: None,
            library_id: "lib-movies".to_string(),
            item_type: MediaType::Movie,
            title: "Stalker".to_string(),
            original_title: None,
            release_year: Some(1979),
            added_at: 1_700_000_100,
            file_path: media_root.join("Stalker.mkv"),
            file_name: "Stalker.mkv".to_string(),
            file_size: 1024,
            technical: TechnicalInfo {
                duration_seconds: 120,
                video_codec: Some("h264".to_string()),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata {
                poster_path: Some(missing_poster.to_string_lossy().into_owned()),
                backdrop_path: Some(external_backdrop.to_string_lossy().into_owned()),
                ..Default::default()
            },
            locked_fields: Vec::new(),
        };
        svc.media_repo.upsert_batch(&[item]).await.unwrap();
        let stored_item = svc
            .media_repo
            .list_cache_references()
            .await
            .unwrap()
            .into_iter()
            .next()
            .unwrap();

        let dangling_sub_path = data_dir
            .join("subtitles")
            .join(stored_item.id.to_string())
            .join("en.srt");
        svc.subtitle_repo
            .create(&SubtitleTrack {
                id: 0,
                media_item_id: stored_item.id,
                source: SubtitleSource::Downloaded,
                language: "en".to_string(),
                title: None,
                format: SubtitleFormat::Srt,
                file_path: Some(dangling_sub_path.to_string_lossy().into_owned()),
                stream_index: None,
                is_default: false,
                is_forced: false,
                created_at: 1_700_000_200,
            })
            .await
            .unwrap();

        // Take manual snapshot of State A
        let manual = svc.create_manual_backup().await.unwrap();
        assert_eq!(manual.kind, BackupKind::Manual);
        assert!(manual.size_bytes > 0);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let dir_mode = std::fs::metadata(svc.backups_dir().await)
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            let file_mode = std::fs::metadata(svc.backups_dir().await.join(&manual.filename))
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(dir_mode, 0o700);
            assert_eq!(file_mode, 0o600);
        }

        // Mutate live DB to State B (divergent server name, extra user, different library)
        svc.settings_repo
            .set(SERVER_NAME_SETTING_KEY, "Mutated Server")
            .await
            .unwrap();
        svc.settings_repo
            .set("plugins.enabled", "false")
            .await
            .unwrap();
        let transient_user = User {
            id: "user-temp".to_string(),
            username: "guest".to_string(),
            pin_hash: String::new(),
            role: UserRole::Standard,
            created_at: 1_700_000_500,
            avatar_color: None,
            token_version: 0,
            library_access_mode: LibraryAccessMode::All,
            allowed_library_ids: Vec::new(),
        };
        svc.user_repo.create_strict(&transient_user).await.unwrap();
        svc.auth_tracker.register_created(&transient_user);

        let mut rx = event_bus.subscribe();

        // Restore State A from vault!
        let resp = svc
            .restore_from_vault(&manual.filename, &admin.id, &admin.username)
            .await
            .unwrap();

        assert_eq!(resp.restored_from, manual.filename);
        assert_eq!(resp.safety_backup.kind, BackupKind::PreRestore);
        assert!(!resp.requires_relogin);
        assert!(resp.session_token.is_some());
        assert_eq!(resp.reconciled_dangling_subtitles, 1);
        assert_eq!(resp.reconciled_dangling_artwork, 1);

        // Verify token is valid for restored admin
        let claims = svc
            .jwt_svc
            .verify_token(resp.session_token.as_deref().unwrap())
            .unwrap();
        assert_eq!(claims.sub, admin.id);

        // Verify live re-hydration: AppConfig, UserAuthTracker, LayoutRegistry, and non-managed backdrop preserved
        {
            let cfg = svc.config.read().await;
            assert_eq!(cfg.server.name, "Cinema One");
            assert!(cfg.plugins.enabled);
        }
        let all_users = svc.user_repo.list_all().await.unwrap();
        assert_eq!(all_users.len(), 1);
        assert_eq!(all_users[0].id, admin.id);

        let resolved_tv_home = svc
            .layout_registry
            .resolve_scoped_screen(&ScreenId::Home, Some(&admin.id), TargetDevice::Tv)
            .unwrap();
        assert_eq!(resolved_tv_home.title, "Custom Home From Backup");
        assert!(svc
            .layout_registry
            .find_screen_for_library("lib-movies", "Indie Films")
            .is_some());

        // Missing managed poster cleared, non-managed external backdrop untouched!
        let refreshed_item = svc
            .media_repo
            .list_cache_references()
            .await
            .unwrap()
            .into_iter()
            .next()
            .unwrap();
        assert!(refreshed_item.poster_path.is_none());
        assert_eq!(
            refreshed_item.backdrop_path.as_deref(),
            Some(external_backdrop.to_string_lossy().as_ref())
        );

        // SSE events emitted
        let ev1 = rx.try_recv().unwrap();
        let ev2 = rx.try_recv().unwrap();
        assert!(matches!(ev1, SystemEvent::LayoutChanged { .. }));
        assert!(matches!(ev2, SystemEvent::LibraryUpdated { .. }));

        // Vault now contains both manual and automatic pre-restore backup; delete pre-restore works
        let backups = svc.list_backups().await;
        assert_eq!(backups.len(), 2);
        svc.delete_backup(&resp.safety_backup.filename)
            .await
            .unwrap();
        assert_eq!(svc.list_backups().await.len(), 1);
    }

    #[tokio::test]
    async fn test_orphan_cache_gc_protects_active_offline_and_fresh_tmp_and_never_touches_media_dir(
    ) {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, _admin, _bus) = build_test_harness(&tmp).await;
        let data_dir = svc.data_dir().await;

        // Create user media library directory with actual media file + sidecar subtitle
        let media_dir = tmp.path().join("user_nas_library");
        std::fs::create_dir_all(&media_dir).unwrap();
        let online_video = media_dir.join("MovieA.mkv");
        let sidecar_srt = media_dir.join("MovieA.en.srt");
        std::fs::write(&online_video, b"fake-video-bytes-12345").unwrap();
        std::fs::write(&sidecar_srt, b"1\n00:00:01,000 --> 00:00:02,000\nHi\n").unwrap();

        // Offline/unmounted media path (does NOT exist on disk, simulating unmounted USB/NAS)
        let offline_video = tmp.path().join("unmounted_usb").join("MovieOffline.mkv");

        svc.lib_repo
            .create("lib-1", "Movies", &media_dir, MediaType::Movie, false, None)
            .await
            .unwrap();

        let artwork_dir = data_dir.join("artwork");
        let thumbs_dir = data_dir.join("thumbnails");
        let sb_dir = data_dir.join("storyboards");
        let subs_dir = data_dir.join("subtitles");
        let subs_cache_dir = data_dir.join("subtitles_cache");
        for d in [
            &artwork_dir,
            &thumbs_dir,
            &sb_dir,
            &subs_dir,
            &subs_cache_dir,
        ] {
            std::fs::create_dir_all(d).unwrap();
        }

        let active_poster = artwork_dir.join("active-poster.jpg");
        let orphan_poster = artwork_dir.join("orphan-poster.jpg");
        std::fs::write(&active_poster, vec![1u8; 200]).unwrap();
        std::fs::write(&orphan_poster, vec![2u8; 300]).unwrap();

        svc.media_repo
            .upsert_batch(&[
                MediaItem {
                    id: None,
                    library_id: "lib-1".to_string(),
                    item_type: MediaType::Movie,
                    title: "Movie A".to_string(),
                    original_title: None,
                    release_year: Some(2024),
                    added_at: 100,
                    file_path: online_video.clone(),
                    file_name: "MovieA.mkv".to_string(),
                    file_size: 22,
                    technical: TechnicalInfo {
                        duration_seconds: 600,
                        video_codec: Some("h264".to_string()),
                        container: Some("mkv".to_string()),
                        ..Default::default()
                    },
                    metadata: MediaMetadata {
                        poster_path: Some(active_poster.to_string_lossy().into_owned()),
                        ..Default::default()
                    },
                    locked_fields: Vec::new(),
                },
                MediaItem {
                    id: None,
                    library_id: "lib-1".to_string(),
                    item_type: MediaType::Movie,
                    title: "Movie Offline".to_string(),
                    original_title: None,
                    release_year: Some(2023),
                    added_at: 101,
                    file_path: offline_video.clone(),
                    file_name: "MovieOffline.mkv".to_string(),
                    file_size: 999,
                    technical: TechnicalInfo {
                        duration_seconds: 900,
                        video_codec: Some("hevc".to_string()),
                        container: Some("mkv".to_string()),
                        ..Default::default()
                    },
                    metadata: MediaMetadata::default(),
                    locked_fields: Vec::new(),
                },
            ])
            .await
            .unwrap();

        let items = svc.media_repo.list_cache_references().await.unwrap();
        let online_item = items.iter().find(|i| i.file_path == online_video).unwrap();

        // 1. Thumbnails: active thumb, fresh .tmp (protected), expired .tmp (orphan), unreferenced thumb (orphan)
        let extractor = ThumbnailExtractor::new(thumbs_dir.clone());
        let active_thumb = extractor.cache_path(&online_video);
        let orphan_thumb = thumbs_dir.join("deadbeef.jpg");
        let fresh_tmp_thumb = thumbs_dir.join(".tmp.123.0.thumb.jpg");
        let stale_tmp_thumb = thumbs_dir.join(".tmp.123.1.stale.jpg");
        std::fs::write(&active_thumb, vec![3u8; 100]).unwrap();
        std::fs::write(&orphan_thumb, vec![4u8; 150]).unwrap();
        std::fs::write(&fresh_tmp_thumb, vec![5u8; 80]).unwrap();
        std::fs::write(&stale_tmp_thumb, vec![6u8; 90]).unwrap();
        backdate_mtime(&stale_tmp_thumb, Duration::from_secs(900));

        // 2. Storyboards:
        // - Online item: active source_hash (keep) + superseded old source_hash (clean)
        // - Offline item: offline path_hash with existing source_hash (MUST KEEP - offline mount safety!)
        // - Deleted item: unknown path_hash (clean)
        let (online_phs, online_sh) = svc
            .storyboard_service
            .expected_cache_hashes(&online_video, 600)
            .await;
        let online_ph = online_phs.iter().next().unwrap().clone();
        let expected_sh = online_sh.unwrap();

        let active_sb_dir = sb_dir.join("items").join(&online_ph).join(&expected_sh);
        let stale_sb_dir = sb_dir
            .join("items")
            .join(&online_ph)
            .join("old_superseded_source_hash");
        std::fs::create_dir_all(&active_sb_dir).unwrap();
        std::fs::create_dir_all(&stale_sb_dir).unwrap();
        std::fs::write(active_sb_dir.join("0.jpg"), vec![7u8; 400]).unwrap();
        std::fs::write(stale_sb_dir.join("0.jpg"), vec![8u8; 410]).unwrap();

        let (offline_phs, offline_sh) = svc
            .storyboard_service
            .expected_cache_hashes(&offline_video, 900)
            .await;
        assert!(offline_sh.is_none());
        let offline_ph = offline_phs.iter().next().unwrap();
        let offline_sb_dir = sb_dir
            .join("items")
            .join(offline_ph)
            .join("cached_before_unmount");
        std::fs::create_dir_all(&offline_sb_dir).unwrap();
        let offline_sheet = offline_sb_dir.join("0.jpg");
        std::fs::write(&offline_sheet, vec![9u8; 500]).unwrap();

        let deleted_sb_dir = sb_dir
            .join("items")
            .join("completely_deleted_item_hash")
            .join("sh1");
        std::fs::create_dir_all(&deleted_sb_dir).unwrap();
        std::fs::write(deleted_sb_dir.join("0.jpg"), vec![10u8; 250]).unwrap();

        // 3. Subtitles & subtitles_cache
        let active_dl_sub = subs_dir
            .join(online_item.id.to_string())
            .join("downloaded.srt");
        let orphan_dl_sub = subs_dir.join("99999").join("orphan.srt");
        std::fs::create_dir_all(active_dl_sub.parent().unwrap()).unwrap();
        std::fs::create_dir_all(orphan_dl_sub.parent().unwrap()).unwrap();
        std::fs::write(&active_dl_sub, b"active-sub").unwrap();
        std::fs::write(&orphan_dl_sub, b"orphan-sub-123").unwrap();

        let sub_id = svc
            .subtitle_repo
            .create(&SubtitleTrack {
                id: 0,
                media_item_id: online_item.id,
                source: SubtitleSource::Downloaded,
                language: "en".to_string(),
                title: None,
                format: SubtitleFormat::Srt,
                file_path: Some(active_dl_sub.to_string_lossy().into_owned()),
                stream_index: None,
                is_default: true,
                is_forced: false,
                created_at: 200,
            })
            .await
            .unwrap();

        let active_vtt = subs_cache_dir.join(format!("{sub_id}.vtt"));
        let orphan_vtt = subs_cache_dir.join("888888.vtt");
        let stamp_file = subs_cache_dir.join(".charset_v2");
        std::fs::write(&active_vtt, b"WEBVTT\n\n").unwrap();
        std::fs::write(&orphan_vtt, b"WEBVTT\n\norphan").unwrap();
        std::fs::write(&stamp_file, b"v2\n").unwrap();

        // Dry-run first: counts orphans without deleting anything
        let dry = svc.run_cache_gc(true).await.unwrap();
        assert!(dry.dry_run);
        assert_eq!(dry.thumbnails.orphan_files, 2); // orphan_thumb + stale_tmp_thumb
        assert_eq!(dry.artwork.orphan_files, 1); // orphan_poster
        assert_eq!(dry.storyboards.orphan_files, 2); // stale_sb_dir/0.jpg + deleted_sb_dir/0.jpg
        assert_eq!(dry.subtitles.orphan_files, 1); // orphan_dl_sub
        assert_eq!(dry.subtitles_cache.orphan_files, 1); // orphan_vtt
        assert_eq!(dry.total_orphan_files, 7);
        assert!(orphan_poster.exists());
        assert!(orphan_thumb.exists());

        // Real GC execution
        let real = svc.run_cache_gc(false).await.unwrap();
        assert!(!real.dry_run);
        assert_eq!(real.total_orphan_files, 7);
        assert_eq!(real.total_reclaimed_bytes, dry.total_reclaimed_bytes);

        // Protected files remain intact
        assert!(online_video.exists());
        assert!(sidecar_srt.exists());
        assert!(active_poster.exists());
        assert!(active_thumb.exists());
        assert!(fresh_tmp_thumb.exists());
        assert!(active_sb_dir.join("0.jpg").exists());
        assert!(offline_sheet.exists()); // offline mount preserved!
        assert!(active_dl_sub.exists());
        assert!(active_vtt.exists());
        assert!(stamp_file.exists());

        // Orphans removed
        assert!(!orphan_poster.exists());
        assert!(!orphan_thumb.exists());
        assert!(!stale_tmp_thumb.exists());
        assert!(!stale_sb_dir.exists());
        assert!(!deleted_sb_dir.exists());
        assert!(!orphan_dl_sub.exists());
        assert!(!orphan_vtt.exists());

        // last_gc_at recorded
        let status = svc.status().await;
        assert!(status.settings.last_gc_at.is_some());
        assert!(status.storage.database_bytes > 0);
        assert!(status.storage.total_cache_bytes > 0);
    }

    #[tokio::test]
    async fn test_op_lock_returns_busy_and_scheduled_tick_creates_and_prunes_backups() {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, _admin, _bus) = build_test_harness(&tmp).await;

        // Hold op_lock manually and verify concurrent operations return Busy (and staged upload is cleaned up)
        let staged_upload = tmp.path().join("staged-upload.db");
        std::fs::write(&staged_upload, b"temp").unwrap();
        {
            let _held = svc.op_lock.lock().await;
            assert!(matches!(
                svc.create_manual_backup().await,
                Err(MaintenanceError::Busy)
            ));
            assert!(matches!(
                svc.run_cache_gc(true).await,
                Err(MaintenanceError::Busy)
            ));
            assert!(matches!(
                svc.restore_from_staged_upload(
                    staged_upload.clone(),
                    "upload.db".to_string(),
                    "admin-1",
                    "boody"
                )
                .await,
                Err(MaintenanceError::Busy)
            ));
        }
        assert!(!staged_upload.exists());

        // Enable daily schedule with retention = 1 and trigger scheduled tick
        svc.update_settings(MaintenanceSettingsUpdate {
            backup_schedule: Some(BackupSchedule::Daily),
            backup_retention: Some(1),
        })
        .await
        .unwrap();

        svc.run_scheduled_tick().await;

        let status = svc.status().await;
        assert!(status.settings.last_scheduled_backup_at.is_some());
        assert!(status.settings.last_gc_at.is_some());
        assert_eq!(status.backups.len(), 1);
        assert_eq!(status.backups[0].kind, BackupKind::Scheduled);
    }

    #[tokio::test]
    async fn test_gc_preserves_backdated_in_flight_storyboard_tmp_dir_and_fresh_utf8_input_ass() {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, _admin, _bus) = build_test_harness(&tmp).await;
        let data_dir = svc.data_dir().await;

        let media_dir = tmp.path().join("media_in_flight");
        std::fs::create_dir_all(&media_dir).unwrap();
        let video_path = media_dir.join("Long4kMovie.mkv");
        std::fs::write(&video_path, b"4k-hevc-video-payload").unwrap();

        svc.lib_repo
            .create("lib-4k", "4K", &media_dir, MediaType::Movie, false, None)
            .await
            .unwrap();
        svc.media_repo
            .upsert_batch(&[MediaItem {
                id: None,
                library_id: "lib-4k".to_string(),
                item_type: MediaType::Movie,
                title: "Long 4K Movie".to_string(),
                original_title: None,
                release_year: Some(2026),
                added_at: 100,
                file_path: video_path.clone(),
                file_name: "Long4kMovie.mkv".to_string(),
                file_size: 21,
                technical: TechnicalInfo {
                    duration_seconds: 7200,
                    video_codec: Some("hevc".to_string()),
                    container: Some("mkv".to_string()),
                    ..Default::default()
                },
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            }])
            .await
            .unwrap();

        let (phs, sh_opt) = svc
            .storyboard_service
            .expected_cache_hashes(&video_path, 7200)
            .await;
        let ph = phs.iter().next().unwrap().clone();
        let in_flight_sh = sh_opt.unwrap();

        // Mark `in_flight_sh` as actively extracting in StoryboardService
        svc.storyboard_service
            .set_source_in_flight_for_test(&in_flight_sh, true);

        let sb_item_dir = data_dir.join("storyboards").join("items").join(&ph);
        let in_flight_tmp_dir = sb_item_dir.join(format!(".tmp.4242.0.{in_flight_sh}"));
        let dead_tmp_dir = sb_item_dir.join(".tmp.4242.1.crashed_not_in_flight_hash");
        std::fs::create_dir_all(&in_flight_tmp_dir).unwrap();
        std::fs::create_dir_all(&dead_tmp_dir).unwrap();
        let in_flight_sheet = in_flight_tmp_dir.join("sheet_001.jpg");
        let dead_sheet = dead_tmp_dir.join("sheet_001.jpg");
        std::fs::write(&in_flight_sheet, vec![0xAA; 512]).unwrap();
        std::fs::write(&dead_sheet, vec![0xBB; 512]).unwrap();

        // Backdate BOTH .tmp.* directories beyond the 10-minute grace window (simulating a 25-min 4K SBC run)
        backdate_mtime(&in_flight_sheet, Duration::from_secs(25 * 60));
        backdate_mtime(&in_flight_tmp_dir, Duration::from_secs(25 * 60));
        backdate_mtime(&dead_sheet, Duration::from_secs(25 * 60));
        backdate_mtime(&dead_tmp_dir, Duration::from_secs(25 * 60));

        // Seed transient ASS/SSA normalized input files in subtitles_cache/
        let subs_cache_dir = data_dir.join("subtitles_cache");
        std::fs::create_dir_all(&subs_cache_dir).unwrap();
        let fresh_ass_tmp =
            subs_cache_dir.join("77.utf8_input.11111111-2222-3333-4444-555555555555.ass");
        let stale_ass_tmp =
            subs_cache_dir.join("78.utf8_input.99999999-8888-7777-6666-555555555555.ass");
        std::fs::write(&fresh_ass_tmp, b"[Script Info]\nTitle: Fresh\n").unwrap();
        std::fs::write(&stale_ass_tmp, b"[Script Info]\nTitle: Stale\n").unwrap();
        backdate_mtime(&stale_ass_tmp, Duration::from_secs(25 * 60));

        let report = svc.run_cache_gc(false).await.unwrap();
        assert_eq!(report.storyboards.orphan_files, 1); // only dead_tmp_dir/sheet_001.jpg
        assert_eq!(report.subtitles_cache.orphan_files, 1); // only stale_ass_tmp

        // Active in-flight .tmp.*.<source_hash> directory and fresh .utf8_input.*.ass preserved!
        assert!(in_flight_tmp_dir.exists());
        assert!(in_flight_sheet.exists());
        assert!(fresh_ass_tmp.exists());

        // Non-in-flight expired .tmp dir and expired .utf8_input.*.ass removed
        assert!(!dead_tmp_dir.exists());
        assert!(!stale_ass_tmp.exists());

        // Once the job finishes (no longer in-flight), a subsequent GC cleans up the backdated .tmp dir
        svc.storyboard_service
            .set_source_in_flight_for_test(&in_flight_sh, false);
        let report_after = svc.run_cache_gc(false).await.unwrap();
        assert_eq!(report_after.storyboards.orphan_files, 1);
        assert!(!in_flight_tmp_dir.exists());
    }

    #[tokio::test]
    async fn test_restore_rehydrates_server_name_and_plugin_settings_to_startup_baselines() {
        let tmp = tempfile::tempdir().unwrap();
        let (svc, admin, _bus) = build_test_harness(&tmp).await;
        let baseline_plugins = PluginSettings {
            enabled: false,
            resolve_timeout_secs: 17,
            allow_private_proxy: true,
        };
        let svc =
            svc.with_config_baselines("TOML Startup Cinema".to_string(), baseline_plugins.clone());
        {
            let mut cfg = svc.config.write().await;
            cfg.server.name = "TOML Startup Cinema".to_string();
            cfg.plugins = baseline_plugins.clone();
        }

        // Take snapshot BEFORE any `server.name` or `plugins.*` overrides exist in SQLite `settings`
        let snap = svc.create_manual_backup().await.unwrap();

        // Admin later mutates both SQLite settings and in-memory AppConfig at runtime
        svc.settings_repo
            .set(SERVER_NAME_SETTING_KEY, "Runtime Mutated Name")
            .await
            .unwrap();
        svc.settings_repo
            .set("plugins.enabled", "true")
            .await
            .unwrap();
        svc.settings_repo
            .set("plugins.resolve_timeout_secs", "45")
            .await
            .unwrap();
        svc.settings_repo
            .set("plugins.allow_private_proxy", "false")
            .await
            .unwrap();
        {
            let mut cfg = svc.config.write().await;
            cfg.server.name = "Runtime Mutated Name".to_string();
            cfg.plugins = PluginSettings {
                enabled: true,
                resolve_timeout_secs: 45,
                allow_private_proxy: false,
            };
        }

        // Restoring the pre-override snapshot must roll AppConfig back to the TOML/env startup baselines!
        svc.restore_from_vault(&snap.filename, &admin.id, &admin.username)
            .await
            .unwrap();

        let cfg = svc.config.read().await;
        assert_eq!(cfg.server.name, "TOML Startup Cinema");
        assert_eq!(cfg.plugins, baseline_plugins);
    }
}
