// crates/kadr-core/tests/models_test.rs
use kadr_core::models::{Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo};
use std::path::PathBuf;

#[test]
fn test_media_item_serialization_roundtrip() {
    let item = MediaItem {
        id: Some(42),
        library_id: "movies".to_string(),
        item_type: MediaType::Movie,
        title: "Cairo Station".to_string(),
        original_title: Some("Bab El Hadid".to_string()),
        release_year: Some(1958),
        added_at: 1700000000,
        file_path: PathBuf::from("/media/movies/Cairo Station (1958).mkv"),
        file_name: "Cairo Station (1958).mkv".to_string(),
        file_size: 4_500_000_000,
        technical: TechnicalInfo {
            duration_seconds: 4620,
            resolution: Some("1080p".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            audio_channels: Some(2),
            container: Some("mkv".to_string()),
            ..Default::default()
        },
        metadata: MediaMetadata {
            director: Some("Youssef Chahine".to_string()),
            writers: vec!["Abdel Hay Adib".to_string()],
            actors: vec!["Farid Shawqi".to_string(), "Hind Rostom".to_string()],
            overview: Some(
                "A crippled newspaper vendor becomes obsessed with a lemonade seller.".to_string(),
            ),
            country: Some("Egypt".to_string()),
            language: Some("ara".to_string()),
            tags: vec!["classic".to_string(), "drama".to_string()],
            studio: Some("Studio Misr".to_string()),
            poster_path: Some("/media/movies/poster.jpg".to_string()),
            backdrop_path: None,
            release_group: Some("Ghareeb".to_string()),
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };

    let serialized = serde_json::to_string(&item).expect("serialization failed");
    let deserialized: MediaItem =
        serde_json::from_str(&serialized).expect("deserialization failed");

    assert_eq!(item, deserialized);
}

#[test]
fn test_library_serialization_roundtrip() {
    let lib = Library {
        id: "movies".to_string(),
        name: "Movies".to_string(),
        path: PathBuf::from("/media/movies"),
        paths: vec![PathBuf::from("/media/movies")],
        media_type: MediaType::Movie,
        is_private: false,
        pin_hash: None,
        created_at: 1700000000,
    };

    let serialized = serde_json::to_string(&lib).expect("serialization failed");
    let deserialized: Library = serde_json::from_str(&serialized).expect("deserialization failed");

    assert_eq!(lib, deserialized);

    // Verify pin_hash is skipped when serialized
    let private_lib = Library {
        id: "priv".to_string(),
        name: "Private".to_string(),
        path: PathBuf::from("/media/private"),
        paths: vec![PathBuf::from("/media/private")],
        media_type: MediaType::Movie,
        is_private: true,
        pin_hash: Some("secret_hash".to_string()),
        created_at: 1700000000,
    };
    let priv_json = serde_json::to_string(&private_lib).expect("serialize private");
    assert!(!priv_json.contains("secret_hash"));
    assert!(!priv_json.contains("pin_hash"));

    // Verify backwards-compatible deserialization when paths field is omitted
    let legacy_json = r#"{"id":"leg","name":"Legacy","path":"/media/leg","media_type":"movie","is_private":false,"created_at":1700000000}"#;
    let leg_lib: Library = serde_json::from_str(legacy_json).expect("deserialize legacy library");
    assert_eq!(leg_lib.paths, Vec::<PathBuf>::new());
}

#[test]
fn test_auth_and_user_models_serialization_roundtrip() {
    use kadr_core::models::{AuthClaims, LibraryAccessMode, User, UserRole};

    let user = User {
        id: "usr_abc123".to_string(),
        username: "ghareeb".to_string(),
        pin_hash: "$argon2id$...".to_string(),
        role: UserRole::Admin,
        created_at: 1700000000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    };

    let serialized = serde_json::to_string(&user).expect("serialization failed");
    assert!(!serialized.contains("avatar_color"));
    assert!(!serialized.contains("allowed_library_ids"));
    let deserialized: User = serde_json::from_str(&serialized).expect("deserialization failed");
    assert_eq!(user, deserialized);

    // Test alias deserialization for UserRole
    let role_admin: UserRole = serde_json::from_str("\"Admin\"").unwrap();
    assert_eq!(role_admin, UserRole::Admin);
    let role_admin_upper: UserRole = serde_json::from_str("\"ADMIN\"").unwrap();
    assert_eq!(role_admin_upper, UserRole::Admin);
    let role_admin_snake: UserRole = serde_json::from_str("\"admin\"").unwrap();
    assert_eq!(role_admin_snake, UserRole::Admin);

    let role_std: UserRole = serde_json::from_str("\"Standard\"").unwrap();
    assert_eq!(role_std, UserRole::Standard);
    let role_std_snake: UserRole = serde_json::from_str("\"standard\"").unwrap();
    assert_eq!(role_std_snake, UserRole::Standard);

    let claims = AuthClaims {
        sub: user.id.clone(),
        username: user.username.clone(),
        role: user.role,
        exp: 1700086400,
        iat: 1700000000,
        token_version: 0,
    };
    let claims_json = serde_json::to_string(&claims).expect("serialization failed");
    let deserialized_claims: AuthClaims =
        serde_json::from_str(&claims_json).expect("deserialization failed");
    assert_eq!(claims, deserialized_claims);
}

#[test]
fn test_playback_models_serialization_roundtrip() {
    use kadr_core::models::{PlaybackSession, PlaybackState, WatchState};

    let state = PlaybackState {
        user_id: "usr_1".to_string(),
        media_item_id: 42,
        playback_position_seconds: 3500,
        watch_state: WatchState::InProgress,
        last_watched_at: 1700003500,
        play_count: 2,
    };

    let serialized = serde_json::to_string(&state).expect("serialization failed");
    let deserialized: PlaybackState =
        serde_json::from_str(&serialized).expect("deserialization failed");
    assert_eq!(state, deserialized);

    // Test WatchState enum values
    let ws_unwatched: WatchState = serde_json::from_str("\"unwatched\"").unwrap();
    assert_eq!(ws_unwatched, WatchState::Unwatched);
    let ws_in_progress: WatchState = serde_json::from_str("\"in_progress\"").unwrap();
    assert_eq!(ws_in_progress, WatchState::InProgress);
    let ws_completed: WatchState = serde_json::from_str("\"completed\"").unwrap();
    assert_eq!(ws_completed, WatchState::Completed);

    let session = PlaybackSession {
        session_id: "sess_xyz".to_string(),
        user_id: "usr_1".to_string(),
        media_item_id: 42,
        duration_seconds: 7200,
        current_position_seconds: 3500,
        started_at: 1700000000,
        last_heartbeat_at: 1700003500,
    };

    let session_json = serde_json::to_string(&session).expect("serialization failed");
    let deserialized_session: PlaybackSession =
        serde_json::from_str(&session_json).expect("deserialization failed");
    assert_eq!(session, deserialized_session);
}

#[test]
fn test_user_has_pin_and_legacy_deserialization() {
    use kadr_core::models::{AuthClaims, User};

    // Legacy JSON without avatar_color or token_version deserializes cleanly
    let legacy_user_json = r##"{
        "id": "u-1",
        "username": "Kids",
        "pin_hash": "",
        "role": "standard",
        "created_at": 1700000000
    }"##;
    let user: User = serde_json::from_str(legacy_user_json).unwrap();
    assert!(!user.has_pin());
    assert_eq!(user.avatar_color, None);
    assert_eq!(user.token_version, 0);

    let pinned = User {
        pin_hash: "$argon2id$v=19$m=19456,t=2,p=1$salt$hash".to_string(),
        avatar_color: Some("#E50914".to_string()),
        token_version: 3,
        ..user
    };
    assert!(pinned.has_pin());

    // Legacy JWT claims without token_version default to 0
    let legacy_claims_json = r#"{
        "sub": "u-1",
        "username": "Kids",
        "role": "standard",
        "exp": 2000000000,
        "iat": 1999990000
    }"#;
    let claims: AuthClaims = serde_json::from_str(legacy_claims_json).unwrap();
    assert_eq!(claims.token_version, 0);
}

