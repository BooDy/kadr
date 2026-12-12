use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use http_body_util::BodyExt;
use kadr_core::ast::{QueryMacro, ScreenId, ScreenLayout, WidgetNode, WidgetQueryBinding};
use kadr_core::models::{
    MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole, SERVER_NAME_SETTING_KEY,
};
use kadr_core::subtitles::{SubtitleFormat, SubtitleSource, SubtitleTrack};
use kadr_ingest::thumbnail::ThumbnailExtractor;
use kadr_server::api::create_router_with_ingest;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::pin::hash_pin;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::config::{AppConfig, StoryboardSettings};
use kadr_server::events::EventBus;
use kadr_server::identity::ServerIdentity;
use kadr_server::layout::LayoutRegistry;
use kadr_server::playback::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_server::storyboard::StoryboardService;
use kadr_server::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use kadr_server::telemetry::TelemetryCollector;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, SettingsRepository,
    SubtitleRepository, UserRepository,
};
use serde_json::{json, Value};
use tempfile::TempDir;
use tokio::sync::RwLock;
use tower::ServiceExt;

struct MaintenanceTestEnv {
    temp_dir: TempDir,
    data_dir: PathBuf,
    app: Router,
    admin_jwt: String,
    alice_id: String,
    alice_jwt: String,
    lib_repo: LibraryRepository,
    media_repo: MediaItemRepository,
    subtitle_repo: SubtitleRepository,
    layout_registry: LayoutRegistry,
    storyboard_service: Arc<StoryboardService>,
}

