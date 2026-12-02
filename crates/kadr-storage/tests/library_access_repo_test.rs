use kadr_core::ast::WidgetFilterConfig;
use kadr_core::filter_ast::{FilterCondition, FilterNode, LogicalOp, SetOp, TextMatch};
use kadr_core::models::{
    Library, LibraryAccessEnvelope, LibraryAccessMode, MediaItem, MediaMetadata, MediaType,
    TechnicalInfo, User, UserRole,
};
use kadr_core::search::SearchQuery;
use kadr_storage::error::StorageError;
use kadr_storage::migrations::{migrations, run_migrations};
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    FavoritesRepository, LayoutOverrideRepository, LibraryRepository, MediaItemRepository,
    PlaylistRepository, SearchRepository, UserMutationError, UserRepository, UserUpdatePatch,
};
use rusqlite::params;
use std::path::PathBuf;
use tempfile::TempDir;

async fn setup_test_pool() -> (TempDir, kadr_storage::StoragePool) {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("library_access_test.db");
    let pool = create_pool(&db_path, 2).expect("create_pool");
    initialize_database(&pool)
        .await
        .expect("initialize_database");
    (dir, pool)
}

fn make_library(id: &str, name: &str, path: &str, is_private: bool) -> Library {
    Library {
        id: id.to_string(),
        name: name.to_string(),
        path: PathBuf::from(path),
        paths: vec![PathBuf::from(path)],
        media_type: MediaType::Movie,
        is_private,
        pin_hash: if is_private {
            Some("pin_hash".to_string())
        } else {
            None
        },
        created_at: 1_700_000_000,
    }
}

#[allow(clippy::too_many_arguments)]
fn make_media_item(
    library_id: &str,
    item_type: MediaType,
    title: &str,
    file_path: &str,
    year: i32,
    added_at: i64,
    genre: &str,
    rating: f32,
    poster: Option<&str>,
    backdrop: Option<&str>,
    series_title: Option<&str>,
    season: Option<u32>,
    episode: Option<u32>,
) -> MediaItem {
    MediaItem {
        id: None,
        library_id: library_id.to_string(),
        item_type,
        title: title.to_string(),
        original_title: None,
        release_year: Some(year),
        added_at,
        file_path: PathBuf::from(file_path),
        file_name: PathBuf::from(file_path)
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned(),
        file_size: 2048,
        technical: TechnicalInfo {
            duration_seconds: 5400,
            resolution: Some("1080p".to_string()),
            video_codec: Some("h264".to_string()),
            audio_codec: Some("aac".to_string()),
            audio_channels: Some(2),
            container: Some("mkv".to_string()),
            audio_tracks: Vec::new(),
        },
        metadata: MediaMetadata {
            overview: Some(format!("Overview for {title}")),
            director: Some(format!("Director {library_id}")),
            genres: vec![genre.to_string()],
            tags: vec![format!("tag-{library_id}")],
            studio: Some(format!("Studio {library_id}")),
            country: Some(format!("Country {library_id}")),
            language: Some("en".to_string()),
            rating: Some(rating),
            poster_path: poster.map(ToOwned::to_owned),
            backdrop_path: backdrop.map(ToOwned::to_owned),
            series_title: series_title.map(ToOwned::to_owned),
            season,
            episode,
            ..Default::default()
        },
        locked_fields: Vec::new(),
    }
}

async fn count_access_rows_for_user(pool: &kadr_storage::StoragePool, user_id: &str) -> i64 {
    let uid = user_id.to_string();
    let conn = pool.get().await.unwrap();
    conn.interact(move |c| {
        c.query_row(
            "SELECT COUNT(*) FROM user_library_access WHERE user_id = ?1",
            params![uid],
            |r| r.get::<_, i64>(0),
        )
        .unwrap()
    })
    .await
    .unwrap()
}

