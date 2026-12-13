use axum::{
    body::Body,
    extract::Extension,
    http::{Request, StatusCode},
    routing::get,
    Router,
};
use kadr_core::models::{User, UserRole};
use kadr_server::auth::jwt::{AuthUser, JwtService, RequireAdmin};
use tower::ServiceExt;

#[test]
fn test_jwt_encode_and_decode() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);
    let user = User {
        id: "u1".to_string(),
        username: "boody".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: None,
        token_version: 2,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };

    let token = service.generate_token(&user).unwrap();
    let claims = service.verify_token(&token).unwrap();

    assert_eq!(claims.sub, "u1");
    assert_eq!(claims.username, "boody");
    assert_eq!(claims.role, UserRole::Admin);
    assert_eq!(claims.token_version, 2);
}

#[test]
fn test_jwt_invalid_signature() {
    let service1 = JwtService::new("key-one-that-is-at-least-32-bytes-long", 3600);
    let service2 = JwtService::new("key-two-that-is-at-least-32-bytes-long", 3600);
    let user = User {
        id: "u1".to_string(),
        username: "boody".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };

    let token = service1.generate_token(&user).unwrap();
    assert!(service2.verify_token(&token).is_err());
}

#[tokio::test]
async fn test_auth_user_extractor_bearer_header() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);
    let user = User {
        id: "u1".to_string(),
        username: "boody".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let token = service.generate_token(&user).unwrap();

    let app = Router::new()
        .route(
            "/protected",
            get(|user: AuthUser| async move { format!("hello {}", user.username) }),
        )
        .layer(Extension(service));

    let req = Request::builder()
        .uri("/protected")
        .header("Authorization", format!("Bearer {}", token))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_auth_user_extractor_query_param() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);
    let user = User {
        id: "u2".to_string(),
        username: "streamer".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let token = service.generate_token(&user).unwrap();

    let app = Router::new()
        .route(
            "/stream",
            get(|user: AuthUser| async move { format!("stream for {}", user.id) }),
        )
        .layer(Extension(service));

    let req = Request::builder()
        .uri(format!("/stream?token={}", token))
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_auth_user_extractor_missing_token() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);

    let app = Router::new()
        .route("/protected", get(|_user: AuthUser| async { "ok" }))
        .layer(Extension(service));

    let req = Request::builder()
        .uri("/protected")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_auth_user_extractor_invalid_token() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);

    let app = Router::new()
        .route("/protected", get(|_user: AuthUser| async { "ok" }))
        .layer(Extension(service));

    let req = Request::builder()
        .uri("/protected")
        .header("Authorization", "Bearer invalid-token-string")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_require_admin_extractor() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);
    let admin_user = User {
        id: "admin-1".to_string(),
        username: "admin".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let standard_user = User {
        id: "std-1".to_string(),
        username: "standard".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };

    let admin_token = service.generate_token(&admin_user).unwrap();
    let standard_token = service.generate_token(&standard_user).unwrap();

    let app =
        Router::new()
            .route(
                "/admin",
                get(|RequireAdmin(user): RequireAdmin| async move {
                    format!("admin {}", user.username)
                }),
            )
            .layer(Extension(service));

    // Admin should succeed
    let req = Request::builder()
        .uri("/admin")
        .header("Authorization", format!("Bearer {}", admin_token))
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);

    // Standard user should be forbidden (403)
    let req = Request::builder()
        .uri("/admin")
        .header("Authorization", format!("Bearer {}", standard_token))
        .body(Body::empty())
        .unwrap();
    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
}

