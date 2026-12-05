pub mod artwork;
pub mod artwork_resize;
pub mod public;
pub mod settings;
pub mod tmdb;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{SystemTime, UNIX_EPOCH};

use futures::StreamExt;
use kadr_core::events::SystemEvent;
use kadr_core::models::{has_real_poster, AutoEnrichmentPatch, MediaItem, MediaType};
use kadr_storage::repos::{LibraryRepository, MediaItemRepository, SettingsRepository};
use serde::{Deserialize, Serialize};
use tokio::sync::{watch, RwLock, Semaphore};

use crate::config::AppConfig;
use crate::events::EventBus;

pub use artwork::{ArtworkDownloader, ArtworkError, ArtworkSlot, MAX_ARTWORK_BYTES};
pub use public::{
    clean_lookup_title, strip_html_tags, PublicMetadataResolver, PublicProviderUrls,
    PublicResolvedMetadata,
};
pub use settings::{
    load_metadata_settings, update_metadata_settings, MetadataSettingsResponse,
    MetadataSettingsUpdate, StoredMetadataSettings, TmdbAuthMode, KEY_PUBLIC_AUTO_ENRICH,
};
pub use tmdb::{TmdbClient, TmdbEnrichedDetails, TmdbError, TmdbMediaType, TmdbSearchMatch};

pub const AUTO_ENRICH_COOLDOWN_SECS: i64 = 7 * 86_400;
pub const MAX_AUTO_ENRICH_BATCH_SIZE: usize = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoEnrichStatus {
    Updated,
    Unchanged,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnrichLibraryResult {
    pub scanned: usize,
    pub matched: usize,
    pub skipped: usize,
    pub errors: usize,
}

/// Outcome of one server-side [`MetadataService::backfill_public_enrichment`] sweep.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackfillResult {
    /// Libraries swept (non-private, non-plugin).
    pub libraries: usize,
    /// Items that still needed an overview or real poster and were not on cooldown.
    pub candidates: usize,
    /// Items whose metadata or poster actually changed.
    pub updated: usize,
    pub errors: usize,
}

