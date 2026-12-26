pub mod access_guard;
pub mod artwork_routes;
pub mod audio_routes;
pub mod auth_routes;
pub mod config_routes;
pub mod discovery_routes;
pub mod events_routes;
pub mod favorite_routes;
pub mod hls_routes;
pub mod item_routes;
pub mod library_routes;
pub mod maintenance_routes;
pub mod metadata_routes;
pub mod playback;
pub mod playlist_routes;
pub mod screen_routes;
pub mod search_routes;
pub mod setup_routes;
pub mod storyboard_routes;
pub mod streaming;
pub mod subtitle_routes;
pub mod system_routes;
pub mod unlock_token;
pub mod user_routes;
pub mod widget_routes;

pub use unlock_token::{UnlockTokenService, UnlockedLibraries};

use crate::auth::jwt::JwtService;
use crate::auth::rate_limiter::RateLimiter;
use crate::events::EventBus;
use crate::identity::ServerIdentity;
use crate::layout::LayoutRegistry;
use crate::playback::SessionRegistry;
use crate::resolver::WidgetResolver;
use crate::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use crate::telemetry::TelemetryCollector;
use axum::{
    routing::{delete, get, patch, post, put},
    Extension, Router,
};
use kadr_storage::repos::{
    FavoritesRepository, LayoutOverrideRepository, LibraryRepository, MediaItemRepository,
    PlaybackErrorRepository, PlaybackRepository, PlaylistRepository, SearchRepository,
    SettingsRepository, SubtitleRepository, UserRepository,
};
use std::sync::Arc;
use tower_http::cors::CorsLayer;

