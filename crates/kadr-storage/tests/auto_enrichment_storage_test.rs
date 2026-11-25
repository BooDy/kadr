use std::path::PathBuf;
use tempfile::tempdir;

use kadr_core::models::{
    AutoEnrichmentPatch, Library, MediaItem, MediaMetadata, MediaType, MetadataUpdate,
    TechnicalInfo,
};
use kadr_core::search::SearchQuery;
use kadr_storage::pool::{create_pool, initialize_database};
use kadr_storage::repos::{LibraryRepository, MediaItemRepository, SearchRepository};

#[tokio::test]
async fn apply_auto_enrichment_upgrades_thumbnail_without_locking_and_survives_rescan_until_sidecar_added(
) {
    let dir = tempdir().unwrap();
    let pool = create_pool(dir.path().join("test.db"), 2).unwrap();
    initialize_database(&pool).await.unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool);

    let lib = Library {
        id: "lib-movies".to_string(),
        name: "Movies".to_string(),
        path: PathBuf::from("/media/movies"),
        paths: vec![PathBuf::from("/media/movies")],
        media_type: MediaType::Movie,
        is_private: false,
        pin_hash: None,
        created_at: 1000,
    };
    lib_repo.insert(&lib).await.unwrap();

    let mut initial_meta = MediaMetadata {
        poster_path: Some("/data/thumbnails/hash1.jpg".to_string()),
        ..Default::default()
    };
    initial_meta
        .extra
        .insert("poster_source".into(), serde_json::json!("thumbnail"));

    let movie = MediaItem {
        id: None,
        library_id: lib.id.clone(),
        item_type: MediaType::Movie,
        title: "Inception".to_string(),
        original_title: None,
        release_year: Some(2010),
        added_at: 1000,
        file_path: PathBuf::from("/media/movies/Inception.2010.mkv"),
        file_name: "Inception.2010.mkv".to_string(),
        file_size: 1024,
        technical: TechnicalInfo::default(),
        metadata: initial_meta,
        locked_fields: Vec::new(),
    };
    media_repo
        .upsert_batch(std::slice::from_ref(&movie))
        .await
        .unwrap();
    let saved = media_repo
        .find_by_path(std::path::Path::new("/media/movies/Inception.2010.mkv"))
        .await
        .unwrap()
        .unwrap();
    let item_id = saved.id.unwrap();

    let patch = AutoEnrichmentPatch {
        overview: Some("A thief who steals corporate secrets through dream-sharing.".into()),
        poster_path: Some("/data/artwork/item_1_poster.jpg".into()),
        poster_rev: Some(1764059000),
        release_year: Some(2010),
        director: Some("Christopher Nolan".into()),
        actors: vec!["Leonardo DiCaprio".into()],
        genres: vec!["Sci-Fi".into()],
        studio: None,
        rating: Some(8.8),
        imdb_id: Some("tt1375666".into()),
        tvmaze_id: None,
        attempted_at: 1764059000,
        matched: true,
    };

    let (enriched, changed) = media_repo
        .apply_auto_enrichment(item_id, &patch)
        .await
        .unwrap()
        .unwrap();
    assert!(changed);
    assert!(
        enriched.locked_fields.is_empty(),
        "auto-enrichment must not lock fields"
    );
    assert_eq!(
        enriched.metadata.overview.as_deref(),
        Some("A thief who steals corporate secrets through dream-sharing.")
    );
    assert_eq!(
        enriched.metadata.poster_path.as_deref(),
        Some("/data/artwork/item_1_poster.jpg")
    );
    assert_eq!(
        enriched
            .metadata
            .extra
            .get("poster_rev")
            .and_then(|v| v.as_i64()),
        Some(1764059000)
    );

    // 1. Rescan with NO sidecars (only ffmpeg thumbnail and overview=None): enriched values MUST survive
    media_repo
        .upsert_batch(std::slice::from_ref(&movie))
        .await
        .unwrap();
    let after_rescan = media_repo.get_by_id(item_id).await.unwrap().unwrap();
    assert_eq!(
        after_rescan.metadata.overview.as_deref(),
        Some("A thief who steals corporate secrets through dream-sharing.")
    );
    assert_eq!(
        after_rescan.metadata.poster_path.as_deref(),
        Some("/data/artwork/item_1_poster.jpg")
    );

    // 2. Rescan AFTER user drops local sidecar poster.jpg & .nfo on disk: local sidecars MUST win!
    let mut with_sidecar = movie;
    with_sidecar.metadata.overview = Some("Custom local NFO synopsis.".into());
    with_sidecar.metadata.poster_path = Some("/media/movies/poster.jpg".into());
    with_sidecar
        .metadata
        .extra
        .insert("poster_source".into(), serde_json::json!("sidecar"));
    media_repo.upsert_batch(&[with_sidecar]).await.unwrap();
    let after_sidecar = media_repo.get_by_id(item_id).await.unwrap().unwrap();
    assert_eq!(
        after_sidecar.metadata.overview.as_deref(),
        Some("Custom local NFO synopsis.")
    );
    assert_eq!(
        after_sidecar.metadata.poster_path.as_deref(),
        Some("/media/movies/poster.jpg")
    );
}