async fn raw_playlist_item_ids(pool: &kadr_storage::StoragePool, playlist_id: &str) -> Vec<i64> {
    let pid = playlist_id.to_string();
    let conn = pool.get().await.unwrap();
    conn.interact(move |c| {
        let mut stmt = c
            .prepare(
                "SELECT media_item_id FROM playlist_items
                 WHERE playlist_id = ?1
                 ORDER BY position ASC, added_at ASC",
            )
            .unwrap();
        stmt.query_map(params![pid], |r| r.get::<_, i64>(0))
            .unwrap()
            .map(|r| r.unwrap())
            .collect::<Vec<_>>()
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn test_migration_019_upgrades_pre_existing_users_to_all_and_preserves_fk_dependents() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db_path = dir.path().join("upgrade_018_to_019.db");
    let pool = create_pool(&db_path, 2).expect("create_pool");

    {
        let conn = pool.get().await.expect("pool get");
        conn.interact(|c| {
            migrations().to_version(c, 18).expect("migrate to v18");
            let v18: i32 = c
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert_eq!(v18, 18);

            c.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at, avatar_color, token_version)
                 VALUES ('u-admin', 'Admin', 'hash_a', 'admin', 1700000000, NULL, 0),
                        ('u-std', 'Nour', '', 'standard', 1700000100, '#22C55E', 2)",
                [],
            )
            .unwrap();
            c.execute(
                "INSERT INTO layout_overrides (screen_id, user_id, target_device, layout_json, updated_at)
                 VALUES ('home', 'u-std', 'web', '{\"id\":\"home\",\"title\":\"Home\",\"widgets\":[]}', 1700000200)",
                [],
            )
            .unwrap();

            run_migrations(c).expect("migrate to latest (v19)");
            let post_version: i32 = c
                .query_row("PRAGMA user_version", [], |r| r.get(0))
                .unwrap();
            assert!(post_version >= 19);
        })
        .await
        .unwrap();
    }

    let user_repo = UserRepository::new(pool.clone());
    let layout_repo = LayoutOverrideRepository::new(pool.clone());

    let std_user = user_repo.get_by_id("u-std").await.unwrap().unwrap();
    assert_eq!(std_user.library_access_mode, LibraryAccessMode::All);
    assert!(std_user.allowed_library_ids.is_empty());
    assert_eq!(std_user.token_version, 2);
    assert_eq!(layout_repo.list_all().await.unwrap().len(), 1);
}

