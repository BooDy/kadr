// crates/kadr-server/tests/widget_resolver_test.rs
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use kadr_core::ast::{
    QueryMacro, ScreenId, ScreenLayout, WidgetFilterConfig, WidgetNode, WidgetQueryBinding,
};
use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, PlaybackState, TechnicalInfo, User, UserRole,
    WatchState,
};
use kadr_server::layout::default_home_layout;
use kadr_server::resolver::{to_card_view_model, to_card_view_model_with_favorite, WidgetResolver};
use kadr_storage::pool::{create_in_memory_pool, create_pool, initialize_database};
use kadr_storage::repos::{
    LibraryRepository, MediaItemRepository, PlaybackRepository, UserRepository,
};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[test]
fn test_card_normalization_movie_and_episode() {
    let now = now_secs();

    // 1. Movie with 4K resolution, release year, poster and backdrop
    let movie_4k = MediaItem {
        id: Some(10),
        library_id: "movies".to_string(),
        item_type: MediaType::Movie,
        title: "Interstellar".to_string(),
        original_title: None,
        release_year: Some(2014),
        added_at: now - 30 * 86400, // 30 days ago (not NEW)
        file_path: PathBuf::from("/media/movies/Interstellar.mkv"),
        file_name: "Interstellar.mkv".to_string(),
        file_size: 25_000_000_000,
        technical: TechnicalInfo {
            duration_seconds: 10140,
            resolution: Some("4K UHD".to_string()),
            video_codec: Some("hevc".to_string()),
            audio_codec: Some("aac".to_string()),
            audio_channels: Some(6),
            container: Some("mkv".to_string()),
            ..Default::default()
        },
        metadata: MediaMetadata {
            poster_path: Some("/artwork/interstellar_poster.jpg".to_string()),
            backdrop_path: Some("/artwork/interstellar_backdrop.jpg".to_string()),
            rating: Some(8.7),
            genres: vec!["Sci-Fi".to_string(), "Adventure".to_string()],
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };

    let card_4k = to_card_view_model(&movie_4k, None);
    assert_eq!(card_4k.id, 10);
    assert_eq!(card_4k.title, "Interstellar");
    assert_eq!(card_4k.subtitle.as_deref(), Some("2014 • 4K UHD"));
    assert_eq!(card_4k.media_type, "movie");
    assert_eq!(
        card_4k.poster_url.as_deref(),
        Some("/api/v1/artwork/10/poster")
    );
    assert_eq!(
        card_4k.backdrop_url.as_deref(),
        Some("/api/v1/artwork/10/backdrop")
    );
    assert_eq!(card_4k.rating, Some(8.7));
    assert_eq!(card_4k.release_year, Some(2014));
    assert_eq!(card_4k.badge.as_deref(), Some("4K"));
    assert_eq!(card_4k.playback_progress, None);
    assert_eq!(card_4k.duration_seconds, Some(10140));
    assert!(!card_4k.is_favorite);
    let card_4k_json = serde_json::to_value(&card_4k).unwrap();
    assert!(card_4k_json.get("is_favorite").is_none());
    assert_eq!(card_4k_json["duration_seconds"], 10140);

    let card_4k_fav = to_card_view_model_with_favorite(&movie_4k, None, true);
    assert!(card_4k_fav.is_favorite);
    let card_4k_fav_json = serde_json::to_value(&card_4k_fav).unwrap();
    assert_eq!(card_4k_fav_json["is_favorite"], true);

    // 2. Movie with InProgress playback -> badge must be RESUME, progress calculated
    let playback = PlaybackState {
        user_id: "user-1".to_string(),
        media_item_id: 10,
        playback_position_seconds: 5070, // 50%
        watch_state: WatchState::InProgress,
        last_watched_at: now,
        play_count: 0,
    };
    let card_resumed = to_card_view_model(&movie_4k, Some(&playback));
    assert_eq!(card_resumed.badge.as_deref(), Some("RESUME"));
    let progress = card_resumed.playback_progress.expect("missing progress");
    assert!((progress - 0.5).abs() < 0.01);

    // 3. Movie added recently (within 14 days) -> badge NEW
    let movie_recent = MediaItem {
        id: Some(11),
        library_id: "movies".to_string(),
        item_type: MediaType::Movie,
        title: "Dune: Part Two".to_string(),
        original_title: None,
        release_year: Some(2024),
        added_at: now - 3 * 86400, // 3 days ago -> NEW
        file_path: PathBuf::from("/media/movies/Dune2.mkv"),
        file_name: "Dune2.mkv".to_string(),
        file_size: 15_000_000_000,
        technical: TechnicalInfo {
            duration_seconds: 9960,
            resolution: Some("1080p".to_string()),
            ..Default::default()
        },
        metadata: MediaMetadata::default(),
        locked_fields: Vec::new(),
    };
    let card_recent = to_card_view_model(&movie_recent, None);
    assert_eq!(card_recent.badge.as_deref(), Some("NEW"));
    assert_eq!(card_recent.subtitle.as_deref(), Some("2024 • 1080p"));

    // 4. Episode card with series_title, season, and episode
    let episode = MediaItem {
        id: Some(20),
        library_id: "shows".to_string(),
        item_type: MediaType::Episode,
        title: "Good News About Hell".to_string(),
        original_title: None,
        release_year: Some(2022),
        added_at: now - 50 * 86400,
        file_path: PathBuf::from("/media/shows/Severance/S01E01.mkv"),
        file_name: "S01E01.mkv".to_string(),
        file_size: 2_000_000_000,
        technical: TechnicalInfo {
            duration_seconds: 3420,
            resolution: Some("1080p".to_string()),
            ..Default::default()
        },
        metadata: MediaMetadata {
            series_title: Some("Severance".to_string()),
            season: Some(1),
            episode: Some(1),
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };
    let card_ep = to_card_view_model(&episode, None);
    assert_eq!(card_ep.title, "Good News About Hell");
    assert_eq!(card_ep.subtitle.as_deref(), Some("S01E01 - Severance"));
    assert_eq!(card_ep.media_type, "episode");

    // 5. Episode without series_title
    let episode_no_series = MediaItem {
        id: Some(21),
        library_id: "shows".to_string(),
        item_type: MediaType::Episode,
        title: "Pilot".to_string(),
        original_title: None,
        release_year: Some(2020),
        added_at: now - 50 * 86400,
        file_path: PathBuf::from("/media/shows/Unknown/S01E02.mkv"),
        file_name: "S01E02.mkv".to_string(),
        file_size: 1_000_000_000,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata {
            season: Some(1),
            episode: Some(2),
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };
    let card_ep2 = to_card_view_model(&episode_no_series, None);
    assert_eq!(card_ep2.subtitle.as_deref(), Some("S01E02"));
    assert_eq!(card_ep2.duration_seconds, None);
    let card_ep2_json = serde_json::to_value(&card_ep2).unwrap();
    assert!(card_ep2_json.get("duration_seconds").is_none());
}

async fn setup_test_environment() -> (
    WidgetResolver,
    MediaItemRepository,
    PlaybackRepository,
    i64,
    i64,
    i64,
) {
    let pool = create_in_memory_pool().expect("failed to create in-memory pool");
    setup_test_environment_with_pool(pool).await
}

async fn setup_test_environment_with_pool(
    pool: kadr_storage::StoragePool,
) -> (
    WidgetResolver,
    MediaItemRepository,
    PlaybackRepository,
    i64,
    i64,
    i64,
) {
    initialize_database(&pool)
        .await
        .expect("failed to run migrations");

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());

    user_repo
        .create(&User {
            id: "user-1".to_string(),
            username: "tester".to_string(),
            pin_hash: "hash".to_string(),
            role: UserRole::Standard,
            created_at: 1000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: Default::default(),
            allowed_library_ids: Vec::new(),
        })
        .await
        .unwrap();

    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/media/movies"),
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    lib_repo
        .insert(&Library {
            id: "shows".to_string(),
            name: "Shows".to_string(),
            path: PathBuf::from("/media/shows"),
            media_type: MediaType::Show,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let now = now_secs();

    let items = vec![
        // Item 1: Spotlight movie (4K, high rating, backdrop)
        MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Spotlight Movie".to_string(),
            original_title: None,
            release_year: Some(2023),
            added_at: now - 20 * 86400,
            file_path: PathBuf::from("/media/movies/spotlight.mkv"),
            file_name: "spotlight.mkv".to_string(),
            file_size: 20_000_000_000,
            technical: TechnicalInfo {
                duration_seconds: 7200,
                resolution: Some("4K".to_string()),
                video_codec: Some("hevc".to_string()),
                audio_codec: Some("truehd".to_string()),
                audio_channels: Some(8),
                container: Some("mkv".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata {
                overview: Some("A breathtaking spotlight film.".to_string()),
                backdrop_path: Some("/artwork/spotlight_backdrop.jpg".to_string()),
                poster_path: Some("/artwork/spotlight_poster.jpg".to_string()),
                rating: Some(9.5),
                genres: vec!["Sci-Fi".to_string(), "Action".to_string()],
                ..Default::default()
            },
            locked_fields: Vec::new(),
        },
        // Item 2: Movie in progress for user-1
        MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Continue Movie".to_string(),
            original_title: None,
            release_year: Some(2021),
            added_at: now - 21 * 86400,
            file_path: PathBuf::from("/media/movies/continue.mkv"),
            file_name: "continue.mkv".to_string(),
            file_size: 10_000_000_000,
            technical: TechnicalInfo {
                duration_seconds: 6000,
                resolution: Some("1080p".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata {
                overview: Some("An engaging thriller.".to_string()),
                rating: Some(8.1),
                genres: vec!["Thriller".to_string()],
                ..Default::default()
            },
            locked_fields: Vec::new(),
        },
        // Item 3: Show container
        MediaItem {
            id: None,
            library_id: "shows".to_string(),
            item_type: MediaType::Show,
            title: "Dark Matter".to_string(),
            original_title: None,
            release_year: Some(2024),
            added_at: now - 22 * 86400,
            file_path: PathBuf::from("/media/shows/DarkMatter"),
            file_name: "DarkMatter".to_string(),
            file_size: 0,
            technical: TechnicalInfo::default(),
            metadata: MediaMetadata {
                overview: Some("Multiverse thriller series.".to_string()),
                rating: Some(8.9),
                genres: vec!["Sci-Fi".to_string(), "Drama".to_string()],
                ..Default::default()
            },
            locked_fields: Vec::new(),
        },
        // Item 4: Dark Matter Episode 1
        MediaItem {
            id: None,
            library_id: "shows".to_string(),
            item_type: MediaType::Episode,
            title: "Dark Matter - S01E01 - Are You Happy?".to_string(),
            original_title: None,
            release_year: Some(2024),
            added_at: now - 23 * 86400,
            file_path: PathBuf::from("/media/shows/DarkMatter/S01E01.mkv"),
            file_name: "S01E01.mkv".to_string(),
            file_size: 3_000_000_000,
            technical: TechnicalInfo {
                duration_seconds: 3000,
                resolution: Some("4K".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata {
                series_title: Some("Dark Matter".to_string()),
                season: Some(1),
                episode: Some(1),
                overview: Some("Jason Dessen is abducted.".to_string()),
                rating: Some(8.5),
                genres: vec!["Sci-Fi".to_string()],
                ..Default::default()
            },
            locked_fields: Vec::new(),
        },
        // Item 5: Dark Matter Episode 2
        MediaItem {
            id: None,
            library_id: "shows".to_string(),
            item_type: MediaType::Episode,
            title: "Dark Matter - S01E02 - Trip of a Lifetime".to_string(),
            original_title: None,
            release_year: Some(2024),
            added_at: now - 24 * 86400,
            file_path: PathBuf::from("/media/shows/DarkMatter/S01E02.mkv"),
            file_name: "S01E02.mkv".to_string(),
            file_size: 3_000_000_000,
            technical: TechnicalInfo {
                duration_seconds: 3100,
                resolution: Some("4K".to_string()),
                ..Default::default()
            },
            metadata: MediaMetadata {
                series_title: Some("Dark Matter".to_string()),
                season: Some(1),
                episode: Some(2),
                overview: Some("Jason wakes up in a different life.".to_string()),
                rating: Some(8.7),
                genres: vec!["Sci-Fi".to_string()],
                ..Default::default()
            },
            locked_fields: Vec::new(),
        },
    ];

    media_repo
        .upsert_batch(&items)
        .await
        .expect("upsert failed");

    let spotlight = media_repo
        .find_spotlight_candidate(None, &[], None)
        .await
        .unwrap()
        .expect("spotlight item");
    let spotlight_id = spotlight.id.unwrap();

    let cont_movie = media_repo
        .get_by_id(spotlight_id + 1)
        .await
        .unwrap()
        .expect("continue movie");
    let cont_movie_id = cont_movie.id.unwrap();

    let show = media_repo
        .get_by_id(spotlight_id + 2)
        .await
        .unwrap()
        .expect("show item");
    let show_id = show.id.unwrap();

    // Set playback in-progress for user-1 on cont_movie
    playback_repo
        .upsert_progress("user-1", cont_movie_id, 3000, WatchState::InProgress, now)
        .await
        .expect("upsert progress failed");

    let resolver = WidgetResolver::new(media_repo.clone(), playback_repo.clone());
    (
        resolver,
        media_repo,
        playback_repo,
        spotlight_id,
        cont_movie_id,
        show_id,
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn test_concurrent_home_screen_resolution() {
    let temp_dir = tempfile::tempdir().expect("failed to create temp dir");
    let db_path = temp_dir.path().join("concurrent_home_resolver.db");
    let pool = create_pool(&db_path, 8).expect("failed to create WAL file pool");
    let (resolver, _, _, spotlight_id, cont_movie_id, _) =
        setup_test_environment_with_pool(pool.clone()).await;

    // 0. Exercise cold multi-connection WAL pool spin-up with a parallel burst of screen resolutions.
    // All 4 concurrent requests fan out across 6 widgets each without SQLITE_BUSY or dropped widgets.
    let burst_futures = (0..4).map(|_| resolver.resolve_screen(default_home_layout(), "user-1"));
    let burst_results = futures::future::join_all(burst_futures).await;
    for burst_screen in &burst_results {
        assert_eq!(burst_screen.widgets.len(), 7);
    }

    // Measure warmed concurrent resolution across the pooled WAL reader connections.
    // Production target in optimized builds is < 50ms; allow a 2000ms ceiling here so unoptimized
    // debug builds under heavy parallel `cargo test --workspace` CPU/IO load do not flake on OS
    // scheduling jitter while still catching 5000ms `busy_timeout` lock stalls or sequential hangs.
    let home_layout = default_home_layout();
    let start_time = std::time::Instant::now();
    let resolved = resolver.resolve_screen(home_layout, "user-1").await;
    let elapsed = start_time.elapsed();

    assert!(
        elapsed < std::time::Duration::from_millis(2000),
        "Screen resolution took {}ms, exceeding 2000ms debug-build ceiling",
        elapsed.as_millis()
    );

    assert_eq!(resolved.id, ScreenId::Home);
    assert_eq!(resolved.title, "Home");
    assert_eq!(resolved.widgets.len(), 7);

    // 1. Verify HeroBanner spotlight
    let hero = resolved.widgets.iter().find(|w| w.id() == "home_spotlight");
    assert!(hero.is_some(), "Hero banner missing");
    if let Some(WidgetNode::HeroBanner { data, .. }) = hero {
        let card = data.as_ref().expect("hero card not populated");
        assert_eq!(card.id, spotlight_id);
        assert_eq!(card.title, "Spotlight Movie");
        assert_eq!(card.badge.as_deref(), Some("4K"));
    } else {
        panic!("home_spotlight is not HeroBanner");
    }

    // 2. Verify Continue Watching carousel
    let cont = resolved
        .widgets
        .iter()
        .find(|w| w.id() == "continue_watching");
    assert!(cont.is_some(), "Continue watching carousel missing");
    if let Some(WidgetNode::Carousel { items, .. }) = cont {
        let cards = items
            .as_ref()
            .expect("continue watching items not populated");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, cont_movie_id);
        assert_eq!(cards[0].title, "Continue Movie");
        assert_eq!(cards[0].badge.as_deref(), Some("RESUME"));
        let progress = cards[0].playback_progress.expect("missing progress");
        assert!((progress - 0.5).abs() < 0.01);
    } else {
        panic!("continue_watching is not Carousel");
    }

    // 3. Verify Recently Added carousel
    let recent = resolved.widgets.iter().find(|w| w.id() == "recently_added");
    assert!(recent.is_some(), "Recently added carousel missing");
    if let Some(WidgetNode::Carousel { items, .. }) = recent {
        let cards = items.as_ref().expect("recently added items not populated");
        assert!(!cards.is_empty());
        // Verify spotlight movie is first (highest added_at)
        assert_eq!(cards[0].id, spotlight_id);
    } else {
        panic!("recently_added is not Carousel");
    }

    // 4. Verify Top Rated carousel
    let top_rated = resolved.widgets.iter().find(|w| w.id() == "top_rated");
    assert!(top_rated.is_some(), "Top rated carousel missing");
    if let Some(WidgetNode::Carousel { items, .. }) = top_rated {
        let cards = items.as_ref().expect("top rated items not populated");
        assert!(!cards.is_empty());
        // Highest rating is spotlight movie (9.5)
        assert_eq!(cards[0].id, spotlight_id);
        assert_eq!(cards[0].rating, Some(9.5));
    } else {
        panic!("top_rated is not Carousel");
    }

    // 5. Verify Action & Sci-Fi genre shelves
    let action_shelf = resolved.widgets.iter().find(|w| w.id() == "genre_action");
    if let Some(WidgetNode::Carousel { items, .. }) = action_shelf {
        let cards = items.as_ref().expect("genre_action items not populated");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0].id, spotlight_id);
    } else {
        panic!("genre_action is missing or not Carousel");
    }

    let scifi_shelf = resolved.widgets.iter().find(|w| w.id() == "genre_scifi");
    if let Some(WidgetNode::Carousel { items, .. }) = scifi_shelf {
        let cards = items.as_ref().expect("genre_scifi items not populated");
        assert_eq!(cards.len(), 2);
    } else {
        panic!("genre_scifi is missing or not Carousel");
    }
}

#[tokio::test]
async fn test_resolve_widget_data_pagination_and_genres() {
    let (resolver, _, _, _, _, _) = setup_test_environment().await;

    // Test GenreShelf for Action
    let action_binding = WidgetQueryBinding::new(QueryMacro::GenreShelf {
        genre: "Action".to_string(),
    })
    .with_limit(5);

    let (cards, next_cursor, _) = resolver
        .resolve_widget_data(&action_binding, "user-1", 0)
        .await
        .expect("resolve widget data failed");

    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].title, "Spotlight Movie");
    assert_eq!(next_cursor, None); // count < limit

    // Test LibraryItems
    let lib_binding = WidgetQueryBinding::new(QueryMacro::LibraryItems {
        library_id: "movies".to_string(),
    })
    .with_limit(1);

    let (cards, next_cursor, total_count) = resolver
        .resolve_widget_data(&lib_binding, "user-1", 0)
        .await
        .expect("resolve library items failed");

    assert_eq!(cards.len(), 1);
    assert_eq!(total_count, Some(2));
    assert_eq!(next_cursor, Some("1".to_string()));
}

#[tokio::test]
async fn test_resolve_item_details_movie_and_show() {
    let (resolver, _, _, spotlight_id, _, show_id) = setup_test_environment().await;

    // 1. Resolve Movie item details
    let movie_details = resolver
        .resolve_item_details(spotlight_id, "user-1")
        .await
        .expect("resolve failed")
        .expect("movie details not found");

    assert_eq!(movie_details.card.id, spotlight_id);
    assert_eq!(movie_details.card.title, "Spotlight Movie");
    assert_eq!(
        movie_details.overview.as_deref(),
        Some("A breathtaking spotlight film.")
    );
    assert_eq!(movie_details.genres, vec!["Sci-Fi", "Action"]);
    assert_eq!(movie_details.duration_seconds, Some(7200));
    assert_eq!(
        movie_details.stream_url,
        format!("/api/v1/stream/{spotlight_id}")
    );
    assert_eq!(movie_details.episodes, None);
    assert!(movie_details.technical.is_some());
    assert_eq!(
        movie_details
            .technical
            .as_ref()
            .unwrap()
            .resolution
            .as_deref(),
        Some("4K")
    );

    // 2. Resolve Series item details with child episodes
    let show_details = resolver
        .resolve_item_details(show_id, "user-1")
        .await
        .expect("resolve failed")
        .expect("show details not found");

    assert_eq!(show_details.card.id, show_id);
    assert_eq!(show_details.card.title, "Dark Matter");
    assert_eq!(show_details.stream_url, format!("/api/v1/stream/{show_id}"));

    let episodes = show_details.episodes.expect("missing episodes");
    assert_eq!(episodes.len(), 2);
    assert_eq!(
        episodes[0].subtitle.as_deref(),
        Some("S01E01 - Dark Matter")
    );
    assert_eq!(
        episodes[1].subtitle.as_deref(),
        Some("S01E02 - Dark Matter")
    );

    // 3. Resolve non-existent item -> None
    let missing = resolver
        .resolve_item_details(99999, "user-1")
        .await
        .expect("resolve missing item returned error");
    assert!(missing.is_none());
}

#[tokio::test]
async fn test_resolve_widget_data_recently_added_exclude_genres() {
    let (resolver, media_repo, _, _, _, _) = setup_test_environment().await;
    let now = now_secs();

    // Insert a horror movie
    let horror_movie = MediaItem {
        id: None,
        library_id: "movies".to_string(),
        item_type: MediaType::Movie,
        title: "The Shining".to_string(),
        original_title: None,
        release_year: Some(1980),
        added_at: now - 5 * 86400,
        file_path: PathBuf::from("/media/movies/TheShining.mkv"),
        file_name: "TheShining.mkv".to_string(),
        file_size: 15_000_000_000,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata {
            genres: vec!["Horror".to_string(), "Mystery".to_string()],
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };
    media_repo.upsert_batch(&[horror_movie]).await.unwrap();

    // Query without filter -> The Shining is present
    let unfiltered_binding = WidgetQueryBinding::new(QueryMacro::RecentlyAdded).with_limit(10);
    let (unfiltered_cards, _, _) = resolver
        .resolve_widget_data(&unfiltered_binding, "user-1", 0)
        .await
        .expect("unfiltered query failed");
    assert!(unfiltered_cards.iter().any(|c| c.title == "The Shining"));

    // Query with exclude_genres: ["Horror"] -> The Shining is excluded
    let filtered_binding = WidgetQueryBinding::new(QueryMacro::RecentlyAdded)
        .with_limit(10)
        .with_filters(WidgetFilterConfig {
            exclude_genres: vec!["Horror".to_string()],
            ..Default::default()
        });
    let (filtered_cards, _, _) = resolver
        .resolve_widget_data(&filtered_binding, "user-1", 0)
        .await
        .expect("filtered query failed");
    assert!(!filtered_cards.iter().any(|c| c.title == "The Shining"));
    assert!(!filtered_cards.is_empty());
}

#[tokio::test]
async fn test_resolve_widget_data_continue_watching_exclude_library() {
    let (resolver, _, _, _, cont_movie_id, _) = setup_test_environment().await;

    // Without filters: continue_watching has "Continue Movie" (from "movies" library)
    let binding_unfiltered = WidgetQueryBinding::new(QueryMacro::ContinueWatching).with_limit(10);
    let (cards, _, _) = resolver
        .resolve_widget_data(&binding_unfiltered, "user-1", 0)
        .await
        .expect("resolve failed");
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0].id, cont_movie_id);

    // With exclude_library_ids: ["movies"] -> "Continue Movie" is excluded
    let binding_filtered = WidgetQueryBinding::new(QueryMacro::ContinueWatching)
        .with_limit(10)
        .with_filters(WidgetFilterConfig {
            exclude_library_ids: vec!["movies".to_string()],
            ..Default::default()
        });
    let (filtered_cards, _, _) = resolver
        .resolve_widget_data(&binding_filtered, "user-1", 0)
        .await
        .expect("resolve failed");
    assert!(filtered_cards.is_empty());

    // With max_age_days = 10 -> "Continue Movie" (added 21 days ago) is excluded
    let binding_max_age_fail = WidgetQueryBinding::new(QueryMacro::ContinueWatching)
        .with_limit(10)
        .with_filters(WidgetFilterConfig {
            max_age_days: Some(10),
            ..Default::default()
        });
    let (max_age_cards_fail, _, _) = resolver
        .resolve_widget_data(&binding_max_age_fail, "user-1", 0)
        .await
        .expect("resolve failed");
    assert!(max_age_cards_fail.is_empty());

    // With max_age_days = 30 -> "Continue Movie" (added 21 days ago) is included
    let binding_max_age_pass = WidgetQueryBinding::new(QueryMacro::ContinueWatching)
        .with_limit(10)
        .with_filters(WidgetFilterConfig {
            max_age_days: Some(30),
            ..Default::default()
        });
    let (max_age_cards_pass, _, _) = resolver
        .resolve_widget_data(&binding_max_age_pass, "user-1", 0)
        .await
        .expect("resolve failed");
    assert_eq!(max_age_cards_pass.len(), 1);
}

#[tokio::test]
async fn test_resolve_widget_data_exclude_private_even_when_unlocked() {
    let (resolver, media_repo, _, _, _, _) = setup_test_environment().await;
    let pool = media_repo.pool().clone();
    let lib_repo = LibraryRepository::new(pool);
    let now = now_secs();

    // Create a private library
    lib_repo
        .insert(&Library {
            id: "vault".to_string(),
            name: "Private Vault".to_string(),
            path: PathBuf::from("/media/vault"),
            media_type: MediaType::Movie,
            is_private: true,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let private_item = MediaItem {
        id: None,
        library_id: "vault".to_string(),
        item_type: MediaType::Movie,
        title: "Secret Documentary".to_string(),
        original_title: None,
        release_year: Some(2023),
        added_at: now - 86400,
        file_path: PathBuf::from("/media/vault/secret.mkv"),
        file_name: "secret.mkv".to_string(),
        file_size: 5_000_000_000,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata::default(),
        locked_fields: Vec::new(),
    };
    media_repo.upsert_batch(&[private_item]).await.unwrap();

    let unlocked = vec!["vault".to_string()];

    // With unlocked token and exclude_private = false -> item is visible
    let binding_allow_private = WidgetQueryBinding::new(QueryMacro::RecentlyAdded).with_limit(10);
    let (unfiltered_cards, _, _) = resolver
        .resolve_widget_data_with_unlocked(&binding_allow_private, "user-1", 0, &unlocked)
        .await
        .expect("resolve failed");
    assert!(unfiltered_cards
        .iter()
        .any(|c| c.title == "Secret Documentary"));

    // With unlocked token and filters.exclude_private: true -> item is EXCLUDED
    let binding_exclude_private = WidgetQueryBinding::new(QueryMacro::RecentlyAdded)
        .with_limit(10)
        .with_filters(WidgetFilterConfig {
            exclude_private: true,
            ..Default::default()
        });
    let (filtered_cards, _, _) = resolver
        .resolve_widget_data_with_unlocked(&binding_exclude_private, "user-1", 0, &unlocked)
        .await
        .expect("resolve failed");
    assert!(!filtered_cards
        .iter()
        .any(|c| c.title == "Secret Documentary"));
}

#[tokio::test]
async fn test_hero_banner_spotlight_respects_filters() {
    let (resolver, _, _, spotlight_id, _, _) = setup_test_environment().await;

    // 1. Dynamic candidate (item_id: None) with filter excluding Sci-Fi
    // Spotlight Movie has genres: ["Sci-Fi", "Action"]
    let binding_filtered_genre =
        WidgetQueryBinding::new(QueryMacro::SpotlightItem { item_id: None }).with_filters(
            WidgetFilterConfig {
                exclude_genres: vec!["Sci-Fi".to_string()],
                ..Default::default()
            },
        );

    let layout_filtered = ScreenLayout {
        id: ScreenId::Home,
        title: "Home".to_string(),
        widgets: vec![WidgetNode::HeroBanner {
            id: "hero".to_string(),
            binding: binding_filtered_genre,
            time_window: None,
            data: None,
        }],
        resolved_scope: None,
    };

    let resolved = resolver.resolve_screen(layout_filtered, "user-1").await;
    if let Some(WidgetNode::HeroBanner { data, .. }) = resolved.widgets.first() {
        // Spotlight Movie was excluded, so no candidate should match (or not spotlight_id)
        if let Some(card) = data {
            assert_ne!(card.id, spotlight_id);
        }
    } else {
        panic!("expected hero banner");
    }

    // 2. Explicit item_id with filter excluding Action
    let binding_explicit_filtered = WidgetQueryBinding::new(QueryMacro::SpotlightItem {
        item_id: Some(spotlight_id),
    })
    .with_filters(WidgetFilterConfig {
        exclude_genres: vec!["Action".to_string()],
        ..Default::default()
    });

    let layout_explicit = ScreenLayout {
        id: ScreenId::Home,
        title: "Home".to_string(),
        widgets: vec![WidgetNode::HeroBanner {
            id: "hero_explicit".to_string(),
            binding: binding_explicit_filtered,
            time_window: None,
            data: None,
        }],
        resolved_scope: None,
    };

    let resolved_explicit = resolver.resolve_screen(layout_explicit, "user-1").await;
    if let Some(WidgetNode::HeroBanner { data, .. }) = resolved_explicit.widgets.first() {
        assert!(
            data.is_none(),
            "Hero card should be None because genre was excluded"
        );
    } else {
        panic!("expected hero banner");
    }
}

#[tokio::test]
async fn test_continue_watching_cursor_advances_by_page_states_len() {
    let (resolver, media_repo, playback_repo, _, _cont_movie_id, _) =
        setup_test_environment().await;

    // Add a second movie in progress
    let now = now_secs();
    let second_path = PathBuf::from("/media/shows/s01e02.mkv");
    let second_item = MediaItem {
        id: None,
        library_id: "shows".to_string(),
        item_type: MediaType::Episode,
        title: "Continue Episode".to_string(),
        original_title: None,
        release_year: Some(2022),
        added_at: now - 5 * 86400,
        file_path: second_path.clone(),
        file_name: "s01e02.mkv".to_string(),
        file_size: 1_000_000_000,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata::default(),
        locked_fields: Vec::new(),
    };
    media_repo.upsert_batch(&[second_item]).await.unwrap();
    let paths_map = media_repo.find_by_paths(&[&second_path]).await.unwrap();
    let second_item_id = paths_map.values().next().unwrap().id.unwrap();

    // Set playback state for second item, with updated_at slightly earlier than cont_movie_id
    playback_repo
        .upsert_progress(
            "user-1",
            second_item_id,
            120,
            WatchState::InProgress,
            now - 100,
        )
        .await
        .unwrap();

    // Query with limit=1, excluding "movies" library.
    // `cont_movie_id` (from movies) is filtered out before counting and slicing,
    // leaving 1 matching ContinueWatching item (`second_item_id` from shows) with exact total_count == Some(1).
    let binding = WidgetQueryBinding::new(QueryMacro::ContinueWatching)
        .with_limit(1)
        .with_filters(WidgetFilterConfig {
            exclude_library_ids: vec!["movies".to_string()],
            ..Default::default()
        });

    let (cards_page0, next_cursor0, total0) = resolver
        .resolve_widget_data(&binding, "user-1", 0)
        .await
        .expect("resolve failed");
    assert_eq!(cards_page0.len(), 1);
    assert_eq!(cards_page0[0].id, second_item_id);
    assert_eq!(next_cursor0, None);
    assert_eq!(total0, Some(1));

    // Page 1 with offset=1 reaches end
    let (cards_page1, next_cursor1, total1) = resolver
        .resolve_widget_data(&binding, "user-1", 1)
        .await
        .expect("resolve failed");
    assert_eq!(cards_page1.len(), 0);
    assert_eq!(next_cursor1, None);
    assert_eq!(total1, Some(1));
}

#[tokio::test]
async fn test_filter_fail_closed_on_missing_or_corrupt_library() {
    let (resolver, media_repo, _, _, _, _) = setup_test_environment().await;

    // Insert an orphaned media item whose library_id does not exist by bypassing FK checks
    let orphan_id: i64 = {
        let conn = media_repo.pool().get().await.unwrap();
        conn.interact(move |c| {
            c.execute("PRAGMA foreign_keys = OFF", []).unwrap();
            c.execute(
                "INSERT INTO media_items (library_id, item_type, title, added_at, file_path, file_name, metadata)
                 VALUES ('non_existent_library', 'movie', 'Orphan Movie', 1000, '/media/orphan.mkv', 'orphan.mkv', '{}')",
                [],
            )
            .unwrap();
            let id = c.last_insert_rowid();
            c.execute("PRAGMA foreign_keys = ON", []).unwrap();
            id
        })
        .await
        .unwrap()
    };

    // Spotlight with explicit item_id pointing to orphan
    let binding = WidgetQueryBinding::new(QueryMacro::SpotlightItem {
        item_id: Some(orphan_id),
    });

    let (cards, _, _) = resolver
        .resolve_widget_data(&binding, "user-1", 0)
        .await
        .expect("resolve failed");

    // Fail-closed must reject item because its library cannot be verified
    assert!(
        cards.is_empty(),
        "Orphan item must be filtered out by fail-closed library check"
    );
}

#[tokio::test]
async fn test_widget_resolves_scoped_to_library_screen_by_default() {
    let (resolver, _media_repo, _playback_repo, _spotlight_id, _continue_id, _show_id) =
        setup_test_environment().await;

    let user_id = "user-1";

    // 1. A Movies screen layout with Recently Added and Continue Watching widgets
    let movies_screen = ScreenLayout::new(
        ScreenId::Movies,
        "Movies",
        vec![
            WidgetNode::Carousel {
                id: "movies_recent".to_string(),
                title: "Recently Added".to_string(),
                binding: WidgetQueryBinding::new(QueryMacro::RecentlyAdded),
                time_window: None,
                items: None,
                next_cursor: None,
            },
            WidgetNode::Carousel {
                id: "movies_continue".to_string(),
                title: "Continue Watching".to_string(),
                binding: WidgetQueryBinding::new(QueryMacro::ContinueWatching),
                time_window: None,
                items: None,
                next_cursor: None,
            },
            WidgetNode::Carousel {
                id: "all_libraries_widget".to_string(),
                title: "All Libraries Recent".to_string(),
                binding: WidgetQueryBinding {
                    macro_type: QueryMacro::RecentlyAdded,
                    limit: 20,
                    sort: None,
                    filters: Some(WidgetFilterConfig {
                        all_libraries: true,
                        ..Default::default()
                    }),
                },
                time_window: None,
                items: None,
                next_cursor: None,
            },
        ],
    );

    let resolved = resolver.resolve_screen(movies_screen, user_id).await;

    // First widget: Recently Added on Movies screen should default to displaying ONLY movies
    match &resolved.widgets[0] {
        WidgetNode::Carousel { items, .. } => {
            let cards = items.as_ref().expect("items must be populated");
            assert!(!cards.is_empty(), "Movies recent must not be empty");
            for card in cards {
                assert_ne!(
                    card.title, "Dark Matter",
                    "Shows (Dark Matter) must NOT appear in Movies recently added by default"
                );
            }
        }
        _ => panic!("Expected carousel"),
    }

    // Second widget: Continue watching on Movies screen should default to displaying ONLY movies
    match &resolved.widgets[1] {
        WidgetNode::Carousel { items, .. } => {
            let cards = items.as_ref().expect("items must be populated");
            assert!(!cards.is_empty(), "Movies continue must not be empty");
            for card in cards {
                assert_ne!(
                    card.title, "Dark Matter",
                    "Shows must NOT appear in Movies continue watching by default"
                );
            }
        }
        _ => panic!("Expected carousel"),
    }

    // Third widget: Told otherwise via `all_libraries: true` -> MUST include items from all libraries (including Dark Matter)
    match &resolved.widgets[2] {
        WidgetNode::Carousel { items, .. } => {
            let cards = items.as_ref().expect("items must be populated");
            let has_dark_matter = cards.iter().any(|c| c.title == "Dark Matter");
            assert!(
                has_dark_matter,
                "Widget with all_libraries: true must include items from other libraries"
            );
        }
        _ => panic!("Expected carousel"),
    }
}

#[tokio::test]
async fn test_dense_list_widget_hydration_and_scope_preservation() {
    use kadr_core::ast::{ResolvedLayoutScope, TargetDevice, TimeWindow};

    let (resolver, _, _, _, _, _) = setup_test_environment().await;
    let mut screen = ScreenLayout::new(
        ScreenId::Home,
        "Home",
        vec![WidgetNode::DenseList {
            id: "dense_top".to_string(),
            title: "Compact Top Picks".to_string(),
            binding: WidgetQueryBinding::new(QueryMacro::LibraryItems {
                library_id: "movies".to_string(),
            })
            .with_limit(2),
            time_window: Some(TimeWindow {
                start: "20:00".to_string(),
                end: "02:00".to_string(),
            }),
            items: None,
            next_cursor: None,
            total_count: None,
        }],
    );
    screen.resolved_scope = Some(ResolvedLayoutScope {
        user_id: Some("user-1".to_string()),
        target_device: TargetDevice::Tv,
        is_exact_override: true,
    });

    let inactive = resolver
        .resolve_screen_with_library_at(screen.clone(), "user-1", &[], None, 14 * 60)
        .await;
    assert!(
        inactive.widgets.is_empty(),
        "Inactive time_window shelf must be omitted at 14:00"
    );

    let resolved = resolver
        .resolve_screen_with_library_at(screen, "user-1", &[], None, 21 * 60)
        .await;
    assert_eq!(
        resolved.resolved_scope.as_ref().map(|s| s.target_device),
        Some(TargetDevice::Tv)
    );
    match &resolved.widgets[0] {
        WidgetNode::DenseList {
            id,
            title,
            time_window,
            items,
            total_count,
            ..
        } => {
            assert_eq!(id, "dense_top");
            assert_eq!(title, "Compact Top Picks");
            assert_eq!(
                time_window.as_ref().map(|tw| tw.start.as_str()),
                Some("20:00")
            );
            let cards = items.as_ref().expect("DenseList items hydrated");
            assert!(!cards.is_empty());
            assert!(cards.iter().any(|c| c.duration_seconds.is_some()));
            assert!(total_count.is_some());
        }
        other => panic!("Expected DenseList, got {other:?}"),
    }
}

#[tokio::test]
async fn paginated_macros_populate_exact_total_count_across_recently_added_top_rated_genre_and_continue_watching(
) {
    use kadr_core::models::LibraryAccessEnvelope;

    let pool = create_in_memory_pool().expect("failed to create in-memory pool");
    initialize_database(&pool)
        .await
        .expect("failed to run migrations");

    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let user_repo = UserRepository::new(pool.clone());

    user_repo
        .create(&User {
            id: "user-1".to_string(),
            username: "tester".to_string(),
            pin_hash: "hash".to_string(),
            role: UserRole::Standard,
            created_at: 1000,
            avatar_color: None,
            token_version: 0,
            library_access_mode: Default::default(),
            allowed_library_ids: Vec::new(),
        })
        .await
        .unwrap();

    lib_repo
        .insert(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/media/movies"),
            media_type: MediaType::Movie,
            created_at: 1000,
            ..Default::default()
        })
        .await
        .unwrap();

    let now = now_secs();
    let specs = [
        ("Movie 1", 9.1, vec!["Sci-Fi".to_string()], true),
        (
            "Movie 2",
            8.8,
            vec!["Sci-Fi".to_string(), "Action".to_string()],
            true,
        ),
        ("Movie 3", 8.5, vec!["Sci-Fi".to_string()], true),
        ("Movie 4", 8.0, vec!["Sci-Fi".to_string()], false),
        ("Movie 5", 7.6, vec!["Drama".to_string()], false),
    ];

    let items: Vec<MediaItem> = specs
        .iter()
        .enumerate()
        .map(|(idx, (title, rating, genres, _in_prog))| MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: (*title).to_string(),
            original_title: None,
            release_year: Some(2020 + idx as i32),
            added_at: now - (idx as i64) * 1000,
            file_path: PathBuf::from(format!("/media/movies/m{idx}.mkv")),
            file_name: format!("m{idx}.mkv"),
            file_size: 1_000_000,
            technical: TechnicalInfo {
                duration_seconds: 7200,
                ..Default::default()
            },
            metadata: MediaMetadata {
                rating: Some(*rating),
                genres: genres.clone(),
                ..Default::default()
            },
            locked_fields: Vec::new(),
        })
        .collect();

    media_repo.upsert_batch(&items).await.unwrap();
    let listed = media_repo.list_by_library("movies", 10, 0).await.unwrap();
    assert_eq!(listed.len(), 5);

    for (idx, (_, _, _, in_prog)) in specs.iter().enumerate() {
        if *in_prog {
            let item = listed
                .iter()
                .find(|m| m.title == format!("Movie {}", idx + 1))
                .expect("seeded movie");
            playback_repo
                .upsert_progress(
                    "user-1",
                    item.id.unwrap(),
                    1800,
                    WatchState::InProgress,
                    now - (idx as i64) * 60,
                )
                .await
                .unwrap();
        }
    }

    let resolver = WidgetResolver::new(media_repo, playback_repo);

    // 1. RecentlyAdded: 5 items total
    let recent_binding = WidgetQueryBinding::new(QueryMacro::RecentlyAdded).with_limit(2);
    let (recent_p0, recent_c0, recent_t0) = resolver
        .resolve_widget_data(&recent_binding, "user-1", 0)
        .await
        .unwrap();
    assert_eq!(recent_p0.len(), 2);
    assert_eq!(recent_t0, Some(5));
    assert_eq!(recent_c0, Some("2".to_string()));

    let (recent_p1, recent_c1, recent_t1) = resolver
        .resolve_widget_data(&recent_binding, "user-1", 2)
        .await
        .unwrap();
    assert_eq!(recent_p1.len(), 2);
    assert_eq!(recent_t1, Some(5));
    assert_eq!(recent_c1, Some("4".to_string()));

    let (recent_p2, recent_c2, recent_t2) = resolver
        .resolve_widget_data(&recent_binding, "user-1", 4)
        .await
        .unwrap();
    assert_eq!(recent_p2.len(), 1);
    assert_eq!(recent_t2, Some(5));
    assert_eq!(recent_c2, None);

    // 2. TopRated: 5 items total
    let top_binding = WidgetQueryBinding::new(QueryMacro::TopRated).with_limit(2);
    let (top_p0, top_c0, top_t0) = resolver
        .resolve_widget_data(&top_binding, "user-1", 0)
        .await
        .unwrap();
    assert_eq!(top_p0.len(), 2);
    assert_eq!(top_t0, Some(5));
    assert_eq!(top_c0, Some("2".to_string()));

    let (top_p1, top_c1, top_t1) = resolver
        .resolve_widget_data(&top_binding, "user-1", 2)
        .await
        .unwrap();
    assert_eq!(top_p1.len(), 2);
    assert_eq!(top_t1, Some(5));
    assert_eq!(top_c1, Some("4".to_string()));

    // 3. GenreShelf { genre: "Sci-Fi" }: 4 items total (page 2 reaches exact end -> next_cursor == None!)
    let genre_binding = WidgetQueryBinding::new(QueryMacro::GenreShelf {
        genre: "Sci-Fi".to_string(),
    })
    .with_limit(2);
    let (genre_p0, genre_c0, genre_t0) = resolver
        .resolve_widget_data(&genre_binding, "user-1", 0)
        .await
        .unwrap();
    assert_eq!(genre_p0.len(), 2);
    assert_eq!(genre_t0, Some(4));
    assert_eq!(genre_c0, Some("2".to_string()));

    let (genre_p1, genre_c1, genre_t1) = resolver
        .resolve_widget_data(&genre_binding, "user-1", 2)
        .await
        .unwrap();
    assert_eq!(genre_p1.len(), 2);
    assert_eq!(genre_t1, Some(4));
    assert_eq!(genre_c1, None);

    // 4. ContinueWatching: 3 items total
    let cw_binding = WidgetQueryBinding::new(QueryMacro::ContinueWatching).with_limit(2);
    let (cw_p0, cw_c0, cw_t0) = resolver
        .resolve_widget_data(&cw_binding, "user-1", 0)
        .await
        .unwrap();
    assert_eq!(cw_p0.len(), 2);
    assert_eq!(cw_t0, Some(3));
    assert_eq!(cw_c0, Some("2".to_string()));

    let (cw_p1, cw_c1, cw_t1) = resolver
        .resolve_widget_data(&cw_binding, "user-1", 2)
        .await
        .unwrap();
    assert_eq!(cw_p1.len(), 1);
    assert_eq!(cw_t1, Some(3));
    assert_eq!(cw_c1, None);

    // 5. Initial screen hydration populates exact total_count on Grid & DenseList widgets across all 4 macros
    let screen = ScreenLayout::new(
        ScreenId::Home,
        "Home",
        vec![
            WidgetNode::Grid {
                id: "grid_recent".to_string(),
                title: "Recent Grid".to_string(),
                binding: recent_binding.clone(),
                columns: 4,
                time_window: None,
                items: None,
                next_cursor: None,
                total_count: None,
            },
            WidgetNode::DenseList {
                id: "dense_top".to_string(),
                title: "Top Dense".to_string(),
                binding: top_binding.clone(),
                time_window: None,
                items: None,
                next_cursor: None,
                total_count: None,
            },
            WidgetNode::Grid {
                id: "grid_genre".to_string(),
                title: "Sci-Fi Grid".to_string(),
                binding: genre_binding.clone(),
                columns: 4,
                time_window: None,
                items: None,
                next_cursor: None,
                total_count: None,
            },
            WidgetNode::DenseList {
                id: "dense_cw".to_string(),
                title: "CW Dense".to_string(),
                binding: cw_binding.clone(),
                time_window: None,
                items: None,
                next_cursor: None,
                total_count: None,
            },
        ],
    );
    let hydrated = resolver.resolve_screen(screen, "user-1").await;
    let hydrated_totals: Vec<Option<u64>> = hydrated
        .widgets
        .iter()
        .map(|w| match w {
            WidgetNode::Grid { total_count, .. } | WidgetNode::DenseList { total_count, .. } => {
                *total_count
            }
            other => panic!("Unexpected widget {other:?}"),
        })
        .collect();
    assert_eq!(hydrated_totals, vec![Some(5), Some(5), Some(4), Some(3)]);

    // 6. Disallowed target library short-circuit returns Some(0) for all 4 paginated macros
    let restricted_access = LibraryAccessEnvelope {
        allowed_library_ids: Some(vec!["other-lib".to_string()]),
        unlocked_private_ids: Vec::new(),
    };
    let empty_unlocked = kadr_server::api::UnlockedLibraries::default();
    for b in [&recent_binding, &top_binding, &genre_binding, &cw_binding] {
        let (cards, cursor, total) = resolver
            .resolve_widget_data_with_access(
                b,
                "user-1",
                0,
                &restricted_access,
                &empty_unlocked,
                Some("movies"),
            )
            .await
            .unwrap();
        assert!(cards.is_empty());
        assert_eq!(cursor, None);
        assert_eq!(total, Some(0));
    }
}

#[tokio::test]
async fn test_episode_details_populates_series_episodes_and_added_at() {
    let (resolver, media_repo, _, _, _, _) = setup_test_environment().await;
    let now = now_secs();

    let ep1 = MediaItem {
        id: None,
        library_id: "shows".to_string(),
        item_type: MediaType::Episode,
        title: "Pilot".to_string(),
        original_title: None,
        release_year: Some(2024),
        added_at: now - 200,
        file_path: PathBuf::from("/media/shows/TestSeries/S01E01.mkv"),
        file_name: "S01E01.mkv".to_string(),
        file_size: 1_000_000_000,
        technical: TechnicalInfo::default(),
        metadata: MediaMetadata {
            series_title: Some("Test Series".to_string()),
            season: Some(1),
            episode: Some(1),
            ..Default::default()
        },
        locked_fields: Vec::new(),
    };
    let mut ep2 = ep1.clone();
    ep2.title = "Episode Two".to_string();
    ep2.added_at = now - 100;
    ep2.file_path = PathBuf::from("/media/shows/TestSeries/S01E02.mkv");
    ep2.file_name = "S01E02.mkv".to_string();
    ep2.metadata.episode = Some(2);

    media_repo
        .upsert_batch(&[ep1.clone(), ep2.clone()])
        .await
        .unwrap();
    let stored_ep1 = media_repo
        .find_by_path(&ep1.file_path)
        .await
        .unwrap()
        .expect("ep1 stored");
    let ep1_id = stored_ep1.id.expect("ep1 id");

    let details = resolver
        .resolve_item_details(ep1_id, "user-1")
        .await
        .expect("resolve_item_details failed")
        .expect("episode details should exist");

    assert_eq!(details.card.media_type, "episode");
    assert_eq!(details.card.added_at, Some(now - 200));

    let episodes = details
        .episodes
        .expect("episode details should include sibling series episodes");
    assert_eq!(episodes.len(), 2);
    assert_eq!(episodes[0].episode, Some(1));
    assert_eq!(episodes[1].episode, Some(2));
}
