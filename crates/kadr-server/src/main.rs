use clap::Parser;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};
use tracing::{error, info, warn};
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

use kadr_core::models::Library;
use kadr_ingest::watcher::{start_library_watcher, IngestPipeline, IngestWorker};
use kadr_server::api::{create_router_with_ingest, mount_web_serving};
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::config::AppConfig;
use kadr_server::events::EventBus;
use kadr_server::identity::{load_or_create_server_id, ServerIdentity};
use kadr_server::layout::LayoutRegistry;
use kadr_server::playback::session::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_server::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use kadr_server::telemetry::TelemetryCollector;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    LayoutOverrideRepository, LibraryRepository, MediaItemRepository, PlaybackRepository,
    SubtitleRepository, UserRepository,
};

/// Delay before the first metadata backfill sweep, so startup scanning settles first.
const METADATA_BACKFILL_STARTUP_DELAY: Duration = Duration::from_secs(60);
/// How often the metadata backfill re-sweeps (lookup cooldown is 7 days).
const METADATA_BACKFILL_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

#[derive(Parser, Debug)]
#[command(name = "kadr", about = "Kadr Media Server")]
struct Args {
    #[arg(short, long)]
    config: Option<PathBuf>,
}

async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("failed to install Ctrl+C handler");
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(e) => {
                error!(error = %e, "Failed to install SIGTERM signal handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
                "kadr=info,kadr_server=info,kadr_ingest=info,kadr_storage=info".into()
            }),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let args = Args::parse();
    info!(config = ?args.config, "Starting Kadr media server");

    let config = match &args.config {
        Some(path) => {
            if !path.exists() {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    format!("Config file not found: {}", path.display()),
                )
                .into());
            }
            AppConfig::load_from_file(path)?
        }
        None => {
            let env_config = std::env::var("KADR_CONFIG").ok().map(PathBuf::from);
            let local_toml = std::path::Path::new("kadr.toml");
            let sys_toml = std::path::Path::new("/etc/kadr/kadr.toml");

            if let Some(ref path) = env_config.filter(|p| p.exists()) {
                info!(path = ?path, "Loading configuration from KADR_CONFIG environment variable");
                AppConfig::load_from_file(path)?
            } else if local_toml.exists() {
                info!(path = ?local_toml, "Loading configuration from local kadr.toml");
                AppConfig::load_from_file(local_toml)?
            } else if sys_toml.exists() {
                info!(path = ?sys_toml, "Loading configuration from /etc/kadr/kadr.toml");
                AppConfig::load_from_file(sys_toml)?
            } else {
                info!("Config file not found (checked KADR_CONFIG, ./kadr.toml, /etc/kadr/kadr.toml), using defaults");
                AppConfig::default()
            }
        }
    };

    let mut config = config;
    if let Ok(port_str) = std::env::var("KADR_PORT") {
        if let Ok(port) = port_str.parse::<u16>() {
            config.server.port = port;
        }
    }
    if let Ok(host) = std::env::var("KADR_HOST") {
        config.server.host = host;
    }
    if let Ok(data_dir) = std::env::var("KADR_DATA_DIR") {
        config.server.data_dir = PathBuf::from(data_dir);
    }

    if let Some(parent) = config.storage.database_path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)?;
        }
    }

    info!(db = ?config.storage.database_path, "Initializing SQLite storage");
    let pool = create_pool(&config.storage.database_path, config.storage.max_readers)?;
    initialize_database(&pool).await?;

    let base_server_name = config.server.name.clone();
    let base_plugin_settings = config.plugins.clone();
    let settings_repo = kadr_storage::repos::SettingsRepository::new(pool.clone());
    if let Ok(Some(saved_name)) = settings_repo
        .get(kadr_core::models::SERVER_NAME_SETTING_KEY)
        .await
    {
        if let Ok(clean_name) = kadr_core::models::validate_server_name(&saved_name) {
            config.server.name = clean_name;
        }
    }
    config.plugins = kadr_server::plugins::settings::load_plugin_settings(
        &settings_repo,
        config.plugins.clone(),
    )
    .await;
    info!(
        plugins_enabled = config.plugins.enabled,
        "Plugin settings loaded"
    );

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());

    // Optional headless/Docker bootstrap via KADR_ADMIN_PIN (+ optional KADR_ADMIN_USER).
    // Validated early so invalid env credentials fail fast before spawning background tasks.
    let env_admin_user = std::env::var("KADR_ADMIN_USER").ok();
    let env_admin_pin = std::env::var("KADR_ADMIN_PIN").ok();
    kadr_server::auth::maybe_bootstrap_env_admin(
        &user_repo,
        env_admin_user.as_deref(),
        env_admin_pin.as_deref(),
    )
    .await
    .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    let auth_tracker = kadr_server::auth::UserAuthTracker::seeded(&user_repo.list_all().await?);

    if let Ok(removed) = media_repo.deduplicate_media_items().await {
        if removed > 0 {
            info!(removed, "Cleaned up duplicate media items from storage");
        }
    }

    // Sync bootstrap libraries
    for lib_cfg in &config.libraries {
        let lib = Library {
            id: lib_cfg.id.clone(),
            name: lib_cfg.name.clone(),
            path: lib_cfg.path.clone(),
            media_type: lib_cfg.media_type,
            created_at: SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)?
                .as_secs() as i64,
            ..Default::default()
        };
        lib_repo.insert(&lib).await?;
    }

    let active_libraries = lib_repo.get_all().await?;
    info!(
        count = active_libraries.len(),
        "Loaded registered libraries"
    );

    let event_bus = Arc::new(EventBus::default_bus());
    let shared_config = Arc::new(tokio::sync::RwLock::new(config.clone()));

    let storyboard_service = Arc::new(kadr_server::storyboard::StoryboardService::new(
        config.server.data_dir.join("storyboards"),
        config.storyboard.clone(),
        config.transcoding.ffmpeg_path.clone(),
    ));
    let metadata_service = Arc::new(kadr_server::metadata::MetadataService::new(
        media_repo.clone(),
        shared_config.clone(),
    ));

    let (ingest_tx, ingest_rx) = tokio::sync::mpsc::channel(200);
    let bus_for_worker = event_bus.clone();
    let bus_for_enrich = event_bus.clone();
    let sb_for_delete = storyboard_service.clone();
    let sb_for_upsert = storyboard_service.clone();
    let meta_for_upsert = metadata_service.clone();
    let worker = IngestWorker::new(ingest_rx, media_repo.clone())
        .with_subtitles(subtitle_repo.clone())
        .with_event_callback(move |ev| {
            bus_for_worker.publish(ev);
        })
        .with_delete_callback(move |path| {
            let sb = sb_for_delete.clone();
            tokio::spawn(async move {
                let _ = sb.purge_for_path(&path).await;
            });
        })
        .with_upsert_callback(move |items| {
            if sb_for_upsert.settings().generate_on_scan && sb_for_upsert.is_available() {
                for item in &items {
                    if kadr_server::storyboard::has_video_stream(item) {
                        let sb = sb_for_upsert.clone();
                        let item_clone = item.clone();
                        tokio::spawn(async move {
                            let _ = sb
                                .get_or_enqueue_manifest(
                                    item_clone.id.unwrap_or(0),
                                    &item_clone.file_path,
                                    item_clone.technical.duration_seconds,
                                )
                                .await;
                        });
                    }
                }
            }

            let meta_svc = meta_for_upsert.clone();
            let bus = bus_for_enrich.clone();
            tokio::spawn(async move {
                meta_svc.enrich_ingested_batch(&items, &bus).await;
            });
        });
    let worker_handle = tokio::spawn(worker.run());

    // Server-side metadata backfill: fill in missing overviews/posters for items that are
    // already in the library so TV clients never have to request lookups. Starts after the
    // initial scan has had time to settle, then re-runs periodically to pick up items whose
    // lookup cooldown expired. Each sweep skips complete/cooled-down items without upstream calls.
    let meta_for_backfill = metadata_service.clone();
    let bus_for_backfill = event_bus.clone();
    let backfill_handle = tokio::spawn(async move {
        // Shrink original-resolution artwork downloaded by earlier versions first: serving
        // multi-megabyte posters made TV clients decode huge images on every screen.
        let shrunk = meta_for_backfill.shrink_stored_artwork().await;
        if shrunk > 0 {
            info!(files = shrunk, "Downscaled oversized stored artwork");
        }
        tokio::time::sleep(METADATA_BACKFILL_STARTUP_DELAY).await;
        let mut interval = tokio::time::interval(METADATA_BACKFILL_INTERVAL);
        loop {
            interval.tick().await;
            let result = meta_for_backfill
                .backfill_public_enrichment(&bus_for_backfill)
                .await;
            if result.candidates > 0 || result.errors > 0 {
                info!(
                    libraries = result.libraries,
                    candidates = result.candidates,
                    updated = result.updated,
                    errors = result.errors,
                    "Metadata backfill sweep finished"
                );
            }
        }
    });

    let thumbnails_dir = config.server.data_dir.join("thumbnails");
    let pipeline = Arc::new(IngestPipeline::new(
        config.scanner.use_ffprobe,
        Some(thumbnails_dir),
    ));
    let watcher_registry = kadr_ingest::watcher::LibraryWatcherRegistry::new();

    for lib in &active_libraries {
        if kadr_core::plugin::is_plugin_path(&lib.path) {
            continue; // virtual plugin library: nothing on disk to watch
        }
        let has_existing_path = lib.paths.iter().any(|p| p.exists()) || lib.path.exists();
        if has_existing_path {
            info!(library = %lib.name, path = ?lib.path, paths = ?lib.paths, "Starting filesystem watcher");
            let watcher = start_library_watcher(
                lib.clone(),
                pipeline.clone(),
                ingest_tx.clone(),
                Duration::from_millis(config.scanner.debounce_millis),
            )
            .await?;
            watcher_registry.insert(lib.id.clone(), watcher).await;
        } else {
            error!(library = %lib.name, path = ?lib.path, "Library path does not exist, skipping watcher");
        }
    }

    // Initialize JWT service with persisted 0600 secret or auto-generate
    let jwt_secret_path = config.server.data_dir.join("jwt.secret");
    let jwt_secret = match kadr_server::auth::load_or_create_jwt_secret(&jwt_secret_path) {
        Ok(secret) => secret,
        Err(e) => {
            warn!(error = %e, path = ?jwt_secret_path, "Could not persist JWT secret to disk; using in-memory secret");
            kadr_server::auth::generate_jwt_secret()
        }
    };
    let jwt_svc = JwtService::new(&jwt_secret, 86400 * 7);

    // Initialize rate limiter (5 attempts, 300s window, 300s lockout)
    let rate_limiter = RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300));

    // Initialize session registry and spawn periodic stale session and rate limiter pruning task
    let session_registry = Arc::new(SessionRegistry::new());
    let sessions_cleanup = session_registry.clone();
    let rate_limiter_cleanup = rate_limiter.clone();
    let prune_handle = tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(30));
        loop {
            interval.tick().await;
            let pruned = sessions_cleanup.prune_stale(Duration::from_secs(60)).await;
            if pruned > 0 {
                info!(pruned, "Pruned stale playback sessions");
            }
            let pruned_ips = rate_limiter_cleanup.prune_stale().await;
            if pruned_ips > 0 {
                info!(pruned = pruned_ips, "Pruned stale rate limiter entries");
            }
        }
    });

    // Initialize layout registry and widget resolver
    let layout_registry = LayoutRegistry::new();
    let config_screens_dir = std::path::Path::new("config/screens");
    if config_screens_dir.exists() {
        if let Err(e) = layout_registry.load_overrides_from_dir(config_screens_dir) {
            warn!(error = %e, "Failed to load layout overrides from config/screens");
        }
    }
    let screens_dir = config.server.data_dir.join("screens");
    if screens_dir.exists() {
        if let Err(e) = layout_registry.load_overrides_from_dir(&screens_dir) {
            warn!(error = %e, "Failed to load layout overrides from disk");
        }
    }

    let layout_override_repo = LayoutOverrideRepository::new(pool.clone());
    match layout_override_repo.list_all().await {
        Ok(entries) => {
            let count = entries.len();
            layout_registry.load_scoped_overrides(entries);
            if count > 0 {
                info!(count, "Loaded scoped layout overrides from storage");
            }
        }
        Err(e) => {
            warn!(error = %e, "Failed to load scoped layout overrides from storage");
        }
    }

    // Register default layouts for all active libraries if not already overridden
    for lib in &active_libraries {
        if layout_registry
            .find_screen_for_library(&lib.id, &lib.name)
            .is_none()
        {
            layout_registry.register_screen(kadr_server::layout::default_library_layout(
                &lib.id, &lib.name,
            ));
        }
    }

    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));

    // Initialize subtitle delivery service and OpenSubtitles client
    let subtitle_cache_dir = config.server.data_dir.join("subtitles_cache");
    if !subtitle_cache_dir.exists() {
        std::fs::create_dir_all(&subtitle_cache_dir)?;
    }
    let subtitle_service = Arc::new(SubtitleDeliveryService::new(
        subtitle_cache_dir,
        subtitle_repo.clone(),
        media_repo.clone(),
    ));
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(None, None));

    // Initialize telemetry collector and spawn periodic broadcaster
    let telemetry_collector = Arc::new(TelemetryCollector::new(
        config.storage.database_path.clone(),
        session_registry.clone(),
        event_bus.clone(),
    ));
    let telemetry_handle = telemetry_collector
        .clone()
        .spawn_periodic_broadcaster(Duration::from_secs(5));

    // Initialize server identity
    let server_id = match load_or_create_server_id(&config.server.data_dir) {
        Ok(id) => id,
        Err(e) => {
            warn!(
                "Failed to load or create server ID in {:?}: {}, generating ephemeral UUID",
                config.server.data_dir, e
            );
            uuid::Uuid::new_v4().to_string()
        }
    };
    let server_identity = Arc::new(ServerIdentity { id: server_id });

    let plugin_service = kadr_server::plugins::PluginService::new(
        pool.clone(),
        jwt_secret.as_bytes(),
        shared_config.clone(),
        event_bus.clone(),
    );
    let health_monitor_handle = kadr_server::plugins::health::spawn_health_monitor(
        plugin_service.clone(),
        std::time::Duration::from_secs(30),
    );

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
        .with_config_baselines(base_server_name, base_plugin_settings)
        .with_ingest(
            watcher_registry.clone(),
            pipeline.clone(),
            ingest_tx.clone(),
        ),
    );
    let maintenance_handle = maintenance_service.clone().spawn_background_loop();

    // Assemble Axum HTTP router
    let mut app = create_router_with_ingest(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc,
        rate_limiter,
        session_registry,
        layout_registry,
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
        event_bus,
        telemetry_collector,
        ingest_tx.clone(),
        pipeline.clone(),
        shared_config.clone(),
        server_identity,
    )
    .layer(axum::Extension(storyboard_service))
    .layer(axum::Extension(plugin_service.clone()))
    .layer(axum::Extension(metadata_service))
    .layer(axum::Extension(watcher_registry.clone()))
    .layer(axum::Extension(auth_tracker))
    .layer(axum::Extension(maintenance_service));

    // Mount static web SPA serving if assets exist
    let env_web = std::env::var("KADR_WEB_DIR")
        .ok()
        .map(std::path::PathBuf::from);
    let config_web = config.server.web_dir.clone();
    let web_dist = std::path::Path::new("web/dist");
    let data_web = config.server.data_dir.join("web");
    let sys_web = std::path::Path::new("/usr/share/kadr/web");

    let web_dir: Option<std::path::PathBuf> = if let Some(ref path) = env_web.filter(|p| p.exists())
    {
        Some(path.clone())
    } else if let Some(ref path) = config_web.filter(|p| p.exists()) {
        Some(path.clone())
    } else if web_dist.exists() {
        Some(web_dist.to_path_buf())
    } else if data_web.exists() {
        Some(data_web)
    } else if sys_web.exists() {
        Some(sys_web.to_path_buf())
    } else {
        None
    };

    if let Some(ref dir) = web_dir {
        info!(path = ?dir, "Static web assets directory found; mounting SPA static file serving");
        app = mount_web_serving(app, dir);
    } else {
        info!("Static web assets directory not found (checked KADR_WEB_DIR, server.web_dir, 'web/dist', data_dir/'web', and '/usr/share/kadr/web'); running in API-only headless mode");
    }

    // Bind TCP listener and serve Axum router
    let addr = format!("{}:{}", config.server.host, config.server.port);
    info!(listen = %addr, "Binding Axum HTTP listener");
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    if let Ok(bound) = listener.local_addr() {
        shared_config.write().await.server.port = bound.port();
    }
    info!("Kadr Milestone 5A HTTP server running at http://{}", addr);

    let startup_plugins = plugin_service.clone();
    tokio::spawn(async move {
        startup_plugins.start_managed_plugins().await;
    });

    let server = axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_signal());

    if let Err(e) = server.await {
        error!(error = ?e, "Axum server terminated with error");
    }

    info!("Shutdown signal received. Stopping maintenance, watchers, and flushing storage...");
    telemetry_handle.abort();
    prune_handle.abort();
    backfill_handle.abort();
    maintenance_handle.abort();
    health_monitor_handle.abort();
    plugin_service.shutdown_managed_plugins().await;
    watcher_registry.clear().await;
    drop(watcher_registry);
    drop(ingest_tx);
    if let Err(e) = worker_handle.await {
        error!(error = ?e, "Ingest worker task panicked or failed during execution");
    }

    info!("Kadr server terminated cleanly.");
    Ok(())
}