#[tokio::test]
async fn test_user_repo_library_access_crud_cascade_and_invariants() {
    let (_dir, pool) = setup_test_pool().await;
    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());

    lib_repo
        .insert(&make_library("lib-kids", "Kids", "/media/kids", false))
        .await
        .unwrap();
    lib_repo
        .insert(&make_library(
            "lib-family",
            "Family",
            "/media/family",
            false,
        ))
        .await
        .unwrap();
    lib_repo
        .insert(&make_library("lib-adult", "Adult", "/media/adult", false))
        .await
        .unwrap();

    // Admin with All succeeds
    let admin = User {
        id: "admin-1".to_string(),
        username: "Admin".to_string(),
        pin_hash: "hash_admin".to_string(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    };
    user_repo.create_strict(&admin).await.unwrap();

    // Creating Admin with Selected fails with AdminCannotBeRestricted
    let restricted_admin = User {
        id: "admin-bad-1".to_string(),
        username: "BadAdmin1".to_string(),
        pin_hash: "hash_admin".to_string(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    assert!(matches!(
        user_repo.create_strict(&restricted_admin).await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));

    // Creating Admin with All + non-empty allowed_library_ids also fails
    let admin_with_ids = User {
        id: "admin-bad-2".to_string(),
        username: "BadAdmin2".to_string(),
        pin_hash: "hash_admin".to_string(),
        role: UserRole::Admin,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    assert!(matches!(
        user_repo.create_strict(&admin_with_ids).await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));

    // Unknown library ID fails with UnknownLibrary
    let bad_lib_user = User {
        id: "u-unknown-lib".to_string(),
        username: "GhostLibUser".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string(), "lib-does-not-exist".to_string()],
    };
    assert!(matches!(
        user_repo.create_strict(&bad_lib_user).await,
        Err(UserMutationError::UnknownLibrary(ref id)) if id == "lib-does-not-exist"
    ));

    // Standard user with Selected + unsorted/duplicated/whitespace IDs normalizes & persists
    let kids = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: Some("#22C55E".to_string()),
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec![
            "  lib-kids  ".to_string(),
            "lib-family".to_string(),
            "   ".to_string(),
            "lib-kids".to_string(),
        ],
    };
    user_repo.create_strict(&kids).await.unwrap();

    let expected_ids = vec!["lib-family".to_string(), "lib-kids".to_string()];
    let by_id = user_repo.get_by_id("u-kids").await.unwrap().unwrap();
    assert_eq!(by_id.library_access_mode, LibraryAccessMode::Selected);
    assert_eq!(by_id.allowed_library_ids, expected_ids);

    let by_name = user_repo.get_by_username("Kids").await.unwrap().unwrap();
    assert_eq!(by_name.library_access_mode, LibraryAccessMode::Selected);
    assert_eq!(by_name.allowed_library_ids, expected_ids);

    let all_users = user_repo.list_all().await.unwrap();
    let listed_kids = all_users.iter().find(|u| u.id == "u-kids").unwrap();
    assert_eq!(listed_kids.library_access_mode, LibraryAccessMode::Selected);
    assert_eq!(listed_kids.allowed_library_ids, expected_ids);
    let listed_admin = all_users.iter().find(|u| u.id == "admin-1").unwrap();
    assert_eq!(listed_admin.library_access_mode, LibraryAccessMode::All);
    assert!(listed_admin.allowed_library_ids.is_empty());

    // Updating Admin to Selected or passing non-empty allowed_library_ids fails
    assert!(matches!(
        user_repo
            .update_profile(
                "admin-1",
                UserUpdatePatch {
                    library_access_mode: Some(LibraryAccessMode::Selected),
                    allowed_library_ids: Some(vec!["lib-kids".to_string()]),
                    ..Default::default()
                },
            )
            .await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));
    assert!(matches!(
        user_repo
            .update_profile(
                "admin-1",
                UserUpdatePatch {
                    allowed_library_ids: Some(vec!["lib-kids".to_string()]),
                    ..Default::default()
                },
            )
            .await,
        Err(UserMutationError::AdminCannotBeRestricted)
    ));

    // Updating Standard user's allowed_library_ids does NOT bump token_version
    let updated_kids = user_repo
        .update_profile(
            "u-kids",
            UserUpdatePatch {
                allowed_library_ids: Some(vec!["lib-kids".to_string()]),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(!updated_kids.token_version_bumped);
    assert_eq!(updated_kids.user.token_version, 0);
    assert_eq!(
        updated_kids.user.library_access_mode,
        LibraryAccessMode::Selected
    );
    assert_eq!(
        updated_kids.user.allowed_library_ids,
        vec!["lib-kids".to_string()]
    );
    assert_eq!(count_access_rows_for_user(&pool, "u-kids").await, 1);

    // Updating Standard user with unknown library fails with UnknownLibrary
    assert!(matches!(
        user_repo
            .update_profile(
                "u-kids",
                UserUpdatePatch {
                    allowed_library_ids: Some(vec!["missing-lib".to_string()]),
                    ..Default::default()
                },
            )
            .await,
        Err(UserMutationError::UnknownLibrary(ref id)) if id == "missing-lib"
    ));

    // Promoting restricted Standard -> Admin resets library_access_mode to All,
    // clears user_library_access rows, and bumps token_version!
    let promoted = user_repo
        .update_profile(
            "u-kids",
            UserUpdatePatch {
                role: Some(UserRole::Admin),
                pin_hash: Some("hash_promoted".to_string()),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    assert!(promoted.token_version_bumped);
    assert_eq!(promoted.user.token_version, 1);
    assert_eq!(promoted.user.role, UserRole::Admin);
    assert_eq!(promoted.user.library_access_mode, LibraryAccessMode::All);
    assert!(promoted.user.allowed_library_ids.is_empty());
    assert_eq!(count_access_rows_for_user(&pool, "u-kids").await, 0);

    let reloaded_promoted = user_repo.get_by_id("u-kids").await.unwrap().unwrap();
    assert_eq!(
        reloaded_promoted.library_access_mode,
        LibraryAccessMode::All
    );
    assert!(reloaded_promoted.allowed_library_ids.is_empty());

    // Create two more restricted users (one via create_strict, one via non-strict create)
    // to verify ON DELETE CASCADE for both LibraryRepository::delete and delete_guarded.
    let guest_1 = User {
        id: "u-guest-1".to_string(),
        username: "Guest1".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-family".to_string(), "lib-kids".to_string()],
    };
    user_repo.create_strict(&guest_1).await.unwrap();

    let guest_2 = User {
        id: "u-guest-2".to_string(),
        username: "Guest2".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    user_repo.create(&guest_2).await.unwrap();
    assert_eq!(
        user_repo
            .get_by_id("u-guest-2")
            .await
            .unwrap()
            .unwrap()
            .allowed_library_ids,
        vec!["lib-kids".to_string()]
    );

    // Deleting a library cascades ON DELETE CASCADE on user_library_access
    assert!(lib_repo.delete("lib-family").await.unwrap());
    let guest_1_after_lib_del = user_repo.get_by_id("u-guest-1").await.unwrap().unwrap();
    assert_eq!(
        guest_1_after_lib_del.library_access_mode,
        LibraryAccessMode::Selected
    );
    assert_eq!(
        guest_1_after_lib_del.allowed_library_ids,
        vec!["lib-kids".to_string()]
    );

    // Deleting a user cascades ON DELETE CASCADE on user_library_access
    let deleted_guest_2 = user_repo.delete_guarded("u-guest-2").await.unwrap();
    assert_eq!(
        deleted_guest_2.allowed_library_ids,
        vec!["lib-kids".to_string()]
    );
    assert_eq!(count_access_rows_for_user(&pool, "u-guest-2").await, 0);
}

#[tokio::test]
async fn test_library_access_envelope_isolates_widgets_facets_fts_favorites_and_playlists() {
    let (_dir, pool) = setup_test_pool().await;
    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let search_repo = SearchRepository::new(pool.clone());
    let fav_repo = FavoritesRepository::new(pool.clone());
    let playlist_repo = PlaylistRepository::new(pool.clone());

    user_repo
        .create(&User {
            id: "u-admin".to_string(),
            username: "Admin".to_string(),
            pin_hash: "hash".to_string(),
            role: UserRole::Admin,
            created_at: 1_700_000_000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: LibraryAccessMode::All,
            allowed_library_ids: Vec::new(),
        })
        .await
        .unwrap();
    user_repo
        .create(&User {
            id: "u-viewer".to_string(),
            username: "Viewer".to_string(),
            pin_hash: String::new(),
            role: UserRole::Standard,
            created_at: 1_700_000_000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: LibraryAccessMode::Selected,
            allowed_library_ids: Vec::new(),
        })
        .await
        .unwrap();

    lib_repo
        .insert(&make_library("lib-kids", "Kids", "/media/kids", false))
        .await
        .unwrap();
    lib_repo
        .insert(&make_library("lib-adult", "Adult", "/media/adult", false))
        .await
        .unwrap();
    lib_repo
        .insert(&make_library("lib-vault", "Vault", "/media/vault", true))
        .await
        .unwrap();

    // Seed movies & episodes in all 3 libraries (shared search keyword "Adventure" + shared series "SharedSaga")
    let seed_items = vec![
        make_media_item(
            "lib-kids",
            MediaType::Movie,
            "Kids Adventure One",
            "/media/kids/adv1.mkv",
            2020,
            1_700_000_100,
            "Animation",
            8.1,
            Some("/art/kids1.jpg"),
            Some("/art/kids1_bg.jpg"),
            None,
            None,
            None,
        ),
        make_media_item(
            "lib-kids",
            MediaType::Movie,
            "Kids Adventure Two",
            "/media/kids/adv2.mkv",
            2022,
            1_700_000_200,
            "Animation",
            7.9,
            Some("/art/kids2.jpg"),
            None,
            None,
            None,
            None,
        ),
        make_media_item(
            "lib-adult",
            MediaType::Movie,
            "Adult Adventure",
            "/media/adult/adv_adult.mkv",
            1999,
            1_700_000_300,
            "Thriller",
            9.2,
            Some("/art/adult.jpg"),
            Some("/art/adult_bg.jpg"),
            None,
            None,
            None,
        ),
        make_media_item(
            "lib-vault",
            MediaType::Movie,
            "Vault Adventure",
            "/media/vault/adv_vault.mkv",
            2024,
            1_700_000_400,
            "Mystery",
            9.8,
            Some("/art/vault.jpg"),
            Some("/art/vault_bg.jpg"),
            None,
            None,
            None,
        ),
        make_media_item(
            "lib-kids",
            MediaType::Episode,
            "SharedSaga - S01E01",
            "/media/kids/saga_s01e01.mkv",
            2021,
            1_700_000_500,
            "Animation",
            8.0,
            None,
            None,
            Some("SharedSaga"),
            Some(1),
            Some(1),
        ),
        make_media_item(
            "lib-adult",
            MediaType::Episode,
            "SharedSaga - S01E02",
            "/media/adult/saga_s01e02.mkv",
            2021,
            1_700_000_501,
            "Thriller",
            8.5,
            None,
            None,
            Some("SharedSaga"),
            Some(1),
            Some(2),
        ),
        make_media_item(
            "lib-vault",
            MediaType::Episode,
            "SharedSaga - S01E03",
            "/media/vault/saga_s01e03.mkv",
            2021,
            1_700_000_502,
            "Mystery",
            9.0,
            None,
            None,
            Some("SharedSaga"),
            Some(1),
            Some(3),
        ),
    ];
    media_repo.upsert_batch(&seed_items).await.unwrap();

    let kids_1_id = media_repo
        .find_by_path("/media/kids/adv1.mkv")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let kids_2_id = media_repo
        .find_by_path("/media/kids/adv2.mkv")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let adult_id = media_repo
        .find_by_path("/media/adult/adv_adult.mkv")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();
    let vault_id = media_repo
        .find_by_path("/media/vault/adv_vault.mkv")
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();

    // Seed favorites across all 3 libraries for u-viewer
    fav_repo
        .add_favorite("u-viewer", kids_1_id, 100)
        .await
        .unwrap();
    fav_repo
        .add_favorite("u-viewer", adult_id, 200)
        .await
        .unwrap();
    fav_repo
        .add_favorite("u-viewer", vault_id, 300)
        .await
        .unwrap();

    // Seed a shared public playlist containing items from all 3 libraries
    let playlist = playlist_repo
        .create_playlist("pl-shared", "u-admin", "Household Mix", None, true)
        .await
        .unwrap();
    playlist_repo
        .add_items(&playlist.id, &[kids_1_id, kids_2_id, adult_id, vault_id])
        .await
        .unwrap();

    // Also seed an editable playlist owned by u-viewer containing items from all 3 libraries
    // (simulating a user whose library grants were narrowed after creating a playlist)
    let viewer_playlist = playlist_repo
        .create_playlist("pl-viewer", "u-viewer", "Viewer Queue", None, false)
        .await
        .unwrap();
    playlist_repo
        .add_items(
            &viewer_playlist.id,
            &[kids_1_id, adult_id, kids_2_id, vault_id],
        )
        .await
        .unwrap();

    // Envelope allowing ONLY lib-kids, EVEN THOUGH unlocked_private_ids contains lib-vault!
    let kids_env = LibraryAccessEnvelope {
        unlocked_private_ids: vec!["lib-vault".to_string()],
        allowed_library_ids: Some(vec!["lib-kids".to_string()]),
    };

    // 1. WidgetQueries / MediaItemRepository isolation
    let recent = media_repo
        .find_recently_added_paginated_for_user_with_access(
            None,
            Some("u-viewer"),
            20,
            0,
            &kids_env,
            None,
        )
        .await
        .unwrap();
    assert_eq!(recent.len(), 2);
    assert!(recent.iter().all(|i| i.library_id == "lib-kids"));

    let top_rated = media_repo
        .find_top_rated_paginated_for_user_with_access(
            None,
            Some("u-viewer"),
            20,
            0,
            &kids_env,
            None,
        )
        .await
        .unwrap();
    assert_eq!(top_rated.len(), 2);
    assert_eq!(top_rated[0].title, "Kids Adventure One");

    let thriller_genre = media_repo
        .find_by_genre_paginated_for_user_with_access(
            "Thriller",
            None,
            Some("u-viewer"),
            20,
            0,
            &kids_env,
            None,
        )
        .await
        .unwrap();
    assert!(thriller_genre.is_empty());

    let (adult_lib_items, adult_lib_total) = media_repo
        .find_by_library_paginated_for_user_with_access(
            "lib-adult",
            Some("u-viewer"),
            20,
            0,
            None,
            &kids_env,
            None,
        )
        .await
        .unwrap();
    assert!(adult_lib_items.is_empty());
    assert_eq!(adult_lib_total, 0);

    let spotlight = media_repo
        .find_spotlight_candidate_for_user_with_access(None, Some("u-viewer"), &kids_env, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(spotlight.library_id, "lib-kids");

    let episodes = media_repo
        .find_episodes_by_series_with_access("SharedSaga", &kids_env)
        .await
        .unwrap();
    assert_eq!(episodes.len(), 1);
    assert_eq!(episodes[0].library_id, "lib-kids");

    // Custom query with hostile NOT / OR FilterNode AST attempting to escape lib-kids
    let escape_filter = WidgetFilterConfig {
        all_libraries: true,
        rule_tree: Some(FilterNode::Group {
            op: LogicalOp::Or,
            negated: false,
            children: vec![
                FilterNode::Rule {
                    negated: true,
                    condition: FilterCondition::LibraryId {
                        op: SetOp::In,
                        values: vec!["lib-kids".to_string()],
                    },
                },
                FilterNode::Rule {
                    negated: false,
                    condition: FilterCondition::Title {
                        matcher: TextMatch::Contains {
                            value: "Adventure".to_string(),
                        },
                    },
                },
            ],
        }),
        ..Default::default()
    };
    let (custom_items, custom_total) = media_repo
        .find_custom_paginated_with_access(
            None,
            "u-viewer",
            20,
            0,
            None,
            &kids_env,
            Some(&escape_filter),
        )
        .await
        .unwrap();
    assert_eq!(custom_total, 2);
    assert!(custom_items.iter().all(|i| i.library_id == "lib-kids"));

    // 2. Catalog facets isolation
    let facets = media_repo
        .get_catalog_facets_with_access(None, &kids_env)
        .await
        .unwrap();
    assert_eq!(facets.genres, vec!["Animation".to_string()]);
    assert_eq!(facets.studios, vec!["Studio lib-kids".to_string()]);
    assert_eq!(facets.year_min, Some(2020));
    assert_eq!(facets.year_max, Some(2022));

    // 3. FTS5 Search isolation (even with unlock token for lib-vault!)
    let fts_res = search_repo
        .search_with_access(
            "u-viewer",
            &SearchQuery {
                q: "Adventure".to_string(),
                item_type: None,
                library_id: None,
                limit: 20,
            },
            &kids_env,
        )
        .await
        .unwrap();
    assert_eq!(fts_res.total, 2);
    assert!(fts_res.items.iter().all(|i| i.library_id == "lib-kids"));

    let fts_disallowed_lib = search_repo
        .search_with_access(
            "u-viewer",
            &SearchQuery {
                q: "Adventure".to_string(),
                item_type: None,
                library_id: Some("lib-adult".to_string()),
                limit: 20,
            },
            &kids_env,
        )
        .await
        .unwrap();
    assert_eq!(fts_disallowed_lib.total, 0);
    assert!(fts_disallowed_lib.items.is_empty());

    // 4. Empty allowlist Some(vec![]) executes cleanly with zero SQL syntax errors
    let empty_env = LibraryAccessEnvelope {
        unlocked_private_ids: vec!["lib-vault".to_string()],
        allowed_library_ids: Some(Vec::new()),
    };
    let (empty_custom, empty_total) = media_repo
        .find_custom_paginated_with_access(None, "u-viewer", 20, 0, None, &empty_env, None)
        .await
        .unwrap();
    assert!(empty_custom.is_empty());
    assert_eq!(empty_total, 0);

    let empty_facets = media_repo
        .get_catalog_facets_with_access(None, &empty_env)
        .await
        .unwrap();
    assert!(empty_facets.genres.is_empty());
    assert_eq!(empty_facets.year_min, None);

    let empty_fts = search_repo
        .search_with_access(
            "u-viewer",
            &SearchQuery {
                q: "Adventure".to_string(),
                item_type: None,
                library_id: None,
                limit: 20,
            },
            &empty_env,
        )
        .await
        .unwrap();
    assert_eq!(empty_fts.total, 0);

    let (empty_favs, empty_fav_total, empty_fav_locked) = fav_repo
        .list_favorites_with_access("u-viewer", None, None, 20, 0, None, &empty_env, None)
        .await
        .unwrap();
    assert!(empty_favs.is_empty());
    assert_eq!(empty_fav_total, 0);
    assert_eq!(empty_fav_locked, 0);

    // 5. FavoritesRepository locked_count scopes strictly to allowed libraries
    let kids_and_vault_locked_env = LibraryAccessEnvelope {
        unlocked_private_ids: Vec::new(),
        allowed_library_ids: Some(vec!["lib-kids".to_string(), "lib-vault".to_string()]),
    };
    let (fav_items, fav_visible_total, fav_locked_count) = fav_repo
        .list_favorites_with_access(
            "u-viewer",
            None,
            None,
            20,
            0,
            None,
            &kids_and_vault_locked_env,
            None,
        )
        .await
        .unwrap();
    assert_eq!(fav_visible_total, 1);
    assert_eq!(fav_items.len(), 1);
    assert_eq!(fav_items[0].1.id, Some(kids_1_id));
    // Only lib-vault is counted as locked; lib-adult is disallowed and completely excluded!
    assert_eq!(fav_locked_count, 1);

    let kids_only_no_unlock_env = LibraryAccessEnvelope {
        unlocked_private_ids: Vec::new(),
        allowed_library_ids: Some(vec!["lib-kids".to_string()]),
    };
    let (_, fav_kids_total, fav_kids_locked) = fav_repo
        .list_favorites_with_access(
            "u-viewer",
            None,
            None,
            20,
            0,
            None,
            &kids_only_no_unlock_env,
            None,
        )
        .await
        .unwrap();
    assert_eq!(fav_kids_total, 1);
    assert_eq!(fav_kids_locked, 0);

    // 6. PlaylistRepository: 3-state visibility (visible vs locked vs disallowed) + reorder preservation
    let (pl_items, pl_locked_for_kids) = playlist_repo
        .get_playlist_items_with_access(&playlist.id, &kids_env)
        .await
        .unwrap();
    assert_eq!(pl_items.len(), 2);
    assert_eq!(pl_items[0].1.id, Some(kids_1_id));
    assert_eq!(pl_items[1].1.id, Some(kids_2_id));
    // lib-vault is disallowed for kids_env, so locked_count MUST be 0!
    assert_eq!(pl_locked_for_kids, 0);

    let summary_for_kids = playlist_repo
        .get_playlist_summary_for_user_with_access(
            &playlist.id,
            "u-viewer",
            false,
            &kids_env,
            Some(adult_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary_for_kids.visible_item_count, 2);
    assert_eq!(summary_for_kids.locked_item_count, 0);
    assert_eq!(summary_for_kids.cover_poster_urls.len(), 2);
    assert_eq!(summary_for_kids.contains_queried_item, Some(false));

    let listed_for_kids = playlist_repo
        .list_playlists_for_user_with_access("u-viewer", false, &kids_env, Some(kids_1_id))
        .await
        .unwrap();
    let shared_in_list = listed_for_kids
        .iter()
        .find(|p| p.id == playlist.id)
        .unwrap();
    assert_eq!(shared_in_list.visible_item_count, 2);
    assert_eq!(shared_in_list.locked_item_count, 0);
    assert_eq!(shared_in_list.contains_queried_item, Some(true));

    // When lib-vault IS allowed but locked, locked_item_count == 1 (while lib-adult remains omitted)
    let summary_with_locked_vault = playlist_repo
        .get_playlist_summary_for_user_with_access(
            &playlist.id,
            "u-viewer",
            false,
            &kids_and_vault_locked_env,
            Some(vault_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary_with_locked_vault.visible_item_count, 2);
    assert_eq!(summary_with_locked_vault.locked_item_count, 1);
    assert_eq!(summary_with_locked_vault.contains_queried_item, Some(false));

    // Reordering visible items as restricted viewer preserves BOTH disallowed (adult_id) and private (vault_id) rows!
    assert!(matches!(
        playlist_repo
            .reorder_visible_items_with_access(
                &viewer_playlist.id,
                &[kids_2_id, kids_1_id, adult_id],
                &kids_env,
            )
            .await,
        Err(StorageError::InvalidInput(_))
    ));

    playlist_repo
        .reorder_visible_items_with_access(&viewer_playlist.id, &[kids_2_id, kids_1_id], &kids_env)
        .await
        .unwrap();

    let raw_after_reorder = raw_playlist_item_ids(&pool, &viewer_playlist.id).await;
    assert_eq!(
        raw_after_reorder,
        vec![kids_2_id, kids_1_id, adult_id, vault_id]
    );
}