#[allow(clippy::too_many_arguments)]
pub fn create_router_with_ingest(
    user_repo: UserRepository,
    playback_repo: PlaybackRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    jwt_svc: JwtService,
    limiter: RateLimiter,
    session_registry: Arc<SessionRegistry>,
    layout_registry: LayoutRegistry,
    widget_resolver: Arc<WidgetResolver>,
    subtitle_service: Arc<SubtitleDeliveryService>,
    opensubtitles_client: Arc<OpenSubtitlesClient>,
    event_bus: Arc<EventBus>,
    telemetry_collector: Arc<TelemetryCollector>,
    ingest_tx: tokio::sync::mpsc::Sender<kadr_ingest::watcher::IngestMessage>,
    pipeline: Arc<kadr_ingest::watcher::IngestPipeline>,
    config: Arc<tokio::sync::RwLock<crate::config::AppConfig>>,
    identity: Arc<ServerIdentity>,
) -> Router {
    let transcoding_settings = config
        .try_read()
        .map(|c| c.transcoding.clone())
        .unwrap_or_default();
    let hls_manager = Arc::new(crate::streaming::hls::HlsSessionManager::new(
        transcoding_settings.clone(),
    ));
    if tokio::runtime::Handle::try_current().is_ok() && transcoding_settings.enabled {
        hls_manager.clone().start_reaper();
    }

    let (storyboard_settings, storyboard_dir, ffmpeg_path) = config
        .try_read()
        .map(|c| {
            (
                c.storyboard.clone(),
                c.server.data_dir.join("storyboards"),
                c.transcoding.ffmpeg_path.clone(),
            )
        })
        .unwrap_or_else(|_| {
            (
                crate::config::StoryboardSettings::default(),
                std::path::PathBuf::from("./data/storyboards"),
                "ffmpeg".to_string(),
            )
        });
    let storyboard_service = Arc::new(crate::storyboard::StoryboardService::new(
        storyboard_dir,
        storyboard_settings,
        ffmpeg_path,
    ));

    let plugin_service = crate::plugins::PluginService::new(
        media_repo.pool().clone(),
        jwt_svc.secret(),
        config.clone(),
        event_bus.clone(),
    );
    let plugin_tokens = crate::plugins::auth::PluginTokenService::new(jwt_svc.secret());
    let favorites_repo = FavoritesRepository::new(media_repo.pool().clone());
    let layout_override_repo = LayoutOverrideRepository::new(media_repo.pool().clone());
    let playlist_repo = PlaylistRepository::new(media_repo.pool().clone());
    let search_repo = SearchRepository::new(media_repo.pool().clone());
    let settings_repo = SettingsRepository::new(media_repo.pool().clone());
    let subdl_client = Arc::new(crate::subtitles::SubDLClient::new(None, None, None));
    let default_online_subtitles = Arc::new(crate::subtitles::OnlineSubtitleService::new(
        settings_repo.clone(),
        opensubtitles_client.clone(),
        subdl_client,
    ));
    let metadata_service = Arc::new(crate::metadata::MetadataService::new(
        media_repo.clone(),
        config.clone(),
    ));
    let audio_probe_service = Arc::new(audio_routes::AudioProbeService::new());
    let playback_error_repo = PlaybackErrorRepository::new(media_repo.pool().clone());
    let playback_error_service = Arc::new(crate::playback::PlaybackErrorService::new(
        playback_error_repo,
        media_repo.clone(),
        event_bus.clone(),
    ));
    let auth_tracker = crate::auth::UserAuthTracker::new();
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

    let router = Router::new()
        .merge(hls_routes::hls_routes())
        .merge(storyboard_routes::storyboard_routes())
        .merge(crate::plugins::plugin_routes())
        .merge(favorite_routes::favorite_routes())
        .merge(playlist_routes::playlist_routes())
        .merge(search_routes::search_routes())
        .merge(metadata_routes::metadata_routes())
        .merge(maintenance_routes::maintenance_routes())
        // Public discovery & first-run setup routes
        .route("/api/v1/discovery", get(discovery_routes::get_discovery))
        .route("/api/v1/setup", post(setup_routes::complete_initial_setup))
        // Public profile list & auth
        .route("/api/v1/users/profiles", get(user_routes::list_profiles))
        .route("/api/v1/auth/profiles", get(user_routes::list_profiles))
        .route(
            "/api/v1/auth/profile-pin",
            post(auth_routes::profile_pin_auth),
        )
        .route("/api/v1/auth/pin", post(auth_routes::profile_pin_auth))
        .route("/api/v1/auth/login", post(auth_routes::profile_pin_auth))
        .route("/api/v1/auth/me", get(auth_routes::get_current_user))
        .route(
            "/api/v1/users",
            get(user_routes::list_users_for_admin).post(user_routes::create_user),
        )
        .route("/api/v1/users/me", patch(user_routes::update_my_profile))
        .route(
            "/api/v1/users/{id}",
            patch(user_routes::update_user_by_admin).delete(user_routes::delete_user_by_admin),
        )
        // Media streaming direct-play route
        .route(
            "/api/v1/stream/{item_id}",
            get(crate::streaming::stream_media_item),
        )
        // Playback session tracking & scrobble synchronization
        .route("/api/v1/playback/sessions", post(playback::create_session))
        .route(
            "/api/v1/playback/sessions/{session_id}",
            delete(playback::close_session),
        )
        .route(
            "/api/v1/playback/{session_id}",
            delete(playback::close_session),
        )
        .route(
            "/api/v1/playback/{session_id}/progress",
            post(playback::progress_heartbeat),
        )
        .route(
            "/api/v1/playback/states",
            axum::routing::put(playback::set_playback_states_batch),
        )
        .route(
            "/api/v1/playback/states/{item_id}",
            get(playback::get_playback_state).put(playback::set_playback_state),
        )
        .route(
            "/api/v1/playback/continue-watching",
            get(playback::list_continue_watching),
        )
        .route(
            "/api/v1/playback/errors",
            post(crate::playback::report_client_playback_error),
        )
        // Screen, Widget AST & Item Details routes
        .route(
            "/api/v1/screens",
            get(screen_routes::list_screens).post(screen_routes::create_screen_handler),
        )
        .route(
            "/api/v1/screens/{screen_id}",
            get(screen_routes::get_screen)
                .put(screen_routes::save_screen_handler)
                .delete(screen_routes::delete_screen_handler),
        )
        .route(
            "/api/v1/catalog/facets",
            get(widget_routes::get_catalog_facets),
        )
        .route(
            "/api/v1/widgets/preview",
            post(widget_routes::preview_widget),
        )
        .route(
            "/api/v1/widgets/{widget_id}/data",
            get(widget_routes::get_widget_data),
        )
        .route(
            "/api/v1/items/{item_id}",
            get(item_routes::get_item_details),
        )
        .route(
            "/api/v1/items/{item_id}/details",
            get(item_routes::get_item_details),
        )
        // Artwork streaming routes
        .route(
            "/api/v1/artwork/{item_id}/poster",
            get(artwork_routes::get_poster),
        )
        .route(
            "/api/v1/artwork/{item_id}/backdrop",
            get(artwork_routes::get_backdrop),
        )
        // Audio track & Subtitle routes
        .route(
            "/api/v1/items/{item_id}/audio-tracks",
            get(audio_routes::list_audio_tracks),
        )
        .route(
            "/api/v1/items/{item_id}/subtitles",
            get(subtitle_routes::list_subtitles),
        )
        .route(
            "/api/v1/items/{item_id}/subtitles/browse",
            get(subtitle_routes::browse_subtitle_files),
        )
        .route(
            "/api/v1/items/{item_id}/subtitles/attach",
            post(subtitle_routes::attach_subtitle_file),
        )
        .route(
            "/api/v1/subtitles/{subtitle_id}/stream.vtt",
            get(subtitle_routes::stream_webvtt),
        )
        .route(
            "/api/v1/subtitles/{item_id}/search",
            get(subtitle_routes::search_online_subtitles),
        )
        .route(
            "/api/v1/subtitles/{item_id}/download",
            post(subtitle_routes::download_subtitle),
        )
        .route(
            "/api/v1/subtitles/{subtitle_id}",
            delete(subtitle_routes::delete_subtitle),
        )
        .route(
            "/api/v1/admin/settings/subtitles",
            get(subtitle_routes::get_subtitle_settings).put(subtitle_routes::put_subtitle_settings),
        )
        // Real-time Event Streaming & System Telemetry routes
        .route("/api/v1/events", get(events_routes::stream_events))
        .route(
            "/api/v1/system/telemetry",
            get(events_routes::get_telemetry),
        )
        .route(
            "/api/v1/system/playback-errors",
            get(crate::playback::list_playback_errors)
                .delete(crate::playback::clear_playback_errors),
        )
        // System configuration and fs routes
        .route("/api/v1/system/config", get(config_routes::get_config))
        .route("/api/v1/system/config", put(config_routes::update_config))
        .route("/api/v1/system/fs", get(system_routes::browse_filesystem))
        // Library management routes
        .route("/api/v1/libraries", get(library_routes::list_libraries))
        .route("/api/v1/libraries", post(library_routes::create_library))
        .route(
            "/api/v1/libraries/{id}",
            patch(library_routes::update_library).delete(library_routes::delete_library),
        )
        .route(
            "/api/v1/libraries/{id}/folders",
            get(library_routes::browse_library_folders),
        )
        .route(
            "/api/v1/libraries/{id}/thumbnail",
            get(library_routes::get_library_thumbnail),
        )
        .route(
            "/api/v1/libraries/{id}/image",
            get(library_routes::get_library_image),
        )
        .route(
            "/api/v1/libraries/{id}/paths",
            post(library_routes::add_library_path).delete(library_routes::remove_library_path),
        )
        .route(
            "/api/v1/libraries/{id}/scan",
            post(library_routes::scan_library),
        )
        .route(
            "/api/v1/libraries/{id}/unlock",
            post(library_routes::unlock_library),
        )
        .route("/api", axum::routing::any(api_not_found))
        .route("/api/{*path}", axum::routing::any(api_not_found))
        .layer(Extension(user_repo))
        .layer(Extension(playback_repo))
        .layer(Extension(media_repo))
        .layer(Extension(lib_repo))
        .layer(Extension(favorites_repo))
        .layer(Extension(layout_override_repo))
        .layer(Extension(playlist_repo))
        .layer(Extension(search_repo))
        .layer(Extension(settings_repo))
        .layer(Extension(UnlockTokenService::new(
            jwt_svc.secret(),
            86400 * 7,
        )))
        .layer(Extension(jwt_svc))
        .layer(Extension(limiter))
        .layer(Extension(session_registry))
        .layer(Extension(layout_registry.clone()))
        .layer(Extension(Arc::new(layout_registry)))
        .layer(Extension(widget_resolver))
        .layer(Extension(subtitle_service))
        .layer(Extension(opensubtitles_client))
        .layer(Extension(event_bus.clone()))
        .layer(Extension((*event_bus).clone()))
        .layer(Extension(telemetry_collector))
        .layer(Extension(ingest_tx))
        .layer(Extension(pipeline))
        .layer(Extension(config))
        .layer(Extension(identity))
        .layer(Extension(plugin_tokens))
        .layer(axum::middleware::from_fn(
            move |mut req: axum::extract::Request, next: axum::middleware::Next| {
                let default_mgr = hls_manager.clone();
                let default_sb = storyboard_service.clone();
                let default_ps = plugin_service.clone();
                let default_meta = metadata_service.clone();
                let default_audio_probe = audio_probe_service.clone();
                let default_playback_errors = playback_error_service.clone();
                let default_auth_tracker = auth_tracker.clone();
                let default_online_subtitles = default_online_subtitles.clone();
                let default_maintenance = default_maintenance_service.clone();
                async move {
                    if req
                        .extensions()
                        .get::<Arc<crate::streaming::hls::HlsSessionManager>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_mgr);
                    }
                    if req
                        .extensions()
                        .get::<Arc<crate::storyboard::StoryboardService>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_sb);
                    }
                    if req
                        .extensions()
                        .get::<crate::plugins::PluginService>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_ps);
                    }
                    if req
                        .extensions()
                        .get::<Arc<crate::metadata::MetadataService>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_meta);
                    }
                    if req
                        .extensions()
                        .get::<Arc<audio_routes::AudioProbeService>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_audio_probe);
                    }
                    if req
                        .extensions()
                        .get::<Arc<crate::playback::PlaybackErrorService>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_playback_errors);
                    }
                    if req
                        .extensions()
                        .get::<crate::auth::UserAuthTracker>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_auth_tracker);
                    }
                    if req
                        .extensions()
                        .get::<Arc<crate::subtitles::OnlineSubtitleService>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_online_subtitles);
                    }
                    if req
                        .extensions()
                        .get::<Arc<crate::maintenance::MaintenanceService>>()
                        .is_none()
                    {
                        req.extensions_mut().insert(default_maintenance);
                    }
                    next.run(req).await
                }
            },
        ))
        .layer(CorsLayer::permissive());

    mount_web_serving(router, std::path::Path::new("web/dist"))
}

