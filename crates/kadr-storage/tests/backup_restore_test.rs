use std::path::PathBuf;

use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo, User, UserRole,
};
use kadr_core::search::SearchQuery;
use kadr_core::subtitles::{SubtitleFormat, SubtitleSource, SubtitleTrack};
use kadr_storage::backup::{
    restore_database_online, vacuum_into_file, validate_and_prepare_restore_db,
    BackupValidationError, SQLITE_HEADER_MAGIC,
};
use kadr_storage::migrations::latest_schema_version;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, SearchRepository, SettingsRepository,
    SubtitleRepository, UserRepository,
};
use tempfile::TempDir;

#[tokio::test]
async fn test_vacuum_into_validate_and_online_restore_roundtrip() {
    let dir = TempDir::new().unwrap();
    let db_path = dir.path().join("kadr.db");
    let pool = create_pool(&db_path, 4).unwrap();
    initialize_database(&pool).await.unwrap();

    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let settings_repo = SettingsRepository::new(pool.clone());
    let search_repo = SearchRepository::new(pool.clone());

    let admin = User {
        id: "admin-1".to_string(),
        username: "AdminOne".to_string(),
        pin_hash: "hash-1234".to_string(),
        role: UserRole::Admin,
        created_at: 1000,
        avatar_color: Some("#E11D48".to_string()),
        token_version: 0,
        library_access_mode: Default::default(),
        allowed_library_ids: Vec::new(),
    };
    user_repo
        .bootstrap_initial_admin(&admin, Some("Before Backup Server"))
        .await
        .unwrap();
    let loaded_admin = user_repo.get_by_id("admin-1").await.unwrap().unwrap();
    assert_eq!(loaded_admin.role, UserRole::Admin);

    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/media/movies"),
            paths: vec![PathBuf::from("/media/movies")],
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut meta = MediaMetadata {
        poster_path: Some("/data/artwork/item_1_poster.jpg".to_string()),
        backdrop_path: Some("/data/artwork/item_1_backdrop.jpg".to_string()),
        ..Default::default()
    };
    meta.extra.insert(
        "poster_source".to_string(),
        serde_json::json!("auto_public"),
    );

    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Arrival".to_string(),
            original_title: None,
            release_year: Some(2016),
            file_path: PathBuf::from("/media/movies/Arrival.2016.mkv"),
            file_name: "Arrival.2016.mkv".to_string(),
            file_size: 1024,
            added_at: 1000,
            technical: TechnicalInfo {
                duration_seconds: 6960,
                video_codec: Some("h264".to_string()),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: meta,
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();

    // 1. Snapshot online via VACUUM INTO
    let backup_path = dir.path().join("backups").join("kadr-manual-test.db");
    let size = vacuum_into_file(&pool, &backup_path).await.unwrap();
    assert!(size > 4096);
    let raw_header = std::fs::read(&backup_path).unwrap();
    assert!(raw_header.starts_with(SQLITE_HEADER_MAGIC));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let file_mode = std::fs::metadata(&backup_path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(file_mode, 0o600);
        let dir_mode = std::fs::metadata(backup_path.parent().unwrap())
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(dir_mode, 0o700);
    }

    // 2. Validate snapshot
    let info = validate_and_prepare_restore_db(&backup_path).unwrap();
    assert_eq!(info.migrated_schema_version, latest_schema_version());
    assert_eq!(info.admin_count, 1);
    assert_eq!(info.library_count, 1);
    assert_eq!(info.media_item_count, 1);

    // 3. Mutate live database heavily (change server.name, insert extra movie)
    settings_repo
        .set("server.name", "Mutated Server")
        .await
        .unwrap();
    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Blade Runner 2049".to_string(),
            original_title: None,
            release_year: Some(2017),
            file_path: PathBuf::from("/media/movies/BR2049.mkv"),
            file_name: "BR2049.mkv".to_string(),
            file_size: 2048,
            added_at: 2000,
            technical: TechnicalInfo::default(),
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();
    assert_eq!(media_repo.list_cache_references().await.unwrap().len(), 2);

    // 4. Online restore overwrites live WAL DB without recreating pool
    restore_database_online(&pool, &backup_path).await.unwrap();

    assert_eq!(
        settings_repo.get("server.name").await.unwrap().as_deref(),
        Some("Before Backup Server")
    );
    let refs = media_repo.list_cache_references().await.unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(
        refs[0].file_path,
        PathBuf::from("/media/movies/Arrival.2016.mkv")
    );

    // FTS5 search index remains healthy immediately after online restore
    let fts_hits = search_repo
        .search(&SearchQuery::new("Arrival"), "admin-1", &[])
        .await
        .unwrap();
    assert_eq!(fts_hits.items.len(), 1);
    let post_hits = search_repo
        .search(&SearchQuery::new("Blade"), "admin-1", &[])
        .await
        .unwrap();
    assert!(post_hits.items.is_empty());
}

#[tokio::test]
async fn test_validate_rejects_invalid_future_non_kadr_and_adminless_backups_and_upgrades_older_schema(
) {
    let dir = TempDir::new().unwrap();

    // 0. Missing or empty file -> EmptyOrMissing; tiny (< 100 bytes) -> NotSqlite
    let missing = dir.path().join("does-not-exist.db");
    assert!(matches!(
        validate_and_prepare_restore_db(&missing),
        Err(BackupValidationError::EmptyOrMissing)
    ));
    let empty = dir.path().join("empty.db");
    std::fs::write(&empty, b"").unwrap();
    assert!(matches!(
        validate_and_prepare_restore_db(&empty),
        Err(BackupValidationError::EmptyOrMissing)
    ));

    // 1. Non-SQLite file (>= 100 bytes so header magic check runs)
    let bogus = dir.path().join("bogus.db");
    std::fs::write(&bogus, [b'x'; 256]).unwrap();
    assert!(matches!(
        validate_and_prepare_restore_db(&bogus),
        Err(BackupValidationError::NotSqlite)
    ));

    // 2. Non-Kadr SQLite file
    let foreign_db = dir.path().join("foreign.db");
    {
        let conn = rusqlite::Connection::open(&foreign_db).unwrap();
        conn.execute_batch("CREATE TABLE notes (id INTEGER PRIMARY KEY, body TEXT);")
            .unwrap();
    }
    assert!(matches!(
        validate_and_prepare_restore_db(&foreign_db),
        Err(BackupValidationError::NotKadrDatabase)
    ));

    // 3. Future schema version (> latest_schema_version())
    let future_db = dir.path().join("future.db");
    {
        let conn = rusqlite::Connection::open(&future_db).unwrap();
        conn.execute_batch(&format!(
            "PRAGMA user_version = {};",
            latest_schema_version() + 5
        ))
        .unwrap();
    }
    assert!(matches!(
        validate_and_prepare_restore_db(&future_db),
        Err(BackupValidationError::NewerSchema { .. })
    ));

    // 4. Empty Kadr schema with 0 admins -> NoAdminUser
    let no_admin_db = dir.path().join("noadmin.db");
    let pool = create_pool(&no_admin_db, 1).unwrap();
    initialize_database(&pool).await.unwrap();
    let snap_no_admin = dir.path().join("noadmin-snap.db");
    vacuum_into_file(&pool, &snap_no_admin).await.unwrap();
    assert!(matches!(
        validate_and_prepare_restore_db(&snap_no_admin),
        Err(BackupValidationError::NoAdminUser)
    ));

    // 5. Older Kadr schema (e.g. first 15 migrations only) upgrades cleanly via run_migrations
    let older_db = dir.path().join("older_v15.db");
    {
        let mut conn = rusqlite::Connection::open(&older_db).unwrap();
        kadr_storage::migrations::migrations()
            .to_version(&mut conn, 15)
            .unwrap();
        conn.execute(
            "INSERT INTO users (id, username, role, pin_hash, created_at) VALUES ('u1', 'OldAdmin', 'admin', 'hash', 100)",
            [],
        )
        .unwrap();
    }
    let upgraded = validate_and_prepare_restore_db(&older_db).unwrap();
    assert_eq!(upgraded.original_schema_version, 15);
    assert_eq!(upgraded.migrated_schema_version, latest_schema_version());
    assert_eq!(upgraded.admin_count, 1);
}

#[tokio::test]
async fn test_cache_reference_queries_and_clear_missing_artwork_slots() {
    let dir = TempDir::new().unwrap();
    let pool = create_pool(dir.path().join("kadr.db"), 2).unwrap();
    initialize_database(&pool).await.unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let sub_repo = SubtitleRepository::new(pool.clone());

    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/movies"),
            media_type: MediaType::Movie,
            created_at: 1,
            ..Default::default()
        })
        .await
        .unwrap();

    let mut meta = MediaMetadata {
        poster_path: Some("/data/artwork/item_1_poster.jpg".to_string()),
        backdrop_path: Some("/data/artwork/item_1_backdrop.jpg".to_string()),
        ..Default::default()
    };
    meta.extra.insert(
        "poster_source".to_string(),
        serde_json::json!("auto_public"),
    );

    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Dune".to_string(),
            original_title: None,
            release_year: Some(2021),
            file_path: PathBuf::from("/movies/Dune.mkv"),
            file_name: "Dune.mkv".to_string(),
            file_size: 500,
            added_at: 1,
            technical: TechnicalInfo {
                duration_seconds: 9000,
                video_codec: Some("hevc".to_string()),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: meta,
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();

    let refs = media_repo.list_cache_references().await.unwrap();
    assert_eq!(refs.len(), 1);
    let item_id = refs[0].id;
    assert_eq!(refs[0].item_type, MediaType::Movie);
    assert_eq!(
        refs[0].poster_path.as_deref(),
        Some("/data/artwork/item_1_poster.jpg")
    );
    assert_eq!(
        refs[0].backdrop_path.as_deref(),
        Some("/data/artwork/item_1_backdrop.jpg")
    );

    sub_repo
        .create(&SubtitleTrack {
            id: 0,
            media_item_id: item_id,
            source: SubtitleSource::Downloaded,
            language: "en".to_string(),
            title: Some("English".to_string()),
            format: SubtitleFormat::Srt,
            file_path: Some("/data/subtitles/1/os_100.srt".to_string()),
            stream_index: None,
            is_default: false,
            is_forced: false,
            created_at: 10,
        })
        .await
        .unwrap();
    assert_eq!(sub_repo.list_all().await.unwrap().len(), 1);

    assert!(!media_repo
        .clear_missing_artwork_slots(item_id, false, false)
        .await
        .unwrap());
    assert!(media_repo
        .clear_missing_artwork_slots(item_id, true, false)
        .await
        .unwrap());
    assert!(!media_repo
        .clear_missing_artwork_slots(item_id, true, false)
        .await
        .unwrap());
    let updated = media_repo.find_by_id(item_id).await.unwrap().unwrap();
    assert!(updated.metadata.poster_path.is_none());
    assert!(!updated.metadata.extra.contains_key("poster_source"));
    assert!(!updated.metadata.extra.contains_key("poster_rev"));
    assert_eq!(
        updated.metadata.backdrop_path.as_deref(),
        Some("/data/artwork/item_1_backdrop.jpg")
    );
}
