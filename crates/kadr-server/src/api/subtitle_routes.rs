use std::path::{Component, Path as FsPath, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::{Path, Query};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::Response;
use axum::{Extension, Json};
use kadr_core::events::SystemEvent;
use kadr_core::subtitles::{
    OnlineSubtitleMatch, SubtitleFormat, SubtitleProvider, SubtitleSource, SubtitleTrack,
};
use kadr_storage::repos::{LibraryRepository, MediaItemRepository};
use serde::{Deserialize, Serialize};

use crate::api::access_guard::{
    verify_library_id_access, verify_optional_user_asset_library_access,
};
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::{AuthUser, RequireAdmin};
use crate::events::EventBus;
use crate::subtitles::{
    normalize_language_code, OnlineSubtitleError, OnlineSubtitleService, SubtitleDeliveryService,
    SubtitleServiceError, SubtitleSettingsResponse, SubtitleSettingsUpdate,
    MAX_SUBTITLE_TEXT_BYTES,
};

/// Subtitle track representation returned to API consumers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleTrackResponse {
    pub id: i64,
    pub media_item_id: i64,
    pub source: SubtitleSource,
    pub language: String,
    pub title: Option<String>,
    pub format: SubtitleFormat,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream_index: Option<u32>,
    pub is_default: bool,
    pub is_forced: bool,
    pub stream_url: String,
}

impl SubtitleTrackResponse {
    pub fn from_track(track: SubtitleTrack) -> Self {
        let stream_url = format!("/api/v1/subtitles/{}/stream.vtt", track.id);
        Self {
            id: track.id,
            media_item_id: track.media_item_id,
            source: track.source,
            language: track.language,
            title: track.title,
            format: track.format,
            stream_index: track.stream_index,
            is_default: track.is_default,
            is_forced: track.is_forced,
            stream_url,
        }
    }
}

/// Query parameters for online subtitle search.
#[derive(Debug, Default, Deserialize)]
pub struct SubtitleSearchQuery {
    pub languages: Option<String>,
}

/// Response payload for online subtitle search.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OnlineSubtitleSearchResponse {
    pub configured: bool,
    #[serde(default)]
    pub preferred_languages: Vec<String>,
    #[serde(default)]
    pub providers: Vec<SubtitleProvider>,
    pub matches: Vec<OnlineSubtitleMatch>,
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// Request body for downloading an online subtitle track.
#[derive(Debug, Deserialize)]
pub struct DownloadSubtitleRequest {
    pub file_id: String,
    pub language: String,
    pub title: Option<String>,
    #[serde(default)]
    pub is_forced: bool,
}

/// Handler for `GET /api/v1/items/{item_id}/subtitles`.
/// Lists all subtitle tracks for a media item.
pub async fn list_subtitles(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(subtitle_service): Extension<Arc<SubtitleDeliveryService>>,
) -> Result<Json<Vec<SubtitleTrackResponse>>, (StatusCode, Json<serde_json::Value>)> {
    // 1. Verify media item exists
    let item_exists = media_repo.find_by_id(item_id).await.map_err(|e| {
        tracing::error!("Database error fetching media item {item_id}: {e}");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "Database error" })),
        )
    })?;

    let item = match item_exists {
        Some(item) => item,
        None => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            ));
        }
    };

    // 2. Enforce per-user library RBAC and private library unlock token
    let lib = verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await?;

    // 3. Fetch subtitle tracks for media item (with lazy probing for supported containers)
    let tracks = subtitle_service
        .list_or_probe_subtitles(&item)
        .await
        .map_err(|e| {
            tracing::error!("Failed to fetch subtitles for item {item_id}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to fetch subtitles" })),
            )
        })?;

    let responses: Vec<SubtitleTrackResponse> = tracks
        .into_iter()
        .map(|track| {
            let mut resp = SubtitleTrackResponse::from_track(track);
            if lib.is_private {
                resp.stream_url = unlocked.decorate_private_asset_url(&lib.id, resp.stream_url);
            }
            resp
        })
        .collect();

    Ok(Json(responses))
}