#[derive(Debug, thiserror::Error)]
pub enum MetadataServiceError {
    #[error("TMDb integration is disabled or API key is not configured")]
    TmdbNotConfigured,
    #[error(transparent)]
    Tmdb(#[from] TmdbError),
    #[error(transparent)]
    Artwork(#[from] ArtworkError),
    #[error("Database error: {0}")]
    Storage(String),
}

type InFlightMap = Arc<StdMutex<HashMap<i64, watch::Receiver<Option<AutoEnrichStatus>>>>>;

struct InFlightGuard {
    item_id: i64,
    in_flight: InFlightMap,
    tx: watch::Sender<Option<AutoEnrichStatus>>,
    completed: bool,
}

impl InFlightGuard {
    fn complete(mut self, status: AutoEnrichStatus) -> AutoEnrichStatus {
        self.remove_from_map();
        let _ = self.tx.send(Some(status));
        self.completed = true;
        status
    }

    fn remove_from_map(&self) {
        let mut map = self
            .in_flight
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(&self.item_id);
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if !self.completed {
            self.remove_from_map();
            if self.tx.borrow().is_none() {
                let _ = self.tx.send(Some(AutoEnrichStatus::Unchanged));
            }
        }
    }
}

#[derive(Clone)]
pub struct MetadataService {
    settings_repo: SettingsRepository,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    tmdb_client: TmdbClient,
    public_resolver: PublicMetadataResolver,
    artwork_downloader: ArtworkDownloader,
    config: Arc<RwLock<AppConfig>>,
    enrich_semaphore: Arc<Semaphore>,
    in_flight: InFlightMap,
}

impl MetadataService {
    pub fn new(media_repo: MediaItemRepository, config: Arc<RwLock<AppConfig>>) -> Self {
        let pool = media_repo.pool().clone();
        let settings_repo = SettingsRepository::new(pool.clone());
        let lib_repo = LibraryRepository::new(pool);
        let (artwork_dir, allow_private) = config
            .try_read()
            .map(|c| {
                (
                    c.server.data_dir.join("artwork"),
                    c.plugins.allow_private_proxy,
                )
            })
            .unwrap_or_else(|_| (PathBuf::from("./data/artwork"), false));
        Self {
            settings_repo,
            media_repo,
            lib_repo,
            tmdb_client: TmdbClient::new(),
            public_resolver: PublicMetadataResolver::new(),
            artwork_downloader: ArtworkDownloader::new(artwork_dir, allow_private),
            config,
            enrich_semaphore: Arc::new(Semaphore::new(2)),
            in_flight: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    pub fn with_tmdb_client(mut self, client: TmdbClient) -> Self {
        self.tmdb_client = client;
        self
    }

    pub fn with_public_resolver(mut self, resolver: PublicMetadataResolver) -> Self {
        self.public_resolver = resolver;
        self
    }

    pub fn with_artwork_downloader(mut self, downloader: ArtworkDownloader) -> Self {
        self.artwork_downloader = downloader;
        self
    }

    pub fn settings_repo(&self) -> &SettingsRepository {
        &self.settings_repo
    }

    pub fn media_repo(&self) -> &MediaItemRepository {
        &self.media_repo
    }

    pub fn tmdb_client(&self) -> &TmdbClient {
        &self.tmdb_client
    }

    pub fn public_resolver(&self) -> &PublicMetadataResolver {
        &self.public_resolver
    }

    pub fn artwork_downloader(&self) -> &ArtworkDownloader {
        &self.artwork_downloader
    }

    pub async fn allow_private_artwork(&self) -> bool {
        self.artwork_downloader.allow_private_hosts()
            || self.config.read().await.plugins.allow_private_proxy
    }

    pub async fn download_artwork(
        &self,
        item_id: i64,
        slot: ArtworkSlot,
        url: &str,
    ) -> Result<PathBuf, ArtworkError> {
        let allow_private = self.allow_private_artwork().await;
        self.artwork_downloader
            .download_and_save(item_id, slot, url, allow_private)
            .await
    }

    pub async fn load_active_tmdb_settings(
        &self,
    ) -> Result<StoredMetadataSettings, MetadataServiceError> {
        let settings = load_metadata_settings(&self.settings_repo).await;
        if !settings.enabled || settings.api_key.trim().is_empty() {
            return Err(MetadataServiceError::TmdbNotConfigured);
        }
        Ok(settings)
    }

    pub async fn search_tmdb(
        &self,
        media_type: TmdbMediaType,
        query: &str,
        year: Option<i32>,
    ) -> Result<Vec<TmdbSearchMatch>, MetadataServiceError> {
        let settings = self.load_active_tmdb_settings().await?;
        Ok(self
            .tmdb_client
            .search(
                &settings.api_key,
                &settings.language,
                media_type,
                query,
                year,
            )
            .await?)
    }

    pub async fn apply_tmdb_to_item(
        &self,
        item_id: i64,
        tmdb_id: i64,
        media_type: TmdbMediaType,
        download_artwork: bool,
    ) -> Result<Option<MediaItem>, MetadataServiceError> {
        let settings = self.load_active_tmdb_settings().await?;
        self.apply_tmdb_with_settings(&settings, item_id, tmdb_id, media_type, download_artwork)
            .await
    }

    async fn apply_tmdb_with_settings(
        &self,
        settings: &StoredMetadataSettings,
        item_id: i64,
        tmdb_id: i64,
        media_type: TmdbMediaType,
        download_artwork: bool,
    ) -> Result<Option<MediaItem>, MetadataServiceError> {
        let mut enriched = self
            .tmdb_client
            .fetch_details(&settings.api_key, &settings.language, media_type, tmdb_id)
            .await?;

        if download_artwork {
            if let Some(ref poster_url) = enriched.poster_url {
                match self
                    .download_artwork(item_id, ArtworkSlot::Poster, poster_url)
                    .await
                {
                    Ok(path) => {
                        enriched.patch.poster_path =
                            Some(Some(path.to_string_lossy().into_owned()));
                    }
                    Err(err) => {
                        tracing::warn!(
                            item_id,
                            tmdb_id,
                            error = %err,
                            "Failed to download TMDb poster artwork"
                        );
                    }
                }
            }
            if let Some(ref backdrop_url) = enriched.backdrop_url {
                match self
                    .download_artwork(item_id, ArtworkSlot::Backdrop, backdrop_url)
                    .await
                {
                    Ok(path) => {
                        enriched.patch.backdrop_path =
                            Some(Some(path.to_string_lossy().into_owned()));
                    }
                    Err(err) => {
                        tracing::warn!(
                            item_id,
                            tmdb_id,
                            error = %err,
                            "Failed to download TMDb backdrop artwork"
                        );
                    }
                }
            }
        }

        self.media_repo
            .update_metadata(item_id, &enriched.patch)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))
    }

    pub async fn enrich_library(
        &self,
        library_id: &str,
    ) -> Result<EnrichLibraryResult, MetadataServiceError> {
        let settings = self.load_active_tmdb_settings().await?;
        let items = self
            .media_repo
            .list_all_by_library(library_id)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))?;

        let scanned = items.len();
        let mut matched = 0usize;
        let mut skipped = 0usize;
        let mut errors = 0usize;

        for item in items {
            let Some(item_id) = item.id else {
                skipped += 1;
                continue;
            };
            if !is_item_eligible_for_auto_enrich(&item) {
                skipped += 1;
                continue;
            };
            let tmdb_type = TmdbMediaType::from_media_type(item.item_type);
            match self
                .tmdb_client
                .search(
                    &settings.api_key,
                    &settings.language,
                    tmdb_type,
                    &item.title,
                    item.release_year,
                )
                .await
            {
                Ok(results) => {
                    if let Some(top) = results.first() {
                        match self
                            .apply_tmdb_with_settings(
                                &settings,
                                item_id,
                                top.tmdb_id,
                                tmdb_type,
                                true,
                            )
                            .await
                        {
                            Ok(Some(_)) => matched += 1,
                            Ok(None) => skipped += 1,
                            Err(err) => {
                                tracing::warn!(
                                    item_id,
                                    title = %item.title,
                                    error = %err,
                                    "Failed to apply TMDb match during library enrichment"
                                );
                                errors += 1;
                            }
                        }
                    } else {
                        skipped += 1;
                    }
                }
                Err(err) => {
                    tracing::warn!(
                        item_id,
                        title = %item.title,
                        error = %err,
                        "TMDb search failed during library enrichment"
                    );
                    errors += 1;
                }
            }
        }

        Ok(EnrichLibraryResult {
            scanned,
            matched,
            skipped,
            errors,
        })
    }

