use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{Request, StatusCode},
    Router,
};
use kadr_core::ast::{ScreenId, ScreenLayout, TargetDevice};
use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
};
use kadr_server::api::create_router_with_layout;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::pin::hash_pin;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::layout::LayoutRegistry;
use kadr_server::playback::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_storage::pool::{create_in_memory_pool, initialize_database};
use kadr_storage::repos::{
    LayoutOverrideRepository, LibraryRepository, MediaItemRepository, PlaybackRepository,
    UserRepository,
};
use serde_json::{json, Value};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

struct TestHarness {
    app: Router,
    user_repo: UserRepository,
    lib_repo: LibraryRepository,
    media_repo: MediaItemRepository,
    layout_override_repo: LayoutOverrideRepository,
    layout_registry: LayoutRegistry,
    session_registry: Arc<SessionRegistry>,
    admin_id: String,
    admin_token: String,
}

async fn setup_harness() -> TestHarness {
    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let layout_override_repo = LayoutOverrideRepository::new(pool.clone());

    let admin = User {
        id: "admin-1".to_string(),
        username: "Admin".to_string(),
        pin_hash: hash_pin("1234").unwrap(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create_strict(&admin).await.unwrap();

    let jwt = JwtService::new("super-secret-key-that-is-at-least-32-bytes-long", 3600);
    let admin_token = jwt.generate_token(&admin).unwrap();
    let rate_limiter = RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));

    let app = create_router_with_layout(
        user_repo.clone(),
        playback_repo,
        media_repo.clone(),
        lib_repo.clone(),
        jwt,
        rate_limiter,
        session_registry.clone(),
        layout_registry.clone(),
        widget_resolver,
    );

    TestHarness {
        app,
        user_repo,
        lib_repo,
        media_repo,
        layout_override_repo,
        layout_registry,
        session_registry,
        admin_id: admin.id,
        admin_token,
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
    let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, json)
}

