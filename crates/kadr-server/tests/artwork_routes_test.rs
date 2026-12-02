use std::fs::File;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use kadr_core::models::{Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo};
use kadr_server::api::artwork_routes::resolve_artwork_mime;
use kadr_server::api::create_router;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::playback::SessionRegistry;
use kadr_storage::pool::{create_in_memory_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, UserRepository,
};
use tempfile::tempdir;
use tower::ServiceExt;

struct ArtworkTestContext {
    app: axum::Router,
    valid_token: String,
    valid_item_id: i64,
    missing_artwork_item_id: i64,
    not_on_disk_item_id: i64,
    poster_bytes: Vec<u8>,
    backdrop_bytes: Vec<u8>,
    _temp_dir: tempfile::TempDir,
}

async fn setup_test_context() -> ArtworkTestContext {
    let pool = create_in_memory_pool().expect("failed to create pool");
    initialize_database(&pool)
        .await
        .expect("failed to initialize db");

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());

    lib_repo
        .insert(&Library {
            id: "lib1".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/tmp/movies"),
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .expect("create lib failed");

    let dir = tempdir().expect("tempdir failed");

    // Poster file
    let poster_path = dir.path().join("poster.jpg");
    let mut poster_file = File::create(&poster_path).expect("create poster file");
    let poster_bytes: Vec<u8> = (0..5000).map(|i| (i % 256) as u8).collect();
    poster_file
        .write_all(&poster_bytes)
        .expect("write poster bytes");

    // Backdrop file
    let backdrop_path = dir.path().join("backdrop.png");
    let mut backdrop_file = File::create(&backdrop_path).expect("create backdrop file");
    let backdrop_bytes: Vec<u8> = (0..8000).map(|i| ((i * 7) % 256) as u8).collect();
    backdrop_file
        .write_all(&backdrop_bytes)
        .expect("write backdrop bytes");

    let dummy1 = dir.path().join("sample1.mp4");
    File::create(&dummy1).expect("create dummy1");
    let dummy2 = dir.path().join("sample2.mp4");
    File::create(&dummy2).expect("create dummy2");
    let dummy3 = dir.path().join("sample3.mp4");
    File::create(&dummy3).expect("create dummy3");

    // 1. Valid item with poster and backdrop
    media_repo
        .upsert_batch(&[
            MediaItem {
                id: None,
                library_id: "lib1".to_string(),
                item_type: MediaType::Movie,
                title: "Valid Movie".to_string(),
                original_title: None,
                release_year: Some(2022),
                added_at: 1000,
                file_path: dummy1,
                file_name: "sample1.mp4".to_string(),
                file_size: 100,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata {
                    poster_path: Some(poster_path.to_str().unwrap().to_string()),
                    backdrop_path: Some(backdrop_path.to_str().unwrap().to_string()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib1".to_string(),
                item_type: MediaType::Movie,
                title: "Missing Artwork Movie".to_string(),
                original_title: None,
                release_year: Some(2023),
                added_at: 1001,
                file_path: dummy2,
                file_name: "sample2.mp4".to_string(),
                file_size: 100,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata {
                    poster_path: None,
                    backdrop_path: Some("   ".to_string()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib1".to_string(),
                item_type: MediaType::Movie,
                title: "Nonexistent File Movie".to_string(),
                original_title: None,
                release_year: Some(2024),
                added_at: 1002,
                file_path: dummy3,
                file_name: "sample3.mp4".to_string(),
                file_size: 100,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata {
                    poster_path: Some("/nonexistent/path/to/poster.jpg".to_string()),
                    backdrop_path: Some("/nonexistent/path/to/backdrop.png".to_string()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
        ])
        .await
        .expect("upsert batch");

    let items = media_repo
        .list_by_library("lib1", 10, 0)
        .await
        .expect("list items");
    let valid_item_id = items
        .iter()
        .find(|i| i.title == "Valid Movie")
        .unwrap()
        .id
        .unwrap();
    let missing_artwork_item_id = items
        .iter()
        .find(|i| i.title == "Missing Artwork Movie")
        .unwrap()
        .id
        .unwrap();
    let not_on_disk_item_id = items
        .iter()
        .find(|i| i.title == "Nonexistent File Movie")
        .unwrap()
        .id
        .unwrap();

    let jwt = JwtService::new("super-secret-key-that-is-at-least-32-bytes-long", 3600);
    let viewer = kadr_core::models::User {
        id: "u-artwork-viewer".to_string(),
        username: "viewer".to_string(),
        pin_hash: kadr_server::auth::pin::hash_pin("1234").expect("hash pin"),
        role: kadr_core::models::UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create(&viewer).await.expect("create viewer");
    let valid_token = jwt.generate_token(&viewer).expect("generate viewer token");

    let app = create_router(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt,
        RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300)),
        Arc::new(SessionRegistry::new()),
    );

    ArtworkTestContext {
        app,
        valid_token,
        valid_item_id,
        missing_artwork_item_id,
        not_on_disk_item_id,
        poster_bytes,
        backdrop_bytes,
        _temp_dir: dir,
    }
}

#[tokio::test]
async fn test_valid_poster_streaming() {
    let ctx = setup_test_context().await;

    // Standard unauthenticated request (e.g. <img> tag in browser)
    let req = Request::builder()
        .uri(format!("/api/v1/artwork/{}/poster", ctx.valid_item_id))
        .body(Body::empty())
        .unwrap();

    let res = ctx.app.clone().oneshot(req).await.unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get("content-type").unwrap(), "image/jpeg");
    assert_eq!(
        res.headers().get("cache-control").unwrap(),
        "public, max-age=86400"
    );
    assert_eq!(res.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(
        res.headers().get("content-length").unwrap(),
        &ctx.poster_bytes.len().to_string()
    );

    let body_bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(body_bytes.as_ref(), &ctx.poster_bytes[..]);
}

#[tokio::test]
async fn test_valid_backdrop_streaming() {
    let ctx = setup_test_context().await;

    // Standard unauthenticated request
    let req = Request::builder()
        .uri(format!("/api/v1/artwork/{}/backdrop", ctx.valid_item_id))
        .body(Body::empty())
        .unwrap();

    let res = ctx.app.clone().oneshot(req).await.unwrap();

    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get("content-type").unwrap(), "image/png");
    assert_eq!(
        res.headers().get("cache-control").unwrap(),
        "public, max-age=86400"
    );
    assert_eq!(res.headers().get("accept-ranges").unwrap(), "bytes");
    assert_eq!(
        res.headers().get("content-length").unwrap(),
        &ctx.backdrop_bytes.len().to_string()
    );

    let body_bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(body_bytes.as_ref(), &ctx.backdrop_bytes[..]);
}

#[tokio::test]
async fn test_artwork_with_query_token_and_auth_header() {
    let ctx = setup_test_context().await;

    // Valid signed JWT in ?token= query param -> 200 OK
    let req = Request::builder()
        .uri(format!(
            "/api/v1/artwork/{}/poster?token={}",
            ctx.valid_item_id,
            urlencoding::encode(&ctx.valid_token)
        ))
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(body_bytes.as_ref(), &ctx.poster_bytes[..]);

    // Valid signed JWT in Authorization: Bearer header -> 200 OK
    let req = Request::builder()
        .uri(format!("/api/v1/artwork/{}/backdrop", ctx.valid_item_id))
        .header("authorization", format!("Bearer {}", ctx.valid_token))
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert_eq!(body_bytes.as_ref(), &ctx.backdrop_bytes[..]);

    // Tampered/invalid query token and Authorization headers MUST fail closed with 401 (never downgrade to None)
    let bad_query_req = Request::builder()
        .uri(format!(
            "/api/v1/artwork/{}/poster?token=tampered_jwt_token",
            ctx.valid_item_id
        ))
        .body(Body::empty())
        .unwrap();
    let bad_query_res = ctx.app.clone().oneshot(bad_query_req).await.unwrap();
    assert_eq!(bad_query_res.status(), StatusCode::UNAUTHORIZED);

    let bad_bearer_req = Request::builder()
        .uri(format!("/api/v1/artwork/{}/backdrop", ctx.valid_item_id))
        .header("authorization", "Bearer tampered_jwt_token")
        .body(Body::empty())
        .unwrap();
    let bad_bearer_res = ctx.app.clone().oneshot(bad_bearer_req).await.unwrap();
    assert_eq!(bad_bearer_res.status(), StatusCode::UNAUTHORIZED);

    let malformed_auth_req = Request::builder()
        .uri(format!("/api/v1/artwork/{}/poster", ctx.valid_item_id))
        .header("authorization", "Basic dXNlcjpwYXNz")
        .body(Body::empty())
        .unwrap();
    let malformed_auth_res = ctx.app.clone().oneshot(malformed_auth_req).await.unwrap();
    assert_eq!(malformed_auth_res.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_missing_artwork_path_returns_404() {
    let ctx = setup_test_context().await;

    // Poster path is None
    let req = Request::builder()
        .uri(format!(
            "/api/v1/artwork/{}/poster",
            ctx.missing_artwork_item_id
        ))
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "Artwork not found");

    // Backdrop path is whitespace-only
    let req = Request::builder()
        .uri(format!(
            "/api/v1/artwork/{}/backdrop",
            ctx.missing_artwork_item_id
        ))
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "Artwork not found");
}

#[tokio::test]
async fn test_artwork_file_not_on_disk_returns_404() {
    let ctx = setup_test_context().await;

    // Poster file doesn't exist on disk
    let req = Request::builder()
        .uri(format!(
            "/api/v1/artwork/{}/poster",
            ctx.not_on_disk_item_id
        ))
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "Artwork not found");

    // Backdrop file doesn't exist on disk
    let req = Request::builder()
        .uri(format!(
            "/api/v1/artwork/{}/backdrop",
            ctx.not_on_disk_item_id
        ))
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "Artwork not found");
}

#[tokio::test]
async fn test_nonexistent_item_id_returns_404() {
    let ctx = setup_test_context().await;

    // Poster for nonexistent item
    let req = Request::builder()
        .uri("/api/v1/artwork/999999/poster")
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "Media item not found");

    // Backdrop for nonexistent item
    let req = Request::builder()
        .uri("/api/v1/artwork/999999/backdrop")
        .body(Body::empty())
        .unwrap();
    let res = ctx.app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::NOT_FOUND);
    let body_bytes = axum::body::to_bytes(res.into_body(), 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "Media item not found");
}

#[test]
fn test_resolve_artwork_mime_types() {
    assert_eq!(resolve_artwork_mime("/path/to/poster.jpg"), "image/jpeg");
    assert_eq!(resolve_artwork_mime("/path/to/poster.JPG"), "image/jpeg");
    assert_eq!(resolve_artwork_mime("image.jpeg"), "image/jpeg");
    assert_eq!(resolve_artwork_mime("image.png"), "image/png");
    assert_eq!(resolve_artwork_mime("image.PNG"), "image/png");
    assert_eq!(resolve_artwork_mime("image.webp"), "image/webp");
    assert_eq!(resolve_artwork_mime("image.avif"), "image/avif");
    assert_eq!(resolve_artwork_mime("image.unknown"), "image/jpeg");
    assert_eq!(resolve_artwork_mime("image_no_ext"), "image/jpeg");
}

fn generate_test_video(path: &std::path::Path) -> bool {
    let output = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=duration=2:size=320x240:rate=10",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            path.to_str().unwrap(),
        ])
        .output();

    matches!(output, Ok(out) if out.status.success())
}

