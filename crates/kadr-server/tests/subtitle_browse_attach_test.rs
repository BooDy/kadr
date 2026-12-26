use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
};
use kadr_server::api::create_router_with_subtitles;
use kadr_server::api::unlock_token::UnlockTokenService;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::pin::hash_pin;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::layout::LayoutRegistry;
use kadr_server::playback::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_server::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use kadr_storage::pool::{create_in_memory_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, SubtitleRepository, UserRepository,
};
use serde_json::{json, Value};
use tempfile::tempdir;
use tower::ServiceExt;

const SAMPLE_SRT: &str = "\
1
00:00:01,000 --> 00:00:03,500
Welcome to Arrakis.
";

struct BrowseTestEnv {
    _temp: tempfile::TempDir,
    app: Router,
    token: String,
    private_unlock_token: String,
    pub_item_id: i64,
    priv_item_id: i64,
}

async fn setup_env() -> BrowseTestEnv {
    let temp = tempdir().unwrap();
    let lib_root = temp.path().join("movies");
    let movie_dir = lib_root.join("Dune");
    let subs_dir = movie_dir.join("Subs");
    let priv_root = temp.path().join("private");
    std::fs::create_dir_all(&subs_dir).unwrap();
    std::fs::create_dir_all(&priv_root).unwrap();

    // Media file + subtitle files + non-subtitle noise file
    let video_path = movie_dir.join("Dune.2021.mkv");
    std::fs::write(&video_path, b"fake-video").unwrap();
    std::fs::write(movie_dir.join("Dune.en.srt"), SAMPLE_SRT).unwrap();
    std::fs::write(movie_dir.join("notes.txt"), b"ignore me").unwrap();
    std::fs::write(subs_dir.join("Arabic.ar.srt"), SAMPLE_SRT).unwrap();
    std::fs::write(subs_dir.join("French.ass"), "[Script Info]\n").unwrap();

    // Outside library root (must never be reachable)
    std::fs::write(temp.path().join("secret.srt"), SAMPLE_SRT).unwrap();

    let priv_video = priv_root.join("Secret.mkv");
    std::fs::write(&priv_video, b"fake-priv").unwrap();
    std::fs::write(priv_root.join("Secret.en.srt"), SAMPLE_SRT).unwrap();

    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());

    let pin_hash = hash_pin("1234").unwrap();
    let user = User {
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
    user_repo.create(&user).await.unwrap();

    lib_repo
        .insert(&Library {
            id: "lib-pub".to_string(),
            name: "Movies".to_string(),
            path: lib_root.clone(),
            paths: vec![lib_root.clone()],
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
            name: "Private".to_string(),
            path: priv_root.clone(),
            paths: vec![priv_root.clone()],
            media_type: MediaType::Movie,
            is_private: true,
            pin_hash: Some(pin_hash),
            created_at: 1000,
        })
        .await
        .unwrap();

    media_repo
        .upsert_batch(&[
            MediaItem {
                id: None,
                library_id: "lib-pub".to_string(),
                item_type: MediaType::Movie,
                title: "Dune".to_string(),
                original_title: None,
                release_year: Some(2021),
                added_at: 1000,
                file_path: video_path.clone(),
                file_name: "Dune.2021.mkv".to_string(),
                file_size: 10,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-priv".to_string(),
                item_type: MediaType::Movie,
                title: "Secret".to_string(),
                original_title: None,
                release_year: Some(2022),
                added_at: 1001,
                file_path: priv_video.clone(),
                file_name: "Secret.mkv".to_string(),
                file_size: 10,
                technical: TechnicalInfo::default(),
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
        ])
        .await
        .unwrap();

    let pub_item_id = media_repo
        .find_by_path(&video_path)
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let priv_item_id = media_repo
        .find_by_path(&priv_video)
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();

    let secret = "test-subtitle-browse-secret-0123456789";
    let jwt_svc = JwtService::new(secret, 3600);
    let token = jwt_svc.generate_token(&user).unwrap();
    let unlock_svc = UnlockTokenService::new(secret.as_bytes(), 3600);
    let (private_unlock_token, _) = unlock_svc.generate_token("lib-priv").unwrap();

    let subtitle_service = Arc::new(SubtitleDeliveryService::new(
        temp.path().join("subs_cache"),
        subtitle_repo,
        media_repo.clone(),
    ));
    let app = create_router_with_subtitles(
        user_repo,
        playback_repo,
        media_repo.clone(),
        lib_repo,
        jwt_svc,
        RateLimiter::new(20, Duration::from_secs(60), Duration::from_secs(60)),
        Arc::new(SessionRegistry::new()),
        LayoutRegistry::new(),
        Arc::new(WidgetResolver::new(
            media_repo,
            PlaybackRepository::new(pool),
        )),
        subtitle_service,
        Arc::new(OpenSubtitlesClient::new(None, None)),
    );

    BrowseTestEnv {
        _temp: temp,
        app,
        token,
        private_unlock_token,
        pub_item_id,
        priv_item_id,
    }
}

async fn send(
    app: &Router,
    method: &str,
    uri: &str,
    token: &str,
    unlocked: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, String) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(u) = unlocked {
        b = b.header("X-Kadr-Unlocked", u);
    }
    let req_body = if let Some(json_body) = body {
        b = b.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&json_body).unwrap())
    } else {
        Body::empty()
    };
    let resp = app
        .clone()
        .oneshot(b.body(req_body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn browse_defaults_to_video_folder_navigates_subdirs_and_blocks_traversal() {
    let env = setup_env().await;

    // 1. Default browse (no path) opens the video's folder ("Dune")
    let (st, raw) = send(
        &env.app,
        "GET",
        &format!("/api/v1/items/{}/subtitles/browse", env.pub_item_id),
        &env.token,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "body: {raw}");
    let body: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(body["current_path"], "Dune");
    assert_eq!(body["parent_path"], "");
    assert_eq!(body["can_go_up"], true);
    assert_eq!(body["directories"].as_array().unwrap().len(), 1);
    assert_eq!(body["directories"][0]["name"], "Subs");
    assert_eq!(body["directories"][0]["path"], "Dune/Subs");
    // Only .srt listed, notes.txt and Dune.2021.mkv excluded
    let files = body["files"].as_array().unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(files[0]["name"], "Dune.en.srt");
    assert_eq!(files[0]["format"], "srt");

    // 2. Navigate into Dune/Subs
    let (st2, raw2) = send(
        &env.app,
        "GET",
        &format!(
            "/api/v1/items/{}/subtitles/browse?path=Dune/Subs",
            env.pub_item_id
        ),
        &env.token,
        None,
        None,
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    let body2: Value = serde_json::from_str(&raw2).unwrap();
    assert_eq!(body2["current_path"], "Dune/Subs");
    assert_eq!(body2["parent_path"], "Dune");
    assert_eq!(body2["files"].as_array().unwrap().len(), 2);

    // 3. Path traversal outside library root is rejected with 403
    let (st3, _) = send(
        &env.app,
        "GET",
        &format!("/api/v1/items/{}/subtitles/browse?path=..", env.pub_item_id),
        &env.token,
        None,
        None,
    )
    .await;
    assert_eq!(st3, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn attach_persists_deduplicates_streams_vtt_and_enforces_validation_and_privacy() {
    let env = setup_env().await;

    // 1. Attach Dune/Subs/Arabic.ar.srt -> 201 Created, infers 'ara'
    let (st, raw) = send(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/subtitles/attach", env.pub_item_id),
        &env.token,
        None,
        Some(json!({ "path": "Dune/Subs/Arabic.ar.srt" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "body: {raw}");
    let track: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(track["source"], "sidecar");
    assert_eq!(track["language"], "ara");
    assert_eq!(track["title"], "Arabic.ar.srt");
    assert_eq!(track["format"], "srt");
    let track_id = track["id"].as_i64().unwrap();
    let stream_url = track["stream_url"].as_str().unwrap();

    // 2. Re-attaching the same file returns 200 OK with the exact same track ID (no duplicate)
    let (st_dup, raw_dup) = send(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/subtitles/attach", env.pub_item_id),
        &env.token,
        None,
        Some(json!({ "path": "Dune/Subs/Arabic.ar.srt" })),
    )
    .await;
    assert_eq!(st_dup, StatusCode::OK);
    let dup: Value = serde_json::from_str(&raw_dup).unwrap();
    assert_eq!(dup["id"].as_i64().unwrap(), track_id);

    // 3. Streaming the attached subtitle converts it to valid WebVTT
    let (st_vtt, vtt_text) = send(&env.app, "GET", stream_url, &env.token, None, None).await;
    assert_eq!(st_vtt, StatusCode::OK);
    assert!(vtt_text.starts_with("WEBVTT"));
    assert!(vtt_text.contains("Welcome to Arrakis."));

    // 4. Rejects non-subtitle file (400) and traversal (403)
    let (st_txt, _) = send(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/subtitles/attach", env.pub_item_id),
        &env.token,
        None,
        Some(json!({ "path": "Dune/notes.txt" })),
    )
    .await;
    assert_eq!(st_txt, StatusCode::BAD_REQUEST);

    let (st_esc, _) = send(
        &env.app,
        "POST",
        &format!("/api/v1/items/{}/subtitles/attach", env.pub_item_id),
        &env.token,
        None,
        Some(json!({ "path": "../secret.srt" })),
    )
    .await;
    assert_eq!(st_esc, StatusCode::FORBIDDEN);

    // 5. Private library requires X-Kadr-Unlocked
    let (st_locked, _) = send(
        &env.app,
        "GET",
        &format!("/api/v1/items/{}/subtitles/browse", env.priv_item_id),
        &env.token,
        None,
        None,
    )
    .await;
    assert_eq!(st_locked, StatusCode::FORBIDDEN);

    let (st_unlocked, _) = send(
        &env.app,
        "GET",
        &format!("/api/v1/items/{}/subtitles/browse", env.priv_item_id),
        &env.token,
        Some(&env.private_unlock_token),
        None,
    )
    .await;
    assert_eq!(st_unlocked, StatusCode::OK);
}
