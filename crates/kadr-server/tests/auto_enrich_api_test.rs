use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use std::time::Duration;

use axum::{
    body::Body,
    extract::{Path, Query, State},
    http::{header, Request, StatusCode, Uri},
    response::IntoResponse,
    routing::get,
    Extension, Json, Router,
};
use http_body_util::BodyExt;
use kadr_core::ast::ItemDetailsPayload;
use kadr_core::events::SystemEvent;
use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
};
use kadr_server::api::{create_router_with_events, UnlockTokenService};
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::pin::hash_pin;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::config::AppConfig;
use kadr_server::events::EventBus;
use kadr_server::layout::LayoutRegistry;
use kadr_server::metadata::{
    ArtworkDownloader, MetadataService, PublicMetadataResolver, PublicProviderUrls, TmdbClient,
};
use kadr_server::playback::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_server::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use kadr_server::telemetry::TelemetryCollector;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, SubtitleRepository, UserRepository,
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::RwLock;
use tower::ServiceExt;

/// Minimal valid JPEG magic bytes (`FF D8 FF E0 ...`).
const FAKE_POSTER_JPEG: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x02,
];

#[derive(Clone, Default)]
struct MockPublicState {
    upstream_hits: Arc<AtomicUsize>,
    poster_hits: Arc<AtomicUsize>,
    base_url: Arc<std::sync::OnceLock<String>>,
}

impl MockPublicState {
    fn total_upstream_hits(&self) -> usize {
        self.upstream_hits.load(Ordering::SeqCst)
    }

    fn reset_hits(&self) {
        self.upstream_hits.store(0, Ordering::SeqCst);
        self.poster_hits.store(0, Ordering::SeqCst);
    }
}

async fn spawn_mock_public_server() -> (String, MockPublicState, tokio::task::JoinHandle<()>) {
    let state = MockPublicState::default();
    let app_state = state.clone();

    let router = Router::new()
        .route(
            "/imdb/x/{*rest}",
            get(|State(st): State<MockPublicState>, uri: Uri| async move {
                st.upstream_hits.fetch_add(1, Ordering::SeqCst);
                let base = st.base_url.get().cloned().unwrap_or_default();
                let path = uri.path();
                if path.contains("inception") {
                    Json(json!({
                        "d": [
                            {
                                "id": "tt1375666",
                                "l": "Inception",
                                "qid": "movie",
                                "y": 2010,
                                "s": "Leonardo DiCaprio, Joseph Gordon-Levitt",
                                "i": {
                                    "imageUrl": format!("{base}/images/inception_poster.jpg"),
                                    "width": 700,
                                    "height": 1037
                                }
                            }
                        ]
                    }))
                    .into_response()
                } else if path.contains("interstellar") {
                    Json(json!({
                        "d": [
                            {
                                "id": "tt0816692",
                                "l": "Interstellar",
                                "qid": "movie",
                                "y": 2014,
                                "s": "Matthew McConaughey, Anne Hathaway",
                                "i": {
                                    "imageUrl": format!("{base}/images/interstellar_poster.jpg"),
                                    "width": 700,
                                    "height": 1037
                                }
                            }
                        ]
                    }))
                    .into_response()
                } else if path.contains("severance") {
                    Json(json!({
                        "d": [
                            {
                                "id": "tt11280740",
                                "l": "Severance",
                                "qid": "tvSeries",
                                "y": 2022,
                                "s": "Adam Scott, Britt Lower",
                                "i": {
                                    "imageUrl": format!("{base}/images/severance_poster.jpg"),
                                    "width": 680,
                                    "height": 1000
                                }
                            }
                        ]
                    }))
                    .into_response()
                } else {
                    Json(json!({ "d": [] })).into_response()
                }
            }),
        )
        .route(
            "/tvmaze/lookup/shows",
            get(
                |State(st): State<MockPublicState>,
                 Query(params): Query<HashMap<String, String>>| async move {
                    st.upstream_hits.fetch_add(1, Ordering::SeqCst);
                    let base = st.base_url.get().cloned().unwrap_or_default();
                    if params.get("imdb").map(String::as_str) == Some("tt11280740") {
                        Json(json!({
                            "id": 44933,
                            "name": "Severance",
                            "premiered": "2022-02-18",
                            "genres": ["Drama", "Science-Fiction"],
                            "rating": { "average": 8.7 },
                            "webChannel": { "name": "Apple TV+" },
                            "image": {
                                "original": format!("{base}/images/severance_poster.jpg")
                            },
                            "summary": "<p>Mark leads a team of office workers whose memories have been surgically divided.</p>",
                            "externals": { "imdb": "tt11280740" }
                        }))
                        .into_response()
                    } else {
                        StatusCode::NOT_FOUND.into_response()
                    }
                },
            ),
        )
        .route(
            "/tvmaze/search/shows",
            get(|State(st): State<MockPublicState>| async move {
                st.upstream_hits.fetch_add(1, Ordering::SeqCst);
                Json(json!([])).into_response()
            }),
        )
        .route(
            "/wikidata/w/api.php",
            get(
                |State(st): State<MockPublicState>,
                 Query(params): Query<HashMap<String, String>>| async move {
                    st.upstream_hits.fetch_add(1, Ordering::SeqCst);
                    match params.get("action").map(String::as_str) {
                        Some("query")
                            if params.get("srsearch").map(String::as_str)
                                == Some("haswbstatement:P345=tt1375666") =>
                        {
                            Json(json!({
                                "query": { "search": [{ "title": "Q25188" }] }
                            }))
                            .into_response()
                        }
                        Some("wbgetentities")
                            if params.get("ids").map(String::as_str) == Some("Q25188") =>
                        {
                            Json(json!({
                                "entities": {
                                    "Q25188": {
                                        "sitelinks": {
                                            "enwiki": { "title": "Inception" }
                                        }
                                    }
                                }
                            }))
                            .into_response()
                        }
                        Some("query")
                            if params.get("srsearch").map(String::as_str)
                                == Some("haswbstatement:P345=tt0816692") =>
                        {
                            Json(json!({
                                "query": { "search": [{ "title": "Q13417189" }] }
                            }))
                            .into_response()
                        }
                        Some("wbgetentities")
                            if params.get("ids").map(String::as_str) == Some("Q13417189") =>
                        {
                            Json(json!({
                                "entities": {
                                    "Q13417189": {
                                        "sitelinks": {
                                            "enwiki": { "title": "Interstellar_(film)" }
                                        }
                                    }
                                }
                            }))
                            .into_response()
                        }
                        _ => Json(json!({ "query": { "search": [] } })).into_response(),
                    }
                },
            ),
        )
        .route(
            "/wiki/w/api.php",
            get(|State(st): State<MockPublicState>| async move {
                st.upstream_hits.fetch_add(1, Ordering::SeqCst);
                Json(json!({ "query": { "search": [] } })).into_response()
            }),
        )
        .route(
            "/wiki/api/rest_v1/page/summary/{title}",
            get(
                |State(st): State<MockPublicState>, Path(title): Path<String>| async move {
                    st.upstream_hits.fetch_add(1, Ordering::SeqCst);
                    match title.as_str() {
                        "Inception" => Json(json!({
                            "type": "standard",
                            "title": "Inception",
                            "description": "2010 science fiction film by Christopher Nolan",
                            "extract": "Dom Cobb is a skilled thief who steals secrets from within the subconscious during the dream state."
                        }))
                        .into_response(),
                        "Interstellar_(film)" => Json(json!({
                            "type": "standard",
                            "title": "Interstellar (film)",
                            "description": "2014 epic science fiction film",
                            "extract": "A team of explorers travel through a wormhole in space in an attempt to ensure humanity's survival."
                        }))
                        .into_response(),
                        _ => StatusCode::NOT_FOUND.into_response(),
                    }
                },
            ),
        )
        .route(
            "/images/{file}",
            get(
                |State(st): State<MockPublicState>, Path(_file): Path<String>| async move {
                    st.poster_hits.fetch_add(1, Ordering::SeqCst);
                    ([(header::CONTENT_TYPE, "image/jpeg")], FAKE_POSTER_JPEG).into_response()
                },
            ),
        )
        .with_state(app_state);

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base_url = format!("http://{addr}");
    let _ = state.base_url.set(base_url.clone());
    let handle = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    (base_url, state, handle)
}