#[tokio::test]
async fn apply_auto_enrichment_never_overwrites_locked_or_existing_real_values() {
    let dir = tempdir().unwrap();
    let pool = create_pool(dir.path().join("test2.db"), 2).unwrap();
    initialize_database(&pool).await.unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool);

    let lib = Library {
        id: "lib-shows".to_string(),
        name: "Shows".to_string(),
        path: PathBuf::from("/media/shows"),
        paths: vec![PathBuf::from("/media/shows")],
        media_type: MediaType::Show,
        is_private: false,
        pin_hash: None,
        created_at: 1000,
    };
    lib_repo.insert(&lib).await.unwrap();

    let mut meta = MediaMetadata {
        poster_path: Some("/media/shows/Breaking Bad/poster.jpg".into()),
        ..Default::default()
    };
    meta.extra
        .insert("poster_source".into(), serde_json::json!("sidecar"));

    let show = MediaItem {
        id: None,
        library_id: lib.id.clone(),
        item_type: MediaType::Show,
        title: "Breaking Bad".to_string(),
        added_at: 1000,
        file_path: PathBuf::from("/media/shows/Breaking Bad"),
        metadata: meta,
        ..Default::default()
    };
    media_repo.upsert_batch(&[show]).await.unwrap();
    let saved = media_repo
        .find_show_by_title(&lib.id, "Breaking Bad")
        .await
        .unwrap()
        .unwrap();
    let id = saved.id.unwrap();

    // Lock overview via manual patch
    media_repo
        .update_metadata(
            id,
            &MetadataUpdate {
                overview: Some(Some("User curated overview".into())),
                ..Default::default()
            },
        )
        .await
        .unwrap();

    let patch = AutoEnrichmentPatch {
        overview: Some("Public scraped overview".into()),
        poster_path: Some("/data/artwork/item_1_poster.jpg".into()),
        poster_rev: Some(999),
        attempted_at: 2000,
        matched: true,
        ..Default::default()
    };
    let (res, changed) = media_repo
        .apply_auto_enrichment(id, &patch)
        .await
        .unwrap()
        .unwrap();
    assert!(!changed);
    assert_eq!(
        res.metadata.overview.as_deref(),
        Some("User curated overview")
    );
    assert_eq!(
        res.metadata.poster_path.as_deref(),
        Some("/media/shows/Breaking Bad/poster.jpg")
    );
}

