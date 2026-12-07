use std::sync::Arc;
use std::time::Duration;

use axum::{
    body::Body,
    http::{Request, StatusCode},
};
use kadr_core::models::{Library, MediaType, User, UserRole};
use kadr_ingest::watcher::{scan_directory_recursive, IngestMessage, IngestPipeline, IngestWorker};
use kadr_server::api::create_router_with_subtitles;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::pin::hash_pin;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::layout::LayoutRegistry;
use kadr_server::playback::session::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_server::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, SubtitleRepository, UserRepository,
};
use serde_json::Value;
use tempfile::tempdir;
use tower::ServiceExt;

#[tokio::test]
async fn test_milestone_4_subtitles_end_to_end_journey() {
    // -------------------------------------------------------------------------
    // Setup temporary environment:
    // - SQLite database with migrations 001 through 004
    // - Media directory with movie file and sidecar subtitle file
    // - Subtitle cache directory
    // -------------------------------------------------------------------------
    let dir = tempdir().expect("Failed to create temporary directory");
    let db_path = dir.path().join("kadr_test.db");
    let pool = create_pool(&db_path, 4).expect("Failed to create SQLite connection pool");
    initialize_database(&pool)
        .await
        .expect("Failed to initialize database and run migrations 001-004");

    let media_dir = dir.path().join("media");
    let movie_dir = media_dir.join("Inception (2010)");
    std::fs::create_dir_all(&movie_dir).expect("Failed to create movie directory");

    let movie_file = movie_dir.join("Inception (2010).mp4");
    std::fs::write(&movie_file, vec![0u8; 8192]).expect("Failed to write mock movie file");

    let srt_file = movie_dir.join("Inception (2010).en.forced.srt");
    let srt_content = "1\n00:00:01,000 --> 00:00:04,000\nThey are sleeping.\n\n2\n00:00:05,000 --> 00:00:08,000\nWake them up.\n";
    std::fs::write(&srt_file, srt_content).expect("Failed to write mock srt subtitle file");

    let subtitle_cache_dir = dir.path().join("subtitles_cache");
    std::fs::create_dir_all(&subtitle_cache_dir)
        .expect("Failed to create subtitle cache directory");

    // Initialize repositories
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());

    // Register library
    let library = Library {
        id: "lib-movies".to_string(),
        name: "Movies".to_string(),
        path: media_dir.clone(),
        media_type: MediaType::Movie,
        created_at: 1000,
        ..Default::default()
    };
    lib_repo
        .insert(&library)
        .await
        .expect("Failed to create library");

    // -------------------------------------------------------------------------
    // Run IngestWorker with subtitles enabled to index media & sidecars
    // -------------------------------------------------------------------------
    let (ingest_tx, ingest_rx) = tokio::sync::mpsc::channel(200);
    let worker =
        IngestWorker::new(ingest_rx, media_repo.clone()).with_subtitles(subtitle_repo.clone());
    let worker_handle = tokio::spawn(worker.run());

    let pipeline = Arc::new(IngestPipeline::new(false, None));
    let scanned_files = scan_directory_recursive(&media_dir);
    for file in scanned_files {
        if let Ok(Some((item, subs))) = pipeline.process_file(&library, &file).await {
            ingest_tx
                .send(IngestMessage::Upsert(item, subs))
                .await
                .expect("Failed to send upsert message to ingest worker");
        }
    }
    drop(ingest_tx);
    worker_handle
        .await
        .expect("IngestWorker task panicked or failed");

    // Retrieve indexed media item
    let items = media_repo
        .list_by_library("lib-movies", 10, 0)
        .await
        .expect("Failed to list media items");
    assert_eq!(items.len(), 1, "Expected exactly 1 media item indexed");
    let media_item_id = items[0].id.expect("Media item must have an assigned id");

    // -------------------------------------------------------------------------
    // Setup Admin User and Assemble Full Axum Router
    // -------------------------------------------------------------------------
    let admin_user = User {
        id: "admin-uid".to_string(),
        username: "admin".to_string(),
        pin_hash: hash_pin("1234").expect("Failed to hash pin"),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo
        .create(&admin_user)
        .await
        .expect("Failed to create admin user");

    let jwt_svc = JwtService::new("test-secret-must-be-at-least-32-chars-long", 3600);
    let rate_limiter = RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_service = Arc::new(SubtitleDeliveryService::new(
        subtitle_cache_dir.clone(),
        subtitle_repo.clone(),
        media_repo.clone(),
    ));
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(None, None));

    let app = create_router_with_subtitles(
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
    );

    // =========================================================================
    // Step 1: Authenticate admin user with PIN (POST /api/v1/auth/pin) -> receive JWT
    // =========================================================================
    let req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/pin")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"user_id":"admin-uid","pin":"1234"}"#))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "POST /api/v1/auth/pin should succeed"
    );
    let body = axum::body::to_bytes(res.into_body(), 1024 * 16)
        .await
        .unwrap();
    let auth_data: Value = serde_json::from_slice(&body).unwrap();
    let token = auth_data["token"]
        .as_str()
        .expect("Token should be present in auth response");

    // =========================================================================
    // Step 2: Query subtitle listing GET /api/v1/items/:id/subtitles with Bearer auth
    // =========================================================================
    let req = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/items/{}/subtitles", media_item_id))
        .header("authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "GET /api/v1/items/:id/subtitles should succeed"
    );

    let body = axum::body::to_bytes(res.into_body(), 1024 * 16)
        .await
        .unwrap();
    let tracks: Value = serde_json::from_slice(&body).unwrap();
    let list = tracks
        .as_array()
        .expect("Expected array of subtitle tracks");
    assert_eq!(list.len(), 1, "Expected exactly 1 sidecar subtitle track");

    let track = &list[0];
    let subtitle_id = track["id"].as_i64().expect("Subtitle id should be an i64");
    let expected_stream_url = format!("/api/v1/subtitles/{}/stream.vtt", subtitle_id);

    // Verify sidecar track properties: language == en/eng, is_forced == true, format == srt, stream_url
    assert!(
        track["language"] == "en" || track["language"] == "eng",
        "Expected language 'en' or 'eng', got {:?}",
        track["language"]
    );
    assert_eq!(track["is_forced"], true, "Subtitle should be forced");
    assert_eq!(track["format"], "srt", "Subtitle format should be srt");
    assert_eq!(
        track["stream_url"], expected_stream_url,
        "stream_url mismatch"
    );

    // =========================================================================
    // Step 3: Stream WebVTT track GET /api/v1/subtitles/:id/stream.vtt WITHOUT auth
    // =========================================================================
    let req = Request::builder()
        .method("GET")
        .uri(&expected_stream_url)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "GET /api/v1/subtitles/:id/stream.vtt should be public (200 OK without auth)"
    );

    let content_type = res
        .headers()
        .get("content-type")
        .expect("Missing Content-Type")
        .to_str()
        .unwrap();
    assert_eq!(content_type, "text/vtt; charset=utf-8");

    let cache_control = res
        .headers()
        .get("cache-control")
        .expect("Missing Cache-Control")
        .to_str()
        .unwrap();
    assert_eq!(cache_control, "public, max-age=86400");

    let body_bytes = axum::body::to_bytes(res.into_body(), 1024 * 64)
        .await
        .unwrap();
    let vtt_str = String::from_utf8(body_bytes.to_vec()).expect("VTT output should be valid UTF-8");
    assert!(
        vtt_str.starts_with("WEBVTT"),
        "WebVTT content must start with 'WEBVTT'"
    );
    assert!(
        vtt_str.contains("00:00:01.000 --> 00:00:04.000"),
        "WebVTT timestamps must have dots instead of commas"
    );
    assert!(
        !vtt_str.contains("00:00:01,000"),
        "WebVTT timestamps must not have commas"
    );
    assert!(
        vtt_str.contains("They are sleeping."),
        "WebVTT content must contain cue text"
    );

    // =========================================================================
    // Step 4: Stream WebVTT track a second time -> Verify cache hit on disk
    // =========================================================================
    let req = Request::builder()
        .method("GET")
        .uri(&expected_stream_url)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "Second streaming request should return 200 OK"
    );

    let cached_vtt_path = subtitle_cache_dir.join(format!("{}.vtt", subtitle_id));
    assert!(
        cached_vtt_path.exists(),
        "Cached WebVTT file must exist on disk at {}",
        cached_vtt_path.display()
    );
    let cached_vtt_data = std::fs::read_to_string(&cached_vtt_path)
        .expect("Failed to read cached WebVTT file from disk");
    assert!(
        cached_vtt_data.starts_with("WEBVTT"),
        "Cached disk WebVTT must start with 'WEBVTT'"
    );

    // =========================================================================
    // Step 5: Test online search GET /api/v1/subtitles/:id/search
    // =========================================================================
    let req = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/subtitles/{}/search", media_item_id))
        .header("authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "GET /api/v1/subtitles/:id/search should return 200 OK"
    );

    let body = axum::body::to_bytes(res.into_body(), 1024 * 16)
        .await
        .unwrap();
    let search_json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        search_json["configured"], false,
        "OpenSubtitles should not be configured"
    );
    let matches = search_json["matches"]
        .as_array()
        .expect("Matches should be an array");
    assert!(
        matches.is_empty(),
        "Matches should be empty when unconfigured"
    );

    // =========================================================================
    // Step 6: Test delete subtitle DELETE /api/v1/subtitles/:id
    // =========================================================================
    let req = Request::builder()
        .method("DELETE")
        .uri(format!("/api/v1/subtitles/{}", subtitle_id))
        .header("authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::OK,
        "DELETE /api/v1/subtitles/:id should return 200 OK"
    );

    let body = axum::body::to_bytes(res.into_body(), 1024 * 16)
        .await
        .unwrap();
    let del_json: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        del_json["deleted"], true,
        "Delete response should have deleted: true"
    );

    // Verify subsequent GET /api/v1/items/:id/subtitles returns empty array
    let req = Request::builder()
        .method("GET")
        .uri(format!("/api/v1/items/{}/subtitles", media_item_id))
        .header("authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = axum::body::to_bytes(res.into_body(), 1024 * 16)
        .await
        .unwrap();
    let remaining_tracks: Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(
        remaining_tracks.as_array().unwrap().len(),
        0,
        "Subtitle track listing must be empty after deletion"
    );

    // Verify subsequent GET /api/v1/subtitles/:id/stream.vtt returns 404 Not Found
    let req = Request::builder()
        .method("GET")
        .uri(&expected_stream_url)
        .body(Body::empty())
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    assert_eq!(
        res.status(),
        StatusCode::NOT_FOUND,
        "Streaming deleted subtitle must return 404 Not Found"
    );

    // Verify cached .vtt file on disk was removed
    assert!(
        !cached_vtt_path.exists(),
        "Cached WebVTT file on disk at {} should have been removed",
        cached_vtt_path.display()
    );
}