async fn setup_maintenance_env() -> MaintenanceTestEnv {
    let temp_dir = tempfile::tempdir().expect("create temp dir");
    let data_dir = temp_dir.path().join("data");
    std::fs::create_dir_all(&data_dir).expect("create data dir");
    let db_path = data_dir.join("kadr.db");

    let pool = create_pool(&db_path, 4).expect("sqlite pool");
    initialize_database(&pool).await.expect("init db");

    let user_repo = UserRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool.clone());

    let admin_user = User {
        id: "u-admin".into(),
        username: "admin".into(),
        pin_hash: hash_pin("1111").unwrap(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: Some("#E50914".into()),
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    let alice_user = User {
        id: "u-alice".into(),
        username: "alice".into(),
        pin_hash: hash_pin("2222").unwrap(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: Some("#0EA5E9".into()),
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo.create_strict(&admin_user).await.unwrap();
    user_repo.create_strict(&alice_user).await.unwrap();

    let jwt_svc = JwtService::new("maintenance-routes-e2e-secret-key-at-least-32-bytes!", 3600);
    let admin_jwt = jwt_svc.generate_token(&admin_user).unwrap();
    let alice_jwt = jwt_svc.generate_token(&alice_user).unwrap();

    let limiter = RateLimiter::new(100, Duration::from_secs(60), Duration::from_secs(60));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_service = Arc::new(SubtitleDeliveryService::with_dirs(
        data_dir.join("subtitles_cache"),
        data_dir.clone(),
        subtitle_repo.clone(),
        media_repo.clone(),
    ));
    let storyboard_service = Arc::new(StoryboardService::with_availability_override(
        data_dir.join("storyboards"),
        StoryboardSettings::default(),
        "ffmpeg".to_string(),
        false,
    ));
    let opensubtitles_client = Arc::new(OpenSubtitlesClient::new(None, None));
    let event_bus = Arc::new(EventBus::default_bus());
    let telemetry_collector = Arc::new(TelemetryCollector::new(
        db_path.clone(),
        session_registry.clone(),
        event_bus.clone(),
    ));
    let (dummy_tx, _) = tokio::sync::mpsc::channel(1);
    let dummy_pipeline = Arc::new(kadr_ingest::watcher::IngestPipeline::new(false, None));

    let mut cfg = AppConfig::default();
    cfg.server.name = "Original Home Cinema".to_string();
    cfg.server.data_dir = data_dir.clone();
    cfg.storage.database_path = db_path;
    settings_repo
        .set(SERVER_NAME_SETTING_KEY, "Original Home Cinema")
        .await
        .unwrap();
    let config = Arc::new(RwLock::new(cfg));
    let identity = Arc::new(ServerIdentity {
        id: "00000000-0000-0000-0000-000000000000".into(),
    });

    let app = create_router_with_ingest(
        user_repo,
        playback_repo,
        media_repo.clone(),
        lib_repo.clone(),
        jwt_svc,
        limiter,
        session_registry,
        layout_registry.clone(),
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
        event_bus,
        telemetry_collector,
        dummy_tx,
        dummy_pipeline,
        config,
        identity,
    )
    .layer(axum::Extension(storyboard_service.clone()));

    MaintenanceTestEnv {
        temp_dir,
        data_dir,
        app,
        admin_jwt,
        alice_id: alice_user.id,
        alice_jwt,
        lib_repo,
        media_repo,
        subtitle_repo,
        layout_registry,
        storyboard_service,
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
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    let body = if let Some(b) = payload {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(serde_json::to_vec(&b).unwrap())
    } else {
        Body::empty()
    };
    let resp = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn send_raw(
    app: &Router,
    method: &str,
    uri: &str,
    bearer: Option<&str>,
    content_type: Option<&str>,
    raw_body: Vec<u8>,
) -> (StatusCode, axum::http::HeaderMap, Vec<u8>) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = bearer {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(ct) = content_type {
        builder = builder.header(header::CONTENT_TYPE, ct);
    }
    let resp = app
        .clone()
        .oneshot(builder.body(Body::from(raw_body)).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    (status, headers, bytes)
}

fn backdate_mtime(path: &Path, age: Duration) {
    let target = SystemTime::now()
        .checked_sub(age)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let file = std::fs::File::options()
        .write(true)
        .open(path)
        .expect("open file to backdate mtime");
    file.set_modified(target).expect("set_modified");
}

#[tokio::test]
async fn test_admin_rbac_and_filename_validation_on_maintenance_routes() {
    let env = setup_maintenance_env().await;

    let endpoints: &[(&str, &str, Option<Value>)] = &[
        ("GET", "/api/v1/admin/maintenance/status", None),
        (
            "PUT",
            "/api/v1/admin/maintenance/settings",
            Some(json!({ "backup_schedule": "daily", "backup_retention": 5 })),
        ),
        ("POST", "/api/v1/admin/backups", None),
        (
            "GET",
            "/api/v1/admin/backups/kadr-manual-20261211-120000.db",
            None,
        ),
        (
            "DELETE",
            "/api/v1/admin/backups/kadr-manual-20261211-120000.db",
            None,
        ),
        (
            "POST",
            "/api/v1/admin/backups/kadr-manual-20261211-120000.db/restore",
            None,
        ),
        ("POST", "/api/v1/admin/backups/restore-upload", None),
        (
            "POST",
            "/api/v1/admin/cache/gc",
            Some(json!({ "dry_run": true })),
        ),
    ];

    // 1. Unauthenticated -> 401 across all maintenance endpoints
    for (method, uri, body) in endpoints {
        let (status, _) = send_json(&env.app, method, uri, None, body.clone()).await;
        assert_eq!(
            status,
            StatusCode::UNAUTHORIZED,
            "expected 401 for unauthenticated {method} {uri}"
        );
    }

    // 2. Standard user (Bearer) -> 403 across all maintenance endpoints
    for (method, uri, body) in endpoints {
        let (status, _) =
            send_json(&env.app, method, uri, Some(&env.alice_jwt), body.clone()).await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "expected 403 for Standard user on {method} {uri}"
        );
    }

    // 3. Standard user via `?token=<standard_jwt>` query string on download route -> 403
    let (status, _) = send_json(
        &env.app,
        "GET",
        &format!(
            "/api/v1/admin/backups/kadr-manual-20261211-120000.db?token={}",
            env.alice_jwt
        ),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // 4. Filename validation rejects hidden dotfile & non-.db extension with 400 INVALID_FILENAME
    let (status_hidden, body_hidden) = send_json(
        &env.app,
        "GET",
        "/api/v1/admin/backups/.hidden.db",
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert_eq!(status_hidden, StatusCode::BAD_REQUEST);
    assert_eq!(body_hidden["code"], "INVALID_FILENAME");

    let (status_bad_ext, body_bad_ext) = send_json(
        &env.app,
        "DELETE",
        "/api/v1/admin/backups/bad.txt",
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert_eq!(status_bad_ext, StatusCode::BAD_REQUEST);
    assert_eq!(body_bad_ext["code"], "INVALID_FILENAME");
}

#[tokio::test]
async fn test_full_backup_mutate_live_restore_download_and_upload_restore_e2e() {
    let env = setup_maintenance_env().await;
    let movies_dir = env.temp_dir.path().join("movies_media");
    std::fs::create_dir_all(&movies_dir).unwrap();

    // Seed State A: Movies library + 1 movie + scoped layout override on `home` + server.name = "Original Home Cinema"
    let movies_lib_id = "lib-movies-1";
    env.lib_repo
        .create(
            movies_lib_id,
            "Movies",
            &movies_dir,
            MediaType::Movie,
            false,
            None,
        )
        .await
        .unwrap();
    env.layout_registry
        .register_screen(kadr_server::layout::default_library_layout(
            movies_lib_id,
            "Movies",
        ));

    let video_path = movies_dir.join("BladeRunner.mkv");
    std::fs::write(&video_path, b"fake-mkv-payload").unwrap();
    env.media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: movies_lib_id.to_string(),
            item_type: MediaType::Movie,
            title: "Blade Runner".to_string(),
            original_title: None,
            release_year: Some(1982),
            added_at: 1_700_000_100,
            file_path: video_path,
            file_name: "BladeRunner.mkv".to_string(),
            file_size: 16,
            technical: TechnicalInfo {
                duration_seconds: 7000,
                video_codec: Some("h264".to_string()),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();

    let original_home = ScreenLayout::new(
        ScreenId::Home,
        "Original Home Layout",
        vec![WidgetNode::Carousel {
            id: "home-recent".to_string(),
            title: "Recently Added".to_string(),
            binding: WidgetQueryBinding::new(QueryMacro::RecentlyAdded).with_limit(10),
            time_window: None,
            items: None,
            next_cursor: None,
        }],
    );
    let (put_home_status, _) = send_json(
        &env.app,
        "PUT",
        "/api/v1/screens/home?target_device=tv",
        Some(&env.admin_jwt),
        Some(serde_json::to_value(&original_home).unwrap()),
    )
    .await;
    assert_eq!(put_home_status, StatusCode::OK);

    // 1. Create manual backup via POST /api/v1/admin/backups (201 Created)
    let (create_status, create_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/admin/backups",
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert_eq!(create_status, StatusCode::CREATED, "body: {create_body}");
    let backup_filename = create_body["backup"]["filename"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(create_body["backup"]["kind"], "manual");
    assert!(create_body["backup"]["size_bytes"].as_u64().unwrap() > 0);

    // 2. Download `.db` bytes via GET /api/v1/admin/backups/{filename}?token=<admin_jwt>
    let (dl_status, dl_headers, downloaded_db_bytes) = send_raw(
        &env.app,
        "GET",
        &format!(
            "/api/v1/admin/backups/{}?token={}",
            backup_filename, env.admin_jwt
        ),
        None,
        None,
        Vec::new(),
    )
    .await;
    assert_eq!(dl_status, StatusCode::OK);
    assert_eq!(
        dl_headers
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("application/vnd.sqlite3")
    );
    let content_disp = dl_headers
        .get(header::CONTENT_DISPOSITION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_disp.contains(&format!("attachment; filename=\"{backup_filename}\"")),
        "unexpected Content-Disposition: {content_disp}"
    );
    assert!(
        downloaded_db_bytes.starts_with(b"SQLite format 3\0"),
        "downloaded backup does not start with SQLite magic header"
    );

    // 3. Mutate live server heavily:
    // 3a. Create post-backup user `bob`, login to mint `bob_jwt`, verify GET /api/v1/auth/me == 200
    let (bob_create_status, bob_created) = send_json(
        &env.app,
        "POST",
        "/api/v1/users",
        Some(&env.admin_jwt),
        Some(json!({
            "username": "bob",
            "role": "standard",
            "pin": "4444"
        })),
    )
    .await;
    assert_eq!(bob_create_status, StatusCode::CREATED);
    let bob_id = bob_created["id"].as_str().unwrap().to_string();

    let (bob_login_status, bob_login_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/auth/pin",
        None,
        Some(json!({ "user_id": bob_id, "pin": "4444" })),
    )
    .await;
    assert_eq!(bob_login_status, StatusCode::OK);
    let bob_jwt = bob_login_body["token"].as_str().unwrap().to_string();

    let (bob_me_status, bob_me_body) =
        send_json(&env.app, "GET", "/api/v1/auth/me", Some(&bob_jwt), None).await;
    assert_eq!(bob_me_status, StatusCode::OK);
    assert_eq!(bob_me_body["username"], "bob");

    // 3b. Rotate `alice`'s PIN (bumping her token_version from 0 -> 1 so pre-mutation `alice_jwt` is superseded)
    let (alice_patch_status, _) = send_json(
        &env.app,
        "PATCH",
        &format!("/api/v1/users/{}", env.alice_id),
        Some(&env.admin_jwt),
        Some(json!({ "pin": "9999" })),
    )
    .await;
    assert_eq!(alice_patch_status, StatusCode::OK);
    let (alice_me_after_rotate, _) = send_json(
        &env.app,
        "GET",
        "/api/v1/auth/me",
        Some(&env.alice_jwt),
        None,
    )
    .await;
    assert_eq!(alice_me_after_rotate, StatusCode::UNAUTHORIZED);

    // 3c. Update server name to "Mutated Name"
    let (cfg_status, _) = send_json(
        &env.app,
        "PUT",
        "/api/v1/system/config",
        Some(&env.admin_jwt),
        Some(json!({ "name": "Mutated Name" })),
    )
    .await;
    assert_eq!(cfg_status, StatusCode::OK);
    let (_, mutated_disc) = send_json(&env.app, "GET", "/api/v1/discovery", None, None).await;
    assert_eq!(mutated_disc["name"], "Mutated Name");

    // 3d. Save mutated scoped layout title "Mutated Home" on TV scope
    let mutated_home = ScreenLayout::new(ScreenId::Home, "Mutated Home", vec![]);
    let (mut_home_status, _) = send_json(
        &env.app,
        "PUT",
        "/api/v1/screens/home?target_device=tv",
        Some(&env.admin_jwt),
        Some(serde_json::to_value(&mutated_home).unwrap()),
    )
    .await;
    assert_eq!(mut_home_status, StatusCode::OK);

    // 3e. Delete `Movies` library
    let (del_lib_status, _) = send_json(
        &env.app,
        "DELETE",
        &format!("/api/v1/libraries/{movies_lib_id}"),
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert!(
        del_lib_status == StatusCode::NO_CONTENT || del_lib_status == StatusCode::OK,
        "unexpected delete library status: {del_lib_status}"
    );

    // 4. Restore from vault via POST /api/v1/admin/backups/{filename}/restore
    let (restore_status, restore_body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/admin/backups/{backup_filename}/restore"),
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert_eq!(restore_status, StatusCode::OK, "body: {restore_body}");
    assert_eq!(restore_body["restored_from"], backup_filename);
    assert_eq!(restore_body["safety_backup"]["kind"], "pre_restore");
    let pre_restore_filename = restore_body["safety_backup"]["filename"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(env
        .data_dir
        .join("backups")
        .join(&pre_restore_filename)
        .is_file());
    assert_eq!(restore_body["requires_relogin"], false);
    let new_admin_token = restore_body["session_token"]
        .as_str()
        .expect("returned session_token")
        .to_string();

    // Returned session_token works on subsequent admin calls
    let (status_after, status_body_after) = send_json(
        &env.app,
        "GET",
        "/api/v1/admin/maintenance/status",
        Some(&new_admin_token),
        None,
    )
    .await;
    assert_eq!(status_after, StatusCode::OK);
    let listed_backups = status_body_after["backups"].as_array().unwrap();
    assert!(listed_backups
        .iter()
        .any(|b| b["filename"] == pre_restore_filename && b["kind"] == "pre_restore"));

    // `bob_jwt` immediately fails with 401 Unauthorized (UserAuthTracker re-seeded in memory!)
    let (bob_after_restore, _) =
        send_json(&env.app, "GET", "/api/v1/auth/me", Some(&bob_jwt), None).await;
    assert_eq!(bob_after_restore, StatusCode::UNAUTHORIZED);

    // Pre-mutation `alice_jwt` (token_version == 0) works again because Alice's restored row has token_version == 0!
    let (alice_after_restore, alice_me) = send_json(
        &env.app,
        "GET",
        "/api/v1/auth/me",
        Some(&env.alice_jwt),
        None,
    )
    .await;
    assert_eq!(alice_after_restore, StatusCode::OK);
    assert_eq!(alice_me["username"], "alice");

    // GET /api/v1/discovery immediately reflects "Original Home Cinema"
    let (disc_status, disc_body) =
        send_json(&env.app, "GET", "/api/v1/discovery", None, None).await;
    assert_eq!(disc_status, StatusCode::OK);
    assert_eq!(disc_body["name"], "Original Home Cinema");

    // GET /api/v1/screens/home?target_device=tv immediately reflects "Original Home Layout"
    let (home_status, home_body) = send_json(
        &env.app,
        "GET",
        "/api/v1/screens/home?target_device=tv&unhydrated=true",
        Some(&new_admin_token),
        None,
    )
    .await;
    assert_eq!(home_status, StatusCode::OK);
    assert_eq!(home_body["title"], "Original Home Layout");

    // Movies library is restored
    let (libs_status, libs_body) = send_json(
        &env.app,
        "GET",
        "/api/v1/libraries",
        Some(&new_admin_token),
        None,
    )
    .await;
    assert_eq!(libs_status, StatusCode::OK);
    assert_eq!(libs_body.as_array().unwrap().len(), 1);
    assert_eq!(libs_body[0]["name"], "Movies");

    // 5. Upload empty body -> 400 INVALID_BACKUP and zero leftover `.upload-restore-*.db` files
    let (empty_up_status, _, empty_up_bytes) = send_raw(
        &env.app,
        "POST",
        "/api/v1/admin/backups/restore-upload?filename=empty.db",
        Some(&new_admin_token),
        Some("application/octet-stream"),
        Vec::new(),
    )
    .await;
    assert_eq!(empty_up_status, StatusCode::BAD_REQUEST);
    let empty_up_json: Value = serde_json::from_slice(&empty_up_bytes).unwrap();
    assert_eq!(empty_up_json["code"], "INVALID_BACKUP");

    // 5b. Upload non-SQLite bytes -> 400 INVALID_BACKUP and zero leftover `.upload-restore-*.db` files
    let (bad_up_status, _, bad_up_bytes) = send_raw(
        &env.app,
        "POST",
        "/api/v1/admin/backups/restore-upload?filename=corrupt.db",
        Some(&new_admin_token),
        Some("application/octet-stream"),
        b"not-a-valid-sqlite-file".to_vec(),
    )
    .await;
    assert_eq!(bad_up_status, StatusCode::BAD_REQUEST);
    let bad_up_json: Value = serde_json::from_slice(&bad_up_bytes).unwrap();
    assert_eq!(bad_up_json["code"], "INVALID_BACKUP");

    // 6. Upload the previously downloaded `.db` binary via POST /api/v1/admin/backups/restore-upload?filename=external-copy.db
    let (up_status, _, up_bytes) = send_raw(
        &env.app,
        "POST",
        "/api/v1/admin/backups/restore-upload?filename=external-copy.db",
        Some(&new_admin_token),
        Some("application/octet-stream"),
        downloaded_db_bytes,
    )
    .await;
    assert_eq!(
        up_status,
        StatusCode::OK,
        "body: {}",
        String::from_utf8_lossy(&up_bytes)
    );
    let up_json: Value = serde_json::from_slice(&up_bytes).unwrap();
    assert_eq!(up_json["restored_from"], "external-copy.db");
    assert_eq!(up_json["requires_relogin"], false);
    let final_admin_token = up_json["session_token"].as_str().unwrap().to_string();
    let upload_safety_filename = up_json["safety_backup"]["filename"]
        .as_str()
        .unwrap()
        .to_string();

    // 7. DELETE /api/v1/admin/backups/{filename} returns 204 No Content, and repeating returns 404 NOT_FOUND
    let (del_status, _) = send_json(
        &env.app,
        "DELETE",
        &format!("/api/v1/admin/backups/{upload_safety_filename}"),
        Some(&final_admin_token),
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::NO_CONTENT);

    let (del_again_status, del_again_body) = send_json(
        &env.app,
        "DELETE",
        &format!("/api/v1/admin/backups/{upload_safety_filename}"),
        Some(&final_admin_token),
        None,
    )
    .await;
    assert_eq!(del_again_status, StatusCode::NOT_FOUND);
    assert_eq!(del_again_body["code"], "NOT_FOUND");

    // Verify no temporary `.upload-restore-*.db` or `.stage-restore-*.db` files remain in `<data_dir>/backups`
    for entry in std::fs::read_dir(env.data_dir.join("backups")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.starts_with(".upload-restore-") && !name.starts_with(".stage-restore-"),
            "unexpected leftover staging file: {name}"
        );
    }
}

#[tokio::test]
async fn test_orphan_cache_gc_dry_run_clean_tmp_grace_and_offline_mount_safety() {
    let env = setup_maintenance_env().await;
    let data_dir = env.data_dir.clone();

    let thumbs_dir = data_dir.join("thumbnails");
    let artwork_dir = data_dir.join("artwork");
    let storyboards_dir = data_dir.join("storyboards");
    let subtitles_dir = data_dir.join("subtitles");
    let subtitles_cache_dir = data_dir.join("subtitles_cache");
    for d in [
        &thumbs_dir,
        &artwork_dir,
        &storyboards_dir,
        &subtitles_dir,
        &subtitles_cache_dir,
    ] {
        std::fs::create_dir_all(d).unwrap();
    }

    let media_dir = env.temp_dir.path().join("active_library");
    std::fs::create_dir_all(&media_dir).unwrap();
    let active_video = media_dir.join("active.mkv");
    std::fs::write(&active_video, b"active-mkv-video-content").unwrap();

    // Offline / unmounted path that does not exist on disk
    let offline_video = PathBuf::from("/mnt/nas_offline/unmounted.mkv");

    env.lib_repo
        .create(
            "lib-gc",
            "Movies",
            &media_dir,
            MediaType::Movie,
            false,
            None,
        )
        .await
        .unwrap();

    let kept_poster = artwork_dir.join("item_1_poster.jpg");
    let orphan_poster = artwork_dir.join("item_999_poster.jpg");
    std::fs::write(&kept_poster, vec![0xAA; 256]).unwrap();
    std::fs::write(&orphan_poster, vec![0xBB; 300]).unwrap();

    env.media_repo
        .upsert_batch(&[
            MediaItem {
                id: None,
                library_id: "lib-gc".to_string(),
                item_type: MediaType::Movie,
                title: "Active Movie".to_string(),
                original_title: None,
                release_year: Some(2025),
                added_at: 100,
                file_path: active_video.clone(),
                file_name: "active.mkv".to_string(),
                file_size: 24,
                technical: TechnicalInfo {
                    duration_seconds: 600,
                    video_codec: Some("h264".to_string()),
                    container: Some("mkv".to_string()),
                    ..Default::default()
                },
                metadata: MediaMetadata {
                    poster_path: Some(kept_poster.to_string_lossy().into_owned()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-gc".to_string(),
                item_type: MediaType::Movie,
                title: "Offline NAS Movie".to_string(),
                original_title: None,
                release_year: Some(2024),
                added_at: 101,
                file_path: offline_video.clone(),
                file_name: "unmounted.mkv".to_string(),
                file_size: 4096,
                technical: TechnicalInfo {
                    duration_seconds: 1200,
                    video_codec: Some("hevc".to_string()),
                    container: Some("mkv".to_string()),
                    ..Default::default()
                },
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            },
        ])
        .await
        .unwrap();

    let refs = env.media_repo.list_cache_references().await.unwrap();
    let active_item = refs.iter().find(|r| r.file_path == active_video).unwrap();
    let offline_item = refs.iter().find(|r| r.file_path == offline_video).unwrap();

    // Seed active downloaded subtitle + dangling downloaded subtitle row pointing to missing file
    let kept_sub_dir = subtitles_dir.join("1");
    std::fs::create_dir_all(&kept_sub_dir).unwrap();
    let kept_sub_file = kept_sub_dir.join("os_1.srt");
    std::fs::write(&kept_sub_file, b"1\n00:00:01,000 --> 00:00:02,000\nHello\n").unwrap();

    let orphan_sub_dir = subtitles_dir.join("888");
    std::fs::create_dir_all(&orphan_sub_dir).unwrap();
    let orphan_sub_file = orphan_sub_dir.join("stale.srt");
    std::fs::write(&orphan_sub_file, b"stale-orphan-subtitle").unwrap();

    let active_sub_id = env
        .subtitle_repo
        .create(&SubtitleTrack {
            id: 0,
            media_item_id: active_item.id,
            source: SubtitleSource::Downloaded,
            language: "en".to_string(),
            title: None,
            format: SubtitleFormat::Srt,
            file_path: Some(kept_sub_file.to_string_lossy().into_owned()),
            stream_index: None,
            is_default: true,
            is_forced: false,
            created_at: 200,
        })
        .await
        .unwrap();

    let missing_sub_path = subtitles_dir.join("99").join("missing.srt");
    let dangling_sub_id = env
        .subtitle_repo
        .create(&SubtitleTrack {
            id: 0,
            media_item_id: offline_item.id,
            source: SubtitleSource::Downloaded,
            language: "fr".to_string(),
            title: None,
            format: SubtitleFormat::Srt,
            file_path: Some(missing_sub_path.to_string_lossy().into_owned()),
            stream_index: None,
            is_default: false,
            is_forced: false,
            created_at: 201,
        })
        .await
        .unwrap();

    // 1. Thumbnails: active hash (KEPT), offline hash (KEPT!), orphan deadbeef.jpg (ORPHAN),
    // fresh .tmp.1.jpg (KEPT), expired .tmp.old.jpg (backdated 20m -> ORPHAN)
    let extractor = ThumbnailExtractor::new(thumbs_dir.clone());
    let active_thumb = extractor.cache_path(&active_video);
    let offline_thumb = extractor.cache_path(&offline_video);
    let orphan_thumb = thumbs_dir.join("deadbeef.jpg");
    let fresh_tmp_thumb = thumbs_dir.join(".tmp.1.jpg");
    let expired_tmp_thumb = thumbs_dir.join(".tmp.old.jpg");
    std::fs::write(&active_thumb, vec![1u8; 120]).unwrap();
    std::fs::write(&offline_thumb, vec![2u8; 130]).unwrap();
    std::fs::write(&orphan_thumb, vec![3u8; 140]).unwrap();
    std::fs::write(&fresh_tmp_thumb, vec![4u8; 80]).unwrap();
    std::fs::write(&expired_tmp_thumb, vec![5u8; 90]).unwrap();
    backdate_mtime(&expired_tmp_thumb, Duration::from_secs(20 * 60));

    // 2. Storyboards:
    // - active `items/<active_path_hash>/<current_source_hash>/manifest.json` (KEPT)
    // - superseded `items/<active_path_hash>/old_source_hash/0.jpg` (ORPHAN)
    // - offline `items/<offline_path_hash>/any_source_hash/0.jpg` (KEPT — offline mount safety!)
    // - deleted `items/deleted_path_hash/src/0.jpg` & `frames/deleted_path_hash/f.jpg` (ORPHAN)
    let (active_phs, active_sh_opt) = env
        .storyboard_service
        .expected_cache_hashes(&active_video, 600)
        .await;
    let active_ph = active_phs.iter().next().unwrap().clone();
    let current_source_hash = active_sh_opt.expect("active file has source hash");

    let active_sb_manifest = storyboards_dir
        .join("items")
        .join(&active_ph)
        .join(&current_source_hash)
        .join("manifest.json");
    std::fs::create_dir_all(active_sb_manifest.parent().unwrap()).unwrap();
    std::fs::write(&active_sb_manifest, b"{\"tiles\":[]}").unwrap();

    let superseded_sb_sheet = storyboards_dir
        .join("items")
        .join(&active_ph)
        .join("old_source_hash")
        .join("0.jpg");
    std::fs::create_dir_all(superseded_sb_sheet.parent().unwrap()).unwrap();
    std::fs::write(&superseded_sb_sheet, vec![6u8; 200]).unwrap();

    let (offline_phs, offline_sh_opt) = env
        .storyboard_service
        .expected_cache_hashes(&offline_video, 1200)
        .await;
    assert!(offline_sh_opt.is_none());
    let offline_ph = offline_phs.iter().next().unwrap().clone();
    let offline_sb_sheet = storyboards_dir
        .join("items")
        .join(&offline_ph)
        .join("any_source_hash")
        .join("0.jpg");
    std::fs::create_dir_all(offline_sb_sheet.parent().unwrap()).unwrap();
    std::fs::write(&offline_sb_sheet, vec![7u8; 220]).unwrap();

    let deleted_item_sheet = storyboards_dir
        .join("items")
        .join("deleted_path_hash")
        .join("src")
        .join("0.jpg");
    let deleted_item_frame = storyboards_dir
        .join("frames")
        .join("deleted_path_hash")
        .join("f.jpg");
    std::fs::create_dir_all(deleted_item_sheet.parent().unwrap()).unwrap();
    std::fs::create_dir_all(deleted_item_frame.parent().unwrap()).unwrap();
    std::fs::write(&deleted_item_sheet, vec![8u8; 180]).unwrap();
    std::fs::write(&deleted_item_frame, vec![9u8; 160]).unwrap();

    // 3. subtitles_cache: `.charset_v2` (KEPT), `<active_sub_id>.vtt` (KEPT), `99999.vtt` (ORPHAN), fresh `1.vtt.tmp.abc` (KEPT)
    let charset_stamp = subtitles_cache_dir.join(".charset_v2");
    let active_vtt = subtitles_cache_dir.join(format!("{active_sub_id}.vtt"));
    let orphan_vtt = subtitles_cache_dir.join("99999.vtt");
    let fresh_tmp_vtt = subtitles_cache_dir.join("1.vtt.tmp.abc");
    std::fs::write(&charset_stamp, b"v2\n").unwrap();
    std::fs::write(&active_vtt, b"WEBVTT\n\nactive").unwrap();
    std::fs::write(&orphan_vtt, b"WEBVTT\n\norphan").unwrap();
    std::fs::write(&fresh_tmp_vtt, b"WEBVTT\n\nin-flight").unwrap();

    // --- Dry Run ---
    let (dry_status, dry_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/admin/cache/gc",
        Some(&env.admin_jwt),
        Some(json!({ "dry_run": true })),
    )
    .await;
    assert_eq!(dry_status, StatusCode::OK, "body: {dry_body}");
    assert_eq!(dry_body["dry_run"], true);
    assert_eq!(dry_body["thumbnails"]["orphan_files"], 2);
    assert_eq!(dry_body["artwork"]["orphan_files"], 1);
    assert_eq!(dry_body["storyboards"]["orphan_files"], 3);
    assert_eq!(dry_body["subtitles"]["orphan_files"], 1);
    assert_eq!(dry_body["subtitles_cache"]["orphan_files"], 1);
    assert_eq!(dry_body["total_orphan_files"], 8);
    assert_eq!(dry_body["dangling_db_rows_cleaned"], 1);

    // Confirm dry run left all orphan files and DB row untouched
    assert!(orphan_thumb.exists());
    assert!(expired_tmp_thumb.exists());
    assert!(orphan_poster.exists());
    assert!(superseded_sb_sheet.exists());
    assert!(deleted_item_sheet.exists());
    assert!(deleted_item_frame.exists());
    assert!(orphan_sub_file.exists());
    assert!(orphan_vtt.exists());
    assert!(env
        .subtitle_repo
        .find_by_id(dangling_sub_id)
        .await
        .unwrap()
        .is_some());

    // --- Real Clean Run ---
    let (clean_status, clean_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/admin/cache/gc",
        Some(&env.admin_jwt),
        Some(json!({ "dry_run": false })),
    )
    .await;
    assert_eq!(clean_status, StatusCode::OK, "body: {clean_body}");
    assert_eq!(clean_body["dry_run"], false);
    assert_eq!(clean_body["total_orphan_files"], 8);
    assert_eq!(
        clean_body["total_reclaimed_bytes"],
        dry_body["total_reclaimed_bytes"]
    );
    assert_eq!(clean_body["dangling_db_rows_cleaned"], 1);

    // Orphans, expired .tmp, empty subtitles/888/ dir, and dangling DB row removed
    assert!(!orphan_thumb.exists());
    assert!(!expired_tmp_thumb.exists());
    assert!(!orphan_poster.exists());
    assert!(!superseded_sb_sheet.exists());
    assert!(!deleted_item_sheet.exists());
    assert!(!deleted_item_frame.exists());
    assert!(!orphan_sub_file.exists());
    assert!(!orphan_sub_dir.exists());
    assert!(!orphan_vtt.exists());
    assert!(env
        .subtitle_repo
        .find_by_id(dangling_sub_id)
        .await
        .unwrap()
        .is_none());

    // Active files, offline-mount thumbnails/storyboards, .charset_v2, and fresh .tmp files remain intact
    assert!(active_thumb.exists());
    assert!(offline_thumb.exists());
    assert!(fresh_tmp_thumb.exists());
    assert!(kept_poster.exists());
    assert!(active_sb_manifest.exists());
    assert!(offline_sb_sheet.exists());
    assert!(kept_sub_file.exists());
    assert!(charset_stamp.exists());
    assert!(active_vtt.exists());
    assert!(fresh_tmp_vtt.exists());
    assert!(env
        .subtitle_repo
        .find_by_id(active_sub_id)
        .await
        .unwrap()
        .is_some());
}

#[tokio::test]
async fn test_scheduled_backup_tick_and_retention_preserves_manual_and_pre_restore() {
    let env = setup_maintenance_env().await;

    // 1. Create 1 manual backup via HTTP API
    let (manual_status, manual_body) = send_json(
        &env.app,
        "POST",
        "/api/v1/admin/backups",
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert_eq!(manual_status, StatusCode::CREATED);
    let manual_filename = manual_body["backup"]["filename"]
        .as_str()
        .unwrap()
        .to_string();

    // 2. Restore that manual backup once so a `pre_restore` safety backup also exists in the vault
    let (restore_status, restore_body) = send_json(
        &env.app,
        "POST",
        &format!("/api/v1/admin/backups/{manual_filename}/restore"),
        Some(&env.admin_jwt),
        None,
    )
    .await;
    assert_eq!(restore_status, StatusCode::OK);
    let pre_restore_filename = restore_body["safety_backup"]["filename"]
        .as_str()
        .unwrap()
        .to_string();
    let admin_jwt = restore_body["session_token"]
        .as_str()
        .unwrap_or(&env.admin_jwt)
        .to_string();

    // 3. Seed 3 scheduled backups in `<data_dir>/backups/` with distinct timestamps
    let backups_dir = env.data_dir.join("backups");
    let manual_bytes = std::fs::read(backups_dir.join(&manual_filename)).unwrap();
    let sched_names = [
        "kadr-scheduled-20261201-030000.db",
        "kadr-scheduled-20261202-030000.db",
        "kadr-scheduled-20261203-030000.db",
    ];
    for (idx, name) in sched_names.iter().enumerate() {
        let p = backups_dir.join(name);
        std::fs::write(&p, &manual_bytes).unwrap();
        // Backdate older scheduled snapshots so newest-first ordering is deterministic
        let age = Duration::from_secs(((3 - idx) as u64) * 3600);
        backdate_mtime(&p, age);
    }

    // 4. Configure `backup_schedule = "daily"` and `backup_retention = 2` via PUT /api/v1/admin/maintenance/settings
    let (put_status, put_body) = send_json(
        &env.app,
        "PUT",
        "/api/v1/admin/maintenance/settings",
        Some(&admin_jwt),
        Some(json!({
            "backup_schedule": "daily",
            "backup_retention": 2
        })),
    )
    .await;
    assert_eq!(put_status, StatusCode::OK, "body: {put_body}");
    assert_eq!(put_body["backup_schedule"], "daily");
    assert_eq!(put_body["backup_retention"], 2);

    // 5. Verify status endpoint lists 2 newest scheduled backups + 1 manual + 1 pre_restore (oldest scheduled pruned!)
    let (st_code, st_body) = send_json(
        &env.app,
        "GET",
        "/api/v1/admin/maintenance/status",
        Some(&admin_jwt),
        None,
    )
    .await;
    assert_eq!(st_code, StatusCode::OK);
    let backups = st_body["backups"].as_array().unwrap();
    let filenames: Vec<&str> = backups
        .iter()
        .map(|b| b["filename"].as_str().unwrap())
        .collect();

    assert_eq!(
        backups.iter().filter(|b| b["kind"] == "scheduled").count(),
        2,
        "expected 2 scheduled backups retained, got: {filenames:?}"
    );
    assert!(!filenames.contains(&"kadr-scheduled-20261201-030000.db"));
    assert!(filenames.contains(&"kadr-scheduled-20261202-030000.db"));
    assert!(filenames.contains(&"kadr-scheduled-20261203-030000.db"));
    assert!(filenames.contains(&manual_filename.as_str()));
    assert!(filenames.contains(&pre_restore_filename.as_str()));

    // 6. Invalid retention (0 and 31) returns 400 INVALID_SETTINGS
    let (bad_ret_status, bad_ret_body) = send_json(
        &env.app,
        "PUT",
        "/api/v1/admin/maintenance/settings",
        Some(&admin_jwt),
        Some(json!({ "backup_retention": 0 })),
    )
    .await;
    assert_eq!(bad_ret_status, StatusCode::BAD_REQUEST);
    assert_eq!(bad_ret_body["code"], "INVALID_SETTINGS");
}