/// Handler for `GET /api/v1/subtitles/{subtitle_id}/stream.vtt`.
/// WebVTT streaming endpoint preserving Smart TV compatibility while enforcing RBAC & private locks.
pub async fn stream_webvtt(
    auth_user: Option<AuthUser>,
    unlocked: UnlockedLibraries,
    Path(subtitle_id): Path<i64>,
    Extension(subtitle_service): Extension<Arc<SubtitleDeliveryService>>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    // 1. Resolve subtitle track -> media item -> library and enforce RBAC + private unlock
    let track = match subtitle_service.get_track(subtitle_id).await {
        Ok(Some(t)) => t,
        Ok(None) => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Subtitle not found" })),
            ));
        }
        Err(err) => {
            tracing::error!("Database error fetching subtitle track {subtitle_id}: {err}");
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            ));
        }
    };

    let item = match media_repo.get_by_id(track.media_item_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Subtitle not found" })),
            ));
        }
        Err(err) => {
            tracing::error!(
                "Database error fetching media item {} for subtitle {subtitle_id}: {err}",
                track.media_item_id
            );
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            ));
        }
    };

    verify_optional_user_asset_library_access(
        auth_user.as_ref(),
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Subtitle not found",
    )
    .await?;

    // 2. Obtain WebVTT file path (converts on-the-fly and caches if needed)
    let vtt_path = match subtitle_service.get_webvtt_path(subtitle_id).await {
        Ok(path) => path,
        Err(SubtitleServiceError::NotFound) | Err(SubtitleServiceError::SourceFileNotFound) => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Subtitle not found" })),
            ));
        }
        Err(err) => {
            tracing::error!("Failed to get WebVTT path for subtitle {subtitle_id}: {err}");
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to stream subtitle" })),
            ));
        }
    };

    // 3. Open file for bounded streaming (zero whole-file in-memory buffering)
    let file = tokio::fs::File::open(&vtt_path).await.map_err(|e| {
        tracing::error!("Failed to open WebVTT file {}: {e}", vtt_path.display());
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Subtitle not found" })),
        )
    })?;

    let stream = tokio_util::io::ReaderStream::with_capacity(file, 64 * 1024);
    let body = axum::body::Body::from_stream(stream);

    let mut response = Response::new(body);
    *response.status_mut() = StatusCode::OK;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/vtt; charset=utf-8"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("public, max-age=86400"),
    );
    response
        .headers_mut()
        .insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));

    Ok(response)
}

/// `GET /api/v1/admin/settings/subtitles`
pub async fn get_subtitle_settings(
    _admin: RequireAdmin,
    Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>,
) -> Json<SubtitleSettingsResponse> {
    let settings = online_subtitles.load_settings().await;
    Json(settings.to_response())
}

/// `PUT /api/v1/admin/settings/subtitles`
pub async fn put_subtitle_settings(
    _admin: RequireAdmin,
    Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>,
    Json(update): Json<SubtitleSettingsUpdate>,
) -> Result<Json<SubtitleSettingsResponse>, (StatusCode, Json<serde_json::Value>)> {
    let updated = online_subtitles
        .update_settings(update)
        .await
        .map_err(|msg| {
            (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({
                    "error": "INVALID_SETTINGS",
                    "message": msg,
                })),
            )
        })?;
    Ok(Json(updated.to_response()))
}

/// Handler for `GET /api/v1/subtitles/{item_id}/search`.
/// Searches configured online subtitle providers for matches for the specified media item.
pub async fn search_online_subtitles(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Query(query): Query<SubtitleSearchQuery>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>,
) -> Result<Json<OnlineSubtitleSearchResponse>, (StatusCode, Json<serde_json::Value>)> {
    // 1. Verify media item exists
    let item = media_repo.find_by_id(item_id).await.map_err(|e| {
        tracing::error!("Database error fetching media item {item_id}: {e}");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "Database error" })),
        )
    })?;

    let item = match item {
        Some(item) => item,
        None => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            ));
        }
    };

    // 2. Enforce library RBAC and private library unlock token
    verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await?;

    // 3. Perform multi-provider search
    let outcome = online_subtitles
        .search_for_item(&item, &media_repo, query.languages.as_deref())
        .await
        .map_err(|err| match err {
            OnlineSubtitleError::BadRequest(msg) => (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": msg })),
            ),
            OnlineSubtitleError::Upstream(msg) => {
                tracing::error!("Online subtitle search failed for item {item_id}: {msg}");
                (
                    StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({ "error": msg })),
                )
            }
        })?;

    Ok(Json(OnlineSubtitleSearchResponse {
        configured: outcome.configured,
        preferred_languages: outcome.preferred_languages,
        providers: outcome.providers,
        matches: outcome.matches,
        warnings: outcome.warnings,
    }))
}