#[tokio::test]
async fn test_e2e_user_lifecycle_and_pinless_auth() {
    let h = setup_harness().await;

    // -------------------------------------------------------------------------
    // 1. Admin creates a PIN-less Standard profile (`Kids`, `#0ea5e9` -> `#0EA5E9`)
    // -------------------------------------------------------------------------
    let (status, kids_created) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({
            "username": "  Kids  ",
            "role": "standard",
            "avatar_color": "#0ea5e9"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {kids_created}");
    let kids_id = kids_created["id"].as_str().unwrap().to_string();
    assert_eq!(kids_created["username"], "Kids");
    assert_eq!(kids_created["role"], "standard");
    assert_eq!(kids_created["has_pin"], false);
    assert_eq!(kids_created["avatar_color"], "#0EA5E9");
    assert!(kids_created.get("pin_hash").is_none());

    // -------------------------------------------------------------------------
    // 2. GET /api/v1/users/profiles & /api/v1/auth/profiles return live has_pin & avatar_color
    // -------------------------------------------------------------------------
    for path in ["/api/v1/users/profiles", "/api/v1/auth/profiles"] {
        let (status, profiles) = send_json(&h.app, "GET", path, None, None).await;
        assert_eq!(status, StatusCode::OK);
        let arr = profiles.as_array().unwrap();
        assert_eq!(arr.len(), 2);

        let admin_card = arr.iter().find(|p| p["id"] == h.admin_id).unwrap();
        assert_eq!(admin_card["has_pin"], true);
        assert!(admin_card.get("avatar_color").is_none());

        let kids_card = arr.iter().find(|p| p["id"] == kids_id).unwrap();
        assert_eq!(kids_card["has_pin"], false);
        assert_eq!(kids_card["avatar_color"], "#0EA5E9");
    }

    // -------------------------------------------------------------------------
    // 3. POST /api/v1/auth/pin logs in PIN-less Standard user without rate-limiter penalty
    // -------------------------------------------------------------------------
    let mut kids_token = String::new();
    for i in 0..6 {
        let payload = if i % 2 == 0 {
            json!({ "user_id": kids_id, "pin": "" })
        } else {
            json!({ "user_id": kids_id })
        };
        let (status, auth_res) =
            send_json(&h.app, "POST", "/api/v1/auth/pin", None, Some(payload)).await;
        assert_eq!(status, StatusCode::OK, "attempt {i} body: {auth_res}");
        assert_eq!(auth_res["user_id"], kids_id);
        assert_eq!(auth_res["role"], "standard");
        assert_eq!(auth_res["user"]["has_pin"], false);
        assert_eq!(auth_res["user"]["avatar_color"], "#0EA5E9");
        kids_token = auth_res["token"].as_str().unwrap().to_string();
    }

    let (status, me) = send_json(&h.app, "GET", "/api/v1/auth/me", Some(&kids_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["id"], kids_id);
    assert_eq!(me["username"], "Kids");
    assert_eq!(me["role"], "standard");
    assert_eq!(me["has_pin"], false);
    assert_eq!(me["avatar_color"], "#0EA5E9");

    // Defense-in-depth: if an Admin row somehow has empty pin_hash in DB, PIN-less login is rejected
    let legacy_corrupt_admin = User {
        id: "corrupt-admin".to_string(),
        username: "CorruptAdmin".to_string(),
        pin_hash: String::new(),
        role: UserRole::Admin,
        created_at: 1_700_000_001,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    h.user_repo.create(&legacy_corrupt_admin).await.unwrap();
    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/auth/pin",
        None,
        Some(json!({ "user_id": "corrupt-admin", "pin": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(err["code"], "ADMIN_PIN_REQUIRED");
    assert!(err["error"].as_str().is_some());
    h.user_repo.delete("corrupt-admin").await.unwrap();

    // -------------------------------------------------------------------------
    // 4. Create validation: Admin without PIN -> 400 ADMIN_REQUIRES_PIN; duplicate -> 409 USERNAME_TAKEN
    // -------------------------------------------------------------------------
    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({ "username": "SecondAdmin", "role": "admin" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "ADMIN_REQUIRES_PIN");

    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({ "username": "kids", "role": "standard" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["code"], "USERNAME_TAKEN");

    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({ "username": "Guest", "role": "standard", "avatar_color": "blue" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_AVATAR_COLOR");

    // -------------------------------------------------------------------------
    // 5. Kids sets a PIN via PATCH /api/v1/users/me -> old JWT immediately 401s, fresh JWT works
    // -------------------------------------------------------------------------
    // Reject non-4-digit new_pin (including empty string) and conflicting pin flags
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&kids_token),
        Some(json!({ "new_pin": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_PIN");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&kids_token),
        Some(json!({ "new_pin": "2468", "clear_pin": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "CONFLICTING_PIN_ACTION");

    let old_kids_token = kids_token.clone();
    let (status, updated_me) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&old_kids_token),
        Some(json!({ "new_pin": "2468" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {updated_me}");
    assert_eq!(updated_me["profile"]["has_pin"], true);
    assert_eq!(updated_me["user"]["has_pin"], true);
    let kids_token_v1 = updated_me["token"].as_str().unwrap().to_string();
    assert_ne!(kids_token_v1, old_kids_token);

    // Old token is immediately rejected
    let (status, _) = send_json(
        &h.app,
        "GET",
        "/api/v1/auth/me",
        Some(&old_kids_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Fresh replacement token succeeds
    let (status, me_v1) =
        send_json(&h.app, "GET", "/api/v1/auth/me", Some(&kids_token_v1), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me_v1["has_pin"], true);

    // -------------------------------------------------------------------------
    // 6. Kids rotates/clears PIN; wrong current_pin -> 401 + rate limit; Admin clear_pin -> 400
    // -------------------------------------------------------------------------
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&kids_token_v1),
        Some(json!({ "new_pin": "1357" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "CURRENT_PIN_REQUIRED");

    // Non-4-digit new_pin when user already has a PIN -> 400 INVALID_PIN
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&kids_token_v1),
        Some(json!({ "current_pin": "2468", "new_pin": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_PIN");

    // Wrong current_pin -> 401 INVALID_CURRENT_PIN
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&kids_token_v1),
        Some(json!({ "current_pin": "0000", "new_pin": "1357" })),
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(err["code"], "INVALID_CURRENT_PIN");

    // Verify rate limiting on wrong current_pin from a distinct external IP
    let attacker_peer: SocketAddr = "203.0.113.77:5000".parse().unwrap();
    for _ in 0..5 {
        let mut req = Request::builder()
            .method("PATCH")
            .uri("/api/v1/users/me")
            .header("authorization", format!("Bearer {kids_token_v1}"))
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "current_pin": "9999", "clear_pin": true }).to_string(),
            ))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(attacker_peer));
        let res = h.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }
    let mut locked_req = Request::builder()
        .method("PATCH")
        .uri("/api/v1/users/me")
        .header("authorization", format!("Bearer {kids_token_v1}"))
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "current_pin": "2468", "clear_pin": true }).to_string(),
        ))
        .unwrap();
    locked_req
        .extensions_mut()
        .insert(ConnectInfo(attacker_peer));
    let locked_res = h.app.clone().oneshot(locked_req).await.unwrap();
    assert_eq!(locked_res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(locked_res.headers().get("Retry-After").is_some());

    // Right current_pin + clear_pin: true + clearing avatar_color -> 200 OK, has_pin: false
    let (status, cleared_res) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&kids_token_v1),
        Some(json!({
            "current_pin": "2468",
            "clear_pin": true,
            "avatar_color": null
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {cleared_res}");
    assert_eq!(cleared_res["profile"]["has_pin"], false);
    assert!(cleared_res["profile"].get("avatar_color").is_none());
    let kids_token_v2 = cleared_res["token"].as_str().unwrap().to_string();

    // Admin attempting clear_pin: true on /api/v1/users/me -> 400 ADMIN_REQUIRES_PIN
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&h.admin_token),
        Some(json!({ "current_pin": "1234", "clear_pin": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "ADMIN_REQUIRES_PIN");

    // -------------------------------------------------------------------------
    // 7. PATCH /api/v1/users/{id}: LAST_ADMIN guard, ADMIN_REQUIRES_PIN, and promotion with PIN
    // -------------------------------------------------------------------------
    // Sole Admin demoting self -> 409 LAST_ADMIN
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{}", h.admin_id),
        Some(&h.admin_token),
        Some(json!({ "role": "standard" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["code"], "LAST_ADMIN");

    // Reject pin: "" on admin PATCH -> 400 INVALID_PIN
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({ "pin": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_PIN");

    // Promoting PIN-less Kids to Admin without pin -> 400 ADMIN_REQUIRES_PIN
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({ "role": "admin" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "ADMIN_REQUIRES_PIN");

    // Promoting Kids to Admin with pin: "9999" -> 200 OK (no replacement token since editing another user)
    let (status, promoted) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({ "role": "admin", "pin": "9999", "avatar_color": "#e50914" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {promoted}");
    assert_eq!(promoted["profile"]["role"], "admin");
    assert_eq!(promoted["profile"]["has_pin"], true);
    assert_eq!(promoted["profile"]["avatar_color"], "#E50914");
    assert!(promoted.get("token").is_none());
    assert!(promoted.get("user").is_none());

    // Kids's previous v2 token was invalidated by role+PIN bump
    let (status, _) = send_json(&h.app, "GET", "/api/v1/auth/me", Some(&kids_token_v2), None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Demote Kids back to Standard & clear PIN via admin endpoint, then log in fresh as Kids
    let (status, demoted) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({ "role": "standard", "clear_pin": true })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {demoted}");
    assert_eq!(demoted["profile"]["role"], "standard");
    assert_eq!(demoted["profile"]["has_pin"], false);

    // Admin updating own avatar_color via PATCH /api/v1/users/{admin_id} includes replacement token & user
    let (status, self_admin_patch) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{}", h.admin_id),
        Some(&h.admin_token),
        Some(json!({ "avatar_color": "#6366f1" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(self_admin_patch["profile"]["avatar_color"], "#6366F1");
    assert!(self_admin_patch["token"].as_str().is_some());
    assert_eq!(self_admin_patch["user"]["avatar_color"], "#6366F1");

    // -------------------------------------------------------------------------
    // 8. DELETE /api/v1/users/{id}: CANNOT_DELETE_SELF, token revocation, and cache eviction
    // -------------------------------------------------------------------------
    let (status, err) = send_json(
        &h.app,
        "DELETE",
        &format!("/api/v1/users/{}", h.admin_id),
        Some(&h.admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["code"], "CANNOT_DELETE_SELF");

    // Log in fresh as PIN-less Kids
    let (status, kids_login) = send_json(
        &h.app,
        "POST",
        "/api/v1/auth/pin",
        None,
        Some(json!({ "user_id": kids_id, "pin": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let kids_active_token = kids_login["token"].as_str().unwrap().to_string();

    // Kids saves a scoped layout override on Home (Web)
    let custom_home = ScreenLayout::new(ScreenId::Home, "Kids Web Home", vec![]);
    let (status, saved_layout) = send_json(
        &h.app,
        "PUT",
        "/api/v1/screens/home?scope_user_id=me&target_device=web",
        Some(&kids_active_token),
        Some(serde_json::to_value(&custom_home).unwrap()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {saved_layout}");
    assert_eq!(saved_layout["title"], "Kids Web Home");

    let resolved_before = h
        .layout_registry
        .resolve_scoped_screen(&ScreenId::Home, Some(&kids_id), TargetDevice::Web)
        .unwrap();
    assert_eq!(resolved_before.title, "Kids Web Home");
    assert_eq!(
        resolved_before.resolved_scope.unwrap().user_id.as_deref(),
        Some(kids_id.as_str())
    );

    // Seed a library + media item and start a playback session for Kids
    h.lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/movies"),
            paths: vec![PathBuf::from("/movies")],
            media_type: MediaType::Movie,
            is_private: false,
            pin_hash: None,
            created_at: 1_700_000_000,
        })
        .await
        .unwrap();
    h.media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Toy Story".to_string(),
            original_title: None,
            release_year: Some(1995),
            added_at: 1_700_000_100,
            file_path: PathBuf::from("/movies/toy_story.mkv"),
            file_name: "toy_story.mkv".to_string(),
            file_size: 2048,
            technical: TechnicalInfo {
                duration_seconds: 4860,
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();
    let media_id = h.media_repo.list_by_library("movies", 1, 0).await.unwrap()[0]
        .id
        .unwrap();

    let (status, sess_res) = send_json(
        &h.app,
        "POST",
        "/api/v1/playback/sessions",
        Some(&kids_active_token),
        Some(json!({ "media_item_id": media_id })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {sess_res}");
    let session_id = sess_res["session_id"].as_str().unwrap().to_string();
    assert!(h.session_registry.get(&session_id).await.is_some());

    // Admin deletes Kids
    let (status, del_res) = send_json(
        &h.app,
        "DELETE",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {del_res}");
    assert_eq!(del_res["deleted"], true);
    assert_eq!(del_res["id"], kids_id);

    // Kids's JWT immediately 401s
    let (status, _) = send_json(
        &h.app,
        "GET",
        "/api/v1/auth/me",
        Some(&kids_active_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    // Playback session is dropped from SessionRegistry
    assert!(h.session_registry.get(&session_id).await.is_none());
    assert_eq!(h.session_registry.len().await, 0);

    // Scoped layout override is evicted from both LayoutRegistry and SQLite storage
    let resolved_after = h
        .layout_registry
        .resolve_scoped_screen(&ScreenId::Home, Some(&kids_id), TargetDevice::Web)
        .unwrap();
    assert_ne!(resolved_after.title, "Kids Web Home");
    assert_eq!(resolved_after.resolved_scope.unwrap().user_id, None);
    assert!(h.layout_override_repo.list_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn test_user_routes_rbac_not_found_and_validation_edge_cases() {
    let h = setup_harness().await;

    // Create two standard users: Alice and Bob
    let (status, alice) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({ "username": "Alice", "role": "standard", "avatar_color": "#10b981" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let alice_id = alice["id"].as_str().unwrap().to_string();

    let (status, bob) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({ "username": "Bob", "role": "standard", "pin": "5555" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let bob_id = bob["id"].as_str().unwrap().to_string();

    // Log in as Alice (PIN-less) via /api/v1/auth/login alias
    let (status, alice_auth) = send_json(
        &h.app,
        "POST",
        "/api/v1/auth/login",
        None,
        Some(json!({ "user_id": alice_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let alice_token = alice_auth["token"].as_str().unwrap().to_string();

    // Standard user forbidden from admin PATCH and DELETE
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{bob_id}"),
        Some(&alice_token),
        Some(json!({ "username": "Hacked" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, _) = send_json(
        &h.app,
        "DELETE",
        &format!("/api/v1/users/{bob_id}"),
        Some(&alice_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Self-service PATCH validation: invalid username, invalid avatar_color, duplicate username, empty string avatar_color reset
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&alice_token),
        Some(json!({ "username": "   " })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_USERNAME");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&alice_token),
        Some(json!({ "avatar_color": "#12345" })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "INVALID_AVATAR_COLOR");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&alice_token),
        Some(json!({ "username": "bob" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["code"], "USERNAME_TAKEN");

    // Empty string avatar_color clears avatar_color to None; live rename updates AuthUserTracker without invalidating token_version
    let (status, renamed) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/me",
        Some(&alice_token),
        Some(json!({ "username": "Alice Wonder", "avatar_color": "" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(renamed["profile"]["username"], "Alice Wonder");
    assert!(renamed["profile"].get("avatar_color").is_none());

    // Admin PATCH validation: conflicting pin flags, duplicate username, and missing user 404
    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{bob_id}"),
        Some(&h.admin_token),
        Some(json!({ "pin": "1111", "clear_pin": true })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(err["code"], "CONFLICTING_PIN_ACTION");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{bob_id}"),
        Some(&h.admin_token),
        Some(json!({ "username": "alice wonder" })),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(err["code"], "USERNAME_TAKEN");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        "/api/v1/users/non-existent-id",
        Some(&h.admin_token),
        Some(json!({ "username": "Nobody" })),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(err["code"], "NOT_FOUND");

    let (status, err) = send_json(
        &h.app,
        "DELETE",
        "/api/v1/users/non-existent-id",
        Some(&h.admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(err["code"], "NOT_FOUND");
}

#[tokio::test]
async fn test_synthetic_auth_me_fallback_and_outer_seeded_tracker_precedence() {
    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let jwt = JwtService::new("super-secret-key-that-is-at-least-32-bytes-long", 3600);
    let rate_limiter = RateLimiter::new(5, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));

    // 1. Empty DB router: synthetic user falls back to has_pin: true, avatar_color: None on GET /api/v1/auth/me
    let empty_app = create_router_with_layout(
        user_repo.clone(),
        playback_repo.clone(),
        media_repo.clone(),
        lib_repo.clone(),
        jwt.clone(),
        rate_limiter.clone(),
        session_registry.clone(),
        layout_registry.clone(),
        widget_resolver.clone(),
    );

    let synth_user = User {
        id: "synth-1".to_string(),
        username: "SynthUser".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let synth_token = jwt.generate_token(&synth_user).unwrap();
    let (status, me) = send_json(
        &empty_app,
        "GET",
        "/api/v1/auth/me",
        Some(&synth_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me["id"], "synth-1");
    assert_eq!(me["username"], "SynthUser");
    assert_eq!(me["has_pin"], true);
    assert!(me.get("avatar_color").is_none());

    // 2. Outer pre-seeded UserAuthTracker (like main.rs) takes precedence over router fallback tracker
    let admin = User {
        id: "admin-seeded".to_string(),
        username: "SeededAdmin".to_string(),
        pin_hash: hash_pin("1234").unwrap(),
        role: UserRole::Admin,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create_strict(&admin).await.unwrap();
    let outer_tracker = kadr_server::auth::UserAuthTracker::seeded(std::slice::from_ref(&admin));
    let seeded_app = create_router_with_layout(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt.clone(),
        rate_limiter,
        session_registry,
        layout_registry,
        widget_resolver,
    )
    .layer(axum::Extension(outer_tracker.clone()));

    let admin_token = jwt.generate_token(&admin).unwrap();
    let (status, _) = send_json(
        &seeded_app,
        "GET",
        "/api/v1/auth/me",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    // Revoking on outer_tracker immediately revokes requests on seeded_app
    outer_tracker.revoke(&admin.id);
    let (status, _) = send_json(
        &seeded_app,
        "GET",
        "/api/v1/auth/me",
        Some(&admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_pinless_standard_login_does_not_reset_admin_pin_rate_limiter() {
    let h = setup_harness().await;

    let (status, kids_created) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({ "username": "Kids", "role": "standard" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let kids_id = kids_created["id"].as_str().unwrap().to_string();

    let peer: SocketAddr = "203.0.113.88:6000".parse().unwrap();

    // 1. Send max_attempts - 1 (4) failed Admin PIN guesses from `peer`
    for _ in 0..4 {
        let mut req = Request::builder()
            .method("POST")
            .uri("/api/v1/auth/pin")
            .header("content-type", "application/json")
            .body(Body::from(
                json!({ "user_id": h.admin_id, "pin": "0000" }).to_string(),
            ))
            .unwrap();
        req.extensions_mut().insert(ConnectInfo(peer));
        let res = h.app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // 2. Interleave 1 successful PIN-less Standard login from the same `peer`
    let mut pinless_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/pin")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "user_id": kids_id, "pin": "" }).to_string(),
        ))
        .unwrap();
    pinless_req.extensions_mut().insert(ConnectInfo(peer));
    let pinless_res = h.app.clone().oneshot(pinless_req).await.unwrap();
    assert_eq!(pinless_res.status(), StatusCode::OK);

    // 3. Send 1 more failed Admin PIN guess (5th total failure)
    let mut fifth_fail_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/pin")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "user_id": h.admin_id, "pin": "0000" }).to_string(),
        ))
        .unwrap();
    fifth_fail_req.extensions_mut().insert(ConnectInfo(peer));
    let fifth_fail_res = h.app.clone().oneshot(fifth_fail_req).await.unwrap();
    assert_eq!(fifth_fail_res.status(), StatusCode::UNAUTHORIZED);

    // 4. Subsequent attempt from `peer` MUST be locked out with 429 RATE_LIMITED
    let mut locked_req = Request::builder()
        .method("POST")
        .uri("/api/v1/auth/pin")
        .header("content-type", "application/json")
        .body(Body::from(
            json!({ "user_id": h.admin_id, "pin": "1234" }).to_string(),
        ))
        .unwrap();
    locked_req.extensions_mut().insert(ConnectInfo(peer));
    let locked_res = h.app.clone().oneshot(locked_req).await.unwrap();
    assert_eq!(locked_res.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(locked_res.headers().get("Retry-After").is_some());
    let locked_bytes = to_bytes(locked_res.into_body(), 1024 * 16).await.unwrap();
    let locked_json: Value = serde_json::from_slice(&locked_bytes).unwrap();
    assert_eq!(locked_json["code"], "RATE_LIMITED");
}

#[tokio::test]
async fn test_admin_user_library_rbac_endpoints_live_session_and_library_prune() {
    let h = setup_harness().await;

    for (id, name) in [
        ("lib-kids", "Kids Cartoons"),
        ("lib-movies", "Movies"),
        ("lib-temp", "Temporary Library"),
    ] {
        h.lib_repo
            .insert(&Library {
                id: id.to_string(),
                name: name.to_string(),
                path: PathBuf::from(format!("/{id}")),
                paths: vec![PathBuf::from(format!("/{id}"))],
                media_type: MediaType::Movie,
                is_private: false,
                pin_hash: None,
                created_at: 1_700_000_000,
            })
            .await
            .unwrap();
    }

    // 1. POST /api/v1/users with Standard + Selected + allowed_library_ids returns 201 AdminUserView
    let (status, kids_created) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({
            "username": "Kids",
            "role": "standard",
            "library_access_mode": "selected",
            "allowed_library_ids": ["lib-temp", "lib-kids", "lib-kids"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {kids_created}");
    let kids_id = kids_created["id"].as_str().unwrap().to_string();
    assert_eq!(kids_created["library_access_mode"], "selected");
    assert_eq!(
        kids_created["allowed_library_ids"],
        json!(["lib-kids", "lib-temp"])
    );
    assert!(kids_created["created_at"].as_i64().is_some());

    // Log in as Kids -> AuthResponse.user includes library_access_mode and sorted allowed_library_ids
    let (status, kids_login) = send_json(
        &h.app,
        "POST",
        "/api/v1/auth/pin",
        None,
        Some(json!({ "user_id": kids_id })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {kids_login}");
    let kids_token = kids_login["token"].as_str().unwrap().to_string();
    assert_eq!(kids_login["user"]["library_access_mode"], "selected");
    assert_eq!(
        kids_login["user"]["allowed_library_ids"],
        json!(["lib-kids", "lib-temp"])
    );

    // 2. GET /api/v1/users requires Admin (401 unauth, 403 Standard, 200 AdminUserView[] for Admin)
    let (status, _) = send_json(&h.app, "GET", "/api/v1/users", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let (status, _) = send_json(&h.app, "GET", "/api/v1/users", Some(&kids_token), None).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    let (status, admin_users) =
        send_json(&h.app, "GET", "/api/v1/users", Some(&h.admin_token), None).await;
    assert_eq!(status, StatusCode::OK, "body: {admin_users}");
    let users_arr = admin_users.as_array().unwrap();
    assert_eq!(users_arr.len(), 2);

    let admin_view = users_arr.iter().find(|u| u["id"] == h.admin_id).unwrap();
    assert_eq!(admin_view["library_access_mode"], "all");
    assert_eq!(admin_view["allowed_library_ids"], json!([]));
    assert!(admin_view["created_at"].as_i64().is_some());

    let kids_view = users_arr.iter().find(|u| u["id"] == kids_id).unwrap();
    assert_eq!(kids_view["library_access_mode"], "selected");
    assert_eq!(
        kids_view["allowed_library_ids"],
        json!(["lib-kids", "lib-temp"])
    );

    // Public GET /api/v1/users/profiles omits library_access_mode and allowed_library_ids
    let (status, public_profiles) =
        send_json(&h.app, "GET", "/api/v1/users/profiles", None, None).await;
    assert_eq!(status, StatusCode::OK);
    for card in public_profiles.as_array().unwrap() {
        assert!(card.get("library_access_mode").is_none());
        assert!(card.get("allowed_library_ids").is_none());
    }

    // 3. Error codes: ADMIN_CANNOT_BE_RESTRICTED and UNKNOWN_LIBRARY on POST and PATCH
    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({
            "username": "RestrictedAdmin",
            "pin": "1234",
            "role": "admin",
            "library_access_mode": "selected",
            "allowed_library_ids": ["lib-kids"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {err}");
    assert_eq!(err["code"], "ADMIN_CANNOT_BE_RESTRICTED");

    let (status, err) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({
            "username": "BadLibUser",
            "role": "standard",
            "library_access_mode": "selected",
            "allowed_library_ids": ["lib-does-not-exist"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {err}");
    assert_eq!(err["code"], "UNKNOWN_LIBRARY");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{}", h.admin_id),
        Some(&h.admin_token),
        Some(json!({
            "library_access_mode": "selected",
            "allowed_library_ids": ["lib-kids"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {err}");
    assert_eq!(err["code"], "ADMIN_CANNOT_BE_RESTRICTED");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{}", h.admin_id),
        Some(&h.admin_token),
        Some(json!({ "allowed_library_ids": ["lib-kids"] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {err}");
    assert_eq!(err["code"], "ADMIN_CANNOT_BE_RESTRICTED");

    let (status, err) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({ "allowed_library_ids": ["lib-missing"] })),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "body: {err}");
    assert_eq!(err["code"], "UNKNOWN_LIBRARY");

    // 4. Omitting library_access_mode while passing allowed_library_ids defaults to Selected on POST & PATCH
    let (status, teen_created) = send_json(
        &h.app,
        "POST",
        "/api/v1/users",
        Some(&h.admin_token),
        Some(json!({
            "username": "Teen",
            "role": "standard",
            "allowed_library_ids": ["lib-movies"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "body: {teen_created}");
    let teen_id = teen_created["id"].as_str().unwrap().to_string();
    assert_eq!(teen_created["library_access_mode"], "selected");
    assert_eq!(teen_created["allowed_library_ids"], json!(["lib-movies"]));

    let (status, teen_all) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{teen_id}"),
        Some(&h.admin_token),
        Some(json!({ "library_access_mode": "all" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(teen_all["profile"]["library_access_mode"], "all");
    assert_eq!(teen_all["profile"]["allowed_library_ids"], json!([]));

    let (status, teen_reselected) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{teen_id}"),
        Some(&h.admin_token),
        Some(json!({ "allowed_library_ids": ["lib-kids"] })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        teen_reselected["profile"]["library_access_mode"],
        "selected"
    );
    assert_eq!(
        teen_reselected["profile"]["allowed_library_ids"],
        json!(["lib-kids"])
    );

    // 5. GET /api/v1/auth/me reflects Kids's Selected allowlist and updates live after Admin PATCH
    //    WITHOUT invalidating Kids's existing JWT!
    let (status, me_before) =
        send_json(&h.app, "GET", "/api/v1/auth/me", Some(&kids_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me_before["library_access_mode"], "selected");
    assert_eq!(
        me_before["allowed_library_ids"],
        json!(["lib-kids", "lib-temp"])
    );

    let (status, patched_kids) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({
            "library_access_mode": "selected",
            "allowed_library_ids": ["lib-movies", "lib-kids", "lib-temp"]
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body: {patched_kids}");
    assert_eq!(
        patched_kids["profile"]["allowed_library_ids"],
        json!(["lib-kids", "lib-movies", "lib-temp"])
    );

    let (status, me_after) =
        send_json(&h.app, "GET", "/api/v1/auth/me", Some(&kids_token), None).await;
    assert_eq!(status, StatusCode::OK, "body: {me_after}");
    assert_eq!(me_after["library_access_mode"], "selected");
    assert_eq!(
        me_after["allowed_library_ids"],
        json!(["lib-kids", "lib-movies", "lib-temp"])
    );

    // 6. DELETE /api/v1/libraries/{id} prunes deleted library from SQLite and live tracker
    let outer_tracker =
        kadr_server::auth::UserAuthTracker::seeded(&h.user_repo.list_all().await.unwrap());
    let seeded_app = h.app.clone().layer(axum::Extension(outer_tracker.clone()));
    let jwt = JwtService::new("super-secret-key-that-is-at-least-32-bytes-long", 3600);
    let kids_claims = jwt.verify_token(&kids_token).unwrap();
    assert_eq!(
        outer_tracker
            .validate_or_hydrate(&kids_claims, None)
            .await
            .unwrap()
            .sorted_allowed_library_ids(),
        vec!["lib-kids", "lib-movies", "lib-temp"]
    );

    let (status, _) = send_json(
        &seeded_app,
        "DELETE",
        "/api/v1/libraries/lib-temp",
        Some(&h.admin_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);

    assert_eq!(
        outer_tracker
            .validate_or_hydrate(&kids_claims, None)
            .await
            .unwrap()
            .sorted_allowed_library_ids(),
        vec!["lib-kids", "lib-movies"]
    );

    let (status, me_after_del) = send_json(
        &seeded_app,
        "GET",
        "/api/v1/auth/me",
        Some(&kids_token),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        me_after_del["allowed_library_ids"],
        json!(["lib-kids", "lib-movies"])
    );

    // 7. Lifting Kids back to "all" keeps JWT valid and omits empty allowed_library_ids on AuthUserSummary
    let (status, _) = send_json(
        &h.app,
        "PATCH",
        &format!("/api/v1/users/{kids_id}"),
        Some(&h.admin_token),
        Some(json!({ "library_access_mode": "all" })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (status, me_all) =
        send_json(&h.app, "GET", "/api/v1/auth/me", Some(&kids_token), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(me_all["library_access_mode"], "all");
    assert!(me_all.get("allowed_library_ids").is_none());
}