#[tokio::test]
async fn test_e2e_windows_1256_sidecar_stream_and_download_utf8_normalization() {
    use axum::{
        http::{header, HeaderMap},
        routing::{get, post},
        Json, Router,
    };

    let dir = tempdir().expect("Failed to create temporary directory");
    let db_path = dir.path().join("kadr_cp1256_e2e.db");
    let pool = create_pool(&db_path, 4).expect("Failed to create SQLite connection pool");
    initialize_database(&pool)
        .await
        .expect("Failed to initialize database");

    let media_dir = dir.path().join("media");
    let movie_dir = media_dir.join("Cairo Station (1958)");
    std::fs::create_dir_all(&movie_dir).unwrap();

    let movie_file = movie_dir.join("Cairo Station (1958).mp4");
    std::fs::write(&movie_file, vec![0u8; 4096]).unwrap();

    // Windows-1256 Arabic sidecar: "مرحبا بكم" -> [0xE3, 0xD1, 0xCD, 0xC8, 0xC7, b' ', 0xC8, 0xDF, 0xE3]
    let sidecar_srt = movie_dir.join("Cairo Station (1958).ara.srt");
    let mut sidecar_bytes = Vec::new();
    sidecar_bytes.extend_from_slice(b"1\r\n00:00:01,000 --> 00:00:03,500\r\n");
    sidecar_bytes.extend_from_slice(&[0xE3, 0xD1, 0xCD, 0xC8, 0xC7, b' ', 0xC8, 0xDF, 0xE3]);
    sidecar_bytes.extend_from_slice(b"\r\n");
    std::fs::write(&sidecar_srt, &sidecar_bytes).unwrap();

    let subtitle_cache_dir = dir.path().join("subtitles_cache");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&subtitle_cache_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());

    let library = Library {
        id: "lib-ar".to_string(),
        name: "Arabic Classics".to_string(),
        path: media_dir.clone(),
        media_type: MediaType::Movie,
        created_at: 1000,
        ..Default::default()
    };
    lib_repo.insert(&library).await.unwrap();

    let (ingest_tx, ingest_rx) = tokio::sync::mpsc::channel(200);
    let worker =
        IngestWorker::new(ingest_rx, media_repo.clone()).with_subtitles(subtitle_repo.clone());
    let worker_handle = tokio::spawn(worker.run());

    let pipeline = Arc::new(IngestPipeline::new(false, None));
    for file in scan_directory_recursive(&media_dir) {
        if let Ok(Some((item, subs))) = pipeline.process_file(&library, &file).await {
            ingest_tx
                .send(IngestMessage::Upsert(item, subs))
                .await
                .unwrap();
        }
    }
    drop(ingest_tx);
    worker_handle.await.unwrap();

    let items = media_repo.list_by_library("lib-ar", 10, 0).await.unwrap();
    assert_eq!(items.len(), 1);
    let media_item_id = items[0].id.unwrap();

    // Mock OpenSubtitles endpoint serving raw Windows-1256 SRT bytes ("باب الحديد")
    let mut downloaded_cp1256 = Vec::new();
    downloaded_cp1256.extend_from_slice(b"1\r\n00:00:02,000 --> 00:00:05,000\r\n");
    downloaded_cp1256
        .extend_from_slice(&[0xC8, 0xC7, 0xC8, b' ', 0xC7, 0xE1, 0xCD, 0xCF, 0xED, 0xCF]);
    downloaded_cp1256.extend_from_slice(b"\r\n");
    let downloaded_cp1256_arc = Arc::new(downloaded_cp1256);

    let mock_app = Router::new()
        .route(
            "/download",
            post(|headers: HeaderMap, Json(body): Json<Value>| async move {
                assert_eq!(headers.get("Api-Key").unwrap(), "test-os-key");
                assert_eq!(body["file_id"], 777);
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "link": "/files/cairo-ar-cp1256.srt",
                        "file_name": "cairo-ar-cp1256.srt"
                    })),
                )
            }),
        )
        .route(
            "/files/cairo-ar-cp1256.srt",
            get({
                let payload = downloaded_cp1256_arc.clone();
                move || {
                    let payload = payload.clone();
                    async move {
                        (
                            [(header::CONTENT_TYPE, "application/octet-stream")],
                            (*payload).clone(),
                        )
                    }
                }
            }),
        );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let local_addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(listener, mock_app.into_make_service())
            .await
            .unwrap();
    });

    let admin_user = User {
        id: "admin-uid".to_string(),
        username: "admin".to_string(),
        pin_hash: hash_pin("1234").unwrap(),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create(&admin_user).await.unwrap();

    let jwt_svc = JwtService::new("test-secret-must-be-at-least-32-chars-long", 3600);
    let token = jwt_svc.generate_token(&admin_user).unwrap();
    let rate_limiter = RateLimiter::new(20, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_service = Arc::new(SubtitleDeliveryService::with_dirs(
        subtitle_cache_dir.clone(),
        data_dir.clone(),
        subtitle_repo.clone(),
        media_repo.clone(),
    ));
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(
        Some("test-os-key".to_string()),
        Some(format!("http://{}", local_addr)),
    ));

    let app = create_router_with_subtitles(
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
    );

    // 1. Stream ingested Windows-1256 Arabic sidecar -> decoded UTF-8 WebVTT
    let tracks = subtitle_repo
        .find_by_media_item(media_item_id)
        .await
        .unwrap();
    assert_eq!(tracks.len(), 1);
    let sidecar_id = tracks[0].id;

    let stream_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/subtitles/{}/stream.vtt", sidecar_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream_res.status(), StatusCode::OK);
    let vtt_bytes = axum::body::to_bytes(stream_res.into_body(), 64 * 1024)
        .await
        .unwrap();
    let vtt_str = String::from_utf8(vtt_bytes.to_vec()).expect("stream.vtt must be valid UTF-8");
    assert!(vtt_str.starts_with("WEBVTT"));
    assert!(
        vtt_str.contains("مرحبا بكم"),
        "Expected decoded Arabic cue in stream.vtt, got: {vtt_str}"
    );
    assert!(!vtt_str.contains('\u{FFFD}'));

    // 2. Download Windows-1256 subtitle -> normalized UTF-8 on disk + clean stream.vtt
    let dl_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/subtitles/{}/download", media_item_id))
                .header("authorization", format!("Bearer {}", token))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "file_id": "777",
                        "language": "ar",
                        "title": "Arabic Downloaded"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::CREATED);
    let dl_body = axum::body::to_bytes(dl_res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let dl_json: Value = serde_json::from_slice(&dl_body).unwrap();
    let downloaded_id = dl_json["id"].as_i64().unwrap();

    let saved_disk_path = data_dir
        .join("subtitles")
        .join(media_item_id.to_string())
        .join("777.srt");
    let saved_raw = std::fs::read(&saved_disk_path).expect("saved downloaded .srt must exist");
    let saved_utf8 =
        std::str::from_utf8(&saved_raw).expect("downloaded .srt on disk must be normalized UTF-8");
    assert!(saved_utf8.contains("باب الحديد"));
    assert!(!saved_utf8.contains('\u{FFFD}'));

    let dl_stream_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/subtitles/{}/stream.vtt", downloaded_id))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_stream_res.status(), StatusCode::OK);
    let dl_vtt_bytes = axum::body::to_bytes(dl_stream_res.into_body(), 64 * 1024)
        .await
        .unwrap();
    let dl_vtt_str = String::from_utf8(dl_vtt_bytes.to_vec()).unwrap();
    assert!(dl_vtt_str.starts_with("WEBVTT"));
    assert!(dl_vtt_str.contains("باب الحديد"));
    assert!(!dl_vtt_str.contains('\u{FFFD}'));
}