/// Handler for `POST /api/v1/subtitles/{item_id}/download`.
/// Downloads an online subtitle file, writes it to disk, and indexes it in the database.
#[allow(clippy::too_many_arguments)]
pub async fn download_subtitle(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(subtitle_service): Extension<Arc<SubtitleDeliveryService>>,
    Extension(online_subtitles): Extension<Arc<OnlineSubtitleService>>,
    event_bus: Option<Extension<Arc<EventBus>>>,
    Json(body): Json<DownloadSubtitleRequest>,
) -> Result<(StatusCode, Json<SubtitleTrackResponse>), (StatusCode, Json<serde_json::Value>)> {
    // 1. Verify media item exists
    let item = media_repo.find_by_id(item_id).await.map_err(|e| {
        tracing::error!("Database error fetching media item {item_id}: {e}");
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "Database error" })),
        )
    })?;

    let Some(item) = item else {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Media item not found" })),
        ));
    };

    // 2. Enforce library RBAC and private library unlock token
    let lib = verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await?;

    // 3. Download and unpack subtitle payload from the matched provider
    let payload = online_subtitles
        .download_for_item(&item, &media_repo, &body.file_id)
        .await
        .map_err(|err| match err {
            OnlineSubtitleError::BadRequest(msg) => (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": msg })),
            ),
            OnlineSubtitleError::Upstream(msg) => {
                tracing::error!("Failed to download subtitle {}: {msg}", body.file_id);
                (
                    StatusCode::BAD_GATEWAY,
                    Json(serde_json::json!({ "error": msg })),
                )
            }
        })?;

    // 4. Save normalized UTF-8 bytes to <data_dir>/subtitles/{item_id}/{safe_file_stem}.{extension}
    let item_subtitles_dir = subtitle_service
        .data_dir()
        .join("subtitles")
        .join(item_id.to_string());

    tokio::fs::create_dir_all(&item_subtitles_dir)
        .await
        .map_err(|e| {
            tracing::error!(
                "Failed to create subtitle save directory {}: {e}",
                item_subtitles_dir.display()
            );
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to create directory on disk" })),
            )
        })?;

    let normalized_language = normalize_language_code(&body.language)
        .ok()
        .flatten()
        .unwrap_or_else(|| body.language.trim().to_lowercase());

    let target_file_path =
        item_subtitles_dir.join(format!("{}.{}", payload.safe_file_stem, payload.extension));
    let normalized_text =
        kadr_core::subtitles::decode_subtitle_bytes(&payload.bytes, Some(&normalized_language));
    tokio::fs::write(&target_file_path, normalized_text.as_bytes())
        .await
        .map_err(|e| {
            tracing::error!(
                "Failed to write downloaded subtitle to {}: {e}",
                target_file_path.display()
            );
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to save file to disk" })),
            )
        })?;

    let file_path_str = target_file_path.to_string_lossy().into_owned();
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    // 5. Insert subtitle record into database
    let track = SubtitleTrack {
        id: 0,
        media_item_id: item_id,
        source: SubtitleSource::Downloaded,
        language: normalized_language,
        title: body.title,
        format: payload.format,
        file_path: Some(file_path_str),
        stream_index: None,
        is_default: false,
        is_forced: body.is_forced,
        created_at: now,
    };

    let inserted_id = subtitle_service
        .subtitle_repo()
        .create(&track)
        .await
        .map_err(|e| {
            tracing::error!("Failed to save subtitle record to database: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to save subtitle record" })),
            )
        })?;

    let mut created_track = track;
    created_track.id = inserted_id;

    if let Some(Extension(event_bus)) = event_bus {
        event_bus.publish(SystemEvent::SubtitleDownloaded {
            item_id,
            subtitle_id: inserted_id,
            language: created_track.language.clone(),
            timestamp: now,
        });
    }

    let mut resp = SubtitleTrackResponse::from_track(created_track);
    if lib.is_private {
        resp.stream_url = unlocked.decorate_private_asset_url(&lib.id, resp.stream_url);
    }

    Ok((StatusCode::CREATED, Json(resp)))
}