#[allow(clippy::too_many_arguments)]
pub fn create_router_with_events(
    user_repo: UserRepository,
    playback_repo: PlaybackRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    jwt_svc: JwtService,
    limiter: RateLimiter,
    session_registry: Arc<SessionRegistry>,
    layout_registry: LayoutRegistry,
    widget_resolver: Arc<WidgetResolver>,
    subtitle_service: Arc<SubtitleDeliveryService>,
    opensubtitles_client: Arc<OpenSubtitlesClient>,
    event_bus: Arc<EventBus>,
    telemetry_collector: Arc<TelemetryCollector>,
) -> Router {
    let (dummy_tx, _) = tokio::sync::mpsc::channel(1);
    let dummy_pipeline = Arc::new(kadr_ingest::watcher::IngestPipeline::new(false, None));
    let default_config = Arc::new(tokio::sync::RwLock::new(crate::config::AppConfig::default()));
    let default_identity = Arc::new(ServerIdentity {
        id: "00000000-0000-0000-0000-000000000000".to_string(),
    });
    create_router_with_ingest(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc,
        limiter,
        session_registry,
        layout_registry,
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
        event_bus,
        telemetry_collector,
        dummy_tx,
        dummy_pipeline,
        default_config,
        default_identity,
    )
}

use tower_http::services::{ServeDir, ServeFile};

