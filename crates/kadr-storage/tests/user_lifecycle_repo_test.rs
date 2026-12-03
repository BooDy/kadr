use kadr_core::ast::{ScreenId, ScreenLayout, TargetDevice};
use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole, WatchState,
};
use kadr_storage::migrations::{migrations, run_migrations};
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    FavoritesRepository, LayoutOverrideRepository, LibraryRepository, MediaItemRepository,
    PlaybackRepository, PlaylistRepository, UserMutationError, UserRepository, UserUpdateOutcome,
    UserUpdatePatch,
};
use rusqlite::params;
use std::path::PathBuf;
use tempfile::TempDir;

async fn setup_test_pool() -> (TempDir, kadr_storage::StoragePool) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("user_lifecycle_test.db");
    let pool = create_pool(&db_path, 2).expect("create_pool");
    initialize_database(&pool)
        .await
        .expect("initialize_database");
    (dir, pool)
}

fn sample_user(id: &str, username: &str, pin_hash: &str, role: UserRole) -> User {
    User {
        id: id.to_string(),
        username: username.to_string(),
        pin_hash: pin_hash.to_string(),
        role,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    }
}

#[tokio::test]
async fn test_migration_018_upgrades_pre_existing_users_with_defaults_and_preserves_fk_dependents()
{
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade_017_to_018.db");
    let pool = create_pool(&db_path, 2).expect("create_pool");

    {
        let conn = pool.get().await.expect("pool get");
        conn.interact(|c| {
            // Migrate strictly up to 017 (pre-018 schema)
            migrations().to_version(c, 17).expect("migrate to v17");

            let pre_version: i32 = c
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(pre_version, 17);

            // Seed pre-018 5-column user rows and a FK-dependent layout_overrides row
            c.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params!["legacy_admin", "RootAdmin", "legacy_hash", "admin", 1_690_000_000_i64],
            )
            .unwrap();
            c.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params!["legacy_user", "omar", "legacy_user_hash", "standard", 1_690_000_100_i64],
            )
            .unwrap();
            c.execute(
                "INSERT INTO layout_overrides (screen_id, user_id, target_device, layout_json, updated_at)
                 VALUES ('home', 'legacy_user', 'web', '{\"id\":\"home\",\"title\":\"Home\",\"widgets\":[]}', 1_690_000_200)",
                [],
            )
            .unwrap();

            // Apply remaining migrations (018_user_lifecycle.sql+)
            run_migrations(c).expect("migrate to latest");

            let post_version: i32 = c
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert!(post_version >= 18);
        })
        .await
        .unwrap();
    }

    let user_repo = UserRepository::new(pool.clone());
    let layout_repo = LayoutOverrideRepository::new(pool.clone());

    let admin = user_repo
        .get_by_id("legacy_admin")
        .await
        .unwrap()
        .expect("legacy_admin must exist");
    assert_eq!(admin.username, "RootAdmin");
    assert_eq!(admin.role, UserRole::Admin);
    assert_eq!(admin.avatar_color, None);
    assert_eq!(admin.token_version, 0);
    assert!(admin.has_pin());

    let standard = user_repo
        .get_by_username("omar")
        .await
        .unwrap()
        .expect("legacy_user must exist");
    assert_eq!(standard.id, "legacy_user");
    assert_eq!(standard.avatar_color, None);
    assert_eq!(standard.token_version, 0);

    // list_all orders case-insensitively: "omar" before "RootAdmin"
    let all = user_repo.list_all().await.unwrap();
    let names: Vec<&str> = all.iter().map(|u| u.username.as_str()).collect();
    assert_eq!(names, vec!["omar", "RootAdmin"]);

    // Dependent row survived ALTER TABLE ADD COLUMN without table recreation
    assert_eq!(layout_repo.list_all().await.unwrap().len(), 1);

    // And ON DELETE CASCADE still functions after migration 018
    user_repo.delete_guarded("legacy_user").await.unwrap();
    assert!(layout_repo.list_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn test_create_strict_enforces_admin_pin_and_case_insensitive_username() {
    let (_dir, pool) = setup_test_pool().await;
    let repo = UserRepository::new(pool);

    // Admin without PIN is rejected
    let bad_admin = sample_user("a1", "Admin", "", UserRole::Admin);
    assert!(matches!(
        repo.create_strict(&bad_admin).await,
        Err(UserMutationError::AdminRequiresPin)
    ));

    // Admin with PIN succeeds and persists avatar_color
    let mut admin = sample_user("a1", "Admin", "argon2_admin", UserRole::Admin);
    admin.avatar_color = Some("#E50914".to_string());
    repo.create_strict(&admin).await.unwrap();
    let loaded_admin = repo.get_by_id("a1").await.unwrap().unwrap();
    assert_eq!(loaded_admin.avatar_color.as_deref(), Some("#E50914"));
    assert_eq!(loaded_admin.token_version, 0);

    // Standard without PIN succeeds
    let kids = sample_user("u1", "Kids", "", UserRole::Standard);
    repo.create_strict(&kids).await.unwrap();
    let loaded = repo.get_by_id("u1").await.unwrap().unwrap();
    assert!(!loaded.has_pin());
    assert_eq!(loaded.token_version, 0);
    assert_eq!(loaded.avatar_color, None);

    // Case-insensitive duplicate username is rejected
    let dup = sample_user("u2", "kids", "argon2_dup", UserRole::Standard);
    assert!(matches!(
        repo.create_strict(&dup).await,
        Err(UserMutationError::UsernameTaken(_))
    ));

    // list_all sorts case-insensitively (COLLATE NOCASE ASC)
    let zebra = sample_user("u3", "boris", "", UserRole::Standard);
    repo.create_strict(&zebra).await.unwrap();
    let all_names: Vec<String> = repo
        .list_all()
        .await
        .unwrap()
        .into_iter()
        .map(|u| u.username)
        .collect();
    assert_eq!(all_names, vec!["Admin", "boris", "Kids"]);
}

#[tokio::test]
async fn test_update_profile_token_version_and_last_admin_guards() {
    let (_dir, pool) = setup_test_pool().await;
    let repo = UserRepository::new(pool);

    repo.create_strict(&sample_user("a1", "Admin", "hash_1", UserRole::Admin))
        .await
        .unwrap();
    repo.create_strict(&sample_user("s1", "Viewer", "", UserRole::Standard))
        .await
        .unwrap();

    // Missing user returns NotFound
    assert!(matches!(
        repo.update_profile("missing", UserUpdatePatch::default())
            .await,
        Err(UserMutationError::NotFound(_))
    ));

    // Username + avatar_color update does NOT bump token_version
    let out1: UserUpdateOutcome = repo
        .update_profile(
            "s1",
            UserUpdatePatch {
                username: Some("Family".to_string()),
                avatar_color: Some(Some("#0EA5E9".to_string())),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!out1.token_version_bumped);
    assert_eq!(out1.user.token_version, 0);
    assert_eq!(out1.user.username, "Family");
    assert_eq!(out1.user.avatar_color.as_deref(), Some("#0EA5E9"));

    // Case-only rename of own username succeeds without UsernameTaken
    let self_case = repo
        .update_profile(
            "s1",
            UserUpdatePatch {
                username: Some("family".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert_eq!(self_case.user.username, "family");
    assert!(!self_case.token_version_bumped);

    // Renaming to another user's username (case-insensitively) fails with UsernameTaken
    assert!(matches!(
        repo.update_profile(
            "s1",
            UserUpdatePatch {
                username: Some("ADMIN".to_string()),
                ..Default::default()
            },
        )
        .await,
        Err(UserMutationError::UsernameTaken(_))
    ));

    // Clearing an Admin's PIN while remaining Admin fails with AdminRequiresPin
    assert!(matches!(
        repo.update_profile(
            "a1",
            UserUpdatePatch {
                pin_hash: Some(String::new()),
                ..Default::default()
            },
        )
        .await,
        Err(UserMutationError::AdminRequiresPin)
    ));

    // Promoting PIN-less standard user to Admin without PIN fails
    assert!(matches!(
        repo.update_profile(
            "s1",
            UserUpdatePatch {
                role: Some(UserRole::Admin),
                ..Default::default()
            },
        )
        .await,
        Err(UserMutationError::AdminRequiresPin)
    ));

    // Demoting sole Admin fails with LastAdmin
    assert!(matches!(
        repo.update_profile(
            "a1",
            UserUpdatePatch {
                role: Some(UserRole::Standard),
                ..Default::default()
            },
        )
        .await,
        Err(UserMutationError::LastAdmin)
    ));

    // Promoting s1 to Admin WITH a PIN bumps token_version
    let promoted = repo
        .update_profile(
            "s1",
            UserUpdatePatch {
                role: Some(UserRole::Admin),
                pin_hash: Some("hash_s1_admin".to_string()),
                avatar_color: Some(None), // clears avatar_color
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(promoted.token_version_bumped);
    assert_eq!(promoted.user.token_version, 1);
    assert_eq!(promoted.user.role, UserRole::Admin);
    assert_eq!(promoted.user.avatar_color, None);

    // Persisted fields match outcome on subsequent read
    let persisted_s1 = repo.get_by_id("s1").await.unwrap().unwrap();
    assert_eq!(persisted_s1.token_version, 1);
    assert_eq!(persisted_s1.role, UserRole::Admin);
    assert_eq!(persisted_s1.avatar_color, None);

    // Now that 2 admins exist, demoting a1 succeeds and bumps a1's token_version
    let demoted = repo
        .update_profile(
            "a1",
            UserUpdatePatch {
                role: Some(UserRole::Standard),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(demoted.token_version_bumped);
    assert_eq!(demoted.user.token_version, 1);
    assert_eq!(demoted.user.role, UserRole::Standard);

    // Clearing a Standard user's PIN bumps token_version
    let cleared_pin = repo
        .update_profile(
            "a1",
            UserUpdatePatch {
                pin_hash: Some(String::new()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(cleared_pin.token_version_bumped);
    assert_eq!(cleared_pin.user.token_version, 2);
    assert!(!cleared_pin.user.has_pin());
}

#[tokio::test]
async fn test_delete_guarded_enforces_last_admin_and_cascades_all_user_data() {
    let (_dir, pool) = setup_test_pool().await;
    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let fav_repo = FavoritesRepository::new(pool.clone());
    let playlist_repo = PlaylistRepository::new(pool.clone());
    let layout_repo = LayoutOverrideRepository::new(pool.clone());

    user_repo
        .create_strict(&sample_user("a1", "Admin", "hash_a1", UserRole::Admin))
        .await
        .unwrap();
    user_repo
        .create_strict(&sample_user("u1", "Alice", "hash_u1", UserRole::Standard))
        .await
        .unwrap();

    // Missing user cannot be deleted
    assert!(matches!(
        user_repo.delete_guarded("does_not_exist").await,
        Err(UserMutationError::NotFound(_))
    ));

    // Sole admin cannot be deleted
    assert!(matches!(
        user_repo.delete_guarded("a1").await,
        Err(UserMutationError::LastAdmin)
    ));

    // Seed media + playback + favorite + playlist (+ playlist_items) + scoped layout for u1
    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/movies"),
            paths: vec![PathBuf::from("/movies")],
            media_type: MediaType::Movie,
            is_private: false,
            pin_hash: None,
            created_at: 100,
        })
        .await
        .unwrap();
    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Solaris".to_string(),
            original_title: None,
            release_year: Some(1972),
            added_at: 200,
            file_path: PathBuf::from("/movies/solaris.mkv"),
            file_name: "solaris.mkv".to_string(),
            file_size: 1024,
            technical: TechnicalInfo {
                duration_seconds: 3600,
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();
    let item_id = media_repo.list_by_library("movies", 1, 0).await.unwrap()[0]
        .id
        .unwrap();

    playback_repo
        .upsert_progress("u1", item_id, 600, WatchState::InProgress, 500)
        .await
        .unwrap();
    fav_repo.add_favorite("u1", item_id, 500).await.unwrap();
    let pl = playlist_repo
        .create_playlist("pl_u1", "u1", "Alice Queue", None, false)
        .await
        .unwrap();
    playlist_repo.add_items(&pl.id, &[item_id]).await.unwrap();
    layout_repo
        .upsert(
            "home",
            Some("u1"),
            TargetDevice::Web,
            &ScreenLayout::new(ScreenId::Home, "Home", Vec::new()),
            500,
        )
        .await
        .unwrap();

    let deleted = user_repo.delete_guarded("u1").await.unwrap();
    assert_eq!(deleted.username, "Alice");
    assert!(user_repo.get_by_id("u1").await.unwrap().is_none());
    assert!(playback_repo
        .get_state("u1", item_id)
        .await
        .unwrap()
        .is_none());
    assert!(!fav_repo.is_favorite("u1", item_id).await.unwrap());
    assert!(playlist_repo
        .get_playlist_raw(&pl.id)
        .await
        .unwrap()
        .is_none());
    assert!(layout_repo.list_all().await.unwrap().is_empty());
}

#[tokio::test]
async fn test_bootstrap_initial_admin_atomic_guard_and_server_name() {
    use kadr_core::models::{LibraryAccessMode, SERVER_NAME_SETTING_KEY};
    use kadr_storage::repos::SettingsRepository;

    let (_dir, pool) = setup_test_pool().await;
    let user_repo = UserRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool.clone());

    // Rejects PIN-less admin
    let mut bad_admin = sample_user("a-0", "admin", "", UserRole::Admin);
    assert!(matches!(
        user_repo.bootstrap_initial_admin(&bad_admin, None).await,
        Err(UserMutationError::AdminRequiresPin)
    ));

    // Rejects non-Admin, Selected access mode, or non-empty allowed_library_ids
    let non_admin = sample_user("s-0", "viewer", "$argon2id$hash", UserRole::Standard);
    assert!(matches!(
        user_repo.bootstrap_initial_admin(&non_admin, None).await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));

    bad_admin.pin_hash = "$argon2id$hash".to_string();
    bad_admin.library_access_mode = LibraryAccessMode::Selected;
    assert!(matches!(
        user_repo.bootstrap_initial_admin(&bad_admin, None).await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));

    bad_admin.library_access_mode = LibraryAccessMode::All;
    bad_admin.allowed_library_ids = vec!["movies".to_string()];
    assert!(matches!(
        user_repo.bootstrap_initial_admin(&bad_admin, None).await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));

    // First valid bootstrap succeeds and persists server.name atomically
    let mut admin = sample_user("admin-1", "Owner", "$argon2id$hash", UserRole::Admin);
    admin.avatar_color = Some("#E50914".to_string());
    user_repo
        .bootstrap_initial_admin(&admin, Some("Living Room Cinema"))
        .await
        .expect("first bootstrap must succeed");

    assert_eq!(user_repo.count().await.unwrap(), 1);
    let persisted = user_repo.get_by_id("admin-1").await.unwrap().unwrap();
    assert_eq!(persisted.username, "Owner");
    assert_eq!(persisted.role, UserRole::Admin);
    assert_eq!(persisted.avatar_color.as_deref(), Some("#E50914"));
    assert_eq!(
        settings_repo
            .get(SERVER_NAME_SETTING_KEY)
            .await
            .unwrap()
            .as_deref(),
        Some("Living Room Cinema")
    );

    // Second bootstrap fails with SetupAlreadyCompleted and leaves server.name & users untouched
    let second_admin = sample_user("admin-2", "Attacker", "$argon2id$other", UserRole::Admin);
    assert!(matches!(
        user_repo
            .bootstrap_initial_admin(&second_admin, Some("Hijacked Server"))
            .await,
        Err(UserMutationError::SetupAlreadyCompleted)
    ));
    assert_eq!(user_repo.count().await.unwrap(), 1);
    assert_eq!(
        settings_repo
            .get(SERVER_NAME_SETTING_KEY)
            .await
            .unwrap()
            .as_deref(),
        Some("Living Room Cinema")
    );

    // Optional server_name (None / whitespace-only) leaves server.name unset on a fresh DB
    let (_dir2, pool2) = setup_test_pool().await;
    let user_repo2 = UserRepository::new(pool2.clone());
    let settings_repo2 = SettingsRepository::new(pool2);
    user_repo2
        .bootstrap_initial_admin(&admin, Some("   "))
        .await
        .expect("bootstrap without server_name must succeed");
    assert_eq!(user_repo2.count().await.unwrap(), 1);
    assert_eq!(
        settings_repo2.get(SERVER_NAME_SETTING_KEY).await.unwrap(),
        None
    );
}

#[tokio::test]
async fn test_bootstrap_initial_admin_concurrent_race_allows_exactly_one_winner() {
    use kadr_core::models::SERVER_NAME_SETTING_KEY;
    use kadr_storage::repos::SettingsRepository;

    let (_dir, pool) = setup_test_pool().await;
    let user_repo_a = UserRepository::new(pool.clone());
    let user_repo_b = UserRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool);

    let admin_a = sample_user(
        "admin-race-a",
        "AlphaAdmin",
        "$argon2id$hash_a",
        UserRole::Admin,
    );
    let admin_b = sample_user(
        "admin-race-b",
        "BetaAdmin",
        "$argon2id$hash_b",
        UserRole::Admin,
    );

    let (res_a, res_b) = tokio::join!(
        user_repo_a.bootstrap_initial_admin(&admin_a, Some("Alpha Cinema")),
        user_repo_b.bootstrap_initial_admin(&admin_b, Some("Beta Cinema")),
    );

    match (&res_a, &res_b) {
        (Ok(()), Err(UserMutationError::SetupAlreadyCompleted)) => {
            let winner = user_repo_a
                .get_by_id("admin-race-a")
                .await
                .unwrap()
                .expect("AlphaAdmin should exist");
            assert_eq!(winner.username, "AlphaAdmin");
            assert!(user_repo_a
                .get_by_id("admin-race-b")
                .await
                .unwrap()
                .is_none());
            assert_eq!(
                settings_repo
                    .get(SERVER_NAME_SETTING_KEY)
                    .await
                    .unwrap()
                    .as_deref(),
                Some("Alpha Cinema")
            );
        }
        (Err(UserMutationError::SetupAlreadyCompleted), Ok(())) => {
            let winner = user_repo_a
                .get_by_id("admin-race-b")
                .await
                .unwrap()
                .expect("BetaAdmin should exist");
            assert_eq!(winner.username, "BetaAdmin");
            assert!(user_repo_a
                .get_by_id("admin-race-a")
                .await
                .unwrap()
                .is_none());
            assert_eq!(
                settings_repo
                    .get(SERVER_NAME_SETTING_KEY)
                    .await
                    .unwrap()
                    .as_deref(),
                Some("Beta Cinema")
            );
        }
        other => panic!("expected one Ok(()) and one Err(SetupAlreadyCompleted), got: {other:?}"),
    }

    assert_eq!(user_repo_a.count().await.unwrap(), 1);
}