/// Handler for `DELETE /api/v1/subtitles/{subtitle_id}`.
/// Deletes a subtitle track record and cleans up cached WebVTT and downloaded source files.
pub async fn delete_subtitle(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Path(subtitle_id): Path<i64>,
    Extension(subtitle_service): Extension<Arc<SubtitleDeliveryService>>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<serde_json::Value>)> {
    let track = match subtitle_service.get_track(subtitle_id).await {
        Ok(Some(t)) => t,
        Ok(None) => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Subtitle track not found" })),
            ));
        }
        Err(err) => {
            tracing::error!("Database error fetching subtitle track {subtitle_id}: {err}");
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            ));
        }
    };

    let item = match media_repo.get_by_id(track.media_item_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return Err((
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Subtitle track not found" })),
            ));
        }
        Err(err) => {
            tracing::error!(
                "Database error fetching media item {} for subtitle {subtitle_id}: {err}",
                track.media_item_id
            );
            return Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            ));
        }
    };

    verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Subtitle track not found",
    )
    .await?;

    let deleted = subtitle_service
        .delete_track(subtitle_id)
        .await
        .map_err(|e| {
            tracing::error!("Failed to delete subtitle track {subtitle_id}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to delete subtitle track" })),
            )
        })?;

    if !deleted {
        return Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Subtitle track not found" })),
        ));
    }

    Ok(Json(serde_json::json!({ "deleted": true })))
}

/// Query parameters for `GET /api/v1/items/{item_id}/subtitles/browse`.
#[derive(Debug, Default, Deserialize)]
pub struct BrowseSubtitleFilesQuery {
    pub path: Option<String>,
}

/// Subdirectory entry returned by `GET /api/v1/items/{item_id}/subtitles/browse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleBrowseDirectory {
    pub name: String,
    pub path: String,
}

/// Subtitle file entry returned by `GET /api/v1/items/{item_id}/subtitles/browse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleBrowseFile {
    pub name: String,
    pub path: String,
    pub format: SubtitleFormat,
    pub size_bytes: u64,
}

/// Response payload for `GET /api/v1/items/{item_id}/subtitles/browse`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubtitleBrowseResponse {
    pub current_path: String,
    pub parent_path: Option<String>,
    pub can_go_up: bool,
    pub directories: Vec<SubtitleBrowseDirectory>,
    pub files: Vec<SubtitleBrowseFile>,
}

/// Request payload for `POST /api/v1/items/{item_id}/subtitles/attach`.
#[derive(Debug, Deserialize)]
pub struct AttachSubtitleFileRequest {
    pub path: String,
    pub language: Option<String>,
    pub title: Option<String>,
    #[serde(default)]
    pub is_forced: bool,
}

fn is_supported_subtitle_extension(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "srt" | "vtt" | "ass" | "ssa"
    )
}

fn resolve_item_library_root(
    lib: &kadr_core::models::Library,
    item_file_path: &FsPath,
) -> Option<PathBuf> {
    let candidates: Vec<PathBuf> = if lib.paths.is_empty() {
        vec![lib.path.clone()]
    } else {
        lib.paths.clone()
    };

    let canonical_roots: Vec<PathBuf> = candidates
        .into_iter()
        .filter_map(|p| std::fs::canonicalize(&p).ok())
        .collect();

    if canonical_roots.is_empty() {
        return None;
    }

    let item_canonical = std::fs::canonicalize(item_file_path)
        .ok()
        .unwrap_or_else(|| item_file_path.to_path_buf());
    if let Some(matched) = canonical_roots
        .iter()
        .find(|root| item_canonical.starts_with(root))
    {
        return Some(matched.clone());
    }

    canonical_roots.into_iter().next()
}

fn path_to_rel_posix(root: &FsPath, target: &FsPath) -> String {
    match target.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => String::new(),
    }
}

fn resolve_contained_path(
    root: &FsPath,
    raw_rel: &str,
) -> Result<PathBuf, (StatusCode, Json<serde_json::Value>)> {
    let normalized = raw_rel.trim().replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/').trim_end_matches('/');

    if trimmed.is_empty() {
        return Ok(root.to_path_buf());
    }

    let mut joined = root.to_path_buf();
    for component in FsPath::new(trimmed).components() {
        match component {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err((
                    StatusCode::FORBIDDEN,
                    Json(serde_json::json!({ "error": "Path escapes library root" })),
                ));
            }
        }
    }

    let canonical = std::fs::canonicalize(&joined).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Path not found" })),
            )
        } else {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to resolve path" })),
            )
        }
    })?;

    if !canonical.starts_with(root) {
        return Err((
            StatusCode::FORBIDDEN,
            Json(serde_json::json!({ "error": "Path escapes library root" })),
        ));
    }

    Ok(canonical)
}

