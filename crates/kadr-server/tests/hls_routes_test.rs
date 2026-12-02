use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use http_body_util::BodyExt;
use tower::ServiceExt;

mod test_helpers {
    use axum::Router;
    use kadr_core::models::{
        Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
    };
    use kadr_server::api::create_router;
    use kadr_server::auth::jwt::JwtService;
    use kadr_server::auth::rate_limiter::RateLimiter;
    use kadr_server::playback::SessionRegistry;
    use kadr_server::streaming::hls::session::HlsSessionManager;
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::{
        LibraryRepository, MediaItemRepository, PlaybackRepository, UserRepository,
    };
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Duration;

    pub struct TestState {
        pub hls_manager: Arc<HlsSessionManager>,
        pub media_repo: MediaItemRepository,
        pub lib_repo: LibraryRepository,
        pub jwt_secret: String,
        pub auth_token: String,
    }

    pub async fn create_test_app() -> (Router, TestState) {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();

        let user_repo = UserRepository::new(pool.clone());
        let playback_repo = PlaybackRepository::new(pool.clone());
        let media_repo = MediaItemRepository::new(pool.clone());
        let lib_repo = LibraryRepository::new(pool.clone());
        let jwt_secret = "test-secret-with-sufficient-length-for-hmac-sha256".to_string();
        let jwt_svc = JwtService::new(&jwt_secret, 3600);

        let user = User {
            id: "u-hls-1".to_string(),
            username: "viewer".to_string(),
            pin_hash: kadr_server::auth::pin::hash_pin("1234").unwrap(),
            role: UserRole::Standard,
            created_at: 1_700_000_000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: Default::default(),
            allowed_library_ids: Vec::new(),
        };
        user_repo.create(&user).await.unwrap();
        let auth_token = jwt_svc.generate_token(&user).unwrap();

        let limiter = RateLimiter::new(5, Duration::from_secs(60), Duration::from_secs(60));
        let session_registry = Arc::new(SessionRegistry::new());

        let app = create_router(
            user_repo,
            playback_repo,
            media_repo.clone(),
            lib_repo.clone(),
            jwt_svc,
            limiter,
            session_registry,
        );

        let hls_manager = Arc::new(HlsSessionManager::new(Default::default()));
        let app = app.layer(axum::Extension(hls_manager.clone()));

        (
            app,
            TestState {
                hls_manager,
                media_repo,
                lib_repo,
                jwt_secret,
                auth_token,
            },
        )
    }