#[tokio::test]
async fn apply_auto_enrichment_handles_missing_item_unmatched_bookkeeping_opportunistic_fields_and_fts(
) {
    let dir = tempdir().unwrap();
    let pool = create_pool(dir.path().join("test3.db"), 2).unwrap();
    initialize_database(&pool).await.unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let search_repo = SearchRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool);

    // Non-existent item returns Ok(None)
    assert!(media_repo
        .apply_auto_enrichment(999_999, &AutoEnrichmentPatch::default())
        .await
        .unwrap()
        .is_none());

    let lib = Library {
        id: "lib-shows-fts".to_string(),
        name: "TV Shows".to_string(),
        path: PathBuf::from("/media/tv"),
        paths: vec![PathBuf::from("/media/tv")],
        media_type: MediaType::Show,
        is_private: false,
        pin_hash: None,
        created_at: 1000,
    };
    lib_repo.insert(&lib).await.unwrap();

    let show = MediaItem {
        id: None,
        library_id: lib.id.clone(),
        item_type: MediaType::Show,
        title: "Severance".to_string(),
        original_title: None,
        release_year: None,
        added_at: 1000,
        file_path: PathBuf::from("/media/tv/Severance"),
        file_name: String::new(),
        file_size: 0,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata {
            studio: Some("Existing Local Studio".into()),
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };
    media_repo
        .upsert_batch(std::slice::from_ref(&show))
        .await
        .unwrap();
    let saved = media_repo
        .find_show_by_title(&lib.id, "Severance")
        .await
        .unwrap()
        .unwrap();
    let item_id = saved.id.unwrap();

    // 1. Unmatched attempt records bookkeeping without setting changed = true
    let unmatched_patch = AutoEnrichmentPatch {
        attempted_at: 1700000100,
        matched: false,
        ..Default::default()
    };
    let (after_unmatched, changed_unmatched) = media_repo
        .apply_auto_enrichment(item_id, &unmatched_patch)
        .await
        .unwrap()
        .unwrap();
    assert!(!changed_unmatched);
    assert!(after_unmatched.locked_fields.is_empty());
    assert_eq!(
        after_unmatched
            .metadata
            .extra
            .get("auto_enrich_attempted_at")
            .and_then(|v| v.as_i64()),
        Some(1700000100)
    );
    assert_eq!(
        after_unmatched
            .metadata
            .extra
            .get("auto_enrich_status")
            .and_then(|v| v.as_str()),
        Some("unmatched")
    );

    // 2. Matched attempt fills empty unlocked fields, preserves already-populated unlocked studio, and syncs FTS5
    let matched_patch = AutoEnrichmentPatch {
        overview: Some(
            "Mark leads a team of office workers whose memories were surgically divided.".into(),
        ),
        poster_path: Some("/data/artwork/item_severance_poster.jpg".into()),
        poster_rev: Some(1700000200),
        release_year: Some(2022),
        director: Some("Ben Stiller".into()),
        actors: vec!["Adam Scott".into(), "Britt Lower".into()],
        genres: vec!["Mystery".into(), "Sci-Fi".into()],
        studio: Some("Apple TV+".into()),
        rating: Some(8.7),
        imdb_id: Some("tt11280740".into()),
        tvmaze_id: Some(44933),
        attempted_at: 1700000200,
        matched: true,
    };
    let (enriched, changed_matched) = media_repo
        .apply_auto_enrichment(item_id, &matched_patch)
        .await
        .unwrap()
        .unwrap();
    assert!(changed_matched);
    assert!(enriched.locked_fields.is_empty());
    assert_eq!(enriched.release_year, Some(2022));
    assert_eq!(enriched.metadata.director.as_deref(), Some("Ben Stiller"));
    assert_eq!(enriched.metadata.actors, vec!["Adam Scott", "Britt Lower"]);
    assert_eq!(enriched.metadata.genres, vec!["Mystery", "Sci-Fi"]);
    assert_eq!(
        enriched.metadata.studio.as_deref(),
        Some("Existing Local Studio"),
        "already-present unlocked studio must not be overwritten"
    );
    assert_eq!(enriched.metadata.rating, Some(8.7));
    assert_eq!(
        enriched
            .metadata
            .extra
            .get("poster_source")
            .and_then(|v| v.as_str()),
        Some("downloaded")
    );
    assert_eq!(
        enriched
            .metadata
            .extra
            .get("imdb_id")
            .and_then(|v| v.as_str()),
        Some("tt11280740")
    );
    assert_eq!(
        enriched
            .metadata
            .extra
            .get("tvmaze_id")
            .and_then(|v| v.as_i64()),
        Some(44933)
    );
    assert_eq!(
        enriched
            .metadata
            .extra
            .get("auto_enrich_status")
            .and_then(|v| v.as_str()),
        Some("matched")
    );

    // FTS5 search finds newly enriched overview, director, and actors immediately via SQLite trigger
    let by_overview = search_repo
        .search(&SearchQuery::new("surgically"), "u1", &[])
        .await
        .unwrap();
    assert_eq!(by_overview.total, 1);
    assert_eq!(by_overview.items[0].id, item_id);
    assert!(by_overview.items[0].poster_url.ends_with("?v=1700000200"));
    assert!(!by_overview.items[0].poster_is_placeholder);

    let by_actor = search_repo
        .search(&SearchQuery::new("Britt Lower"), "u1", &[])
        .await
        .unwrap();
    assert_eq!(by_actor.total, 1);

    // 3. Rescan with empty scan fields preserves opportunistic fields and extra bookkeeping
    let bare_rescan = MediaItem {
        id: None,
        library_id: lib.id.clone(),
        item_type: MediaType::Show,
        title: "Severance".to_string(),
        release_year: None,
        added_at: 1000,
        file_path: PathBuf::from("/media/tv/Severance"),
        metadata: MediaMetadata::default(),
        ..Default::default()
    };
    media_repo
        .upsert_batch(std::slice::from_ref(&bare_rescan))
        .await
        .unwrap();
    let after_bare_rescan = media_repo.get_by_id(item_id).await.unwrap().unwrap();
    assert_eq!(after_bare_rescan.release_year, Some(2022));
    assert_eq!(
        after_bare_rescan.metadata.director.as_deref(),
        Some("Ben Stiller")
    );
    assert_eq!(
        after_bare_rescan.metadata.actors,
        vec!["Adam Scott", "Britt Lower"]
    );
    assert_eq!(after_bare_rescan.metadata.genres, vec!["Mystery", "Sci-Fi"]);
    assert_eq!(
        after_bare_rescan.metadata.studio.as_deref(),
        Some("Existing Local Studio")
    );
    assert_eq!(after_bare_rescan.metadata.rating, Some(8.7));
    assert_eq!(
        after_bare_rescan
            .metadata
            .extra
            .get("imdb_id")
            .and_then(|v| v.as_str()),
        Some("tt11280740")
    );
    assert_eq!(
        after_bare_rescan
            .metadata
            .extra
            .get("tvmaze_id")
            .and_then(|v| v.as_i64()),
        Some(44933)
    );
    assert_eq!(
        after_bare_rescan
            .metadata
            .extra
            .get("auto_enrich_attempted_at")
            .and_then(|v| v.as_i64()),
        Some(1700000200)
    );
    assert_eq!(
        after_bare_rescan
            .metadata
            .extra
            .get("auto_enrich_status")
            .and_then(|v| v.as_str()),
        Some("matched")
    );
    assert_eq!(
        after_bare_rescan
            .metadata
            .extra
            .get("poster_source")
            .and_then(|v| v.as_str()),
        Some("downloaded")
    );
    assert_eq!(
        after_bare_rescan
            .metadata
            .extra
            .get("poster_rev")
            .and_then(|v| v.as_i64()),
        Some(1700000200)
    );

    // 4. Rescan with a real local sidecar bumps poster_rev so clients reload the new sidecar
    let mut sidecar_rescan = bare_rescan;
    sidecar_rescan.metadata.poster_path = Some("/media/tv/Severance/poster.jpg".into());
    sidecar_rescan
        .metadata
        .extra
        .insert("poster_source".into(), serde_json::json!("sidecar"));
    media_repo.upsert_batch(&[sidecar_rescan]).await.unwrap();
    let after_sidecar = media_repo.get_by_id(item_id).await.unwrap().unwrap();
    assert_eq!(
        after_sidecar.metadata.poster_path.as_deref(),
        Some("/media/tv/Severance/poster.jpg")
    );
    let bumped_rev = after_sidecar
        .metadata
        .extra
        .get("poster_rev")
        .and_then(|v| v.as_i64())
        .expect("poster_rev should be set when sidecar arrives");
    assert!(
        bumped_rev > 1700000200,
        "expected bumped poster_rev > 1700000200, got {bumped_rev}"
    );
}