    /// Zero-key public enrichment for a single item (`Movie`, `Show`, or `Anime`).
    pub async fn auto_enrich_item(
        &self,
        item_id: i64,
        force: bool,
    ) -> Result<AutoEnrichStatus, MetadataServiceError> {
        let settings = load_metadata_settings(&self.settings_repo).await;
        if !force && !settings.public_auto_enrich {
            return Ok(AutoEnrichStatus::Skipped);
        }

        let Some(item) = self
            .media_repo
            .get_by_id(item_id)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))?
        else {
            return Ok(AutoEnrichStatus::Skipped);
        };

        if let Some(lib) = self
            .lib_repo
            .get_by_id(&item.library_id)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))?
        {
            if lib.is_private && !force {
                return Ok(AutoEnrichStatus::Skipped);
            }
        }

        let (needs_overview, needs_poster) = needs_public_enrichment(&item);
        if !needs_overview && !needs_poster {
            return Ok(AutoEnrichStatus::Skipped);
        }

        let now = unix_now_secs();
        if !force && is_on_cooldown(&item, now) {
            return Ok(AutoEnrichStatus::Skipped);
        }

        let existing_waiter = {
            let mut map = self
                .in_flight
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some(rx) = map.get(&item_id) {
                Err(rx.clone())
            } else {
                let (tx, rx) = watch::channel(None);
                map.insert(item_id, rx);
                Ok(InFlightGuard {
                    item_id,
                    in_flight: Arc::clone(&self.in_flight),
                    tx,
                    completed: false,
                })
            }
        };

        let in_flight_guard = match existing_waiter {
            Ok(guard) => guard,
            Err(mut rx) => {
                let waited = rx.wait_for(|opt| opt.is_some()).await.ok().and_then(|v| *v);
                let status =
                    waited.unwrap_or_else(|| (*rx.borrow()).unwrap_or(AutoEnrichStatus::Unchanged));
                return Ok(status);
            }
        };

        let _permit = self.enrich_semaphore.acquire().await.ok();

        let Some(item) = self
            .media_repo
            .get_by_id(item_id)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))?
        else {
            return Ok(in_flight_guard.complete(AutoEnrichStatus::Skipped));
        };

        let (needs_overview, needs_poster) = needs_public_enrichment(&item);
        if !needs_overview && !needs_poster {
            return Ok(in_flight_guard.complete(AutoEnrichStatus::Skipped));
        }

        let now_after_permit = unix_now_secs().max(now);
        if !force && is_on_cooldown(&item, now_after_permit) {
            return Ok(in_flight_guard.complete(AutoEnrichStatus::Skipped));
        }

        let resolved = self
            .public_resolver
            .resolve(
                item.item_type,
                &item.title,
                item.release_year,
                &settings.language,
            )
            .await;

        let attempted_at = unix_now_secs().max(now_after_permit).max(1);
        let patch = match resolved {
            Some(res) => {
                let mut downloaded_poster_path = None;
                let mut poster_rev = None;

                let latest_item = self.media_repo.get_by_id(item_id).await.ok().flatten();
                let current_item = latest_item.as_ref().unwrap_or(&item);
                let still_needs_poster = needs_poster && needs_public_enrichment(current_item).1;

                if still_needs_poster {
                    if let Some(ref poster_url) = res.poster_url {
                        match self
                            .download_artwork(item_id, ArtworkSlot::Poster, poster_url)
                            .await
                        {
                            Ok(saved) => {
                                downloaded_poster_path = Some(saved.to_string_lossy().into_owned());
                                let prev_rev = prev_poster_rev_i64(current_item);
                                poster_rev = Some(attempted_at.max(prev_rev.saturating_add(1)));
                            }
                            Err(err) => {
                                tracing::warn!(
                                    item_id,
                                    title = %item.title,
                                    error = %err,
                                    "Failed to download public poster artwork"
                                );
                            }
                        }
                    }
                }

                AutoEnrichmentPatch {
                    overview: if needs_overview { res.overview } else { None },
                    poster_path: downloaded_poster_path,
                    poster_rev,
                    release_year: res.release_year,
                    director: res.director,
                    actors: res.actors,
                    genres: res.genres,
                    studio: res.studio,
                    rating: res.rating,
                    imdb_id: res.imdb_id,
                    tvmaze_id: res.tvmaze_id,
                    attempted_at,
                    matched: true,
                }
            }
            None => AutoEnrichmentPatch {
                attempted_at,
                matched: false,
                ..Default::default()
            },
        };

        let status = match self
            .media_repo
            .apply_auto_enrichment(item_id, &patch)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))?
        {
            Some((_updated, true)) => AutoEnrichStatus::Updated,
            Some((_updated, false)) => AutoEnrichStatus::Unchanged,
            None => AutoEnrichStatus::Skipped,
        };
        Ok(in_flight_guard.complete(status))
    }

    /// Queues up to 24 eligible, non-private, non-cooldown items for background auto-enrichment.
    pub async fn enqueue_auto_enrich_batch(
        self: &Arc<Self>,
        item_ids: Vec<i64>,
        event_bus: Arc<EventBus>,
    ) -> usize {
        let settings = load_metadata_settings(&self.settings_repo).await;
        if !settings.public_auto_enrich {
            return 0;
        }

        let mut seen = HashSet::new();
        let deduped: Vec<i64> = item_ids
            .into_iter()
            .filter(|&id| id > 0 && seen.insert(id))
            .take(MAX_AUTO_ENRICH_BATCH_SIZE)
            .collect();

        if deduped.is_empty() {
            return 0;
        }

        let items_map = match self.media_repo.get_by_ids(&deduped).await {
            Ok(m) => m,
            Err(err) => {
                tracing::warn!(error = %err, "Failed to load items for auto-enrich batch");
                return 0;
            }
        };

        let libs_map: HashMap<String, bool> = self
            .lib_repo
            .get_all()
            .await
            .map(|libs| libs.into_iter().map(|l| (l.id, l.is_private)).collect())
            .unwrap_or_default();

        let now = unix_now_secs();
        let mut to_process: Vec<(i64, String)> = Vec::new();

        for id in deduped {
            let Some(item) = items_map.get(&id) else {
                continue;
            };
            if libs_map.get(&item.library_id).copied().unwrap_or(false) {
                continue;
            }
            let (needs_overview, needs_poster) = needs_public_enrichment(item);
            if !needs_overview && !needs_poster {
                continue;
            }
            if is_on_cooldown(item, now) {
                continue;
            }
            let already_in_flight = self
                .in_flight
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .contains_key(&id);
            if already_in_flight {
                continue;
            }
            to_process.push((id, item.library_id.clone()));
        }

        let queued = to_process.len();
        if queued == 0 {
            return 0;
        }

        let svc = Arc::clone(self);
        tokio::spawn(async move {
            let updated_libs: HashSet<String> = futures::stream::iter(to_process)
                .map(|(item_id, library_id)| {
                    let svc_ref = Arc::clone(&svc);
                    async move {
                        match svc_ref.auto_enrich_item(item_id, false).await {
                            Ok(AutoEnrichStatus::Updated) => Some(library_id),
                            Ok(_) => None,
                            Err(err) => {
                                tracing::warn!(
                                    item_id,
                                    error = %err,
                                    "Background batch auto-enrichment failed"
                                );
                                None
                            }
                        }
                    }
                })
                .buffer_unordered(2)
                .collect::<Vec<_>>()
                .await
                .into_iter()
                .flatten()
                .collect();
            if !updated_libs.is_empty() {
                let ts = unix_now_secs();
                for lib_id in updated_libs {
                    let count = svc.media_repo.count_by_library(&lib_id).await.unwrap_or(0);
                    event_bus.publish(SystemEvent::LibraryUpdated {
                        library_id: lib_id,
                        item_count: count,
                        timestamp: ts,
                    });
                }
            }
        });

        queued
    }

    /// Admin-triggered zero-key auto-enrichment across an entire library.
    pub async fn auto_enrich_library(
        &self,
        library_id: &str,
    ) -> Result<EnrichLibraryResult, MetadataServiceError> {
        let items = self
            .media_repo
            .list_all_by_library(library_id)
            .await
            .map_err(|e| MetadataServiceError::Storage(e.to_string()))?;

        let scanned = items.len();
        let mut matched = 0usize;
        let mut skipped = 0usize;
        let mut errors = 0usize;

        for item in items {
            let Some(item_id) = item.id else {
                skipped += 1;
                continue;
            };
            match self.auto_enrich_item(item_id, true).await {
                Ok(AutoEnrichStatus::Updated) => matched += 1,
                Ok(AutoEnrichStatus::Unchanged | AutoEnrichStatus::Skipped) => skipped += 1,
                Err(err) => {
                    tracing::warn!(
                        item_id,
                        title = %item.title,
                        error = %err,
                        "Auto-enrichment failed during library sweep"
                    );
                    errors += 1;
                }
            }
        }

        Ok(EnrichLibraryResult {
            scanned,
            matched,
            skipped,
            errors,
        })
    }

    /// Server-side sweep that fills in missing overviews/posters for items already in the
    /// library (e.g. scanned before zero-key enrichment existed), so clients never have to
    /// request lookups themselves.
    ///
    /// Only touches non-private, non-plugin libraries; items that are complete or on cooldown
    /// are skipped without any upstream call, so repeated sweeps are cheap. Lookups go through
    /// [`Self::auto_enrich_item`], sharing its concurrency limit and in-flight de-duplication.
    /// Emits at most one `LibraryUpdated` per library that actually changed.
    pub async fn backfill_public_enrichment(&self, event_bus: &EventBus) -> BackfillResult {
        let mut result = BackfillResult::default();
        if !load_metadata_settings(&self.settings_repo)
            .await
            .public_auto_enrich
        {
            return result;
        }

        let libraries = match self.lib_repo.get_all().await {
            Ok(libs) => libs,
            Err(err) => {
                tracing::warn!(error = %err, "Metadata backfill could not list libraries");
                return result;
            }
        };

        for lib in libraries {
            if lib.is_private || kadr_core::plugin::is_plugin_path(&lib.path) {
                continue;
            }
            let items = match self.media_repo.list_all_by_library(&lib.id).await {
                Ok(items) => items,
                Err(err) => {
                    tracing::warn!(library_id = %lib.id, error = %err, "Metadata backfill could not list items");
                    result.errors += 1;
                    continue;
                }
            };
            result.libraries += 1;

            let now = unix_now_secs();
            let mut lib_updated = 0usize;
            for item in items {
                let Some(item_id) = item.id else { continue };
                let (needs_overview, needs_poster) = needs_public_enrichment(&item);
                if (!needs_overview && !needs_poster) || is_on_cooldown(&item, now) {
                    continue;
                }
                result.candidates += 1;
                match self.auto_enrich_item(item_id, false).await {
                    Ok(AutoEnrichStatus::Updated) => lib_updated += 1,
                    Ok(AutoEnrichStatus::Unchanged | AutoEnrichStatus::Skipped) => {}
                    Err(err) => {
                        tracing::warn!(item_id, title = %item.title, error = %err, "Metadata backfill failed for item");
                        result.errors += 1;
                    }
                }
            }

            if lib_updated > 0 {
                result.updated += lib_updated;
                let count = self.media_repo.count_by_library(&lib.id).await.unwrap_or(0);
                event_bus.publish(SystemEvent::LibraryUpdated {
                    library_id: lib.id.clone(),
                    item_count: count,
                    timestamp: unix_now_secs(),
                });
            }
        }

        result
    }

    /// Shrinks oversized artwork that was downloaded before downscaling existed, in place, and
    /// bumps `poster_rev` for changed posters so clients drop their cached full-size copies.
    ///
    /// Only files inside the server's own artwork directory are touched (never sidecar artwork
    /// in media folders). Already-small files are detected from their header alone, so the
    /// sweep is cheap to repeat. Returns the number of files rewritten.
    pub async fn shrink_stored_artwork(&self) -> usize {
        let artwork_dir = self.artwork_downloader.artwork_dir().to_path_buf();
        let artwork_dir = std::fs::canonicalize(&artwork_dir).unwrap_or(artwork_dir);
        let libraries = match self.lib_repo.get_all().await {
            Ok(libs) => libs,
            Err(err) => {
                tracing::warn!(error = %err, "Artwork shrink could not list libraries");
                return 0;
            }
        };

        let mut rewritten = 0usize;
        for lib in libraries {
            let Ok(items) = self.media_repo.list_all_by_library(&lib.id).await else {
                continue;
            };
            for item in items {
                let Some(item_id) = item.id else { continue };
                let slots = [
                    (ArtworkSlot::Poster, item.metadata.poster_path.clone()),
                    (ArtworkSlot::Backdrop, item.metadata.backdrop_path.clone()),
                ];
                for (slot, path) in slots {
                    let Some(path) = path.filter(|p| !p.trim().is_empty()) else {
                        continue;
                    };
                    let path = PathBuf::from(path);
                    let Ok(canonical) = std::fs::canonicalize(&path) else {
                        continue;
                    };
                    if !canonical.starts_with(&artwork_dir) {
                        continue;
                    }
                    let max = artwork_resize::max_dimensions(slot);
                    let changed = tokio::task::spawn_blocking(move || {
                        artwork_resize::downscale_file_in_place(&canonical, max)
                    })
                    .await;
                    match changed {
                        Ok(Ok(true)) => {
                            rewritten += 1;
                            if slot == ArtworkSlot::Poster {
                                let rev = unix_now_secs().max(prev_poster_rev_i64(&item) + 1);
                                if let Err(err) = self.media_repo.set_poster_rev(item_id, rev).await
                                {
                                    tracing::warn!(item_id, error = %err, "Failed to bump poster_rev after shrinking artwork");
                                }
                            }
                        }
                        Ok(Ok(false)) => {}
                        Ok(Err(err)) => {
                            tracing::warn!(item_id, path = ?path, error = %err, "Failed to shrink stored artwork");
                        }
                        Err(err) => {
                            tracing::warn!(item_id, error = %err, "Artwork shrink task failed");
                        }
                    }
                }
            }
        }
        rewritten
    }

    /// Background helper invoked after `IngestWorker` upserts.
    /// Runs TMDb auto-fetch first (when configured and enabled), then zero-key public auto-enrichment.
    pub async fn enrich_ingested_batch(&self, raw_items: &[MediaItem], event_bus: &EventBus) {
        if raw_items.is_empty() {
            return;
        }

        let settings = load_metadata_settings(&self.settings_repo).await;
        let run_tmdb =
            settings.enabled && settings.auto_fetch_on_scan && !settings.api_key.trim().is_empty();
        let run_public = settings.public_auto_enrich;
        if !run_tmdb && !run_public {
            return;
        }

        let path_refs: Vec<&std::path::Path> =
            raw_items.iter().map(|i| i.file_path.as_path()).collect();
        let mut candidates: Vec<MediaItem> = match self.media_repo.find_by_paths(&path_refs).await {
            Ok(map) => map.into_values().collect(),
            Err(err) => {
                tracing::warn!(error = %err, "Failed to resolve ingested items for auto-enrichment");
                return;
            }
        };

        // Also include parent Show records created for episodes in this batch.
        let mut checked_shows = HashSet::new();
        for raw in raw_items {
            if let Some(ref series) = raw.metadata.series_title {
                let key = (raw.library_id.clone(), series.trim().to_lowercase());
                if !series.trim().is_empty() && checked_shows.insert(key) {
                    if let Ok(Some(show)) = self
                        .media_repo
                        .find_show_by_title(&raw.library_id, series.trim())
                        .await
                    {
                        candidates.push(show);
                    }
                }
            }
        }

        let mut updated_libs = HashSet::new();

        if run_tmdb {
            let mut seen_ids = HashSet::new();
            for item in &candidates {
                let Some(item_id) = item.id else { continue };
                if !seen_ids.insert(item_id) || !is_item_eligible_for_auto_enrich(item) {
                    continue;
                }
                let tmdb_type = TmdbMediaType::from_media_type(item.item_type);
                if let Ok(results) = self
                    .tmdb_client
                    .search(
                        &settings.api_key,
                        &settings.language,
                        tmdb_type,
                        &item.title,
                        item.release_year,
                    )
                    .await
                {
                    if let Some(top) = results.first() {
                        if let Ok(Some(_)) = self
                            .apply_tmdb_with_settings(
                                &settings,
                                item_id,
                                top.tmdb_id,
                                tmdb_type,
                                true,
                            )
                            .await
                        {
                            updated_libs.insert(item.library_id.clone());
                        }
                    }
                }
            }
        }

        if run_public {
            let libs_map: HashMap<String, bool> = self
                .lib_repo
                .get_all()
                .await
                .map(|libs| libs.into_iter().map(|l| (l.id, l.is_private)).collect())
                .unwrap_or_default();

            let mut seen_public_ids = HashSet::new();
            for item in &candidates {
                let Some(item_id) = item.id else { continue };
                if !seen_public_ids.insert(item_id) {
                    continue;
                }
                if !matches!(
                    item.item_type,
                    MediaType::Movie | MediaType::Show | MediaType::Anime
                ) {
                    continue;
                }
                if libs_map.get(&item.library_id).copied().unwrap_or(false) {
                    continue;
                }
                if let Ok(AutoEnrichStatus::Updated) = self.auto_enrich_item(item_id, false).await {
                    updated_libs.insert(item.library_id.clone());
                }
            }
        }

        let now = unix_now_secs();
        for lib_id in updated_libs {
            let count = self.media_repo.count_by_library(&lib_id).await.unwrap_or(0);
            event_bus.publish(SystemEvent::LibraryUpdated {
                library_id: lib_id,
                item_count: count,
                timestamp: now,
            });
        }
    }
}