fn infer_language_from_filename(filename: &str) -> String {
    let stem = FsPath::new(filename)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(filename);
    for token in stem.rsplit(['.', '_', '-', ' ', '(', ')', '[', ']']) {
        let t = token.trim().to_ascii_lowercase();
        let mapped = match t.as_str() {
            "ar" | "ara" | "arabic" => Some("ara"),
            "en" | "eng" | "english" => Some("eng"),
            "fr" | "fre" | "fra" | "french" => Some("fre"),
            "es" | "spa" | "spanish" => Some("spa"),
            "de" | "ger" | "deu" | "german" => Some("ger"),
            "it" | "ita" | "italian" => Some("ita"),
            "pt" | "por" | "portuguese" => Some("por"),
            "ru" | "rus" | "russian" => Some("rus"),
            "ja" | "jpn" | "japanese" => Some("jpn"),
            "ko" | "kor" | "korean" => Some("kor"),
            "zh" | "chi" | "zho" | "chinese" => Some("zho"),
            "tr" | "tur" | "turkish" => Some("tur"),
            _ => None,
        };
        if let Some(code) = mapped {
            return code.to_string();
        }
    }
    "und".to_string()
}

/// Handler for `GET /api/v1/items/{item_id}/subtitles/browse`.
/// Browses subdirectories and subtitle files (.srt/.vtt/.ass/.ssa) inside the item's library root.
pub async fn browse_subtitle_files(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Query(query): Query<BrowseSubtitleFilesQuery>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
) -> Result<Json<SubtitleBrowseResponse>, (StatusCode, Json<serde_json::Value>)> {
    let item = media_repo
        .find_by_id(item_id)
        .await
        .map_err(|e| {
            tracing::error!("Database error fetching media item {item_id}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            )
        })?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            )
        })?;

    let lib = verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await?;

    let root = resolve_item_library_root(&lib, &item.file_path).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Library path not found on disk" })),
        )
    })?;

    let target_dir = match query.path.as_deref() {
        Some(raw) => resolve_contained_path(&root, raw)?,
        None => {
            // Default to the video's own parent folder when inside the library root
            let default_dir = item
                .file_path
                .parent()
                .and_then(|p| std::fs::canonicalize(p).ok())
                .filter(|p| p.starts_with(&root) && p.is_dir())
                .unwrap_or_else(|| root.clone());
            default_dir
        }
    };

    if !target_dir.is_dir() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Requested path is not a directory" })),
        ));
    }

    let root_for_scan = root.clone();
    let dir_for_scan = target_dir.clone();
    let (directories, files) = tokio::task::spawn_blocking(move || {
        let mut dirs = Vec::new();
        let mut sub_files = Vec::new();
        let entries = std::fs::read_dir(&dir_for_scan)?;
        for entry in entries.flatten() {
            let entry_path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(canonical) = std::fs::canonicalize(&entry_path) else {
                continue;
            };
            if !canonical.starts_with(&root_for_scan) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(&canonical) else {
                continue;
            };
            let rel_path = path_to_rel_posix(&root_for_scan, &canonical);
            if meta.is_dir() {
                dirs.push(SubtitleBrowseDirectory {
                    name,
                    path: rel_path,
                });
            } else if meta.is_file() {
                let ext = canonical.extension().and_then(|e| e.to_str()).unwrap_or("");
                if is_supported_subtitle_extension(ext) {
                    sub_files.push(SubtitleBrowseFile {
                        name,
                        path: rel_path,
                        format: SubtitleFormat::from_extension(ext),
                        size_bytes: meta.len(),
                    });
                }
            }
        }
        dirs.sort_by_key(|a| a.name.to_lowercase());
        sub_files.sort_by_key(|a| a.name.to_lowercase());
        Ok::<_, std::io::Error>((dirs, sub_files))
    })
    .await
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "Failed to scan directory" })),
        )
    })?
    .map_err(|e| {
        tracing::error!("Failed to read subtitle directory {:?}: {e}", target_dir);
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": "Failed to read directory" })),
        )
    })?;

    let current_path = path_to_rel_posix(&root, &target_dir);
    let can_go_up = !current_path.is_empty();
    let parent_path = if can_go_up {
        match current_path.rsplit_once('/') {
            Some((parent, _)) => Some(parent.to_string()),
            None => Some(String::new()),
        }
    } else {
        None
    };

    Ok(Json(SubtitleBrowseResponse {
        current_path,
        parent_path,
        can_go_up,
        directories,
        files,
    }))
}