#[allow(clippy::too_many_arguments)]
async fn create_test_router_with_pipeline(
    user_repo: UserRepository,
    playback_repo: PlaybackRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    jwt_svc: JwtService,
    limiter: RateLimiter,
    session_registry: Arc<SessionRegistry>,
    pipeline: Arc<kadr_ingest::watcher::IngestPipeline>,
) -> axum::Router {
    let layout_registry = kadr_server::layout::LayoutRegistry::new();
    let widget_resolver = Arc::new(kadr_server::resolver::WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_repo = kadr_storage::repos::SubtitleRepository::new(media_repo.pool().clone());
    let temp_cache = std::env::temp_dir().join(format!("kadr-subtitles-{}", uuid::Uuid::new_v4()));
    let subtitle_service = Arc::new(kadr_server::subtitles::SubtitleDeliveryService::new(
        temp_cache,
        subtitle_repo,
        media_repo.clone(),
    ));
    let opensubtitles_client =
        Arc::new(kadr_server::subtitles::OpenSubtitlesClient::new(None, None));
    let event_bus = Arc::new(kadr_server::events::EventBus::default_bus());
    let telemetry_collector = Arc::new(kadr_server::telemetry::TelemetryCollector::new(
        std::path::PathBuf::from(":memory:"),
        session_registry.clone(),
        event_bus.clone(),
    ));
    let (dummy_tx, _) = tokio::sync::mpsc::channel(1);
    let default_config = Arc::new(tokio::sync::RwLock::new(
        kadr_server::config::AppConfig::default(),
    ));
    let default_identity = Arc::new(kadr_server::identity::ServerIdentity {
        id: "00000000-0000-0000-0000-000000000000".to_string(),
    });

    kadr_server::api::create_router_with_ingest(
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
        pipeline,
        default_config,
        default_identity,
    )
}

#[tokio::test]
async fn test_on_demand_thumbnail_fallback_when_poster_missing() {
    let pool = create_in_memory_pool().expect("failed to create pool");
    initialize_database(&pool)
        .await
        .expect("failed to initialize db");

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());

    let dir = tempdir().expect("tempdir failed");
    let video_path = dir.path().join("sample_video.mp4");
    if !generate_test_video(&video_path) {
        eprintln!("ffmpeg not available or failed to generate test video; skipping test");
        return;
    }

    let thumbs_dir = dir.path().join("thumbnails");
    let pipeline = Arc::new(kadr_ingest::watcher::IngestPipeline::new(
        false,
        Some(thumbs_dir.clone()),
    ));

    lib_repo
        .insert(&Library {
            id: "lib1".to_string(),
            name: "Movies".to_string(),
            path: dir.path().to_path_buf(),
            paths: vec![dir.path().to_path_buf()],
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .expect("create lib failed");

    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "lib1".to_string(),
            item_type: MediaType::Movie,
            title: "On Demand Movie".to_string(),
            original_title: None,
            release_year: Some(2025),
            added_at: 1000,
            file_path: video_path.clone(),
            file_name: "sample_video.mp4".to_string(),
            file_size: 100,
            technical: TechnicalInfo {
                duration_seconds: 10,
                ..Default::default()
            },
            metadata: MediaMetadata {
                poster_path: None,
                ..Default::default()
            },
            locked_fields: Vec::new(),
        }])
        .await
        .expect("upsert failed");

    let items = media_repo.list_by_library("lib1", 10, 0).await.unwrap();
    let item_id = items[0].id.unwrap();

    let jwt = JwtService::new("super-secret-key-that-is-at-least-32-bytes-long", 3600);
    let app = create_test_router_with_pipeline(
        user_repo,
        playback_repo,
        media_repo.clone(),
        lib_repo,
        jwt,
        RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300)),
        Arc::new(SessionRegistry::new()),
        pipeline,
    )
    .await;

    let req = Request::builder()
        .uri(format!("/api/v1/artwork/{}/poster", item_id))
        .body(Body::empty())
        .unwrap();

    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    assert_eq!(res.headers().get("content-type").unwrap(), "image/jpeg");
    assert_eq!(
        res.headers().get("cache-control").unwrap(),
        "public, max-age=86400"
    );

    let body_bytes = axum::body::to_bytes(res.into_body(), 1024 * 1024)
        .await
        .unwrap();
    assert!(!body_bytes.is_empty());

    // Verify DB update
    let updated_item = media_repo.get_by_id(item_id).await.unwrap().unwrap();
    assert!(updated_item.metadata.poster_path.is_some());
    assert_eq!(
        updated_item
            .metadata
            .extra
            .get("poster_source")
            .and_then(|v| v.as_str()),
        Some("thumbnail")
    );
    let poster_path = PathBuf::from(updated_item.metadata.poster_path.unwrap());
    assert!(poster_path.exists());
    assert!(poster_path.starts_with(&thumbs_dir));
}