#[test]
fn test_jwt_expired_token() {
    use jsonwebtoken::{encode, EncodingKey, Header};
    use kadr_core::models::AuthClaims;

    let secret = "my-secret-key-that-is-at-least-32-bytes-long";
    let service = JwtService::new(secret, 3600);

    // Create a token expired in 1970
    let claims = AuthClaims {
        sub: "u1".to_string(),
        username: "boody".to_string(),
        role: UserRole::Admin,
        exp: 10,
        iat: 0,
        token_version: 0,
    };
    let expired_token = encode(
        &Header::default(),
        &claims,
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .unwrap();

    let result = service.verify_token(&expired_token);
    assert!(result.is_err());
}

#[tokio::test]
async fn test_auth_user_extractor_missing_jwt_service() {
    // App WITHOUT .layer(Extension(service))
    let app = Router::new().route("/protected", get(|_user: AuthUser| async { "ok" }));

    let req = Request::builder()
        .uri("/protected")
        .header("Authorization", "Bearer some-token")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn test_auth_user_extractor_query_param_with_non_bearer_header() {
    let service = JwtService::new("my-secret-key-that-is-at-least-32-bytes-long", 3600);
    let user = User {
        id: "u3".to_string(),
        username: "streamer3".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 1000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let token = service.generate_token(&user).unwrap();

    let app = Router::new()
        .route(
            "/stream",
            get(|user: AuthUser| async move { user.username }),
        )
        .layer(Extension(service));

    // Request has non-Bearer auth header AND valid query token
    let req = Request::builder()
        .uri(format!("/stream?token={}", token))
        .header("Authorization", "Basic dXNlcjpwYXNz")
        .body(Body::empty())
        .unwrap();

    let response = app.oneshot(req).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
}

#[tokio::test]
async fn test_seeded_user_auth_tracker_revokes_stale_token_and_deleted_user() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::get,
        Extension, Router,
    };
    use kadr_core::models::{User, UserRole};
    use kadr_server::auth::{AuthUser, JwtService, UserAuthTracker};
    use tower::ServiceExt;

    let jwt = JwtService::new("secret-key-at-least-32-bytes-long!!", 3600);
    let mut alice = User {
        id: "u-alice".to_string(),
        username: "Alice".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };

    let tracker = UserAuthTracker::seeded(std::slice::from_ref(&alice));
    let token_v0 = jwt.generate_token(&alice).unwrap();

    let app = Router::new()
        .route(
            "/whoami",
            get(|u: AuthUser| async move { format!("{}:{:?}", u.username, u.role) }),
        )
        .layer(Extension(jwt.clone()))
        .layer(Extension(tracker.clone()));

    // Valid v0 token succeeds and returns seeded username + role
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let body = to_bytes(res.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"Alice:Standard");

    // Live username and role update without token_version bump reflects immediately
    alice.username = "Alice Renamed".to_string();
    alice.role = UserRole::Admin;
    tracker.upsert(&alice);
    let res_live = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_live.status(), StatusCode::OK);
    let live_body = to_bytes(res_live.into_body(), 1024).await.unwrap();
    assert_eq!(&live_body[..], b"Alice Renamed:Admin");

    // Unknown user ID in seeded tracker immediately 401s
    let ghost = User {
        id: "u-ghost".to_string(),
        username: "Ghost".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let ghost_token = jwt.generate_token(&ghost).unwrap();
    let res_unknown = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", ghost_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_unknown.status(), StatusCode::UNAUTHORIZED);

    // Bump token_version to 1 (e.g. PIN rotated): old v0 token immediately 401s
    alice.token_version = 1;
    tracker.upsert(&alice);
    let res_stale = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_stale.status(), StatusCode::UNAUTHORIZED);

    // Fresh v1 token succeeds until user is revoked (deleted)
    let token_v1 = jwt.generate_token(&alice).unwrap();
    let res_v1_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v1))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_v1_ok.status(), StatusCode::OK);

    tracker.revoke("u-alice");
    let res_deleted = app
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v1))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_deleted.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_unseeded_user_auth_tracker_hydrates_from_db_and_allows_synthetic_empty_db() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::get,
        Extension, Router,
    };
    use kadr_core::models::{User, UserRole};
    use kadr_server::auth::{AuthUser, JwtService, UserAuthTracker};
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::UserRepository;
    use tower::ServiceExt;

    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();
    let user_repo = UserRepository::new(pool);

    let jwt = JwtService::new("secret-key-at-least-32-bytes-long!!", 3600);
    let tracker = UserAuthTracker::new();

    let app = Router::new()
        .route(
            "/whoami",
            get(|u: AuthUser| async move { format!("{}:{:?}", u.username, u.role) }),
        )
        .layer(Extension(jwt.clone()))
        .layer(Extension(tracker.clone()))
        .layer(Extension(user_repo.clone()));

    // 1. When UserRepository has 0 rows, synthetic tokens are allowed
    let synth = User {
        id: "u-synth".to_string(),
        username: "Synthetic".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let synth_token = jwt.generate_token(&synth).unwrap();
    let res_synth = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", synth_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_synth.status(), StatusCode::OK);
    let synth_body = to_bytes(res_synth.into_body(), 1024).await.unwrap();
    assert_eq!(&synth_body[..], b"Synthetic:Standard");

    // 2. Once DB users exist, unseeded tracker lazily hydrates from UserRepository
    let stale_bob_claims_user = User {
        id: "u-bob".to_string(),
        username: "Bob Old".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 200,
        avatar_color: None,
        token_version: 1,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let bob_stale_token = jwt.generate_token(&stale_bob_claims_user).unwrap();

    let db_bob = User {
        id: "u-bob".to_string(),
        username: "Bob Hydrated".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Admin,
        created_at: 200,
        avatar_color: None,
        token_version: 2,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create(&db_bob).await.unwrap();

    // Stale token_version (1 != 2) is rejected after lazy hydration
    let res_bob_stale = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", bob_stale_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_bob_stale.status(), StatusCode::UNAUTHORIZED);

    // Matching token_version (2 == 2) succeeds with DB-hydrated username and role
    let valid_bob_claims_user = User {
        token_version: 2,
        ..stale_bob_claims_user
    };
    let bob_valid_token = jwt.generate_token(&valid_bob_claims_user).unwrap();
    let res_bob_ok = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", bob_valid_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_bob_ok.status(), StatusCode::OK);
    let bob_body = to_bytes(res_bob_ok.into_body(), 1024).await.unwrap();
    assert_eq!(&bob_body[..], b"Bob Hydrated:Admin");

    // Unknown user when DB has >0 rows is rejected and revoked in tracker
    let res_synth_now_rejected = app
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", synth_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_synth_now_rejected.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_user_cache_eviction_in_layout_and_session_registries() {
    use kadr_core::ast::{ScreenId, ScreenLayout, TargetDevice};
    use kadr_core::models::PlaybackSession;
    use kadr_server::layout::LayoutRegistry;
    use kadr_server::playback::SessionRegistry;

    // 1. LayoutRegistry::remove_user_overrides evicts all target_device slots for deleted user
    //    while preserving global overrides and other users' overrides.
    let layout_reg = LayoutRegistry::new();
    layout_reg.set_scoped_override(
        ScreenId::Home,
        Some("u-deleted".to_string()),
        TargetDevice::Web,
        ScreenLayout::new(ScreenId::Home, "Deleted Web Home", vec![]),
    );
    layout_reg.set_scoped_override(
        ScreenId::Home,
        Some("u-deleted".to_string()),
        TargetDevice::All,
        ScreenLayout::new(ScreenId::Home, "Deleted All Home", vec![]),
    );
    layout_reg.set_scoped_override(
        ScreenId::Movies,
        Some("u-deleted".to_string()),
        TargetDevice::Tv,
        ScreenLayout::new(ScreenId::Movies, "Deleted TV Movies", vec![]),
    );
    layout_reg.set_scoped_override(
        ScreenId::Home,
        Some("u-other".to_string()),
        TargetDevice::Web,
        ScreenLayout::new(ScreenId::Home, "Other Web Home", vec![]),
    );
    layout_reg.set_scoped_override(
        ScreenId::Home,
        None,
        TargetDevice::Web,
        ScreenLayout::new(ScreenId::Home, "Global Web Home", vec![]),
    );

    let removed_overrides = layout_reg.remove_user_overrides("u-deleted");
    assert_eq!(removed_overrides, 3);
    assert_eq!(layout_reg.remove_user_overrides("u-deleted"), 0);

    // Deleted user falls back to Global Web Home on Web, and baseline Movies on TV
    let resolved_deleted_home = layout_reg
        .resolve_scoped_screen(&ScreenId::Home, Some("u-deleted"), TargetDevice::Web)
        .unwrap();
    assert_eq!(resolved_deleted_home.title, "Global Web Home");
    assert_eq!(resolved_deleted_home.resolved_scope.unwrap().user_id, None);

    let resolved_deleted_movies = layout_reg
        .resolve_scoped_screen(&ScreenId::Movies, Some("u-deleted"), TargetDevice::Tv)
        .unwrap();
    assert_eq!(resolved_deleted_movies.title, "Movies");

    // Other user's override remains intact
    let resolved_other_home = layout_reg
        .resolve_scoped_screen(&ScreenId::Home, Some("u-other"), TargetDevice::Web)
        .unwrap();
    assert_eq!(resolved_other_home.title, "Other Web Home");

    // 2. SessionRegistry::remove_by_user purges only that user's playback sessions
    let session_reg = SessionRegistry::new();
    session_reg
        .insert(PlaybackSession {
            session_id: "sess-del-1".to_string(),
            user_id: "u-deleted".to_string(),
            media_item_id: 1,
            duration_seconds: 1200,
            current_position_seconds: 120,
            started_at: 1000,
            last_heartbeat_at: 1010,
        })
        .await;
    session_reg
        .insert_live(
            PlaybackSession {
                session_id: "sess-del-2".to_string(),
                user_id: "u-deleted".to_string(),
                media_item_id: 2,
                duration_seconds: 0,
                current_position_seconds: 30,
                started_at: 1005,
                last_heartbeat_at: 1015,
            },
            true,
        )
        .await;
    session_reg
        .insert(PlaybackSession {
            session_id: "sess-keep-1".to_string(),
            user_id: "u-other".to_string(),
            media_item_id: 1,
            duration_seconds: 1200,
            current_position_seconds: 600,
            started_at: 1000,
            last_heartbeat_at: 1020,
        })
        .await;

    let removed_sessions = session_reg.remove_by_user("u-deleted").await;
    assert_eq!(removed_sessions, 2);
    assert_eq!(session_reg.remove_by_user("u-deleted").await, 0);
    assert!(session_reg.get("sess-del-1").await.is_none());
    assert!(session_reg.get("sess-del-2").await.is_none());
    assert!(session_reg.get("sess-keep-1").await.is_some());
    assert_eq!(session_reg.len().await, 1);
}

#[tokio::test]
async fn test_user_auth_tracker_upsert_is_monotonic_and_does_not_unrevoke_deleted_user() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::{get, post},
        Extension, Router,
    };
    use kadr_core::models::{User, UserRole};
    use kadr_server::api::auth_routes::profile_pin_auth;
    use kadr_server::auth::pin::hash_pin;
    use kadr_server::auth::rate_limiter::RateLimiter;
    use kadr_server::auth::{AuthUser, JwtService, UserAuthTracker};
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::UserRepository;
    use tower::ServiceExt;

    let jwt = JwtService::new("secret-key-at-least-32-bytes-long!!", 3600);
    let pin_hash = hash_pin("1234").unwrap();

    let v1_user = User {
        id: "u-race".to_string(),
        username: "Racer V1".to_string(),
        pin_hash: pin_hash.clone(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 1,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let v2_user = User {
        username: "Racer V2".to_string(),
        token_version: 2,
        ..v1_user.clone()
    };

    let tracker = UserAuthTracker::seeded(std::slice::from_ref(&v1_user));
    let token_v1 = jwt.generate_token(&v1_user).unwrap();
    let token_v2 = jwt.generate_token(&v2_user).unwrap();

    let app = Router::new()
        .route(
            "/whoami",
            get(|u: AuthUser| async move { format!("{}:{:?}", u.username, u.role) }),
        )
        .layer(Extension(jwt.clone()))
        .layer(Extension(tracker.clone()));

    // 1. Monotonic token_version: v2 followed by out-of-order v1 returns false and preserves v2
    assert!(tracker.upsert(&v2_user));
    assert!(!tracker.upsert(&v1_user));

    let res_v1 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v1))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_v1.status(), StatusCode::UNAUTHORIZED);

    let res_v2 = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v2))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_v2.status(), StatusCode::OK);
    let v2_body = to_bytes(res_v2.into_body(), 1024).await.unwrap();
    assert_eq!(&v2_body[..], b"Racer V2:Standard");

    // 2. Non-resurrecting revoke: upsert after revoke returns false and keeps user revoked (401)
    tracker.revoke(&v2_user.id);
    assert!(!tracker.upsert(&v2_user));
    let v3_user = User {
        token_version: 3,
        ..v2_user.clone()
    };
    assert!(!tracker.upsert(&v3_user));

    let res_revoked = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v2))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_revoked.status(), StatusCode::UNAUTHORIZED);

    // Explicit register_created clears revoked_ids when creating a user profile
    tracker.register_created(&v2_user);
    let res_recreated = app
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v2))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_recreated.status(), StatusCode::OK);

    // 3. profile_pin_auth rejects stale/revoked logins on both PIN and PIN-less paths
    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();
    let user_repo = UserRepository::new(pool);

    let pinless_v0 = User {
        id: "u-pinless".to_string(),
        username: "Pinless".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let pinned_v0 = User {
        id: "u-pinned".to_string(),
        username: "Pinned".to_string(),
        pin_hash,
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create(&pinless_v0).await.unwrap();
    user_repo.create(&pinned_v0).await.unwrap();

    // Simulate concurrent deletion of pinless_v0 and concurrent token_version bump of pinned_v0
    let login_tracker = UserAuthTracker::seeded(&[
        pinless_v0.clone(),
        User {
            token_version: 1,
            ..pinned_v0.clone()
        },
    ]);
    login_tracker.revoke(&pinless_v0.id);

    let auth_app = Router::new()
        .route("/api/v1/auth/pin", post(profile_pin_auth))
        .layer(Extension(user_repo))
        .layer(Extension(jwt))
        .layer(Extension(RateLimiter::new(
            10,
            std::time::Duration::from_secs(60),
            std::time::Duration::from_secs(60),
        )))
        .layer(Extension(login_tracker));

    let res_pinless = auth_app
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/pin")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"user_id":"u-pinless","pin":""}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_pinless.status(), StatusCode::UNAUTHORIZED);
    let pinless_err: serde_json::Value =
        serde_json::from_slice(&to_bytes(res_pinless.into_body(), 2048).await.unwrap()).unwrap();
    assert_eq!(pinless_err["code"], "SESSION_SUPERSEDED");

    let res_pinned = auth_app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/auth/pin")
                .header("content-type", "application/json")
                .body(Body::from(r#"{"user_id":"u-pinned","pin":"1234"}"#))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_pinned.status(), StatusCode::UNAUTHORIZED);
    let pinned_err: serde_json::Value =
        serde_json::from_slice(&to_bytes(res_pinned.into_body(), 2048).await.unwrap()).unwrap();
    assert_eq!(pinned_err["code"], "SESSION_SUPERSEDED");
}

#[tokio::test]
async fn test_tracker_hydrates_library_rbac_updates_live_and_prunes_deleted_library() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::get,
        Extension, Json, Router,
    };
    use kadr_core::models::{Library, LibraryAccessMode, MediaType, User, UserRole};
    use kadr_server::auth::{AuthUser, JwtService, UserAuthTracker};
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::{LibraryRepository, UserRepository};
    use std::path::PathBuf;
    use tower::ServiceExt;

    let pool = create_in_memory_pool().unwrap();
    initialize_database(&pool).await.unwrap();
    let lib_repo = LibraryRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());

    for id in ["lib-kids", "lib-family", "lib-old"] {
        lib_repo
            .insert(&Library {
                id: id.to_string(),
                name: id.to_string(),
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

    let mut kids = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string(), "lib-old".to_string()],
    };
    user_repo.create_strict(&kids).await.unwrap();

    let jwt = JwtService::new("secret-key-at-least-32-bytes-long!!", 3600);
    let kids_token = jwt.generate_token(&kids).unwrap();
    let tracker = UserAuthTracker::new();

    let inspect_handler = |u: AuthUser| async move {
        Json(serde_json::json!({
            "mode": u.library_access_mode,
            "allowed": u.sorted_allowed_library_ids(),
            "can_kids": u.can_access_library("lib-kids"),
            "can_family": u.can_access_library("lib-family"),
            "can_old": u.can_access_library("lib-old"),
        }))
    };

    let app_with_db = Router::new()
        .route("/inspect", get(inspect_handler))
        .layer(Extension(jwt.clone()))
        .layer(Extension(tracker.clone()))
        .layer(Extension(user_repo));

    // 1. First request lazily hydrates Selected + allowed_library_ids into UserAuthTracker
    let res1 = app_with_db
        .oneshot(
            Request::builder()
                .uri("/inspect")
                .header("authorization", format!("Bearer {kids_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res1.status(), StatusCode::OK);
    let body1: serde_json::Value =
        serde_json::from_slice(&to_bytes(res1.into_body(), 2048).await.unwrap()).unwrap();
    assert_eq!(body1["mode"], "selected");
    assert_eq!(body1["allowed"], serde_json::json!(["lib-kids", "lib-old"]));
    assert_eq!(body1["can_kids"], true);
    assert_eq!(body1["can_family"], false);
    assert_eq!(body1["can_old"], true);

    // 2. Subsequent requests serve directly from in-memory tracker with ZERO DB queries
    //    (app_cached does not even mount UserRepository)
    let app_cached = Router::new()
        .route("/inspect", get(inspect_handler))
        .layer(Extension(jwt.clone()))
        .layer(Extension(tracker.clone()));

    let res2 = app_cached
        .clone()
        .oneshot(
            Request::builder()
                .uri("/inspect")
                .header("authorization", format!("Bearer {kids_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res2.status(), StatusCode::OK);
    let body2: serde_json::Value =
        serde_json::from_slice(&to_bytes(res2.into_body(), 2048).await.unwrap()).unwrap();
    assert_eq!(body2["mode"], "selected");
    assert_eq!(body2["allowed"], serde_json::json!(["lib-kids", "lib-old"]));

    // 3. tracker.upsert(&updated_user) updates allowed_library_ids live while keeping token_version == 0
    kids.allowed_library_ids = vec![
        "lib-family".to_string(),
        "lib-kids".to_string(),
        "lib-old".to_string(),
    ];
    assert!(tracker.upsert(&kids));

    let res3 = app_cached
        .clone()
        .oneshot(
            Request::builder()
                .uri("/inspect")
                .header("authorization", format!("Bearer {kids_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res3.status(), StatusCode::OK);
    let body3: serde_json::Value =
        serde_json::from_slice(&to_bytes(res3.into_body(), 2048).await.unwrap()).unwrap();
    assert_eq!(
        body3["allowed"],
        serde_json::json!(["lib-family", "lib-kids", "lib-old"])
    );
    assert_eq!(body3["can_family"], true);

    // 4. tracker.prune_deleted_library("lib-old") immediately drops "lib-old" from Selected snapshots
    tracker.prune_deleted_library("lib-old");

    let res4 = app_cached
        .oneshot(
            Request::builder()
                .uri("/inspect")
                .header("authorization", format!("Bearer {kids_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res4.status(), StatusCode::OK);
    let body4: serde_json::Value =
        serde_json::from_slice(&to_bytes(res4.into_body(), 2048).await.unwrap()).unwrap();
    assert_eq!(
        body4["allowed"],
        serde_json::json!(["lib-family", "lib-kids"])
    );
    assert_eq!(body4["can_old"], false);
}

#[tokio::test]
async fn test_auth_user_envelope_and_access_guard_precedence() {
    use axum::{body::to_bytes, http::StatusCode, response::IntoResponse};
    use kadr_core::models::{Library, LibraryAccessMode, MediaType, User, UserRole};
    use kadr_server::api::access_guard::{
        check_optional_user_asset_access, check_user_library_access, LibraryDenial,
    };
    use kadr_server::api::UnlockedLibraries;
    use kadr_server::auth::AuthUser;
    use std::collections::HashSet;
    use std::path::PathBuf;

    let kids_user = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-b".to_string(), "lib-a".to_string()],
    };
    let auth_kids = AuthUser::from_user(&kids_user);
    assert_eq!(auth_kids.library_access_mode, LibraryAccessMode::Selected);
    assert_eq!(
        auth_kids.sorted_allowed_library_ids(),
        vec!["lib-a", "lib-b"]
    );
    assert!(auth_kids.can_access_library("lib-a"));
    assert!(!auth_kids.can_access_library("lib-secret"));

    let unlocked = UnlockedLibraries::new(HashSet::from([
        "lib-a".to_string(),
        "lib-secret".to_string(),
    ]));
    let env = auth_kids.access_envelope(&unlocked);
    assert_eq!(
        env.allowed_library_ids,
        Some(vec!["lib-a".to_string(), "lib-b".to_string()])
    );
    assert!(env.is_library_visible("lib-a", true));
    assert!(!env.is_library_visible("lib-b", true));
    assert!(!env.is_library_visible("lib-secret", true));

    let unrestricted = AuthUser::unrestricted("u-admin", "Admin", UserRole::Admin);
    assert_eq!(unrestricted.library_access_mode, LibraryAccessMode::All);
    assert!(unrestricted.allowed_library_ids.is_none());
    assert!(unrestricted
        .access_envelope(&unlocked)
        .allowed_library_ids
        .is_none());

    let lib_a_priv = Library {
        id: "lib-a".to_string(),
        name: "Allowed Private".to_string(),
        path: PathBuf::from("/a"),
        paths: vec![PathBuf::from("/a")],
        media_type: MediaType::Movie,
        is_private: true,
        pin_hash: Some("hash".to_string()),
        created_at: 0,
    };
    let lib_secret_priv = Library {
        id: "lib-secret".to_string(),
        name: "Disallowed Private".to_string(),
        path: PathBuf::from("/s"),
        paths: vec![PathBuf::from("/s")],
        media_type: MediaType::Movie,
        is_private: true,
        pin_hash: Some("hash".to_string()),
        created_at: 0,
    };

    let empty_unlocked = UnlockedLibraries::default();
    assert_eq!(
        check_user_library_access(&auth_kids, &lib_a_priv, &empty_unlocked),
        Err(LibraryDenial::Locked)
    );
    assert_eq!(
        check_user_library_access(&auth_kids, &lib_a_priv, &unlocked),
        Ok(())
    );
    // Disallowed private library returns Forbidden (NOT Locked) even when unlocked header has token
    assert_eq!(
        check_user_library_access(&auth_kids, &lib_secret_priv, &unlocked),
        Err(LibraryDenial::Forbidden)
    );
    assert_eq!(
        check_optional_user_asset_access(Some(&auth_kids), &lib_secret_priv, &unlocked),
        Err(LibraryDenial::Forbidden)
    );
    assert_eq!(
        check_optional_user_asset_access(None, &lib_secret_priv, &empty_unlocked),
        Err(LibraryDenial::Locked)
    );
    assert_eq!(
        check_optional_user_asset_access(None, &lib_secret_priv, &unlocked),
        Ok(())
    );

    let forbidden_res = LibraryDenial::Forbidden.into_response();
    assert_eq!(forbidden_res.status(), StatusCode::FORBIDDEN);
    let forbidden_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(forbidden_res.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(forbidden_json["code"], "LIBRARY_FORBIDDEN");

    let locked_res = LibraryDenial::Locked.into_response();
    assert_eq!(locked_res.status(), StatusCode::FORBIDDEN);
    let locked_json: serde_json::Value =
        serde_json::from_slice(&to_bytes(locked_res.into_body(), 1024).await.unwrap()).unwrap();
    assert_eq!(locked_json["code"], "LIBRARY_LOCKED");

    let (forbidden_st, forbidden_with_id) =
        LibraryDenial::Forbidden.into_api_error_with_library_id("lib-secret");
    assert_eq!(forbidden_st, StatusCode::FORBIDDEN);
    assert_eq!(forbidden_with_id.0["code"], "LIBRARY_FORBIDDEN");
    assert!(forbidden_with_id.0.get("library_id").is_none());

    let (locked_st, locked_with_id) = LibraryDenial::Locked.into_api_error_with_library_id("lib-a");
    assert_eq!(locked_st, StatusCode::FORBIDDEN);
    assert_eq!(locked_with_id.0["code"], "LIBRARY_LOCKED");
    assert_eq!(locked_with_id.0["library_id"], "lib-a");
}

#[tokio::test]
async fn test_optional_auth_user_extractor_fails_closed_on_invalid_expired_revoked_and_missing_service(
) {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::get,
        Extension, Json, Router,
    };
    use jsonwebtoken::{encode, EncodingKey, Header};
    use kadr_core::models::{AuthClaims, LibraryAccessMode, User, UserRole};
    use kadr_server::auth::{AuthUser, JwtService, UserAuthTracker};
    use tower::ServiceExt;

    let secret = "optional-auth-test-secret-key-at-least-32-bytes!";
    let jwt = JwtService::new(secret, 3600);

    let kids_v0 = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    let valid_token = jwt.generate_token(&kids_v0).unwrap();
    let expired_token = encode(
        &Header::default(),
        &AuthClaims {
            sub: kids_v0.id.clone(),
            username: kids_v0.username.clone(),
            role: kids_v0.role,
            exp: 10,
            iat: 0,
            token_version: 0,
        },
        &EncodingKey::from_secret(secret.as_bytes()),
    )
    .unwrap();

    let tracker = UserAuthTracker::seeded(std::slice::from_ref(&kids_v0));
    let handler = |auth: Option<AuthUser>| async move {
        Json(serde_json::json!({
            "authenticated": auth.is_some(),
            "user_id": auth.as_ref().map(|u| u.id.as_str()),
        }))
    };

    let app = Router::new()
        .route("/asset", get(handler))
        .layer(Extension(jwt))
        .layer(Extension(tracker.clone()));

    // 1. Genuinely unauthenticated requests (no header, empty ?token=, whitespace header) -> Ok(None)
    for req in [
        Request::builder()
            .uri("/asset")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset?unlocked=abc")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset?token=")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset")
            .header("authorization", "   ")
            .body(Body::empty())
            .unwrap(),
    ] {
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(body["authenticated"], false);
    }

    // 2. Valid Bearer & ?token= -> Ok(Some(u))
    for req in [
        Request::builder()
            .uri("/asset")
            .header("authorization", format!("Bearer {valid_token}"))
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri(format!("/asset?token={valid_token}"))
            .body(Body::empty())
            .unwrap(),
    ] {
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::OK);
        let body: serde_json::Value =
            serde_json::from_slice(&to_bytes(res.into_body(), 1024).await.unwrap()).unwrap();
        assert_eq!(body["authenticated"], true);
        assert_eq!(body["user_id"], "u-kids");
    }

    // 3. Malformed header, tampered token, and expired token -> 401 Unauthorized (never Ok(None))
    for req in [
        Request::builder()
            .uri("/asset")
            .header("authorization", "Basic dXNlcjpwYXNz")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset")
            .header("authorization", "Bearer")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset")
            .header("authorization", "Bearer tampered.jwt.value")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset?token=tampered.jwt.value")
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri("/asset")
            .header("authorization", format!("Bearer {expired_token}"))
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri(format!("/asset?token={expired_token}"))
            .body(Body::empty())
            .unwrap(),
    ] {
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // 4. Bumped token_version -> stale token fails closed with 401 on BOTH Bearer and ?token=
    tracker.upsert(&User {
        token_version: 1,
        ..kids_v0.clone()
    });
    for req in [
        Request::builder()
            .uri("/asset")
            .header("authorization", format!("Bearer {valid_token}"))
            .body(Body::empty())
            .unwrap(),
        Request::builder()
            .uri(format!("/asset?token={valid_token}"))
            .body(Body::empty())
            .unwrap(),
    ] {
        let res = app.clone().oneshot(req).await.unwrap();
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
    }

    // 5. Revoked (deleted) user -> 401
    tracker.revoke("u-kids");
    let res_revoked = app
        .oneshot(
            Request::builder()
                .uri(format!("/asset?token={valid_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_revoked.status(), StatusCode::UNAUTHORIZED);

    // 6. Missing JwtService extension when credential is supplied -> 500 Internal Server Error
    let app_no_jwt = Router::new().route("/asset", get(handler));
    let res_no_jwt = app_no_jwt
        .oneshot(
            Request::builder()
                .uri(format!("/asset?token={valid_token}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_no_jwt.status(), StatusCode::INTERNAL_SERVER_ERROR);
}