/// Handler for `POST /api/v1/items/{item_id}/subtitles/attach`.
/// Attaches an existing subtitle file inside the item's library root as a Sidecar track.
#[allow(clippy::too_many_arguments)]
pub async fn attach_subtitle_file(
    auth_user: AuthUser,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(subtitle_service): Extension<Arc<SubtitleDeliveryService>>,
    event_bus: Option<Extension<Arc<EventBus>>>,
    Json(body): Json<AttachSubtitleFileRequest>,
) -> Result<(StatusCode, Json<SubtitleTrackResponse>), (StatusCode, Json<serde_json::Value>)> {
    if body.path.trim().is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Subtitle file path is required" })),
        ));
    }

    let item = media_repo
        .find_by_id(item_id)
        .await
        .map_err(|e| {
            tracing::error!("Database error fetching media item {item_id}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            )
        })?
        .ok_or_else(|| {
            (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            )
        })?;

    let lib = verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await?;

    let root = resolve_item_library_root(&lib, &item.file_path).ok_or_else(|| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Library path not found on disk" })),
        )
    })?;

    let canonical_file = resolve_contained_path(&root, &body.path)?;
    let meta = std::fs::metadata(&canonical_file).map_err(|_| {
        (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Subtitle file not found" })),
        )
    })?;

    if !meta.is_file() {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Selected path is not a file" })),
        ));
    }

    let ext = canonical_file
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    if !is_supported_subtitle_extension(ext) {
        return Err((
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "error": "Unsupported subtitle file format (expected .srt, .vtt, .ass, or .ssa)"
            })),
        ));
    }

    if meta.len() > MAX_SUBTITLE_TEXT_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({ "error": "Subtitle file exceeds maximum size limit" })),
        ));
    }

    let canonical_str = canonical_file.to_string_lossy().into_owned();

    // Deduplicate if this exact file is already attached to this media item
    if let Ok(existing_tracks) = subtitle_service
        .subtitle_repo()
        .find_by_media_item(item_id)
        .await
    {
        if let Some(existing) = existing_tracks
            .into_iter()
            .find(|t| t.file_path.as_deref() == Some(canonical_str.as_str()))
        {
            let mut resp = SubtitleTrackResponse::from_track(existing);
            if lib.is_private {
                resp.stream_url = unlocked.decorate_private_asset_url(&lib.id, resp.stream_url);
            }
            return Ok((StatusCode::OK, Json(resp)));
        }
    }

    let filename = canonical_file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("Subtitle")
        .to_string();

    let language = body
        .language
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|s| normalize_language_code(s).ok().flatten())
        .unwrap_or_else(|| infer_language_from_filename(&filename));

    let title = body
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .unwrap_or(filename);

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;

    let track = SubtitleTrack {
        id: 0,
        media_item_id: item_id,
        source: SubtitleSource::Sidecar,
        language,
        title: Some(title),
        format: SubtitleFormat::from_extension(ext),
        file_path: Some(canonical_str),
        stream_index: None,
        is_default: false,
        is_forced: body.is_forced,
        created_at: now,
    };

    let inserted_id = subtitle_service
        .subtitle_repo()
        .create(&track)
        .await
        .map_err(|e| {
            tracing::error!("Failed to attach subtitle record to database: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to attach subtitle record" })),
            )
        })?;

    let mut created_track = track;
    created_track.id = inserted_id;

    if let Some(Extension(event_bus)) = event_bus {
        event_bus.publish(SystemEvent::SubtitleDownloaded {
            item_id,
            subtitle_id: inserted_id,
            language: created_track.language.clone(),
            timestamp: now,
        });
    }

    let mut resp = SubtitleTrackResponse::from_track(created_track);
    if lib.is_private {
        resp.stream_url = unlocked.decorate_private_asset_url(&lib.id, resp.stream_url);
    }

    Ok((StatusCode::CREATED, Json(resp)))
}