struct AutoEnrichTestEnv {
    _temp: TempDir,
    data_dir: std::path::PathBuf,
    app: Router,
    media_repo: MediaItemRepository,
    event_bus: Arc<EventBus>,
    admin_token: String,
    standard_token: String,
    private_unlock_token: String,
    movie_id: i64,
    batch_movie_id: i64,
    unmatched_movie_id: i64,
    private_movie_id: i64,
    show_id: i64,
    episode_id: i64,
    mock_state: MockPublicState,
    metadata_svc: Arc<MetadataService>,
    _mock_handle: tokio::task::JoinHandle<()>,
}

async fn setup_auto_enrich_env() -> AutoEnrichTestEnv {
    let temp = TempDir::new().unwrap();
    let data_dir = temp.path().join("data");
    std::fs::create_dir_all(data_dir.join("thumbnails")).unwrap();
    let db_path = data_dir.join("kadr.db");

    let pool = create_pool(&db_path, 4).unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());

    let pin_hash = hash_pin("1234").unwrap();
    let admin = User {
        id: "admin-1".to_string(),
        username: "admin".to_string(),
        pin_hash: pin_hash.clone(),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let standard = User {
        id: "user-1".to_string(),
        username: "viewer".to_string(),
        pin_hash: pin_hash.clone(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create(&admin).await.unwrap();
    user_repo.create(&standard).await.unwrap();

    lib_repo
        .insert(&Library {
            id: "lib-pub".to_string(),
            name: "Public Movies".to_string(),
            path: temp.path().join("pub"),
            media_type: MediaType::Movie,
            is_private: false,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    lib_repo
        .insert(&Library {
            id: "lib-priv".to_string(),
            name: "Private Vault".to_string(),
            path: temp.path().join("priv"),
            media_type: MediaType::Movie,
            is_private: true,
            pin_hash: Some(pin_hash),
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let thumb_path = data_dir.join("thumbnails/inception_frame.jpg");
    std::fs::write(&thumb_path, FAKE_POSTER_JPEG).unwrap();

    let movie_path = temp.path().join("pub/Inception.2010.mkv");
    let batch_movie_path = temp.path().join("pub/Interstellar.2014.mkv");
    let unmatched_path = temp.path().join("pub/ZzzNonExistentFilm9999.mkv");
    let priv_movie_path = temp.path().join("priv/Inception.Private.mkv");
    let show_path = temp.path().join("pub/Severance");
    let episode_path = temp.path().join("pub/Severance/S01E01.mkv");

    media_repo
        .upsert_batch(&[
            MediaItem {
                id: None,
                library_id: "lib-pub".to_string(),
                item_type: MediaType::Movie,
                title: "Inception".to_string(),
                original_title: None,
                release_year: Some(2010),
                added_at: 1000,
                file_path: movie_path.clone(),
                file_name: "Inception.2010.mkv".to_string(),
                file_size: 4096,
                technical: TechnicalInfo {
                    duration_seconds: 8880,
                    resolution: Some("1080p".to_string()),
                    ..Default::default()
                },
                metadata: MediaMetadata {
                    poster_path: Some(thumb_path.to_string_lossy().into_owned()),
                    overview: None,
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-pub".to_string(),
                item_type: MediaType::Movie,
                title: "Interstellar".to_string(),
                original_title: None,
                release_year: Some(2014),
                added_at: 1001,
                file_path: batch_movie_path.clone(),
                file_name: "Interstellar.2014.mkv".to_string(),
                file_size: 4096,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-pub".to_string(),
                item_type: MediaType::Movie,
                title: "ZzzNonExistentFilm9999".to_string(),
                original_title: None,
                release_year: Some(2024),
                added_at: 1002,
                file_path: unmatched_path.clone(),
                file_name: "ZzzNonExistentFilm9999.mkv".to_string(),
                file_size: 1024,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-priv".to_string(),
                item_type: MediaType::Movie,
                title: "Inception".to_string(),
                original_title: None,
                release_year: Some(2010),
                added_at: 1003,
                file_path: priv_movie_path.clone(),
                file_name: "Inception.Private.mkv".to_string(),
                file_size: 2048,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-pub".to_string(),
                item_type: MediaType::Show,
                title: "Severance".to_string(),
                original_title: None,
                release_year: Some(2022),
                added_at: 1004,
                file_path: show_path.clone(),
                file_name: String::new(),
                file_size: 0,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-pub".to_string(),
                item_type: MediaType::Episode,
                title: "Good News About Hell".to_string(),
                original_title: None,
                release_year: Some(2022),
                added_at: 1005,
                file_path: episode_path.clone(),
                file_name: "S01E01.mkv".to_string(),
                file_size: 1024,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata {
                    series_title: Some("Severance".to_string()),
                    season: Some(1),
                    episode: Some(1),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
        ])
        .await
        .unwrap();

    let id_for = |p: &std::path::PathBuf| {
        let repo = media_repo.clone();
        let path = p.clone();
        async move { repo.find_by_path(&path).await.unwrap().unwrap().id.unwrap() }
    };

    let movie_id = id_for(&movie_path).await;
    let batch_movie_id = id_for(&batch_movie_path).await;
    let unmatched_movie_id = id_for(&unmatched_path).await;
    let private_movie_id = id_for(&priv_movie_path).await;
    let show_id = id_for(&show_path).await;
    let episode_id = id_for(&episode_path).await;

    let secret = "test-jwt-secret-auto-enrich-0123456789";
    let jwt_svc = JwtService::new(secret, 3600);
    let admin_token = jwt_svc.generate_token(&admin).unwrap();
    let standard_token = jwt_svc.generate_token(&standard).unwrap();
    let unlock_svc = UnlockTokenService::new(secret.as_bytes(), 3600);
    let (private_unlock_token, _) = unlock_svc.generate_token("lib-priv").unwrap();

    let limiter = RateLimiter::new(20, Duration::from_secs(60), Duration::from_secs(60));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_service = Arc::new(SubtitleDeliveryService::new(
        data_dir.join("subs"),
        subtitle_repo,
        media_repo.clone(),
    ));
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(None, None));
    let event_bus = Arc::new(EventBus::default_bus());
    let telemetry_collector = Arc::new(TelemetryCollector::new(
        db_path,
        session_registry.clone(),
        event_bus.clone(),
    ));

    let (mock_base_url, mock_state, mock_handle) = spawn_mock_public_server().await;

    let mut cfg = AppConfig::default();
    cfg.server.data_dir = data_dir.clone();
    let shared_cfg = Arc::new(RwLock::new(cfg));

    let public_resolver = PublicMetadataResolver::with_urls(PublicProviderUrls {
        imdb_suggestion_base: format!("{mock_base_url}/imdb"),
        tvmaze_base: format!("{mock_base_url}/tvmaze"),
        wikidata_api_url: format!("{mock_base_url}/wikidata/w/api.php"),
        wikipedia_base_template: format!("{mock_base_url}/wiki"),
    });

    let metadata_svc = Arc::new(
        MetadataService::new(media_repo.clone(), shared_cfg)
            .with_tmdb_client(TmdbClient::with_urls(&mock_base_url, &mock_base_url))
            .with_public_resolver(public_resolver)
            .with_artwork_downloader(ArtworkDownloader::new(data_dir.join("artwork"), true)),
    );

    let app = create_router_with_events(
        user_repo,
        playback_repo,
        media_repo.clone(),
        lib_repo,
        jwt_svc,
        limiter,
        session_registry,
        layout_registry,
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
        event_bus.clone(),
        telemetry_collector,
    )
    .layer(Extension(metadata_svc.clone()));

    AutoEnrichTestEnv {
        _temp: temp,
        data_dir,
        app,
        media_repo,
        event_bus,
        admin_token,
        standard_token,
        private_unlock_token,
        movie_id,
        batch_movie_id,
        unmatched_movie_id,
        private_movie_id,
        show_id,
        episode_id,
        mock_state,
        metadata_svc,
        _mock_handle: mock_handle,
    }
}

async fn send_json(
    app: &Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    unlocked: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(unl) = unlocked {
        builder = builder.header("X-Kadr-Unlocked", unl);
    }
    let req_body = if let Some(b) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&b).unwrap())
    } else {
        Body::empty()
    };
    let resp = app
        .clone()
        .oneshot(builder.body(req_body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let json_val = serde_json::from_slice::<Value>(&bytes).unwrap_or(Value::Null);
    (status, json_val)
}

#[tokio::test]
async fn metadata_settings_default_public_auto_enrich_true_and_put_toggles_it() {
    let env = setup_auto_enrich_env().await;

    // 1. Fresh DB defaults `public_auto_enrich` to `true`
    let (status, settings) = send_json(
        &env.app,
        "GET",
        "/api/v1/admin/settings/metadata",
        Some(&env.admin_token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(settings["public_auto_enrich"], true);
    assert_eq!(settings["enabled"], false);

    // 2. PUT toggles `public_auto_enrich` to `false`
    let (put_status, updated) = send_json(
        &env.app,
        "PUT",
        "/api/v1/admin/settings/metadata",
        Some(&env.admin_token),
        None,
        Some(json!({ "public_auto_enrich": false })),
    )
    .await;
    assert_eq!(put_status, StatusCode::OK);
    assert_eq!(updated["public_auto_enrich"], false);

    // When disabled, `force: false` skips with zero upstream calls
    env.mock_state.reset_hits();
    let (enrich_st, enrich_body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.movie_id),
        Some(&env.standard_token),
        None,
        None,
    )
    .await;
    assert_eq!(enrich_st, StatusCode::OK);
    assert_eq!(enrich_body["status"], "skipped");
    assert_eq!(env.mock_state.total_upstream_hits(), 0);

    // 3. PUT toggles `public_auto_enrich` back to `true`
    let (put_status2, updated2) = send_json(
        &env.app,
        "PUT",
        "/api/v1/admin/settings/metadata",
        Some(&env.admin_token),
        None,
        Some(json!({ "public_auto_enrich": true })),
    )
    .await;
    assert_eq!(put_status2, StatusCode::OK);
    assert_eq!(updated2["public_auto_enrich"], true);
}

#[tokio::test]
async fn standard_user_auto_enriches_placeholder_poster_and_episode_parent_show() {
    let env = setup_auto_enrich_env().await;
    let mut rx = env.event_bus.subscribe();

    // Unauthenticated caller is rejected with 401
    let (unauth_st, _) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.movie_id),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED);

    // Before enrichment, item has placeholder thumbnail poster
    let (_, initial_details_val) = send_json(
        &env.app,
        "GET",
        &format!("/api/v1/items/{}", env.movie_id),
        Some(&env.standard_token),
        None,
        None,
    )
    .await;
    let initial_details: ItemDetailsPayload = serde_json::from_value(initial_details_val).unwrap();
    assert!(initial_details.card.poster_is_placeholder);
    assert!(initial_details.overview.is_none());

    // Standard (non-admin) user triggers empty-body POST /api/v1/items/{id}/auto-enrich
    let (status, body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.movie_id),
        Some(&env.standard_token),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "updated");

    let details: ItemDetailsPayload = serde_json::from_value(body["details"].clone()).unwrap();
    assert_eq!(
        details.overview.as_deref(),
        Some("Dom Cobb is a skilled thief who steals secrets from within the subconscious during the dream state.")
    );
    assert!(!details.card.poster_is_placeholder);
    let poster_url = details
        .card
        .poster_url
        .as_deref()
        .expect("poster_url should be present");
    assert!(
        poster_url.contains("?v="),
        "poster_url should include ?v= cache-buster, got {poster_url}"
    );
    assert!(
        details.locked_fields.is_empty(),
        "auto-enrichment must not lock fields"
    );

    let saved_poster = env
        .data_dir
        .join("artwork")
        .join(format!("item_{}_poster.jpg", env.movie_id));
    assert!(
        saved_poster.exists(),
        "downloaded poster should exist on disk"
    );

    // Emits LibraryUpdated
    let ev = tokio::time::timeout(Duration::from_secs(1), rx.recv())
        .await
        .unwrap()
        .unwrap();
    assert!(matches!(
        ev,
        SystemEvent::LibraryUpdated { ref library_id, .. } if library_id == "lib-pub"
    ));

    // Calling auto-enrich on an Episode enriches its parent Show and returns Episode details
    let (ep_status, ep_body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.episode_id),
        Some(&env.standard_token),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(ep_status, StatusCode::OK);
    assert_eq!(ep_body["status"], "updated");
    assert_eq!(ep_body["details"]["card"]["id"], env.episode_id);

    let updated_show = env
        .media_repo
        .get_by_id(env.show_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        updated_show.metadata.overview.as_deref(),
        Some("Mark leads a team of office workers whose memories have been surgically divided.")
    );
}

#[tokio::test]
async fn unmatched_item_stamps_cooldown_skips_repeat_and_force_bypasses_cooldown() {
    let env = setup_auto_enrich_env().await;
    env.mock_state.reset_hits();

    // 1. First attempt hits upstream and stamps `auto_enrich_attempted_at`
    let (st1, body1) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.unmatched_movie_id),
        Some(&env.standard_token),
        None,
        None,
    )
    .await;
    assert_eq!(st1, StatusCode::OK);
    assert_eq!(body1["status"], "unchanged");
    let first_hits = env.mock_state.total_upstream_hits();
    assert!(first_hits > 0, "first lookup should hit upstream");

    let stored = env
        .media_repo
        .get_by_id(env.unmatched_movie_id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        stored
            .metadata
            .extra
            .get("auto_enrich_attempted_at")
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            > 0,
        "auto_enrich_attempted_at should be stamped"
    );

    // 2. Immediate second call (`force: false`) returns `skipped` with 0 upstream hits
    env.mock_state.reset_hits();
    let (st2, body2) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.unmatched_movie_id),
        Some(&env.standard_token),
        None,
        Some(json!({ "force": false })),
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(body2["status"], "skipped");
    assert_eq!(env.mock_state.total_upstream_hits(), 0);

    // 3. `{ "force": true }` bypasses cooldown and hits upstream again
    let (st3, body3) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.unmatched_movie_id),
        Some(&env.standard_token),
        None,
        Some(json!({ "force": true })),
    )
    .await;
    assert_eq!(st3, StatusCode::OK);
    assert_eq!(body3["status"], "unchanged");
    assert!(
        env.mock_state.total_upstream_hits() > 0,
        "force: true should bypass cooldown and query upstream"
    );
}