#[tokio::test]
async fn test_artwork_enforces_private_library_unlock_and_user_library_rbac() {
    use kadr_core::models::{LibraryAccessMode, User, UserRole};
    use kadr_server::api::unlock_token::UnlockTokenService;
    use kadr_server::auth::pin::hash_pin;

    let pool = create_in_memory_pool().expect("failed to create pool");
    initialize_database(&pool)
        .await
        .expect("failed to initialize db");

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());

    let dir = tempdir().expect("tempdir failed");
    let poster_path = dir.path().join("vault_poster.jpg");
    std::fs::write(&poster_path, b"vault-poster").unwrap();
    let backdrop_path = dir.path().join("vault_backdrop.png");
    std::fs::write(&backdrop_path, b"vault-backdrop").unwrap();
    let video_path = dir.path().join("vault.mp4");
    std::fs::write(&video_path, b"vault-video").unwrap();

    lib_repo
        .insert(&Library {
            id: "lib-kids".to_string(),
            name: "Kids".to_string(),
            path: dir.path().join("kids"),
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();
    lib_repo
        .insert(&Library {
            id: "lib-vault".to_string(),
            name: "Vault".to_string(),
            path: dir.path().join("vault"),
            media_type: MediaType::Movie,
            is_private: true,
            pin_hash: Some(hash_pin("4321").unwrap()),
            created_at: 1001,
            ..Default::default()
        })
        .await
        .unwrap();

    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "lib-vault".to_string(),
            item_type: MediaType::Movie,
            title: "Vault Film".to_string(),
            original_title: None,
            release_year: Some(2024),
            added_at: 1002,
            file_path: video_path,
            file_name: "vault.mp4".to_string(),
            file_size: 11,
            technical: TechnicalInfo::default(),
            metadata: MediaMetadata {
                poster_path: Some(poster_path.to_str().unwrap().to_string()),
                backdrop_path: Some(backdrop_path.to_str().unwrap().to_string()),
                ..Default::default()
            },
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();
    let vault_item_id = media_repo.list_by_library("lib-vault", 1, 0).await.unwrap()[0]
        .id
        .unwrap();

    let kids_user = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: hash_pin("1111").unwrap(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    user_repo.create(&kids_user).await.unwrap();

    let secret = "super-secret-key-that-is-at-least-32-bytes-long";
    let jwt = JwtService::new(secret, 3600);
    let kids_token = jwt.generate_token(&kids_user).unwrap();
    let (unlock_tok, _) = UnlockTokenService::new(secret, 3600)
        .generate_token("lib-vault")
        .unwrap();

    let app = create_router(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt,
        RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300)),
        Arc::new(SessionRegistry::new()),
    );

    // 1. Unauthenticated private poster without unlock -> 403 LIBRARY_LOCKED
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/artwork/{vault_item_id}/poster"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    // 2. Unauthenticated private poster WITH ?unlocked= -> 200 OK
    let res_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/artwork/{vault_item_id}/poster?unlocked={}",
                    urlencoding::encode(&unlock_tok)
                ))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_ok.status(), StatusCode::OK);

    // 3. Disallowed Kids user EVEN WITH ?unlocked= -> 403 LIBRARY_FORBIDDEN
    let res_forb = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!(
                    "/api/v1/artwork/{vault_item_id}/backdrop?unlocked={}",
                    urlencoding::encode(&unlock_tok)
                ))
                .header("authorization", format!("Bearer {kids_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_forb.status(), StatusCode::FORBIDDEN);
    let body_bytes = axum::body::to_bytes(res_forb.into_body(), 1024)
        .await
        .unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(json["error"], "LIBRARY_FORBIDDEN");
}
