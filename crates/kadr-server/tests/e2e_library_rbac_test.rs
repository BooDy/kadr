use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use futures::StreamExt;
use http_body_util::BodyExt;
use kadr_core::ast::{
    QueryMacro, ScreenId, ScreenLayout, WidgetFilterConfig, WidgetNode, WidgetQueryBinding,
};
use kadr_core::events::{
    PlaybackDeliveryMode, PlaybackErrorRecord, PlaybackErrorSeverity, PlaybackErrorSource,
    PlaybackErrorStage, SystemEvent, TelemetrySnapshot,
};
use kadr_core::filter_ast::{FilterCondition, FilterNode, LogicalOp, SetOp};
use kadr_core::models::{
    Library, LibraryAccessMode, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
    WatchState,
};
use kadr_server::api::create_router_with_events;
use kadr_server::auth::jwt::JwtService;
use kadr_server::auth::pin::hash_pin;
use kadr_server::auth::rate_limiter::RateLimiter;
use kadr_server::events::EventBus;
use kadr_server::layout::{default_library_layout, LayoutRegistry};
use kadr_server::playback::SessionRegistry;
use kadr_server::resolver::WidgetResolver;
use kadr_server::subtitles::{OpenSubtitlesClient, SubtitleDeliveryService};
use kadr_server::telemetry::TelemetryCollector;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    FavoritesRepository, LibraryRepository, MediaItemRepository, PlaybackRepository,
    PlaylistRepository, SubtitleRepository, UserRepository,
};
use serde_json::{json, Value};
use tempfile::{tempdir, TempDir};
use tower::ServiceExt;

struct RbacTestEnv {
    _temp_dir: TempDir,
    pool: kadr_storage::StoragePool,
    app: axum::Router,
    jwt_svc: JwtService,
    event_bus: Arc<EventBus>,
    admin_token: String,
    family_token: String,
    kids_token: String,
    kids_item_id: i64,
    adult_item_id: i64,
    vault_item_id: i64,
    shared_playlist_id: String,
    kids_playlist_id: String,
    horror_dir: PathBuf,
}