#[tokio::test]
async fn update_metadata_poster_override_advances_poster_rev_and_sets_manual_source() {
    let dir = tempdir().unwrap();
    let pool = create_pool(dir.path().join("test_manual_poster_rev.db"), 2).unwrap();
    initialize_database(&pool).await.unwrap();

    let lib_repo = LibraryRepository::new(pool.clone());
    let search_repo = SearchRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool);

    let lib = Library {
        id: "lib-manual-rev".to_string(),
        name: "Movies".to_string(),
        path: PathBuf::from("/media/movies"),
        paths: vec![PathBuf::from("/media/movies")],
        media_type: MediaType::Movie,
        is_private: false,
        pin_hash: None,
        created_at: 1000,
    };
    lib_repo.insert(&lib).await.unwrap();

    let movie = MediaItem {
        id: None,
        library_id: lib.id.clone(),
        item_type: MediaType::Movie,
        title: "Arrival".to_string(),
        original_title: None,
        release_year: Some(2016),
        added_at: 1000,
        file_path: PathBuf::from("/media/movies/Arrival.2016.mkv"),
        file_name: "Arrival.2016.mkv".to_string(),
        file_size: 2048,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata::default(),
        locked_fields: Vec::new(),
    };
    media_repo
        .upsert_batch(std::slice::from_ref(&movie))
        .await
        .unwrap();
    let item_id = media_repo
        .find_by_path(std::path::Path::new("/media/movies/Arrival.2016.mkv"))
        .await
        .unwrap()
        .unwrap()
        .id
        .unwrap();

    // Auto-enrich with a poster_rev slightly ahead of wall clock to verify monotonic max(now, prev + 1)
    let now_secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let initial_rev = now_secs + 500;
    let auto_patch = AutoEnrichmentPatch {
        overview: Some("Auto overview".into()),
        poster_path: Some("/data/artwork/item_1_poster.jpg".into()),
        poster_rev: Some(initial_rev),
        attempted_at: now_secs,
        matched: true,
        ..Default::default()
    };
    let (auto_item, changed) = media_repo
        .apply_auto_enrichment(item_id, &auto_patch)
        .await
        .unwrap()
        .unwrap();
    assert!(changed);
    assert_eq!(
        auto_item
            .metadata
            .extra
            .get("poster_source")
            .and_then(|v| v.as_str()),
        Some("downloaded")
    );
    assert_eq!(
        auto_item
            .metadata
            .extra
            .get("poster_rev")
            .and_then(|v| v.as_i64()),
        Some(initial_rev)
    );

    // Override poster via update_metadata (used by both Edit Metadata and TMDb Identify)
    let updated = media_repo
        .update_metadata(
            item_id,
            &MetadataUpdate {
                poster_path: Some(Some("/data/artwork/item_1_poster.jpg".into())),
                tmdb_id: Some(Some(329865)),
                ..Default::default()
            },
        )
        .await
        .unwrap()
        .unwrap();

    assert!(updated.locked_fields.iter().any(|f| f == "poster_path"));
    assert_eq!(
        updated
            .metadata
            .extra
            .get("poster_source")
            .and_then(|v| v.as_str()),
        Some("manual")
    );
    let next_rev = updated
        .metadata
        .extra
        .get("poster_rev")
        .and_then(|v| v.as_i64())
        .expect("poster_rev must be set after update_metadata poster override");
    assert_eq!(
        next_rev,
        initial_rev + 1,
        "poster_rev must monotonically advance past previous auto-enriched poster_rev"
    );

    // Search card poster_url immediately reflects the bumped cache-buster
    let search_hits = search_repo
        .search(&SearchQuery::new("Arrival"), "u1", &[])
        .await
        .unwrap();
    assert_eq!(search_hits.total, 1);
    assert!(
        search_hits.items[0]
            .poster_url
            .ends_with(&format!("?v={next_rev}")),
        "expected ?v={next_rev}, got {}",
        search_hits.items[0].poster_url
    );

    // Subsequent rescan preserves locked manual poster and bumped poster_rev
    media_repo
        .upsert_batch(std::slice::from_ref(&movie))
        .await
        .unwrap();
    let after_rescan = media_repo.get_by_id(item_id).await.unwrap().unwrap();
    assert_eq!(
        after_rescan
            .metadata
            .extra
            .get("poster_source")
            .and_then(|v| v.as_str()),
        Some("manual")
    );
    assert_eq!(
        after_rescan
            .metadata
            .extra
            .get("poster_rev")
            .and_then(|v| v.as_i64()),
        Some(next_rev)
    );
}