async fn api_not_found() -> (axum::http::StatusCode, axum::Json<serde_json::Value>) {
    (
        axum::http::StatusCode::NOT_FOUND,
        axum::Json(serde_json::json!({ "error": "Not found" })),
    )
}

pub fn mount_web_serving(router: Router, web_dir: &std::path::Path) -> Router {
    if web_dir.exists() {
        let index_file = web_dir.join("index.html");
        if index_file.exists() {
            let serve_dir = ServeDir::new(web_dir).fallback(ServeFile::new(index_file));
            return router.fallback_service(serve_dir);
        }
    }
    router
}

pub use create_router_with_events as create_full_router;

#[allow(clippy::too_many_arguments)]
pub fn create_router_with_subtitles(
    user_repo: UserRepository,
    playback_repo: PlaybackRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    jwt_svc: JwtService,
    limiter: RateLimiter,
    session_registry: Arc<SessionRegistry>,
    layout_registry: LayoutRegistry,
    widget_resolver: Arc<WidgetResolver>,
    subtitle_service: Arc<SubtitleDeliveryService>,
    opensubtitles_client: Arc<OpenSubtitlesClient>,
) -> Router {
    let event_bus = Arc::new(EventBus::default_bus());
    let telemetry_collector = Arc::new(TelemetryCollector::new(
        std::path::PathBuf::from(":memory:"),
        session_registry.clone(),
        event_bus.clone(),
    ));
    create_router_with_events(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc,
        limiter,
        session_registry,
        layout_registry,
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
        event_bus,
        telemetry_collector,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn create_router_with_layout(
    user_repo: UserRepository,
    playback_repo: PlaybackRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    jwt_svc: JwtService,
    limiter: RateLimiter,
    session_registry: Arc<SessionRegistry>,
    layout_registry: LayoutRegistry,
    widget_resolver: Arc<WidgetResolver>,
) -> Router {
    let subtitle_repo = SubtitleRepository::new(media_repo.pool().clone());
    let temp_cache = std::env::temp_dir().join(format!("kadr-subtitles-{}", uuid::Uuid::new_v4()));
    let subtitle_service = Arc::new(SubtitleDeliveryService::new(
        temp_cache,
        subtitle_repo,
        media_repo.clone(),
    ));
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(None, None));
    create_router_with_subtitles(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc,
        limiter,
        session_registry,
        layout_registry,
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
    )
}

pub fn create_router(
    user_repo: UserRepository,
    playback_repo: PlaybackRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    jwt_svc: JwtService,
    limiter: RateLimiter,
    session_registry: Arc<SessionRegistry>,
) -> Router {
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    create_router_with_layout(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc,
        limiter,
        session_registry,
        layout_registry,
        widget_resolver,
    )
}