#[tokio::test]
async fn private_library_item_skips_auto_enrich_when_unlocked_without_force() {
    let env = setup_auto_enrich_env().await;
    env.mock_state.reset_hits();

    // Locked private library without unlock token -> 403 LIBRARY_LOCKED
    let (locked_st, locked_body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.private_movie_id),
        Some(&env.standard_token),
        None,
        None,
    )
    .await;
    assert_eq!(locked_st, StatusCode::FORBIDDEN);
    assert_eq!(locked_body["error"], "LIBRARY_LOCKED");
    assert_eq!(env.mock_state.total_upstream_hits(), 0);

    // Unlocked private library with `force: false` -> returns `status: "skipped"` with 0 upstream calls
    let (unlocked_st, unlocked_body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/auto-enrich", env.private_movie_id),
        Some(&env.standard_token),
        Some(&env.private_unlock_token),
        Some(json!({ "force": false })),
    )
    .await;
    assert_eq!(unlocked_st, StatusCode::OK);
    assert_eq!(unlocked_body["status"], "skipped");
    assert_eq!(env.mock_state.total_upstream_hits(), 0);
}

#[tokio::test]
async fn auto_enrich_batch_returns_202_enriches_in_background_and_admin_library_enrich_works() {
    let env = setup_auto_enrich_env().await;
    let mut rx = env.event_bus.subscribe();

    // Queue batch with public movie (duplicated), private movie, and missing ID -> only 1 queued!
    let (batch_st, batch_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/items/auto-enrich-batch",
        Some(&env.standard_token),
        Some(&env.private_unlock_token),
        Some(json!({
            "item_ids": [
                env.batch_movie_id,
                env.batch_movie_id,
                env.private_movie_id,
                999_999
            ]
        })),
    )
    .await;
    assert_eq!(batch_st, StatusCode::ACCEPTED);
    assert_eq!(batch_body["queued"], 1);

    // Wait for background `SystemEvent::LibraryUpdated`
    let ev = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Ok(ev) = rx.recv().await {
                if matches!(&ev, SystemEvent::LibraryUpdated { library_id, .. } if library_id == "lib-pub") {
                    return ev;
                }
            }
        }
    })
    .await
    .expect("timed out waiting for LibraryUpdated from background batch enrichment");
    assert!(matches!(ev, SystemEvent::LibraryUpdated { .. }));

    let enriched_batch_movie = env
        .media_repo
        .get_by_id(env.batch_movie_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        enriched_batch_movie.metadata.overview.as_deref(),
        Some("A team of explorers travel through a wormhole in space in an attempt to ensure humanity's survival.")
    );
    assert!(env
        .data_dir
        .join("artwork")
        .join(format!("item_{}_poster.jpg", env.batch_movie_id))
        .exists());

    // Admin library auto-enrich endpoint: standard user -> 403, admin -> 200 EnrichLibraryResult
    let (forbid_st, _) = send_json(
        &env.app,
        "POST",
        "/api/v1/admin/libraries/lib-pub/auto-enrich",
        Some(&env.standard_token),
        None,
        None,
    )
    .await;
    assert_eq!(forbid_st, StatusCode::FORBIDDEN);

    let (admin_st, admin_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/admin/libraries/lib-pub/auto-enrich",
        Some(&env.admin_token),
        None,
        None,
    )
    .await;
    assert_eq!(admin_st, StatusCode::OK);
    // lib-pub has 5 items:
    // - movie_id ("Inception" -> matched!)
    // - batch_movie_id ("Interstellar" -> already enriched -> skipped)
    // - unmatched_movie_id ("ZzzNonExistentFilm9999" -> unchanged -> skipped)
    // - show_id ("Severance" -> matched!)
    // - episode_id ("Good News About Hell" -> episode -> skipped)
    assert_eq!(admin_body["scanned"], 5);
    assert_eq!(admin_body["matched"], 2);
    assert_eq!(admin_body["skipped"], 3);
    assert_eq!(admin_body["errors"], 0);
}

