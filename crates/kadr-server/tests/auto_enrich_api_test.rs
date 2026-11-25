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
    };
    let standard = User {
        id: "user-1".to_string(),
        username: "viewer".to_string(),
        pin_hash: pin_hash.clone(),
        role: UserRole::Standard,
        created_at: 1000,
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
    .layer(Extension(metadata_svc));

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
    assert!(saved_poster.exists(), "downloaded poster should exist on disk");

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