fn build_deflate_zip(entry_name: &str, raw_data: &[u8]) -> Vec<u8> {
    use flate2::write::DeflateEncoder;
    use flate2::Compression;
    use std::io::Write;

    const LOCAL_HEADER_SIGNATURE: u32 = 0x0403_4b50;
    const CD_HEADER_SIGNATURE: u32 = 0x0201_4b50;
    const EOCD_SIGNATURE: u32 = 0x0605_4b50;

    let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
    enc.write_all(raw_data).unwrap();
    let compressed = enc.finish().unwrap();

    let mut archive = Vec::new();
    let name_bytes = entry_name.as_bytes();
    let comp_len = compressed.len() as u32;
    let uncomp_len = raw_data.len() as u32;

    // Local file header (30 bytes + name + compressed data)
    archive.extend_from_slice(&LOCAL_HEADER_SIGNATURE.to_le_bytes());
    archive.extend_from_slice(&20u16.to_le_bytes()); // version needed
    archive.extend_from_slice(&0u16.to_le_bytes()); // flags
    archive.extend_from_slice(&8u16.to_le_bytes()); // method = Deflate (8)
    archive.extend_from_slice(&0u16.to_le_bytes()); // mod time
    archive.extend_from_slice(&0u16.to_le_bytes()); // mod date
    archive.extend_from_slice(&0u32.to_le_bytes()); // crc32
    archive.extend_from_slice(&comp_len.to_le_bytes());
    archive.extend_from_slice(&uncomp_len.to_le_bytes());
    archive.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes()); // extra len
    archive.extend_from_slice(name_bytes);
    archive.extend_from_slice(&compressed);

    let cd_offset = archive.len() as u32;
    let mut cd = Vec::new();
    cd.extend_from_slice(&CD_HEADER_SIGNATURE.to_le_bytes());
    cd.extend_from_slice(&20u16.to_le_bytes()); // version made by
    cd.extend_from_slice(&20u16.to_le_bytes()); // version needed
    cd.extend_from_slice(&0u16.to_le_bytes()); // flags
    cd.extend_from_slice(&8u16.to_le_bytes()); // method = Deflate (8)
    cd.extend_from_slice(&0u16.to_le_bytes()); // mod time
    cd.extend_from_slice(&0u16.to_le_bytes()); // mod date
    cd.extend_from_slice(&0u32.to_le_bytes()); // crc32
    cd.extend_from_slice(&comp_len.to_le_bytes());
    cd.extend_from_slice(&uncomp_len.to_le_bytes());
    cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
    cd.extend_from_slice(&0u16.to_le_bytes()); // extra len
    cd.extend_from_slice(&0u16.to_le_bytes()); // comment len
    cd.extend_from_slice(&0u16.to_le_bytes()); // disk start
    cd.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
    cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
    cd.extend_from_slice(&0u32.to_le_bytes()); // local header offset = 0
    cd.extend_from_slice(name_bytes);

    let cd_size = cd.len() as u32;
    archive.extend_from_slice(&cd);

    // EOCD (22 bytes)
    archive.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());
    archive.extend_from_slice(&1u16.to_le_bytes());
    archive.extend_from_slice(&1u16.to_le_bytes());
    archive.extend_from_slice(&cd_size.to_le_bytes());
    archive.extend_from_slice(&cd_offset.to_le_bytes());
    archive.extend_from_slice(&0u16.to_le_bytes());

    archive
}

