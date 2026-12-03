use axum::{
    body::{to_bytes, Body},
    http::{Request, StatusCode},
    Extension, Router,
};
use kadr_core::models::{User, UserRole, SERVER_NAME_SETTING_KEY};
use kadr_server::api::create_router;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::auth::UserAuthTracker;
use kadr_server::playback::SessionRegistry;
use kadr_storage::pool::{create_in_memory_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, SettingsRepository, UserRepository,
};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

struct SetupWizardHarness {
    app: Router,
    user_repo: UserRepository,
    settings_repo: SettingsRepository,
    jwt_svc: JwtService,
    auth_tracker: UserAuthTracker,
}

async fn setup_empty_harness() -> SetupWizardHarness {
    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool.clone());

    let jwt_svc = JwtService::new("setup-wizard-test-secret-key-at-least-32-bytes", 3600);
    let limiter = RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let auth_tracker = UserAuthTracker::seeded(&[]);

    let app = create_router(
        user_repo.clone(),
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc.clone(),
        limiter,
        session_registry,
    )
    .layer(Extension(auth_tracker.clone()));

    SetupWizardHarness {
        app,
        user_repo,
        settings_repo,
        jwt_svc,
        auth_tracker,
    }
}

async fn send_json(
    app: &Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    payload: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let body = match payload {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let req = builder.body(body).unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let bytes = to_bytes(res.into_body(), 1024 * 64).await.unwrap();
    let json = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, json)
}