async fn setup_rbac_env() -> RbacTestEnv {
    let temp_dir = tempdir().expect("create tempdir");
    let db_path = temp_dir.path().join("rbac_test.db");
    let pool = create_pool(&db_path, 4).expect("create sqlite pool");
    initialize_database(&pool).await.expect("init db");

    let kids_dir = temp_dir.path().join("media_kids");
    let adult_dir = temp_dir.path().join("media_adult");
    let vault_dir = temp_dir.path().join("media_vault");
    let horror_dir = temp_dir.path().join("media_horror");
    std::fs::create_dir_all(&kids_dir).unwrap();
    std::fs::create_dir_all(&adult_dir).unwrap();
    std::fs::create_dir_all(&vault_dir).unwrap();
    std::fs::create_dir_all(&horror_dir).unwrap();

    let kids_file = kids_dir.join("ToyStory.mp4");
    let adult_file = adult_dir.join("Heat.mp4");
    let vault_file = vault_dir.join("TopSecret.mp4");
    let vault_photo = vault_dir.join("cover.jpg");
    let kids_photo = kids_dir.join("banner.jpg");
    std::fs::write(&kids_file, b"kids-video").unwrap();
    std::fs::write(&adult_file, b"adult-video").unwrap();
    std::fs::write(&vault_file, b"vault-video").unwrap();
    std::fs::write(&vault_photo, b"vault-photo").unwrap();
    std::fs::write(&kids_photo, b"kids-photo").unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let favorites_repo = FavoritesRepository::new(pool.clone());
    let playlist_repo = PlaylistRepository::new(pool.clone());
    let subtitle_repo = SubtitleRepository::new(pool.clone());

    // Insert lib-adult FIRST so ScreenId::Movies without user filtering would pick lib-adult!
    lib_repo
        .insert(&Library {
            id: "lib-adult".to_string(),
            name: "Adult Cinema".to_string(),
            path: adult_dir.clone(),
            paths: vec![adult_dir.clone()],
            media_type: MediaType::Movie,
            is_private: false,
            pin_hash: None,
            created_at: 1_700_000_000,
        })
        .await
        .unwrap();

    lib_repo
        .insert(&Library {
            id: "lib-kids".to_string(),
            name: "Kids Corner".to_string(),
            path: kids_dir.clone(),
            paths: vec![kids_dir.clone()],
            media_type: MediaType::Movie,
            is_private: false,
            pin_hash: None,
            created_at: 1_700_000_010,
        })
        .await
        .unwrap();

    lib_repo
        .insert(&Library {
            id: "lib-vault".to_string(),
            name: "Private Vault".to_string(),
            path: vault_dir.clone(),
            paths: vec![vault_dir.clone()],
            media_type: MediaType::Movie,
            is_private: true,
            pin_hash: Some(hash_pin("4321").unwrap()),
            created_at: 1_700_000_020,
        })
        .await
        .unwrap();

    let admin_user = User {
        id: "u-admin".to_string(),
        username: "Admin".to_string(),
        pin_hash: hash_pin("1111").unwrap(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    };
    let family_user = User {
        id: "u-family".to_string(),
        username: "Family".to_string(),
        pin_hash: hash_pin("2222").unwrap(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    };
    let kids_user = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: hash_pin("3333").unwrap(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };

    user_repo.create(&admin_user).await.unwrap();
    user_repo.create(&family_user).await.unwrap();
    user_repo.create(&kids_user).await.unwrap();

    media_repo
        .upsert_batch(&[
            MediaItem {
                id: None,
                library_id: "lib-kids".to_string(),
                item_type: MediaType::Movie,
                title: "Starlight Toy Story".to_string(),
                original_title: None,
                release_year: Some(1995),
                added_at: 1_700_001_000,
                file_path: kids_file,
                file_name: "ToyStory.mp4".to_string(),
                file_size: 1000,
                technical: TechnicalInfo {
                    duration_seconds: 4800,
                    resolution: Some("1080p".to_string()),
                    video_codec: Some("h264".to_string()),
                    audio_codec: Some("aac".to_string()),
                    audio_channels: Some(2),
                    container: Some("mp4".to_string()),
                    audio_tracks: Vec::new(),
                },
                metadata: MediaMetadata {
                    overview: Some("Animated adventure in space".to_string()),
                    genres: vec!["Animation".to_string(), "Family".to_string()],
                    studio: Some("Pixar".to_string()),
                    director: Some("John Lasseter".to_string()),
                    rating: Some(8.3),
                    poster_path: Some("/art/kids_poster.jpg".to_string()),
                    backdrop_path: Some("/art/kids_backdrop.jpg".to_string()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-adult".to_string(),
                item_type: MediaType::Movie,
                title: "Starlight Heat".to_string(),
                original_title: None,
                release_year: Some(1995),
                added_at: 1_700_002_000,
                file_path: adult_file,
                file_name: "Heat.mp4".to_string(),
                file_size: 2000,
                technical: TechnicalInfo {
                    duration_seconds: 10200,
                    resolution: Some("4K".to_string()),
                    video_codec: Some("hevc".to_string()),
                    audio_codec: Some("eac3".to_string()),
                    audio_channels: Some(6),
                    container: Some("mp4".to_string()),
                    audio_tracks: Vec::new(),
                },
                metadata: MediaMetadata {
                    overview: Some("Crime thriller in Los Angeles".to_string()),
                    genres: vec!["Crime".to_string(), "Thriller".to_string()],
                    studio: Some("Warner Bros".to_string()),
                    director: Some("Michael Mann".to_string()),
                    rating: Some(9.2),
                    poster_path: Some("/art/adult_poster.jpg".to_string()),
                    backdrop_path: Some("/art/adult_backdrop.jpg".to_string()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
            MediaItem {
                id: None,
                library_id: "lib-vault".to_string(),
                item_type: MediaType::Movie,
                title: "Starlight Vault Dossier".to_string(),
                original_title: None,
                release_year: Some(2024),
                added_at: 1_700_003_000,
                file_path: vault_file,
                file_name: "TopSecret.mp4".to_string(),
                file_size: 3000,
                technical: TechnicalInfo {
                    duration_seconds: 3600,
                    resolution: Some("4K".to_string()),
                    video_codec: Some("av1".to_string()),
                    audio_codec: Some("opus".to_string()),
                    audio_channels: Some(2),
                    container: Some("mp4".to_string()),
                    audio_tracks: Vec::new(),
                },
                metadata: MediaMetadata {
                    overview: Some("Classified vault feature".to_string()),
                    genres: vec!["Classified".to_string()],
                    studio: Some("Vault Studio".to_string()),
                    director: Some("Vault Director".to_string()),
                    rating: Some(9.9),
                    poster_path: Some("/art/vault_poster.jpg".to_string()),
                    backdrop_path: Some("/art/vault_backdrop.jpg".to_string()),
                    ..Default::default()
                },
                locked_fields: Vec::new(),
            },
        ])
        .await
        .unwrap();

    let kids_item_id = media_repo.list_by_library("lib-kids", 1, 0).await.unwrap()[0]
        .id
        .unwrap();
    let adult_item_id = media_repo.list_by_library("lib-adult", 1, 0).await.unwrap()[0]
        .id
        .unwrap();
    let vault_item_id = media_repo.list_by_library("lib-vault", 1, 0).await.unwrap()[0]
        .id
        .unwrap();

    // Seed pre-existing favorite & in-progress state on `adult_item_id` for `u-kids`
    // (simulating an admin revoking `lib-adult` after `Kids` had interacted with it).
    favorites_repo
        .add_favorite("u-kids", kids_item_id, 1_700_005_000)
        .await
        .unwrap();
    favorites_repo
        .add_favorite("u-kids", adult_item_id, 1_700_005_001)
        .await
        .unwrap();
    playback_repo
        .upsert_progress(
            "u-kids",
            kids_item_id,
            600,
            WatchState::InProgress,
            1_700_005_010,
        )
        .await
        .unwrap();
    playback_repo
        .upsert_progress(
            "u-kids",
            adult_item_id,
            900,
            WatchState::InProgress,
            1_700_005_020,
        )
        .await
        .unwrap();

    // Shared public playlist owned by Admin containing [kids_item, adult_item, vault_item]
    let shared_playlist_id = "pl-shared-family".to_string();
    playlist_repo
        .create_playlist(
            &shared_playlist_id,
            "u-admin",
            "Mixed Shared Playlist",
            Some("Contains kids, adult, and vault items"),
            true,
        )
        .await
        .unwrap();
    playlist_repo
        .add_items(
            &shared_playlist_id,
            &[kids_item_id, adult_item_id, vault_item_id],
        )
        .await
        .unwrap();

    // Personal playlist owned by Kids
    let kids_playlist_id = "pl-kids-own".to_string();
    playlist_repo
        .create_playlist(&kids_playlist_id, "u-kids", "Kids Watchlist", None, false)
        .await
        .unwrap();
    playlist_repo
        .add_items(&kids_playlist_id, &[kids_item_id])
        .await
        .unwrap();

    let jwt_svc = JwtService::new("rbac-e2e-secret-key-with-plenty-of-entropy-123456", 3600);
    let admin_token = jwt_svc.generate_token(&admin_user).unwrap();
    let family_token = jwt_svc.generate_token(&family_user).unwrap();
    let kids_token = jwt_svc.generate_token(&kids_user).unwrap();

    // Tight rate limiter (3 attempts) so we can also prove disallowed unlock does NOT burn attempts
    let limiter = RateLimiter::new(3, Duration::from_secs(300), Duration::from_secs(300));
    let session_registry = Arc::new(SessionRegistry::new());
    let layout_registry = LayoutRegistry::new();
    layout_registry.register_screen(default_library_layout("lib-kids", "Kids Corner"));
    layout_registry.register_screen(default_library_layout("lib-adult", "Adult Cinema"));
    layout_registry.register_screen(default_library_layout("lib-vault", "Private Vault"));

    let widget_resolver = Arc::new(WidgetResolver::new(
        media_repo.clone(),
        playback_repo.clone(),
    ));
    let subtitle_service = Arc::new(SubtitleDeliveryService::new(
        temp_dir.path().join("subtitles"),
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

    let app = create_router_with_events(
        user_repo,
        playback_repo,
        media_repo,
        lib_repo,
        jwt_svc.clone(),
        limiter,
        session_registry,
        layout_registry,
        widget_resolver,
        subtitle_service,
        opensubtitles_client,
        event_bus.clone(),
        telemetry_collector,
    );

    RbacTestEnv {
        _temp_dir: temp_dir,
        pool,
        app,
        jwt_svc,
        event_bus,
        admin_token,
        family_token,
        kids_token,
        kids_item_id,
        adult_item_id,
        vault_item_id,
        shared_playlist_id,
        kids_playlist_id,
        horror_dir,
    }
}

async fn send_req(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    unlocked_header: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(tok) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {tok}"));
    }
    if let Some(uh) = unlocked_header {
        builder = builder.header("X-Kadr-Unlocked", uh);
    }
    let req_body = if let Some(json_val) = body {
        builder = builder.header(header::CONTENT_TYPE, "application/json");
        Body::from(json_val.to_string())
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
    if bytes.is_empty() {
        (status, Value::Null)
    } else {
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, parsed)
    }
}

fn assert_library_forbidden(status: StatusCode, body: &Value, context: &str) {
    assert_eq!(
        status,
        StatusCode::FORBIDDEN,
        "Expected 403 FORBIDDEN for {context}, got {status}: {body}"
    );
    assert_eq!(
        body["error"], "LIBRARY_FORBIDDEN",
        "Expected error=LIBRARY_FORBIDDEN for {context}, got {body}"
    );
    assert_eq!(
        body["code"], "LIBRARY_FORBIDDEN",
        "Expected code=LIBRARY_FORBIDDEN for {context}, got {body}"
    );
}

#[tokio::test]
async fn test_unauthenticated_library_unlock_and_folder_routes_return_401() {
    let env = setup_rbac_env().await;

    let (st_libs, _) = send_req(&env.app, "GET", "/api/v1/libraries", None, None, None).await;
    assert_eq!(st_libs, StatusCode::UNAUTHORIZED);

    let (st_unlock, _) = send_req(
        &env.app,
        "POST",
        "/api/v1/libraries/lib-vault/unlock",
        None,
        None,
        Some(json!({ "pin": "4321" })),
    )
    .await;
    assert_eq!(st_unlock, StatusCode::UNAUTHORIZED);

    let (st_folders, _) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries/lib-kids/folders",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st_folders, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn test_kids_restricted_library_catalog_screens_widgets_facets_and_search_rbac() {
    let env = setup_rbac_env().await;

    // 1. GET /api/v1/libraries for Kids -> only ["lib-kids"]
    let (st, libs_json) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let lib_ids: Vec<&str> = libs_json
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(lib_ids, vec!["lib-kids"]);

    // 2. POST /api/v1/libraries/lib-vault/unlock with VALID PIN 4321 -> 403 LIBRARY_FORBIDDEN
    // Run 5 times to also verify it happens BEFORE rate-limiter checks / failure recording!
    for _ in 0..5 {
        let (st_unlock, err_unlock) = send_req(
            &env.app,
            "POST",
            "/api/v1/libraries/lib-vault/unlock",
            Some(&env.kids_token),
            None,
            Some(json!({ "pin": "4321" })),
        )
        .await;
        assert_library_forbidden(st_unlock, &err_unlock, "Kids unlock lib-vault");
    }
    // Family can still immediately unlock lib-vault (not rate-limited by Kids' forbidden calls)
    let (st_fam_unlock, fam_unlock_body) = send_req(
        &env.app,
        "POST",
        "/api/v1/libraries/lib-vault/unlock",
        Some(&env.family_token),
        None,
        Some(json!({ "pin": "4321" })),
    )
    .await;
    assert_eq!(st_fam_unlock, StatusCode::OK);
    let vault_unlock_tok = fam_unlock_body["unlock_token"].as_str().unwrap();

    // Even if Kids steals a valid HMAC unlock token, folder browse on lib-vault & lib-adult -> 403 LIBRARY_FORBIDDEN
    let (st_adult_folders, body_adult_folders) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries/lib-adult/folders",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_library_forbidden(
        st_adult_folders,
        &body_adult_folders,
        "Kids browse lib-adult folders",
    );

    let (st_vault_folders, body_vault_folders) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries/lib-vault/folders",
        Some(&env.kids_token),
        Some(vault_unlock_tok),
        None,
    )
    .await;
    assert_library_forbidden(
        st_vault_folders,
        &body_vault_folders,
        "Kids browse lib-vault folders with stolen unlock token",
    );

    // Kids CAN browse lib-kids folders
    let (st_kids_folders, body_kids_folders) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries/lib-kids/folders",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_kids_folders, StatusCode::OK);
    assert_eq!(body_kids_folders["items"].as_array().unwrap().len(), 1);
    assert_eq!(body_kids_folders["items"][0]["id"], env.kids_item_id);
    // Non-private URLs are completely undecorated
    assert_eq!(
        body_kids_folders["items"][0]["poster_url"],
        format!("/api/v1/artwork/{}/poster", env.kids_item_id)
    );

    // 3. GET /api/v1/screens omits lib-adult and lib-vault; GET/PUT/DELETE on lib-adult -> 403 LIBRARY_FORBIDDEN
    let (st_screens, screens_json) = send_req(
        &env.app,
        "GET",
        "/api/v1/screens",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_screens, StatusCode::OK);
    let screen_ids: Vec<&str> = screens_json
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["id"].as_str().unwrap())
        .collect();
    assert!(!screen_ids.contains(&"lib-adult"));
    assert!(!screen_ids.contains(&"lib-vault"));
    assert!(screen_ids.contains(&"home"));
    assert!(screen_ids.contains(&"lib-kids"));

    let (st_get_adult_scr, body_get_adult_scr) = send_req(
        &env.app,
        "GET",
        "/api/v1/screens/lib-adult",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_library_forbidden(
        st_get_adult_scr,
        &body_get_adult_scr,
        "GET /screens/lib-adult",
    );

    let sample_layout =
        ScreenLayout::new(ScreenId::Custom("lib-adult".to_string()), "Adult", vec![]);
    for suffix in ["?scope=user", "?scope_user_id=me"] {
        let (st_put_scr, body_put_scr) = send_req(
            &env.app,
            "PUT",
            &format!("/api/v1/screens/lib-adult{suffix}"),
            Some(&env.kids_token),
            None,
            Some(serde_json::to_value(&sample_layout).unwrap()),
        )
        .await;
        assert_library_forbidden(st_put_scr, &body_put_scr, "PUT /screens/lib-adult");

        let (st_del_scr, body_del_scr) = send_req(
            &env.app,
            "DELETE",
            &format!("/api/v1/screens/lib-adult{suffix}"),
            Some(&env.kids_token),
            None,
            None,
        )
        .await;
        assert_library_forbidden(st_del_scr, &body_del_scr, "DELETE /screens/lib-adult");
    }

    // 4. GET /api/v1/screens/home and GET /api/v1/screens/movies return ONLY lib-kids items
    for path in ["/api/v1/screens/home", "/api/v1/screens/movies"] {
        let (st_scr, scr_val) = send_req(
            &env.app,
            "GET",
            path,
            Some(&env.kids_token),
            Some(vault_unlock_tok),
            None,
        )
        .await;
        assert_eq!(st_scr, StatusCode::OK);
        let screen: ScreenLayout = serde_json::from_value(scr_val).unwrap();
        let mut seen_ids = Vec::new();
        for w in &screen.widgets {
            match w {
                WidgetNode::HeroBanner {
                    data: Some(card), ..
                } => seen_ids.push(card.id),
                WidgetNode::Carousel {
                    items: Some(cards), ..
                }
                | WidgetNode::Grid {
                    items: Some(cards), ..
                }
                | WidgetNode::DenseList {
                    items: Some(cards), ..
                } => {
                    for c in cards {
                        seen_ids.push(c.id);
                    }
                }
                _ => {}
            }
        }
        assert!(
            !seen_ids.contains(&env.adult_item_id),
            "{path} leaked adult_item_id"
        );
        assert!(
            !seen_ids.contains(&env.vault_item_id),
            "{path} leaked vault_item_id"
        );
        assert!(
            seen_ids.contains(&env.kids_item_id),
            "{path} should include kids_item_id (even on /screens/movies where lib-adult was registered first!)"
        );
    }

    // 5. GET /api/v1/widgets/{id}/data
    // Disallowed library grid widget -> 403 LIBRARY_FORBIDDEN
    let (st_w_forb, body_w_forb) = send_req(
        &env.app,
        "GET",
        "/api/v1/widgets/lib-adult_grid/data",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_library_forbidden(st_w_forb, &body_w_forb, "GET /widgets/lib-adult_grid/data");

    // Home recently_added widget -> only kids_item_id
    let (st_home_unhyd, home_unhyd) = send_req(
        &env.app,
        "GET",
        "/api/v1/screens/home?unhydrated=true",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_home_unhyd, StatusCode::OK);
    let first_shelf_id = home_unhyd["widgets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["type"] == "carousel")
        .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_w_ok, body_w_ok) = send_req(
        &env.app,
        "GET",
        &format!("/api/v1/widgets/{first_shelf_id}/data"),
        Some(&env.kids_token),
        Some(vault_unlock_tok),
        None,
    )
    .await;
    assert_eq!(st_w_ok, StatusCode::OK);
    for item in body_w_ok["items"].as_array().unwrap() {
        assert_eq!(item["id"], env.kids_item_id);
    }

    // 6. POST /api/v1/widgets/preview
    // Adversarial FilterNode::Group { negated: true } (`NOT (library_id IN ['lib-kids'])`) -> 0 items
    let inverted_tree = FilterNode::Group {
        op: LogicalOp::And,
        negated: true,
        children: vec![FilterNode::Rule {
            negated: false,
            condition: FilterCondition::LibraryId {
                op: SetOp::In,
                values: vec!["lib-kids".to_string()],
            },
        }],
    };
    let preview_inverted_binding =
        WidgetQueryBinding::new(QueryMacro::CustomQuery).with_filters(WidgetFilterConfig {
            rule_tree: Some(inverted_tree),
            ..Default::default()
        });
    let (st_prev_not, body_prev_not) = send_req(
        &env.app,
        "POST",
        "/api/v1/widgets/preview",
        Some(&env.kids_token),
        Some(vault_unlock_tok),
        Some(json!({ "binding": preview_inverted_binding })),
    )
    .await;
    assert_eq!(st_prev_not, StatusCode::OK);
    assert_eq!(body_prev_not["total_count"], 0);
    assert!(body_prev_not["items"].as_array().unwrap().is_empty());

    // Explicit library_id: "lib-adult" on /widgets/preview -> 403 LIBRARY_FORBIDDEN
    let preview_explicit_adult =
        WidgetQueryBinding::new(QueryMacro::CustomQuery).with_filters(WidgetFilterConfig {
            library_id: Some("lib-adult".to_string()),
            ..Default::default()
        });
    let (st_prev_forb, body_prev_forb) = send_req(
        &env.app,
        "POST",
        "/api/v1/widgets/preview",
        Some(&env.kids_token),
        None,
        Some(json!({ "binding": preview_explicit_adult })),
    )
    .await;
    assert_library_forbidden(
        st_prev_forb,
        &body_prev_forb,
        "preview library_id=lib-adult",
    );

    // 7. GET /api/v1/catalog/facets & GET /api/v1/search
    let (st_facets, facets_body) = send_req(
        &env.app,
        "GET",
        "/api/v1/catalog/facets",
        Some(&env.kids_token),
        Some(vault_unlock_tok),
        None,
    )
    .await;
    assert_eq!(st_facets, StatusCode::OK);
    let genres: Vec<&str> = facets_body["genres"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g.as_str().unwrap())
        .collect();
    assert!(genres.contains(&"Animation"));
    assert!(!genres.contains(&"Crime"));
    assert!(!genres.contains(&"Classified"));

    let (st_facets_forb, facets_forb) = send_req(
        &env.app,
        "GET",
        "/api/v1/catalog/facets?library_id=lib-adult",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_library_forbidden(
        st_facets_forb,
        &facets_forb,
        "catalog/facets?library_id=lib-adult",
    );

    let (st_search, search_body) = send_req(
        &env.app,
        "GET",
        "/api/v1/search?q=Starlight",
        Some(&env.kids_token),
        Some(vault_unlock_tok),
        None,
    )
    .await;
    assert_eq!(st_search, StatusCode::OK);
    assert_eq!(search_body["total"], 1);
    assert_eq!(search_body["items"][0]["id"], env.kids_item_id);

    let (st_search_forb, search_forb) = send_req(
        &env.app,
        "GET",
        "/api/v1/search?q=Starlight&library_id=lib-adult",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_library_forbidden(st_search_forb, &search_forb, "search?library_id=lib-adult");
}

#[tokio::test]
async fn test_kids_item_favorites_playlists_playback_dynamic_libraries_and_url_decoration() {
    let env = setup_rbac_env().await;

    // 1. Direct item, audio-tracks, auto-enrich, favorites, playback, and playlist mutations on adult_item_id -> 403 LIBRARY_FORBIDDEN
    let forbidden_calls: Vec<(&str, String, Option<Value>)> = vec![
        ("GET", format!("/api/v1/items/{}", env.adult_item_id), None),
        (
            "GET",
            format!("/api/v1/items/{}/audio-tracks", env.adult_item_id),
            None,
        ),
        (
            "POST",
            format!("/api/v1/items/{}/auto-enrich", env.adult_item_id),
            None,
        ),
        (
            "PUT",
            format!("/api/v1/favorites/{}", env.adult_item_id),
            None,
        ),
        (
            "DELETE",
            format!("/api/v1/favorites/{}", env.adult_item_id),
            None,
        ),
        (
            "POST",
            "/api/v1/playback/sessions".to_string(),
            Some(json!({ "media_item_id": env.adult_item_id })),
        ),
        (
            "GET",
            format!("/api/v1/playback/states/{}", env.adult_item_id),
            None,
        ),
        (
            "PUT",
            format!("/api/v1/playback/states/{}", env.adult_item_id),
            Some(json!({ "watched": true })),
        ),
        (
            "PUT",
            "/api/v1/playback/states".to_string(),
            Some(json!({ "item_ids": [env.kids_item_id, env.adult_item_id], "watched": true })),
        ),
        (
            "POST",
            "/api/v1/playback/errors".to_string(),
            Some(json!({
                "media_item_id": env.adult_item_id,
                "error_code": "ERR_PROBE",
                "message": "probe disallowed item"
            })),
        ),
        (
            "POST",
            format!("/api/v1/playlists/{}/items", env.kids_playlist_id),
            Some(json!({ "item_ids": [env.adult_item_id] })),
        ),
        (
            "POST",
            format!("/api/v1/playlists/{}/items", env.kids_playlist_id),
            Some(json!({ "folder": { "library_id": "lib-adult", "path": "", "recursive": true } })),
        ),
    ];

    for (method, uri, payload) in forbidden_calls {
        let (st, body) =
            send_req(&env.app, method, &uri, Some(&env.kids_token), None, payload).await;
        assert_library_forbidden(st, &body, &format!("{method} {uri}"));
    }

    // auto-enrich-batch silently skips disallowed items (`queued == 0`)
    let (st_batch, batch_body) = send_req(
        &env.app,
        "POST",
        "/api/v1/items/auto-enrich-batch",
        Some(&env.kids_token),
        None,
        Some(json!({ "item_ids": [env.adult_item_id, env.vault_item_id] })),
    )
    .await;
    assert_eq!(st_batch, StatusCode::ACCEPTED);
    assert_eq!(batch_body["queued"], 0);

    // Pre-existing favorites & continue-watching for Kids omit revoked lib-adult items
    let (st_favs, favs_body) = send_req(
        &env.app,
        "GET",
        "/api/v1/favorites",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_favs, StatusCode::OK);
    assert_eq!(favs_body["total_count"], 1);
    assert_eq!(favs_body["locked_item_count"], 0);
    assert_eq!(favs_body["items"][0]["card"]["id"], env.kids_item_id);

    let (st_cw, cw_body) = send_req(
        &env.app,
        "GET",
        "/api/v1/playback/continue-watching",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_cw, StatusCode::OK);
    let cw_items = cw_body.as_array().unwrap();
    assert_eq!(cw_items.len(), 1);
    assert_eq!(cw_items[0]["media_item_id"], env.kids_item_id);

    // 2. Shared public playlist visibility:
    // Kids sees ONLY kids_item (visible_item_count == 1, locked_item_count == 0)
    let (st_pl_list, pl_list_body) = send_req(
        &env.app,
        "GET",
        "/api/v1/playlists",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_pl_list, StatusCode::OK);
    let shared_summary = pl_list_body["playlists"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == env.shared_playlist_id)
        .expect("shared playlist present");
    assert_eq!(shared_summary["visible_item_count"], 1);
    assert_eq!(shared_summary["locked_item_count"], 0);
    assert_eq!(
        shared_summary["cover_poster_urls"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (st_pl_get, pl_get_body) = send_req(
        &env.app,
        "GET",
        &format!("/api/v1/playlists/{}", env.shared_playlist_id),
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_pl_get, StatusCode::OK);
    assert_eq!(pl_get_body["summary"]["visible_item_count"], 1);
    assert_eq!(pl_get_body["summary"]["locked_item_count"], 0);
    let pl_items = pl_get_body["items"].as_array().unwrap();
    assert_eq!(pl_items.len(), 1);
    assert_eq!(pl_items[0]["card"]["id"], env.kids_item_id);

    // Family (All, locked) sees 2 visible + 1 locked; once unlocked, sees all 3 AND decorated private URLs!
    let (_, fam_pl_locked) = send_req(
        &env.app,
        "GET",
        &format!("/api/v1/playlists/{}", env.shared_playlist_id),
        Some(&env.family_token),
        None,
        None,
    )
    .await;
    assert_eq!(fam_pl_locked["summary"]["visible_item_count"], 2);
    assert_eq!(fam_pl_locked["summary"]["locked_item_count"], 1);

    let (_, unlock_resp) = send_req(
        &env.app,
        "POST",
        "/api/v1/libraries/lib-vault/unlock",
        Some(&env.family_token),
        None,
        Some(json!({ "pin": "4321" })),
    )
    .await;
    let vault_tok = unlock_resp["unlock_token"].as_str().unwrap();

    let (_, fam_pl_unlocked) = send_req(
        &env.app,
        "GET",
        &format!("/api/v1/playlists/{}", env.shared_playlist_id),
        Some(&env.family_token),
        Some(vault_tok),
        None,
    )
    .await;
    assert_eq!(fam_pl_unlocked["summary"]["visible_item_count"], 3);
    assert_eq!(fam_pl_unlocked["summary"]["locked_item_count"], 0);
    let cover_urls: Vec<&str> = fam_pl_unlocked["summary"]["cover_poster_urls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap())
        .collect();
    assert_eq!(cover_urls.len(), 3);
    assert_eq!(
        cover_urls[0],
        format!("/api/v1/artwork/{}/poster", env.kids_item_id),
        "Public kids cover URL in playlist detail summary must NOT have unlocked="
    );
    assert_eq!(
        cover_urls[1],
        format!("/api/v1/artwork/{}/poster", env.adult_item_id),
        "Public adult cover URL in playlist detail summary must NOT have unlocked="
    );
    assert!(
        cover_urls[2].starts_with(&format!(
            "/api/v1/artwork/{}/poster?unlocked=",
            env.vault_item_id
        )),
        "Private vault cover URL in playlist detail summary must include unlocked token: {}",
        cover_urls[2]
    );

    let (_, fam_pl_list_unlocked) = send_req(
        &env.app,
        "GET",
        "/api/v1/playlists",
        Some(&env.family_token),
        Some(vault_tok),
        None,
    )
    .await;
    let fam_shared_summary = fam_pl_list_unlocked["playlists"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == env.shared_playlist_id)
        .expect("shared playlist present in unlocked list");
    let list_cover_urls: Vec<&str> = fam_shared_summary["cover_poster_urls"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u.as_str().unwrap())
        .collect();
    assert_eq!(
        list_cover_urls[0],
        format!("/api/v1/artwork/{}/poster", env.kids_item_id)
    );
    assert_eq!(
        list_cover_urls[1],
        format!("/api/v1/artwork/{}/poster", env.adult_item_id)
    );
    assert!(list_cover_urls[2].starts_with(&format!(
        "/api/v1/artwork/{}/poster?unlocked=",
        env.vault_item_id
    )));

    let fam_items = fam_pl_unlocked["items"].as_array().unwrap();
    let kids_card_poster = fam_items[0]["card"]["poster_url"].as_str().unwrap();
    let vault_card_poster = fam_items[2]["card"]["poster_url"].as_str().unwrap();
    assert!(
        !kids_card_poster.contains("unlocked="),
        "Public library poster URL must stay undecorated: {kids_card_poster}"
    );
    assert!(
        vault_card_poster.contains("unlocked="),
        "Unlocked private library poster URL must include unlocked token: {vault_card_poster}"
    );

    // Search & folder browse with unlocked private library also decorate private URLs while leaving public URLs untouched
    let (_, fam_search) = send_req(
        &env.app,
        "GET",
        "/api/v1/search?q=Starlight",
        Some(&env.family_token),
        Some(vault_tok),
        None,
    )
    .await;
    assert_eq!(fam_search["total"], 3);
    for s_item in fam_search["items"].as_array().unwrap() {
        let p_url = s_item["poster_url"].as_str().unwrap();
        if s_item["library_id"] == "lib-vault" {
            assert!(p_url.contains("unlocked="));
        } else {
            assert!(!p_url.contains("unlocked="));
        }
    }

    let (_, fam_vault_folders) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries/lib-vault/folders",
        Some(&env.family_token),
        Some(vault_tok),
        None,
    )
    .await;
    assert!(fam_vault_folders["items"][0]["poster_url"]
        .as_str()
        .unwrap()
        .contains("unlocked="));
    assert!(fam_vault_folders["images"][0]["url"]
        .as_str()
        .unwrap()
        .contains("unlocked="));

    // 3. Dynamic All vs Selected when Admin creates a new library `lib-horror`
    let (st_create_lib, created_lib) = send_req(
        &env.app,
        "POST",
        "/api/v1/libraries",
        Some(&env.admin_token),
        None,
        Some(json!({
            "name": "Horror Vault",
            "path": env.horror_dir,
            "media_type": "movie",
            "is_private": false
        })),
    )
    .await;
    assert_eq!(st_create_lib, StatusCode::CREATED);
    let horror_id = created_lib["id"].as_str().unwrap();

    let (_, fam_libs_after) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries",
        Some(&env.family_token),
        None,
        None,
    )
    .await;
    let fam_ids: Vec<&str> = fam_libs_after
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert!(
        fam_ids.contains(&horror_id),
        "Family (All) must immediately see newly created library"
    );

    let (_, kids_libs_after) = send_req(
        &env.app,
        "GET",
        "/api/v1/libraries",
        Some(&env.kids_token),
        None,
        None,
    )
    .await;
    let kids_ids: Vec<&str> = kids_libs_after
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["id"].as_str().unwrap())
        .collect();
    assert_eq!(
        kids_ids,
        vec!["lib-kids"],
        "Kids (Selected) must NOT see newly created library"
    );
}

#[tokio::test]
async fn test_sse_events_filter_disallowed_libraries_and_admin_only_events() {
    let env = setup_rbac_env().await;

    let kids_sse_resp = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/events?token={}", env.kids_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(kids_sse_resp.status(), StatusCode::OK);
    let mut kids_stream = kids_sse_resp.into_body().into_data_stream();

    let admin_sse_resp = env
        .app
        .clone()
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/events?token={}", env.admin_token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(admin_sse_resp.status(), StatusCode::OK);
    let mut admin_stream = admin_sse_resp.into_body().into_data_stream();

    // Publish disallowed LibraryUpdated + admin-only events first, then allowed LibraryUpdated(lib-kids)
    env.event_bus.publish(SystemEvent::LibraryUpdated {
        library_id: "lib-adult".to_string(),
        item_count: 99,
        timestamp: 1_700_010_001,
    });
    env.event_bus
        .publish(SystemEvent::SystemTelemetry(TelemetrySnapshot {
            active_sessions_count: 2,
            rss_memory_bytes: 1024,
            db_size_bytes: 2048,
            wal_size_bytes: 512,
            timestamp: 1_700_010_002,
        }));
    env.event_bus.publish(SystemEvent::PluginError {
        plugin_id: "secret-plugin".to_string(),
        message: "internal trace".to_string(),
        timestamp: 1_700_010_003,
    });
    env.event_bus
        .publish(SystemEvent::PlaybackError(Box::new(PlaybackErrorRecord {
            id: 1,
            created_at: 1_700_010_004,
            severity: PlaybackErrorSeverity::Error,
            source: PlaybackErrorSource::Server,
            client_name: None,
            driver: None,
            user_id: None,
            username: None,
            media_item_id: Some(env.adult_item_id),
            media_title: Some("Starlight Heat".to_string()),
            session_id: None,
            hls_session_id: None,
            stage: PlaybackErrorStage::Start,
            delivery_mode: PlaybackDeliveryMode::Hls,
            position_seconds: None,
            target_seconds: None,
            error_code: "FFMPEG_EXIT".to_string(),
            message: "ffmpeg failed".to_string(),
            details: None,
        })));
    env.event_bus.publish(SystemEvent::LibraryUpdated {
        library_id: "lib-kids".to_string(),
        item_count: 1,
        timestamp: 1_700_010_005,
    });

    // Kids' VERY FIRST received SSE frame must be `lib-kids` (all 4 preceding events were skipped!)
    let kids_chunk = tokio::time::timeout(Duration::from_secs(2), kids_stream.next())
        .await
        .expect("timeout waiting for kids SSE frame")
        .expect("kids stream ended")
        .expect("kids chunk error");
    let kids_text = String::from_utf8_lossy(&kids_chunk);
    assert!(
        kids_text.contains("\"library_id\":\"lib-kids\""),
        "Expected lib-kids event first for Kids, got: {kids_text}"
    );
    assert!(!kids_text.contains("lib-adult"));
    assert!(!kids_text.contains("system:telemetry"));
    assert!(!kids_text.contains("plugin:error"));
    assert!(!kids_text.contains("playback:error"));

    // Admin's first SSE frame is `lib-adult`
    let admin_chunk = tokio::time::timeout(Duration::from_secs(2), admin_stream.next())
        .await
        .expect("timeout waiting for admin SSE frame")
        .expect("admin stream ended")
        .expect("admin chunk error");
    let admin_text = String::from_utf8_lossy(&admin_chunk);
    assert!(
        admin_text.contains("\"library_id\":\"lib-adult\""),
        "Expected Admin to receive lib-adult event, got: {admin_text}"
    );
}

#[tokio::test]
async fn test_mixed_batch_and_playlist_mutations_prioritize_library_forbidden_over_locked() {
    let env = setup_rbac_env().await;

    // Create Teen user with access to ["lib-kids", "lib-vault"] (`lib-vault` is allowed-but-locked; `lib-adult` is disallowed)
    let user_repo = UserRepository::new(env.pool.clone());
    let playlist_repo = PlaylistRepository::new(env.pool.clone());
    let teen_user = User {
        id: "u-teen".to_string(),
        username: "Teen".to_string(),
        pin_hash: hash_pin("5555").unwrap(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string(), "lib-vault".to_string()],
    };
    user_repo.create(&teen_user).await.unwrap();
    let teen_token = env.jwt_svc.generate_token(&teen_user).unwrap();

    let teen_pl_id = "pl-teen-own".to_string();
    playlist_repo
        .create_playlist(&teen_pl_id, "u-teen", "Teen Queue", None, false)
        .await
        .unwrap();

    // Baseline: allowed-but-locked item alone returns 403 LIBRARY_LOCKED
    let (st_locked_batch, body_locked_batch) = send_req(
        &env.app,
        "PUT",
        "/api/v1/playback/states",
        Some(&teen_token),
        None,
        Some(json!({ "item_ids": [env.vault_item_id], "watched": true })),
    )
    .await;
    assert_eq!(st_locked_batch, StatusCode::FORBIDDEN);
    assert_eq!(body_locked_batch["error"], "LIBRARY_LOCKED");

    let (st_locked_pl, body_locked_pl) = send_req(
        &env.app,
        "POST",
        &format!("/api/v1/playlists/{teen_pl_id}/items"),
        Some(&teen_token),
        None,
        Some(json!({ "item_ids": [env.vault_item_id] })),
    )
    .await;
    assert_eq!(st_locked_pl, StatusCode::FORBIDDEN);
    assert_eq!(body_locked_pl["error"], "LIBRARY_LOCKED");

    // Mixed `[allowed_locked_item, disallowed_item]` AND `[disallowed_item, allowed_locked_item]`
    // MUST deterministically return 403 LIBRARY_FORBIDDEN (never LIBRARY_LOCKED)
    for pair in [
        vec![env.vault_item_id, env.adult_item_id],
        vec![env.adult_item_id, env.vault_item_id],
    ] {
        let (st_pb, body_pb) = send_req(
            &env.app,
            "PUT",
            "/api/v1/playback/states",
            Some(&teen_token),
            None,
            Some(json!({ "item_ids": pair, "watched": true })),
        )
        .await;
        assert_library_forbidden(
            st_pb,
            &body_pb,
            &format!("PUT /api/v1/playback/states mixed {pair:?}"),
        );

        let (st_pl, body_pl) = send_req(
            &env.app,
            "POST",
            &format!("/api/v1/playlists/{teen_pl_id}/items"),
            Some(&teen_token),
            None,
            Some(json!({ "item_ids": pair })),
        )
        .await;
        assert_library_forbidden(
            st_pl,
            &body_pl,
            &format!("POST /api/v1/playlists/{teen_pl_id}/items mixed {pair:?}"),
        );
    }

    // Mixed allowed-but-locked item_ids + disallowed folder spec also returns 403 LIBRARY_FORBIDDEN
    let (st_pl_folder, body_pl_folder) = send_req(
        &env.app,
        "POST",
        &format!("/api/v1/playlists/{teen_pl_id}/items"),
        Some(&teen_token),
        None,
        Some(json!({
            "item_ids": [env.vault_item_id],
            "folder": { "library_id": "lib-adult", "path": "", "recursive": true }
        })),
    )
    .await;
    assert_library_forbidden(
        st_pl_folder,
        &body_pl_folder,
        "POST /playlists/items locked item + disallowed folder",
    );
}

#[tokio::test]
async fn test_missing_library_row_fails_closed_across_item_metadata_and_playback_routes() {
    let env = setup_rbac_env().await;

    let lib_repo = LibraryRepository::new(env.pool.clone());
    let media_repo = MediaItemRepository::new(env.pool.clone());
    let playback_repo = PlaybackRepository::new(env.pool.clone());

    lib_repo
        .insert(&Library {
            id: "lib-orphan".to_string(),
            name: "Orphan Private".to_string(),
            path: env.horror_dir.clone(),
            paths: vec![env.horror_dir.clone()],
            media_type: MediaType::Movie,
            is_private: true,
            pin_hash: Some(hash_pin("9999").unwrap()),
            created_at: 1_700_000_050,
        })
        .await
        .unwrap();

    let orphan_file = env.horror_dir.join("Orphan.mp4");
    std::fs::write(&orphan_file, b"orphan-video").unwrap();
    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "lib-orphan".to_string(),
            item_type: MediaType::Movie,
            title: "Orphan Classified Film".to_string(),
            original_title: None,
            release_year: Some(2025),
            added_at: 1_700_004_000,
            file_path: orphan_file,
            file_name: "Orphan.mp4".to_string(),
            file_size: 4000,
            technical: TechnicalInfo {
                duration_seconds: 3000,
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();

    let orphan_item_id = media_repo
        .list_by_library("lib-orphan", 1, 0)
        .await
        .unwrap()[0]
        .id
        .unwrap();

    // Seed in-progress playback states for Family (`LibraryAccessMode::All`) on kids, locked vault, and orphan
    for id in [env.kids_item_id, env.vault_item_id, orphan_item_id] {
        playback_repo
            .upsert_progress("u-family", id, 500, WatchState::InProgress, 1_700_006_000)
            .await
            .unwrap();
    }

    // Remove ONLY the `libraries` row with foreign keys temporarily disabled to simulate an orphaned media_item
    let conn = env.pool.get().await.unwrap();
    conn.interact(|conn| {
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF;
             DELETE FROM libraries WHERE id = 'lib-orphan';
             PRAGMA foreign_keys = ON;",
        )
    })
    .await
    .unwrap()
    .unwrap();

    // 1. Restricted user (`Kids`) still receives 403 LIBRARY_FORBIDDEN first before missing-library 404
    for (method, uri, body) in [
        ("GET", format!("/api/v1/items/{orphan_item_id}"), None),
        (
            "GET",
            format!("/api/v1/playback/states/{orphan_item_id}"),
            None,
        ),
        (
            "PUT",
            format!("/api/v1/playback/states/{orphan_item_id}"),
            Some(json!({ "watched": true })),
        ),
        (
            "POST",
            "/api/v1/playback/errors".to_string(),
            Some(json!({
                "media_item_id": orphan_item_id,
                "error_code": "ERR_ORPHAN",
                "message": "probe"
            })),
        ),
    ] {
        let (st, resp_body) =
            send_req(&env.app, method, &uri, Some(&env.kids_token), None, body).await;
        assert_library_forbidden(st, &resp_body, &format!("Kids orphan {method} {uri}"));
    }

    // 2. `Family` (`LibraryAccessMode::All`) fails CLOSED (`404 Not Found`) on all item, metadata, and playback endpoints
    for (method, uri, body) in [
        ("GET", format!("/api/v1/items/{orphan_item_id}"), None),
        (
            "GET",
            format!("/api/v1/items/{orphan_item_id}/audio-tracks"),
            None,
        ),
        (
            "POST",
            format!("/api/v1/items/{orphan_item_id}/auto-enrich"),
            None,
        ),
        (
            "POST",
            "/api/v1/playback/sessions".to_string(),
            Some(json!({ "media_item_id": orphan_item_id })),
        ),
        (
            "GET",
            format!("/api/v1/playback/states/{orphan_item_id}"),
            None,
        ),
        (
            "PUT",
            format!("/api/v1/playback/states/{orphan_item_id}"),
            Some(json!({ "watched": true })),
        ),
        (
            "PUT",
            "/api/v1/playback/states".to_string(),
            Some(json!({ "item_ids": [orphan_item_id], "watched": true })),
        ),
        (
            "POST",
            "/api/v1/playback/errors".to_string(),
            Some(json!({
                "media_item_id": orphan_item_id,
                "error_code": "ERR_ORPHAN",
                "message": "probe"
            })),
        ),
    ] {
        let (st, resp_body) =
            send_req(&env.app, method, &uri, Some(&env.family_token), None, body).await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "Expected 404 fail-closed for Family on {method} {uri}, got {st}: {resp_body}"
        );
    }

    // Locked private library playback error report also fails closed with 403 LIBRARY_LOCKED
    let (st_vault_err, body_vault_err) = send_req(
        &env.app,
        "POST",
        "/api/v1/playback/errors",
        Some(&env.family_token),
        None,
        Some(json!({
            "media_item_id": env.vault_item_id,
            "error_code": "ERR_LOCKED",
            "message": "probe locked"
        })),
    )
    .await;
    assert_eq!(st_vault_err, StatusCode::FORBIDDEN);
    assert_eq!(body_vault_err["error"], "LIBRARY_LOCKED");

    // 3. `GET /api/v1/playback/continue-watching` and `GET /api/v1/screens/home` for `Family`
    // omit BOTH locked `vault_item_id` AND orphaned `orphan_item_id`!
    let (st_cw, cw_body) = send_req(
        &env.app,
        "GET",
        "/api/v1/playback/continue-watching",
        Some(&env.family_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_cw, StatusCode::OK);
    let cw_ids: Vec<i64> = cw_body
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["media_item_id"].as_i64().unwrap())
        .collect();
    assert_eq!(cw_ids, vec![env.kids_item_id]);

    let (st_home, home_val) = send_req(
        &env.app,
        "GET",
        "/api/v1/screens/home",
        Some(&env.family_token),
        None,
        None,
    )
    .await;
    assert_eq!(st_home, StatusCode::OK);
    let home_screen: ScreenLayout = serde_json::from_value(home_val).unwrap();
    for w in &home_screen.widgets {
        if let WidgetNode::Carousel {
            items: Some(cards), ..
        } = w
        {
            for c in cards {
                assert_ne!(c.id, orphan_item_id, "home screen leaked orphan_item_id");
                assert_ne!(c.id, env.vault_item_id, "home screen leaked vault_item_id");
            }
        }
    }
}