#[tokio::test]
async fn test_e2e_subdl_zip_arabic_cp1256_download_and_dual_provider_search() {
    use axum::{
        extract::Query,
        http::{header, HeaderMap},
        routing::get,
        Json, Router,
    };
    use kadr_server::subtitles::{OnlineSubtitleService, SubDLClient};
    use kadr_storage::repos::SettingsRepository;
    use std::collections::HashMap;

    let dir = tempdir().expect("Failed to create temporary directory");
    let db_path = dir.path().join("kadr_subdl_e2e.db");
    let pool = create_pool(&db_path, 4).expect("Failed to create SQLite connection pool");
    initialize_database(&pool)
        .await
        .expect("Failed to initialize database");

    let media_dir = dir.path().join("media");
    let movie_dir = media_dir.join("Cairo Station (1958)");
    std::fs::create_dir_all(&movie_dir).unwrap();

    let movie_file = movie_dir.join("Cairo.Station.1958.1080p.BluRay.x264-SPARKS.mp4");
    std::fs::write(&movie_file, vec![0u8; 4096]).unwrap();

    let subtitle_cache_dir = dir.path().join("subtitles_cache");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&subtitle_cache_dir).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool.clone());

    let library = Library {
        id: "lib-ar-dual".to_string(),
        name: "Arabic Cinema".to_string(),
        path: media_dir.clone(),
        media_type: MediaType::Movie,
        created_at: 1000,
        ..Default::default()
    };
    lib_repo.insert(&library).await.unwrap();

    let (ingest_tx, ingest_rx) = tokio::sync::mpsc::channel(200);
    let worker =
        IngestWorker::new(ingest_rx, media_repo.clone()).with_subtitles(subtitle_repo.clone());
    let worker_handle = tokio::spawn(worker.run());

    let pipeline = Arc::new(IngestPipeline::new(false, None));
    for file in scan_directory_recursive(&media_dir) {
        if let Ok(Some((item, subs))) = pipeline.process_file(&library, &file).await {
            ingest_tx
                .send(IngestMessage::Upsert(item, subs))
                .await
                .unwrap();
        }
    }
    drop(ingest_tx);
    worker_handle.await.unwrap();

    let items = media_repo
        .list_by_library("lib-ar-dual", 10, 0)
        .await
        .unwrap();
    assert_eq!(items.len(), 1);
    let media_item_id = items[0].id.unwrap();

    // Build Deflate-compressed .zip containing a Windows-1256 Arabic .srt:
    // "باب الحديد" -> [0xC8, 0xC7, 0xC8, b' ', 0xC7, 0xE1, 0xCD, 0xCF, 0xED, 0xCF]
    // "مرحبا بكم" -> [0xE3, 0xD1, 0xCD, 0xC8, 0xC7, b' ', 0xC8, 0xDF, 0xE3]
    let mut cp1256_srt = Vec::new();
    cp1256_srt.extend_from_slice(b"1\r\n00:00:01,000 --> 00:00:03,500\r\n");
    cp1256_srt.extend_from_slice(&[0xC8, 0xC7, 0xC8, b' ', 0xC7, 0xE1, 0xCD, 0xCF, 0xED, 0xCF]);
    cp1256_srt.extend_from_slice(b"\r\n\r\n2\r\n00:00:04,000 --> 00:00:07,000\r\n");
    cp1256_srt.extend_from_slice(&[0xE3, 0xD1, 0xCD, 0xC8, 0xC7, b' ', 0xC8, 0xDF, 0xE3]);
    cp1256_srt.extend_from_slice(b"\r\n");

    let zip_payload = Arc::new(build_deflate_zip(
        "Cairo.Station.1958.1080p.BluRay.x264-SPARKS.ar.srt",
        &cp1256_srt,
    ));

    // Mock OpenSubtitles server
    let os_mock = Router::new().route(
        "/subtitles",
        get(
            |headers: HeaderMap, Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(
                    headers.get("Api-Key").and_then(|v| v.to_str().ok()),
                    Some("live-os-e2e-key-1111")
                );
                assert_eq!(params.get("languages").map(String::as_str), Some("ar,en"));
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "data": [{
                            "id": "os-match-1",
                            "attributes": {
                                "language": "en",
                                "release": "Cairo.Station.1958.720p.WEB-DL",
                                "hearing_impaired": false,
                                "download_count": 400,
                                "ratings": 8.5,
                                "format": "srt",
                                "files": [{
                                    "file_id": 554433,
                                    "file_name": "Cairo.Station.1958.en.srt"
                                }]
                            }
                        }]
                    })),
                )
            },
        ),
    );
    let os_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let os_addr = os_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(os_listener, os_mock).await.unwrap();
    });

    // Mock SubDL server (search + Deflate .zip download)
    let sd_mock = Router::new()
        .route(
            "/api/v1/subtitles",
            get(|Query(params): Query<HashMap<String, String>>| async move {
                assert_eq!(
                    params.get("api_key").map(String::as_str),
                    Some("live-sd-e2e-key-2222")
                );
                assert_eq!(params.get("languages").map(String::as_str), Some("AR,EN"));
                (
                    StatusCode::OK,
                    Json(serde_json::json!({
                        "status": true,
                        "subtitles": [{
                            "release_name": "Cairo.Station.1958.1080p.BluRay.x264-SPARKS",
                            "lang": "AR",
                            "url": "/subtitle/3197651-3213944.zip",
                            "hi": 0,
                            "rating": 9.8,
                            "download_count": 180
                        }]
                    })),
                )
            }),
        )
        .route(
            "/subtitle/3197651-3213944.zip",
            get({
                let zip_payload = zip_payload.clone();
                move |headers: HeaderMap| {
                    let zip_payload = zip_payload.clone();
                    async move {
                        assert_eq!(
                            headers.get("x-api-key").and_then(|v| v.to_str().ok()),
                            Some("live-sd-e2e-key-2222")
                        );
                        (
                            [(header::CONTENT_TYPE, "application/zip")],
                            (*zip_payload).clone(),
                        )
                    }
                }
            }),
        );
    let sd_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let sd_addr = sd_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(sd_listener, sd_mock).await.unwrap();
    });

    let admin_user = User {
        id: "admin-uid".to_string(),
        username: "admin".to_string(),
        pin_hash: hash_pin("1234").unwrap(),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create(&admin_user).await.unwrap();

    let jwt_svc = JwtService::new("test-secret-must-be-at-least-32-chars-long", 3600);
    let token = jwt_svc.generate_token(&admin_user).unwrap();
    let rate_limiter = RateLimiter::new(20, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_service = Arc::new(SubtitleDeliveryService::with_dirs(
        subtitle_cache_dir.clone(),
        data_dir.clone(),
        subtitle_repo.clone(),
        media_repo.clone(),
    ));

    // Startup with ZERO configured API keys
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(
        None,
        Some(format!("http://{os_addr}")),
    ));
    let subdl_client = Arc::new(SubDLClient::new(
        None,
        Some(format!("http://{sd_addr}/api/v1")),
        Some(format!("http://{sd_addr}")),
    ));
    let online_subtitles = Arc::new(OnlineSubtitleService::new(
        settings_repo,
        opensubtitles_client.clone(),
        subdl_client,
    ));

    let app = create_router_with_subtitles(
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
    )
    .layer(axum::Extension(online_subtitles));

    // 1. Configure keys live via PUT /api/v1/admin/settings/subtitles
    let put_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri("/api/v1/admin/settings/subtitles")
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "preferred_languages": ["ar", "en"],
                        "hearing_impaired": "include",
                        "opensubtitles_enabled": true,
                        "opensubtitles_api_key": "live-os-e2e-key-1111",
                        "subdl_enabled": true,
                        "subdl_api_key": "live-sd-e2e-key-2222"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_res.status(), StatusCode::OK);
    let put_bytes = axum::body::to_bytes(put_res.into_body(), 4096)
        .await
        .unwrap();
    let put_str = String::from_utf8(put_bytes.to_vec()).unwrap();
    assert!(!put_str.contains("live-os-e2e-key-1111"));
    assert!(!put_str.contains("live-sd-e2e-key-2222"));

    // 2. Call GET /api/v1/subtitles/{item_id}/search WITHOUT ?languages=
    //    Verifies stored preferred_languages ["ar", "en"] are used and merged ranked results
    //    contain both "opensubtitles" and "subdl" matches (with exact-stem SubDL ranked #1).
    let search_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/subtitles/{media_item_id}/search"))
                .header("authorization", format!("Bearer {token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(search_res.status(), StatusCode::OK);
    let search_bytes = axum::body::to_bytes(search_res.into_body(), 32 * 1024)
        .await
        .unwrap();
    let search_json: Value = serde_json::from_slice(&search_bytes).unwrap();
    assert_eq!(search_json["configured"], true);
    assert_eq!(
        search_json["preferred_languages"],
        serde_json::json!(["ar", "en"])
    );
    assert_eq!(
        search_json["providers"],
        serde_json::json!(["opensubtitles", "subdl"])
    );
    let matches = search_json["matches"].as_array().unwrap();
    assert_eq!(matches.len(), 2);
    // Exact stem + first preferred language ("ar") ranks SubDL match #1
    assert_eq!(matches[0]["provider"], "subdl");
    assert_eq!(matches[0]["id"], "sd:/subtitle/3197651-3213944.zip");
    assert_eq!(matches[1]["provider"], "opensubtitles");
    assert_eq!(matches[1]["id"], "os:554433");

    // 3. Download SubDL "sd:/subtitle/3197651-3213944.zip" match -> unpacked & normalized to UTF-8
    let dl_res = app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!("/api/v1/subtitles/{media_item_id}/download"))
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(
                    serde_json::to_vec(&serde_json::json!({
                        "file_id": "sd:/subtitle/3197651-3213944.zip",
                        "language": "Arabic",
                        "title": "Arabic SubDL ZIP"
                    }))
                    .unwrap(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(dl_res.status(), StatusCode::CREATED);
    let dl_bytes = axum::body::to_bytes(dl_res.into_body(), 16 * 1024)
        .await
        .unwrap();
    let dl_json: Value = serde_json::from_slice(&dl_bytes).unwrap();
    assert_eq!(dl_json["format"], "srt");
    assert_eq!(dl_json["source"], "downloaded");
    assert_eq!(dl_json["language"], "ar");
    let downloaded_id = dl_json["id"].as_i64().unwrap();

    // Verify unpacked .srt on disk is normalized UTF-8 with clean filename stem
    let saved_disk_path = data_dir
        .join("subtitles")
        .join(media_item_id.to_string())
        .join("sd_3197651-3213944.srt");
    let saved_raw = std::fs::read(&saved_disk_path)
        .expect("unpacked SubDL .srt must exist on disk at sanitized path");
    let saved_utf8 =
        std::str::from_utf8(&saved_raw).expect("unpacked SubDL .srt on disk must be valid UTF-8");
    assert!(saved_utf8.contains("باب الحديد"));
    assert!(saved_utf8.contains("مرحبا بكم"));
    assert!(!saved_utf8.contains('\u{FFFD}'));

    // 4. Stream via GET /api/v1/subtitles/{id}/stream.vtt -> clean Arabic UTF-8 WebVTT with zero U+FFFD
    let stream_res = app
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/subtitles/{downloaded_id}/stream.vtt"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(stream_res.status(), StatusCode::OK);
    let vtt_bytes = axum::body::to_bytes(stream_res.into_body(), 64 * 1024)
        .await
        .unwrap();
    let vtt_str = String::from_utf8(vtt_bytes.to_vec()).expect("WebVTT stream must be valid UTF-8");
    assert!(vtt_str.starts_with("WEBVTT"));
    assert!(vtt_str.contains("00:00:01.000 --> 00:00:03.500"));
    assert!(vtt_str.contains("باب الحديد"));
    assert!(vtt_str.contains("مرحبا بكم"));
    assert!(!vtt_str.contains('\u{FFFD}'));
}
