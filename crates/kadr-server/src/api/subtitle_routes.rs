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