#[tokio::test]
async fn test_e2e_first_run_setup_wizard_and_step2_library_creation() {
    let h = setup_empty_harness().await;
    let temp_media = tempfile::tempdir().unwrap();
    let media_dir = temp_media.path().join("movies");
    std::fs::create_dir_all(&media_dir).unwrap();

    // 1. Fresh DB discovery reports setup_completed == false and default server name
    let (status, disc) = send_json(&h.app, "GET", "/api/v1/discovery", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disc["setup_completed"], false);
    assert_eq!(disc["name"], "Kadr Media Server");

    // 2. Public profile list is empty (zero default credentials)
    let (status, profiles) = send_json(&h.app, "GET", "/api/v1/users/profiles", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(profiles, json!([]));

    // 3. Stale JWT from a deleted/previous DB user is rejected with 401 Unauthorized
    let stale_user = User {
        id: "stale-deleted-admin".to_string(),
        username: "ghost".to_string(),
        pin_hash: "fake-hash".to_string(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let stale_jwt = h.jwt_svc.generate_token(&stale_user).unwrap();
    let (status, _) = send_json(&h.app, "GET", "/api/v1/libraries", Some(&stale_jwt), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 4. Unauthenticated GET /api/v1/system/fs and POST /api/v1/libraries return 401 while setup_completed == false
    let (status, _) = send_json(&h.app, "GET", "/api/v1/system/fs", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send_json(
        &h.app,
        "POST",
        "/api/v1/libraries",
        None,
        Some(json!({
            "name": "Movies",
            "paths": [media_dir.to_string_lossy()],
            "media_type": "movie"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 5. Validation errors on POST /api/v1/setup
    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "   ",
            "pin": "4826"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_USERNAME");

    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "Boody",
            "pin": "482"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_PIN");

    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "Boody",
            "pin": "4826",
            "avatar_color": "not-a-hex"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_AVATAR_COLOR");

    let too_long_server_name = "S".repeat(81);
    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "Boody",
            "pin": "4826",
            "server_name": too_long_server_name
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_SERVER_NAME");

    // 6. Valid POST /api/v1/setup creates initial admin and persists server.name
    let (status, setup_res) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "Boody",
            "pin": "4826",
            "avatar_color": "#e50914",
            "server_name": "Boody's Home Theater"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let admin_token = setup_res["token"]
        .as_str()
        .expect("setup response must return JWT token")
        .to_string();
    assert!(!admin_token.is_empty());
    assert_eq!(setup_res["server_name"], "Boody's Home Theater");
    assert_eq!(setup_res["user"]["username"], "Boody");
    assert_eq!(setup_res["user"]["role"], "admin");
    assert_eq!(setup_res["user"]["has_pin"], true);
    assert_eq!(setup_res["user"]["avatar_color"], "#E50914");
    assert_eq!(setup_res["user"]["library_access_mode"], "all");

    // 7. SQLite settings and GET /api/v1/discovery reflect completed setup & custom server name
    assert_eq!(h.user_repo.count().await.unwrap(), 1);
    assert_eq!(
        h.settings_repo.get(SERVER_NAME_SETTING_KEY).await.unwrap(),
        Some("Boody's Home Theater".to_string())
    );

    let (status, disc_after) = send_json(&h.app, "GET", "/api/v1/discovery", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disc_after["setup_completed"], true);
    assert_eq!(disc_after["name"], "Boody's Home Theater");

    // 8. Second POST /api/v1/setup immediately returns 409 SETUP_ALREADY_COMPLETED
    // (including with invalid fields, proving the fast pre-check runs before validation/Argon2id)
    let (status, conflict) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "Attacker",
            "pin": "9999"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict["code"], "SETUP_ALREADY_COMPLETED");

    let (status, conflict_bogus) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "",
            "pin": "bad"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(conflict_bogus["code"], "SETUP_ALREADY_COMPLETED");

    // Stale JWT from earlier remains rejected after setup
    let (status, _) = send_json(&h.app, "GET", "/api/v1/libraries", Some(&stale_jwt), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // 9. Step 2 of wizard works with the returned Admin JWT: GET /api/v1/system/fs & POST /api/v1/libraries
    let fs_uri = format!(
        "/api/v1/system/fs?path={}",
        urlencoding::encode(&temp_media.path().to_string_lossy())
    );
    let (status, fs_res) = send_json(&h.app, "GET", &fs_uri, Some(&admin_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(fs_res["directories"]
        .as_array()
        .unwrap()
        .iter()
        .any(|d| d["name"] == "movies"));

    let (status, lib_res) = send_json(
        &h.app,
        "POST",
        "/api/v1/libraries",
        Some(&admin_token),
        Some(json!({
            "name": "Movies",
            "paths": [media_dir.to_string_lossy()],
            "media_type": "movie"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(lib_res["name"], "Movies");
}

#[tokio::test]
async fn test_put_system_config_persists_server_name_to_settings_repo_and_validates() {
    let h = setup_empty_harness().await;

    let admin = User {
        id: "admin-cfg-1".to_string(),
        username: "Admin".to_string(),
        pin_hash: kadr_server::auth::pin::hash_pin("1234").unwrap(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    h.user_repo
        .bootstrap_initial_admin(&admin, None)
        .await
        .unwrap();
    h.auth_tracker.seed_from_users(std::slice::from_ref(&admin));
    let app = h.app.clone();
    let admin_token = h.jwt_svc.generate_token(&admin).unwrap();

    // 1. Valid PUT /api/v1/system/config updates both discovery and SettingsRepository
    let (status, cfg_res) = send_json(
        &app,
        "PUT",
        "/api/v1/system/config",
        Some(&admin_token),
        Some(json!({ "name": "  Updated Cinema  " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cfg_res["name"], "Updated Cinema");

    let (status, disc) = send_json(&app, "GET", "/api/v1/discovery", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(disc["name"], "Updated Cinema");

    assert_eq!(
        h.settings_repo.get(SERVER_NAME_SETTING_KEY).await.unwrap(),
        Some("Updated Cinema".to_string())
    );

    // 2. Control characters in name -> 400 INVALID_SERVER_NAME (leaves persisted value intact)
    let (status, bad_err) = send_json(
        &app,
        "PUT",
        "/api/v1/system/config",
        Some(&admin_token),
        Some(json!({ "name": "Bad\nName" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_err["code"], "INVALID_SERVER_NAME");

    // 3. > 80 chars -> 400 INVALID_SERVER_NAME
    let (status, long_err) = send_json(
        &app,
        "PUT",
        "/api/v1/system/config",
        Some(&admin_token),
        Some(json!({ "name": "X".repeat(81) })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(long_err["code"], "INVALID_SERVER_NAME");

    // 4. Whitespace-only or omitted name remains a no-op
    let (status, noop_res) = send_json(
        &app,
        "PUT",
        "/api/v1/system/config",
        Some(&admin_token),
        Some(json!({ "name": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(noop_res["name"], "Updated Cinema");
    assert_eq!(
        h.settings_repo.get(SERVER_NAME_SETTING_KEY).await.unwrap(),
        Some("Updated Cinema".to_string())
    );
}

#[tokio::test]
async fn test_setup_without_optional_fields_keeps_default_server_name_and_allows_pin_login() {
    let h = setup_empty_harness().await;

    let (status, setup_res) = send_json(
        &h.app,
        "POST",
        "/api/v1/setup",
        None,
        Some(json!({
            "username": "  admin  ",
            "pin": "7391",
            "avatar_color": "   ",
            "server_name": "   "
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(setup_res["server_name"], "Kadr Media Server");
    assert_eq!(setup_res["user"]["username"], "admin");
    assert_eq!(setup_res["user"]["role"], "admin");
    assert_eq!(setup_res["user"]["has_pin"], true);
    assert!(setup_res["user"].get("avatar_color").is_none());
    assert_eq!(
        h.settings_repo.get(SERVER_NAME_SETTING_KEY).await.unwrap(),
        None
    );

    let user_id = setup_res["user"]["id"].as_str().unwrap();
    let (status, login_res) = send_json(
        &h.app,
        "POST",
        "/api/v1/auth/profile-pin",
        None,
        Some(json!({
            "user_id": user_id,
            "pin": "7391"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(login_res["user"]["id"], user_id);
}