#[tokio::test]
async fn coalesced_concurrent_callers_both_receive_updated_and_post_semaphore_recheck_skips_locked_poster(
) {
    let imdb_hits = Arc::new(AtomicUsize::new(0));
    let poster_hits = Arc::new(AtomicUsize::new(0));
    let gate_notify = Arc::new(tokio::sync::Notify::new());
    let slow_arrived = Arc::new(tokio::sync::Notify::new());
    let base_holder = Arc::new(std::sync::OnceLock::<String>::new());

    let imdb_hits_route = Arc::clone(&imdb_hits);
    let gate_route = Arc::clone(&gate_notify);
    let arrived_route = Arc::clone(&slow_arrived);
    let base_route = Arc::clone(&base_holder);
    let poster_hits_route = Arc::clone(&poster_hits);

    let router = Router::new()
        .route(
            "/imdb/x/{*rest}",
            get(move |uri: Uri| {
                let hits = Arc::clone(&imdb_hits_route);
                let gate = Arc::clone(&gate_route);
                let arrived = Arc::clone(&arrived_route);
                let base = Arc::clone(&base_route);
                async move {
                    let path = uri.path().to_string();
                    let url_base = base.get().cloned().unwrap_or_default();
                    if path.contains("slowblocker") {
                        arrived.notify_one();
                        gate.notified().await;
                        Json(json!({ "d": [] })).into_response()
                    } else if path.contains("inception") {
                        hits.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        Json(json!({
                            "d": [{
                                "id": "tt1375666",
                                "l": "Inception",
                                "qid": "movie",
                                "y": 2010,
                                "i": { "imageUrl": format!("{url_base}/poster.jpg") }
                            }]
                        }))
                        .into_response()
                    } else if path.contains("interstellar") {
                        hits.fetch_add(1, Ordering::SeqCst);
                        Json(json!({
                            "d": [{
                                "id": "tt0816692",
                                "l": "Interstellar",
                                "qid": "movie",
                                "y": 2014,
                                "i": { "imageUrl": format!("{url_base}/poster.jpg") }
                            }]
                        }))
                        .into_response()
                    } else {
                        Json(json!({ "d": [] })).into_response()
                    }
                }
            }),
        )
        .route(
            "/wikidata/w/api.php",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                match params.get("action").map(String::as_str) {
                    Some("query")
                        if params.get("srsearch").map(String::as_str)
                            == Some("haswbstatement:P345=tt0816692") =>
                    {
                        Json(json!({ "query": { "search": [{ "title": "Q13417189" }] } }))
                    }
                    Some("wbgetentities")
                        if params.get("ids").map(String::as_str) == Some("Q13417189") =>
                    {
                        Json(json!({
                            "entities": {
                                "Q13417189": {
                                    "sitelinks": { "enwiki": { "title": "Interstellar_(film)" } }
                                }
                            }
                        }))
                    }
                    _ => Json(json!({ "query": { "search": [] } })),
                }
            }),
        )
        .route(
            "/wiki/w/api.php",
            get(|| async move { Json(json!({ "query": { "search": [] } })) }),
        )
        .route(
            "/wiki/api/rest_v1/page/summary/{title}",
            get(|Path(title): Path<String>| async move {
                Json(json!({
                    "type": "standard",
                    "title": title,
                    "description": "2014 epic science fiction film",
                    "extract": "Enriched synopsis resolved after semaphore wait."
                }))
            }),
        )
        .route(
            "/poster.jpg",
            get(move || {
                let ph = Arc::clone(&poster_hits_route);
                async move {
                    ph.fetch_add(1, Ordering::SeqCst);
                    ([(header::CONTENT_TYPE, "image/jpeg")], FAKE_POSTER_JPEG).into_response()
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let base = format!("http://{addr}");
    let _ = base_holder.set(base.clone());
    let _srv = tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    });

    let temp = TempDir::new().unwrap();
    let artwork_dir = temp.path().join("artwork");
    std::fs::create_dir_all(&artwork_dir).unwrap();
    let pool = create_pool(temp.path().join("race_test.db"), 4).unwrap();
    initialize_database(&pool).await.unwrap();
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool);

    lib_repo
        .insert(&Library {
            id: "lib-1".to_string(),
            name: "Movies".to_string(),
            path: temp.path().join("movies"),
            media_type: MediaType::Movie,
            is_private: false,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let p_inception = temp.path().join("movies/Inception.mkv");
    let p_slow1 = temp.path().join("movies/SlowBlockerOne.mkv");
    let p_slow2 = temp.path().join("movies/SlowBlockerTwo.mkv");
    let p_interstellar = temp.path().join("movies/Interstellar.mkv");

    media_repo
        .upsert_batch(&[
            MediaItem {
                library_id: "lib-1".to_string(),
                item_type: MediaType::Movie,
                title: "Inception".to_string(),
                release_year: Some(2010),
                file_path: p_inception.clone(),
                file_name: "Inception.mkv".to_string(),
                ..Default::default()
            },
            MediaItem {
                library_id: "lib-1".to_string(),
                item_type: MediaType::Movie,
                title: "SlowBlockerOne".to_string(),
                release_year: Some(2020),
                file_path: p_slow1.clone(),
                file_name: "SlowBlockerOne.mkv".to_string(),
                ..Default::default()
            },
            MediaItem {
                library_id: "lib-1".to_string(),
                item_type: MediaType::Movie,
                title: "SlowBlockerTwo".to_string(),
                release_year: Some(2021),
                file_path: p_slow2.clone(),
                file_name: "SlowBlockerTwo.mkv".to_string(),
                ..Default::default()
            },
            MediaItem {
                library_id: "lib-1".to_string(),
                item_type: MediaType::Movie,
                title: "Interstellar".to_string(),
                release_year: Some(2014),
                file_path: p_interstellar.clone(),
                file_name: "Interstellar.mkv".to_string(),
                ..Default::default()
            },
        ])
        .await
        .unwrap();

    let inception_id = media_repo
        .find_by_path(&p_inception)
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let slow1_id = media_repo
        .find_by_path(&p_slow1)
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let slow2_id = media_repo
        .find_by_path(&p_slow2)
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let interstellar_id = media_repo
        .find_by_path(&p_interstellar)
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();

    let cfg = Arc::new(RwLock::new(AppConfig::default()));
    let svc = Arc::new(
        MetadataService::new(media_repo.clone(), cfg)
            .with_public_resolver(PublicMetadataResolver::with_urls(PublicProviderUrls {
                imdb_suggestion_base: format!("{base}/imdb"),
                tvmaze_base: format!("{base}/tvmaze"),
                wikidata_api_url: format!("{base}/wikidata/w/api.php"),
                wikipedia_base_template: format!("{base}/wiki"),
            }))
            .with_artwork_downloader(ArtworkDownloader::new(artwork_dir.clone(), true)),
    );

    // Part A: Coalesced concurrent callers BOTH receive AutoEnrichStatus::Updated with 1 IMDb + 1 poster hit
    let svc_a = Arc::clone(&svc);
    let svc_b = Arc::clone(&svc);
    let (res_a, res_b) = tokio::join!(
        svc_a.auto_enrich_item(inception_id, false),
        svc_b.auto_enrich_item(inception_id, false)
    );
    assert_eq!(
        res_a.unwrap(),
        kadr_server::metadata::AutoEnrichStatus::Updated
    );
    assert_eq!(
        res_b.unwrap(),
        kadr_server::metadata::AutoEnrichStatus::Updated
    );
    assert_eq!(imdb_hits.load(Ordering::SeqCst), 1);
    assert_eq!(poster_hits.load(Ordering::SeqCst), 1);

    // Part B: Post-semaphore TOCTOU re-check skips download_artwork when poster_path was locked while waiting on semaphore
    imdb_hits.store(0, Ordering::SeqCst);
    poster_hits.store(0, Ordering::SeqCst);

    let s1 = Arc::clone(&svc);
    let s2 = Arc::clone(&svc);
    let blocker1 = tokio::spawn(async move { s1.auto_enrich_item(slow1_id, false).await });
    slow_arrived.notified().await;
    let blocker2 = tokio::spawn(async move { s2.auto_enrich_item(slow2_id, false).await });
    slow_arrived.notified().await;

    // Both semaphore permits are now held; spawn Interstellar auto_enrich_item so it passes pre-check and waits on semaphore
    let s_target = Arc::clone(&svc);
    let target_fut =
        tokio::spawn(async move { s_target.auto_enrich_item(interstellar_id, false).await });
    tokio::time::sleep(Duration::from_millis(30)).await;

    // While target_fut waits on the semaphore, write manual poster bytes to disk and lock poster_path via update_metadata
    let manual_poster_file = artwork_dir.join(format!("item_{interstellar_id}_poster.jpg"));
    let manual_bytes = b"CURATED_MANUAL_POSTER_DO_NOT_OVERWRITE";
    std::fs::write(&manual_poster_file, manual_bytes).unwrap();
    media_repo
        .update_metadata(
            interstellar_id,
            &kadr_core::models::MetadataUpdate {
                poster_path: Some(Some(manual_poster_file.to_string_lossy().into_owned())),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    // Release semaphore blockers
    gate_notify.notify_waiters();
    let _ = tokio::join!(blocker1, blocker2);

    let target_status = target_fut.await.unwrap().unwrap();
    assert_eq!(
        target_status,
        kadr_server::metadata::AutoEnrichStatus::Updated,
        "overview was still missing so overview should enrich"
    );
    assert_eq!(
        poster_hits.load(Ordering::SeqCst),
        0,
        "download_artwork must NOT run when poster_path was locked while waiting on semaphore"
    );
    assert_eq!(
        std::fs::read(&manual_poster_file).unwrap(),
        manual_bytes,
        "curated manual poster file on disk must not be overwritten"
    );
    let final_item = media_repo
        .get_by_id(interstellar_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        final_item.metadata.overview.as_deref(),
        Some("Enriched synopsis resolved after semaphore wait.")
    );
}

#[tokio::test]
async fn server_backfill_enriches_existing_public_items_without_client_requests() {
    let env = setup_auto_enrich_env().await;
    let mut rx = env.event_bus.subscribe();
    env.mock_state.reset_hits();

    // No client calls at all: the server sweeps existing items on its own.
    let result = env
        .metadata_svc
        .backfill_public_enrichment(&env.event_bus)
        .await;

    // lib-pub candidates: Inception (thumbnail poster, no overview), Interstellar, the unmatched
    // movie and the Severance show. Episodes and the private library are never touched.
    assert_eq!(result.candidates, 4);
    assert_eq!(result.updated, 3);
    assert_eq!(result.errors, 0);

    for id in [env.movie_id, env.batch_movie_id, env.show_id] {
        let item = env.media_repo.get_by_id(id).await.unwrap().unwrap();
        assert!(
            item.metadata
                .overview
                .as_deref()
                .is_some_and(|o| !o.is_empty()),
            "item {id} should have been enriched by the backfill"
        );
    }
    let private = env
        .media_repo
        .get_by_id(env.private_movie_id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        private.metadata.overview.is_none(),
        "private libraries are skipped"
    );
    let unmatched = env
        .media_repo
        .get_by_id(env.unmatched_movie_id)
        .await
        .unwrap()
        .unwrap();
    assert!(
        unmatched
            .metadata
            .extra
            .get("auto_enrich_attempted_at")
            .and_then(|v| v.as_i64())
            .unwrap_or(0)
            > 0,
        "unmatched items are stamped so they enter cooldown"
    );

    // Exactly one LibraryUpdated for the library that changed.
    let mut lib_events = 0;
    while let Ok(ev) = rx.try_recv() {
        if matches!(&ev, SystemEvent::LibraryUpdated { library_id, .. } if library_id == "lib-pub")
        {
            lib_events += 1;
        }
    }
    assert_eq!(lib_events, 1);

    // A second sweep finds nothing left to do and makes no upstream calls.
    env.mock_state.reset_hits();
    let again = env
        .metadata_svc
        .backfill_public_enrichment(&env.event_bus)
        .await;
    assert_eq!(again.candidates, 0);
    assert_eq!(again.updated, 0);
    assert_eq!(env.mock_state.total_upstream_hits(), 0);
}

fn big_jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::DynamicImage::ImageRgb8(image::ImageBuffer::from_pixel(
        w,
        h,
        image::Rgb([30u8, 60, 90]),
    ));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Jpeg).unwrap();
    out.into_inner()
}

#[tokio::test]
async fn shrink_stored_artwork_downscales_downloaded_posters_bumps_rev_and_skips_sidecars() {
    let env = setup_auto_enrich_env().await;

    // Inception's poster_path is a scanner thumbnail outside the artwork dir: never touched.
    let inception = env
        .media_repo
        .get_by_id(env.movie_id)
        .await
        .unwrap()
        .unwrap();
    let sidecar = std::path::PathBuf::from(inception.metadata.poster_path.clone().unwrap());
    std::fs::write(&sidecar, big_jpeg(1600, 2400)).unwrap();

    // Download Interstellar's poster, then simulate an original-resolution file from an
    // older server version sitting in the artwork dir.
    env.metadata_svc
        .backfill_public_enrichment(&env.event_bus)
        .await;
    let before = env
        .media_repo
        .get_by_id(env.batch_movie_id)
        .await
        .unwrap()
        .unwrap();
    let downloaded = std::path::PathBuf::from(before.metadata.poster_path.clone().unwrap());
    assert!(downloaded.starts_with(env.data_dir.join("artwork")));
    std::fs::write(&downloaded, big_jpeg(2000, 3000)).unwrap();
    let rev_before = kadr_core::models::poster_rev_value(&before.metadata);

    let rewritten = env.metadata_svc.shrink_stored_artwork().await;
    assert_eq!(rewritten, 1);

    assert_eq!(image::image_dimensions(&downloaded).unwrap(), (600, 900));
    assert_eq!(image::image_dimensions(&sidecar).unwrap(), (1600, 2400));
    let after = env
        .media_repo
        .get_by_id(env.batch_movie_id)
        .await
        .unwrap()
        .unwrap();
    let rev_after = kadr_core::models::poster_rev_value(&after.metadata);
    assert!(rev_after.is_some());
    assert_ne!(
        rev_after, rev_before,
        "poster_rev must change so clients refetch"
    );

    // Idempotent.
    assert_eq!(env.metadata_svc.shrink_stored_artwork().await, 0);
}