    pub async fn seed_media_item(
        media_repo: &MediaItemRepository,
        lib_repo: &LibraryRepository,
        is_private: bool,
        file_path: PathBuf,
    ) -> (Library, MediaItem) {
        let lib_id = format!("lib-{}", uuid::Uuid::new_v4());
        let lib_path = PathBuf::from(format!("/tmp/{lib_id}"));
        let lib = Library {
            id: lib_id.clone(),
            name: "Test Library".to_string(),
            path: lib_path.clone(),
            paths: vec![lib_path],
            media_type: MediaType::Movie,
            is_private,
            pin_hash: if is_private {
                Some(kadr_server::auth::pin::hash_pin("1234").unwrap())
            } else {
                None
            },
            created_at: 1_700_000_000,
        };
        lib_repo.insert(&lib).await.unwrap();

        let item = MediaItem {
            id: None,
            library_id: lib_id,
            item_type: MediaType::Movie,
            title: "Test Movie".to_string(),
            original_title: None,
            release_year: Some(2024),
            added_at: 1_700_000_000,
            file_path,
            file_name: "test.mp4".to_string(),
            file_size: 1024,
            technical: TechnicalInfo {
                duration_seconds: 60,
                resolution: Some("1080p".to_string()),
                video_codec: Some("h264".to_string()),
                audio_codec: Some("aac".to_string()),
                audio_channels: Some(2),
                container: Some("mp4".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        };
        media_repo.upsert_batch(&[item]).await.unwrap();
        let items = media_repo.list_by_library(&lib.id, 1, 0).await.unwrap();
        (lib, items[0].clone())
    }
}

#[tokio::test]
async fn test_hls_invalid_uuid_segment_path_returns_bad_request() {
    let (app, _state) = test_helpers::create_test_app().await;

    let req = Request::builder()
        .uri("/api/v1/media/1/hls/sessions/not-a-valid-uuid/segment_0000.ts")
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_hls_invalid_uuid_delete_session_returns_bad_request() {
    let (app, _state) = test_helpers::create_test_app().await;

    let req = Request::builder()
        .uri("/api/v1/media/1/hls/sessions/not-a-valid-uuid")
        .method("DELETE")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_hls_delete_session_success() {
    let (app, state) = test_helpers::create_test_app().await;

    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("delete_target.mp4");
    tokio::fs::write(&video_file, b"content").await.unwrap();
    let (_lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, false, video_file).await;
    let item_id = item.id.unwrap();

    let session_id = uuid::Uuid::new_v4().to_string();
    let session_path = temp_dir.path().join(&session_id);
    tokio::fs::create_dir_all(&session_path).await.unwrap();

    state
        .hls_manager
        .register_test_session(&session_id, item_id, session_path.clone(), false)
        .await;

    assert_eq!(state.hls_manager.active_session_count().await, 1);

    // Unauthenticated DELETE -> 401 and session remains active
    let unauth_req = Request::builder()
        .uri(format!("/api/v1/media/{item_id}/hls/sessions/{session_id}"))
        .method("DELETE")
        .body(Body::empty())
        .unwrap();
    let unauth_resp = app.clone().oneshot(unauth_req).await.unwrap();
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(state.hls_manager.active_session_count().await, 1);

    let req = Request::builder()
        .uri(format!("/api/v1/media/{item_id}/hls/sessions/{session_id}"))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("DELETE")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(state.hls_manager.active_session_count().await, 0);
}

#[tokio::test]
async fn test_hls_master_playlist_not_found_item() {
    let (app, state) = test_helpers::create_test_app().await;

    let unauth_req = Request::builder()
        .uri("/api/v1/media/99999/hls/master.m3u8")
        .method("GET")
        .body(Body::empty())
        .unwrap();
    let unauth_resp = app.clone().oneshot(unauth_req).await.unwrap();
    assert_eq!(unauth_resp.status(), StatusCode::UNAUTHORIZED);

    let req = Request::builder()
        .uri("/api/v1/media/99999/hls/master.m3u8")
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_hls_master_playlist_locked_library_forbidden() {
    let (app, state) = test_helpers::create_test_app().await;

    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("secret.mp4");
    tokio::fs::write(&video_file, b"content").await.unwrap();

    let (_lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, true, video_file).await;
    let item_id = item.id.unwrap();

    // 1. Authenticated without unlock token: 403 Forbidden
    let req = Request::builder()
        .uri(format!("/api/v1/media/{}/hls/master.m3u8", item_id))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let body_str = String::from_utf8_lossy(&body);
    assert!(body_str.contains("LIBRARY_LOCKED"));
}

#[tokio::test]
async fn test_hls_master_playlist_rewrites_urls() {
    let (app, state) = test_helpers::create_test_app().await;

    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("source.mp4");
    tokio::fs::write(&video_file, b"sample-video-bytes")
        .await
        .unwrap();

    let (_lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, false, video_file).await;
    let item_id = item.id.unwrap();

    let session_id = uuid::Uuid::new_v4().to_string();
    let session_path = temp_dir.path().join(&session_id);
    tokio::fs::create_dir_all(&session_path).await.unwrap();

    let playlist_file = session_path.join("playlist.m3u8");
    let initial_m3u8 = "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.000000,\nsegment_0000.ts\n#EXTINF:4.000000,\n/custom/path/segment_0001.ts\n#EXT-X-ENDLIST\n";
    tokio::fs::write(&playlist_file, initial_m3u8)
        .await
        .unwrap();

    state
        .hls_manager
        .register_test_session(&session_id, item_id, session_path, false)
        .await;

    let req = Request::builder()
        .uri(format!("/api/v1/media/{}/hls/master.m3u8", item_id))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/vnd.apple.mpegurl"
    );

    let body = resp.into_body().collect().await.unwrap().to_bytes();
    let body_str = String::from_utf8_lossy(&body);

    let encoded_tok = urlencoding::encode(&state.auth_token);
    assert!(body_str.contains(&format!(
        "/api/v1/media/{}/hls/sessions/{}/segment_0000.ts?token={}",
        item_id, session_id, encoded_tok
    )));
    assert!(body_str.contains(&format!(
        "/api/v1/media/{}/hls/sessions/{}/segment_0001.ts?token={}",
        item_id, session_id, encoded_tok
    )));
}

#[tokio::test]
async fn test_hls_stream_segment_invalid_segment_format() {
    let (app, _state) = test_helpers::create_test_app().await;
    let session_id = uuid::Uuid::new_v4().to_string();

    let req = Request::builder()
        .uri(format!(
            "/api/v1/media/1/hls/sessions/{}/invalid_segment.txt",
            session_id
        ))
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_hls_stream_segment_not_found_session() {
    let (app, state) = test_helpers::create_test_app().await;
    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("movie.mp4");
    tokio::fs::write(&video_file, b"video").await.unwrap();
    let (_lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, false, video_file).await;
    let item_id = item.id.unwrap();
    let session_id = uuid::Uuid::new_v4().to_string();

    let req = Request::builder()
        .uri(format!(
            "/api/v1/media/{item_id}/hls/sessions/{session_id}/segment_0000.ts"
        ))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn test_hls_stream_segment_media_id_mismatch() {
    let (app, state) = test_helpers::create_test_app().await;
    let session_id = uuid::Uuid::new_v4().to_string();
    let temp_dir = tempfile::tempdir().unwrap();
    let file_a = temp_dir.path().join("a.mp4");
    let file_b = temp_dir.path().join("b.mp4");
    tokio::fs::write(&file_a, b"a").await.unwrap();
    tokio::fs::write(&file_b, b"b").await.unwrap();
    let (_lib_a, item_a) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, false, file_a).await;
    let (_lib_b, item_b) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, false, file_b).await;

    let session_path = temp_dir.path().join(&session_id);
    tokio::fs::create_dir_all(&session_path).await.unwrap();

    state
        .hls_manager
        .register_test_session(&session_id, item_a.id.unwrap(), session_path, false)
        .await;

    // Requested media_id is item_b, but session.media_id is item_a
    let req = Request::builder()
        .uri(format!(
            "/api/v1/media/{}/hls/sessions/{}/segment_0000.ts",
            item_b.id.unwrap(),
            session_id
        ))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn test_hls_stream_segment_success() {
    let (app, state) = test_helpers::create_test_app().await;

    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("movie.mp4");
    tokio::fs::write(&video_file, b"dummy-video").await.unwrap();

    let (_lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, false, video_file).await;
    let item_id = item.id.unwrap();

    let session_id = uuid::Uuid::new_v4().to_string();
    let session_path = temp_dir.path().join(&session_id);
    tokio::fs::create_dir_all(&session_path).await.unwrap();

    let segment_file = session_path.join("segment_0000.ts");
    let test_bytes = b"ts-transport-stream-data-chunk";
    tokio::fs::write(&segment_file, test_bytes).await.unwrap();

    state
        .hls_manager
        .register_test_session(&session_id, item_id, session_path, false)
        .await;

    let req = Request::builder()
        .uri(format!(
            "/api/v1/media/{}/hls/sessions/{}/segment_0000.ts?token={}",
            item_id, session_id, state.auth_token
        ))
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "video/mp2t"
    );
    assert_eq!(
        resp.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=3600"
    );

    let body = resp.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(body.as_ref(), test_bytes);
}

#[tokio::test]
async fn test_hls_stream_segment_locked_library_without_token() {
    let (app, state) = test_helpers::create_test_app().await;

    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("private_movie.mp4");
    tokio::fs::write(&video_file, b"private-video")
        .await
        .unwrap();

    let (lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, true, video_file).await;
    let item_id = item.id.unwrap();

    let session_id = uuid::Uuid::new_v4().to_string();
    let session_path = temp_dir.path().join(&session_id);
    tokio::fs::create_dir_all(&session_path).await.unwrap();

    let segment_file = session_path.join("segment_0000.ts");
    tokio::fs::write(&segment_file, b"bytes").await.unwrap();

    state
        .hls_manager
        .register_test_session(&session_id, item_id, session_path, false)
        .await;

    // 1. Authenticated without unlock token: 403 Forbidden
    let req = Request::builder()
        .uri(format!(
            "/api/v1/media/{}/hls/sessions/{}/segment_0000.ts",
            item_id, session_id
        ))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp = app.clone().oneshot(req).await.unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // 2. Authenticated with valid unlock token: 200 OK
    let unlock_svc =
        kadr_server::api::unlock_token::UnlockTokenService::new(&state.jwt_secret, 3600);
    let (token, _) = unlock_svc.generate_token(&lib.id).unwrap();

    let req_unlocked = Request::builder()
        .uri(format!(
            "/api/v1/media/{}/hls/sessions/{}/segment_0000.ts",
            item_id, session_id
        ))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .header("X-Kadr-Unlocked", token)
        .method("GET")
        .body(Body::empty())
        .unwrap();

    let resp_unlocked = app.oneshot(req_unlocked).await.unwrap();
    assert_eq!(resp_unlocked.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_hls_master_playlist_bearer_precedence_and_empty_query_params() {
    let (app, state) = test_helpers::create_test_app().await;

    let temp_dir = tempfile::tempdir().unwrap();
    let video_file = temp_dir.path().join("private_precedence.mp4");
    tokio::fs::write(&video_file, b"private-video-bytes")
        .await
        .unwrap();

    let (lib, item) =
        test_helpers::seed_media_item(&state.media_repo, &state.lib_repo, true, video_file).await;
    let item_id = item.id.unwrap();

    let session_id = uuid::Uuid::new_v4().to_string();
    let session_path = temp_dir.path().join(&session_id);
    tokio::fs::create_dir_all(&session_path).await.unwrap();

    let playlist_file = session_path.join("playlist.m3u8");
    tokio::fs::write(
        &playlist_file,
        "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:4\n#EXTINF:4.0,\nsegment_0000.ts\n#EXT-X-ENDLIST\n",
    )
    .await
    .unwrap();
    let segment_bytes = b"\x47ts-segment-bytes";
    tokio::fs::write(session_path.join("segment_0000.ts"), segment_bytes)
        .await
        .unwrap();

    state
        .hls_manager
        .register_test_session(&session_id, item_id, session_path, false)
        .await;

    let unlock_svc =
        kadr_server::api::unlock_token::UnlockTokenService::new(&state.jwt_secret, 3600);
    let (unlock_tok, _) = unlock_svc.generate_token(&lib.id).unwrap();

    // Case 1: Leading-whitespace Authorization Bearer + empty `?token=` + valid query `unlocked`
    let req_empty_tok = Request::builder()
        .uri(format!(
            "/api/v1/media/{item_id}/hls/master.m3u8?token=&unlocked={}",
            urlencoding::encode(&unlock_tok)
        ))
        .header(
            header::AUTHORIZATION,
            format!("   Bearer   {}  ", state.auth_token),
        )
        .method("GET")
        .body(Body::empty())
        .unwrap();
    let resp1 = app.clone().oneshot(req_empty_tok).await.unwrap();
    assert_eq!(resp1.status(), StatusCode::OK);
    let body1 = String::from_utf8_lossy(&resp1.into_body().collect().await.unwrap().to_bytes())
        .into_owned();
    let seg_line1 = body1
        .lines()
        .find(|l| l.contains("segment_0000.ts"))
        .expect("segment line 1");
    assert!(
        seg_line1.contains(&format!("token={}", urlencoding::encode(&state.auth_token))),
        "Expected Bearer token on segment URL, got: {seg_line1}"
    );
    assert!(
        !seg_line1.contains("token=&"),
        "Must not forward empty token= parameter: {seg_line1}"
    );

    // Fetch rewritten segment URL without headers -> 200 OK
    let seg_resp1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(seg_line1)
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg_resp1.status(), StatusCode::OK);

    // Case 2: `Authorization: Bearer <valid>` + `?token=stale` + `X-Kadr-Unlocked: <valid>` + `?unlocked=` (empty)
    let req_stale_and_empty_unlock = Request::builder()
        .uri(format!(
            "/api/v1/media/{item_id}/hls/master.m3u8?token=stale.invalid.jwt&unlocked="
        ))
        .header(
            header::AUTHORIZATION,
            format!("Bearer {}", state.auth_token),
        )
        .header("X-Kadr-Unlocked", &unlock_tok)
        .method("GET")
        .body(Body::empty())
        .unwrap();
    let resp2 = app
        .clone()
        .oneshot(req_stale_and_empty_unlock)
        .await
        .unwrap();
    assert_eq!(resp2.status(), StatusCode::OK);
    let body2 = String::from_utf8_lossy(&resp2.into_body().collect().await.unwrap().to_bytes())
        .into_owned();
    let seg_line2 = body2
        .lines()
        .find(|l| l.contains("segment_0000.ts"))
        .expect("segment line 2");
    assert!(
        seg_line2.contains(&format!("token={}", urlencoding::encode(&state.auth_token))),
        "Bearer header must win over stale ?token= in rewritten URL: {seg_line2}"
    );
    assert!(
        !seg_line2.contains("stale.invalid.jwt"),
        "Stale ?token= must be dropped when Authorization Bearer is present: {seg_line2}"
    );
    assert!(
        seg_line2.contains(&format!("unlocked={}", urlencoding::encode(&unlock_tok))),
        "Valid X-Kadr-Unlocked token must replace empty ?unlocked=: {seg_line2}"
    );

    // Fetch rewritten segment URL without headers -> 200 OK (proves neither stale token nor empty unlocked broke segment fetch!)
    let seg_resp2 = app
        .oneshot(
            Request::builder()
                .uri(seg_line2)
                .method("GET")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(seg_resp2.status(), StatusCode::OK);
    let seg_body2 = seg_resp2.into_body().collect().await.unwrap().to_bytes();
    assert_eq!(seg_body2.as_ref(), segment_bytes);
}