#[test]
fn test_validate_avatar_color_and_username() {
    use kadr_core::models::{validate_avatar_color, validate_username};

    assert_eq!(validate_avatar_color(" #e50914 ").unwrap(), "#E50914");
    assert_eq!(validate_avatar_color("#0EA5E9").unwrap(), "#0EA5E9");
    assert!(validate_avatar_color("e50914").is_err());
    assert!(validate_avatar_color("#FFF").is_err());
    assert!(validate_avatar_color("#GGGGGG").is_err());
    assert!(validate_avatar_color("").is_err());

    assert_eq!(validate_username("  Cinema Kids  ").unwrap(), "Cinema Kids");
    assert_eq!(validate_username("كادر").unwrap(), "كادر");
    assert!(validate_username("   ").is_err());
    assert!(validate_username(&"a".repeat(65)).is_err());
    assert!(validate_username("bad\nname").is_err());
}

#[test]
fn test_library_access_mode_and_user_helpers() {
    use kadr_core::models::{LibraryAccessEnvelope, LibraryAccessMode, User, UserRole};

    // Legacy JSON without library_access_mode or allowed_library_ids defaults to All + []
    let legacy_json = r#"{
        "id": "u-legacy",
        "username": "alice",
        "pin_hash": "",
        "role": "standard",
        "created_at": 1700000000
    }"#;
    let decoded: User = serde_json::from_str(legacy_json).expect("deserialize legacy user");
    assert_eq!(decoded.library_access_mode, LibraryAccessMode::All);
    assert!(decoded.allowed_library_ids.is_empty());
    assert!(decoded.has_unrestricted_library_access());
    assert!(decoded.can_access_library("any-lib"));

    // Selected Standard user only accesses listed libraries
    let kids = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: Some("#22C55E".to_string()),
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    assert!(!kids.has_unrestricted_library_access());
    assert!(kids.can_access_library("lib-kids"));
    assert!(!kids.can_access_library("lib-adult"));

    // Admin always has unrestricted access regardless of fields
    let admin = User {
        role: UserRole::Admin,
        pin_hash: "$argon2id$hash".to_string(),
        ..kids.clone()
    };
    assert!(admin.has_unrestricted_library_access());
    assert!(admin.can_access_library("lib-adult"));

    // LibraryAccessEnvelope visibility intersection (allowlist ∩ private unlock)
    let env = LibraryAccessEnvelope {
        unlocked_private_ids: vec![
            "lib-priv-allowed".to_string(),
            "lib-priv-blocked".to_string(),
        ],
        allowed_library_ids: Some(vec![
            "lib-public-allowed".to_string(),
            "lib-priv-allowed".to_string(),
            "lib-priv-locked".to_string(),
        ]),
    };
    assert!(env.is_library_visible("lib-public-allowed", false));
    assert!(env.is_library_visible("lib-priv-allowed", true));
    assert!(!env.is_library_visible("lib-priv-locked", true));
    assert!(!env.is_library_visible("lib-priv-blocked", true));
    assert!(!env.is_library_visible("lib-public-other", false));

    // LibraryAccessMode DB/serde helpers and unrestricted envelope
    assert_eq!(LibraryAccessMode::All.as_str(), "all");
    assert_eq!(LibraryAccessMode::Selected.as_str(), "selected");
    assert_eq!(
        LibraryAccessMode::from_db_str(" SELECTED "),
        LibraryAccessMode::Selected
    );
    assert_eq!(
        LibraryAccessMode::from_db_str("all"),
        LibraryAccessMode::All
    );
    assert_eq!(
        LibraryAccessMode::from_db_str("unexpected"),
        LibraryAccessMode::All
    );
    assert_eq!(
        serde_json::from_str::<LibraryAccessMode>("\"Selected\"").unwrap(),
        LibraryAccessMode::Selected
    );
    assert_eq!(
        serde_json::from_str::<LibraryAccessMode>("\"ALL\"").unwrap(),
        LibraryAccessMode::All
    );

    let unrestricted = LibraryAccessEnvelope::unrestricted(vec!["priv-1".to_string()]);
    assert!(unrestricted.can_access_library("any-lib"));
    assert!(unrestricted.is_library_visible("priv-1", true));
    assert!(!unrestricted.is_library_visible("priv-2", true));
}

#[test]
fn test_validate_server_name() {
    use kadr_core::models::{validate_server_name, SERVER_NAME_SETTING_KEY};

    assert_eq!(SERVER_NAME_SETTING_KEY, "server.name");
    assert_eq!(
        validate_server_name("  Boody's Cinema 🎬  ").unwrap(),
        "Boody's Cinema 🎬"
    );
    assert!(validate_server_name("").is_err());
    assert!(validate_server_name("   ").is_err());
    assert!(validate_server_name("Bad\nName").is_err());
    assert!(validate_server_name("Bad\0Name").is_err());
    let eighty = "A".repeat(80);
    assert_eq!(validate_server_name(&eighty).unwrap(), eighty);
    let eighty_one = "A".repeat(81);
    assert!(validate_server_name(&eighty_one).is_err());
}