pub fn needs_public_enrichment(item: &MediaItem) -> (bool, bool) {
    if item.title.trim().is_empty() {
        return (false, false);
    }
    if !matches!(
        item.item_type,
        MediaType::Movie | MediaType::Show | MediaType::Anime
    ) {
        return (false, false);
    }

    let needs_overview = !item.locked_fields.iter().any(|f| f == "overview")
        && item
            .metadata
            .overview
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty();

    let needs_poster =
        !item.locked_fields.iter().any(|f| f == "poster_path") && !has_real_poster(item);

    (needs_overview, needs_poster)
}

pub fn is_on_cooldown(item: &MediaItem, now: i64) -> bool {
    item.metadata
        .extra
        .get("auto_enrich_attempted_at")
        .and_then(|v| v.as_i64())
        .is_some_and(|ts| ts > 0 && now.saturating_sub(ts) < AUTO_ENRICH_COOLDOWN_SECS)
}

fn prev_poster_rev_i64(item: &MediaItem) -> i64 {
    item.metadata
        .extra
        .get("poster_rev")
        .and_then(|v| {
            v.as_i64()
                .or_else(|| v.as_str().and_then(|s| s.trim().parse::<i64>().ok()))
        })
        .unwrap_or(0)
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

fn is_item_eligible_for_auto_enrich(item: &MediaItem) -> bool {
    if item.title.trim().is_empty() {
        return false;
    }
    if item.metadata.extra.contains_key("tmdb_id") {
        return false;
    }
    if !item.locked_fields.is_empty() {
        return false;
    }
    matches!(
        item.item_type,
        MediaType::Movie | MediaType::Show | MediaType::Anime | MediaType::Unknown
    )
}

#[cfg(test)]
mod auto_enrich_unit_tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use axum::{http::header, response::IntoResponse, routing::get, Json, Router};
    use kadr_core::models::{Library, MediaMetadata};
    use kadr_storage::pool::{create_pool, initialize_database};
    use serde_json::json;
    use tempfile::TempDir;

    const MINI_JPEG: &[u8] = &[
        0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00,
    ];

    #[tokio::test]
    async fn deduplicates_concurrent_in_flight_calls_and_advances_poster_rev_monotonically() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_for_imdb = Arc::clone(&hits);
        let base_holder = Arc::new(std::sync::OnceLock::<String>::new());
        let base_for_imdb = Arc::clone(&base_holder);

        let router = Router::new()
            .route(
                "/imdb/x/{*rest}",
                get(move || {
                    let hits = Arc::clone(&hits_for_imdb);
                    let base = Arc::clone(&base_for_imdb);
                    async move {
                        hits.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(60)).await;
                        let url_base = base.get().cloned().unwrap_or_default();
                        Json(json!({
                            "d": [{
                                "id": "tt1375666",
                                "l": "Inception",
                                "qid": "movie",
                                "y": 2010,
                                "i": { "imageUrl": format!("{url_base}/poster.jpg") }
                            }]
                        }))
                    }
                }),
            )
            .route(
                "/wikidata/w/api.php",
                get(|| async move { Json(json!({ "query": { "search": [] } })) }),
            )
            .route(
                "/wiki/w/api.php",
                get(|| async move { Json(json!({ "query": { "search": [] } })) }),
            )
            .route(
                "/poster.jpg",
                get(|| async move {
                    ([(header::CONTENT_TYPE, "image/jpeg")], MINI_JPEG).into_response()
                }),
            );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let _ = base_holder.set(base.clone());
        let _srv = tokio::spawn(async move {
            let _ = axum::serve(listener, router).await;
        });

        let temp = TempDir::new().unwrap();
        let pool = create_pool(temp.path().join("test.db"), 4).unwrap();
        initialize_database(&pool).await.unwrap();
        let lib_repo = LibraryRepository::new(pool.clone());
        let media_repo = MediaItemRepository::new(pool);

        lib_repo
            .insert(&Library {
                id: "lib-1".to_string(),
                name: "Movies".to_string(),
                path: temp.path().join("movies"),
                media_type: MediaType::Movie,
                created_at: 1000,
                ..Default::default()
            })
            .await
            .unwrap();

        let file_path = temp.path().join("movies/Inception.mkv");
        let mut meta = MediaMetadata {
            poster_path: Some("./data/thumbnails/thumb.jpg".to_string()),
            overview: Some("Existing overview".to_string()),
            ..Default::default()
        };
        let future_rev = unix_now_secs() + 500;
        meta.extra
            .insert("poster_rev".to_string(), json!(future_rev));

        media_repo
            .upsert_batch(&[MediaItem {
                library_id: "lib-1".to_string(),
                item_type: MediaType::Movie,
                title: "Inception".to_string(),
                release_year: Some(2010),
                file_path: file_path.clone(),
                file_name: "Inception.mkv".to_string(),
                metadata: meta,
                ..Default::default()
            }])
            .await
            .unwrap();
        let item_id = media_repo
            .find_by_path(&file_path)
            .await
            .unwrap()
            .unwrap()
            .id
            .unwrap();

        let cfg = Arc::new(RwLock::new(AppConfig::default()));
        let svc = Arc::new(
            MetadataService::new(media_repo.clone(), cfg)
                .with_public_resolver(PublicMetadataResolver::with_urls(PublicProviderUrls {
                    imdb_suggestion_base: format!("{base}/imdb"),
                    tvmaze_base: format!("{base}/tvmaze"),
                    wikidata_api_url: format!("{base}/wikidata/w/api.php"),
                    wikipedia_base_template: format!("{base}/wiki"),
                }))
                .with_artwork_downloader(ArtworkDownloader::new(temp.path().join("artwork"), true)),
        );

        let svc_a = Arc::clone(&svc);
        let svc_b = Arc::clone(&svc);
        let (r1, r2) = tokio::join!(
            svc_a.auto_enrich_item(item_id, false),
            svc_b.auto_enrich_item(item_id, false)
        );
        let statuses = [r1.unwrap(), r2.unwrap()];
        assert_eq!(
            statuses,
            [AutoEnrichStatus::Updated, AutoEnrichStatus::Updated]
        );
        assert_eq!(
            hits.load(Ordering::SeqCst),
            1,
            "concurrent calls must coalesce into 1 IMDb hit"
        );

        let updated = media_repo.get_by_id(item_id).await.unwrap().unwrap();
        assert_eq!(prev_poster_rev_i64(&updated), future_rev + 1);
    }
}
