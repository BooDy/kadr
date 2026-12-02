use axum::{
    body::Body,
    extract::{Extension, Path, Query, RawQuery},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get},
    Json, Router,
};
use kadr_core::transcoding::TranscodeParameters;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository};
use serde::Deserialize;
use std::fmt::Write;
use std::sync::Arc;
use tokio_util::io::ReaderStream;
use uuid::Uuid;

use crate::api::access_guard::verify_library_id_access;
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::AuthUser;
use crate::plugins::playback::plugin_error_response;
use crate::plugins::PluginService;
use crate::streaming::hls::session::{HlsError, HlsSessionManager};
use kadr_core::events::{
    NewPlaybackError, PlaybackDeliveryMode, PlaybackErrorSeverity, PlaybackErrorSource,
    PlaybackErrorStage,
};
use kadr_core::models::MediaItem;
use kadr_core::plugin::{ClientCapabilities, PlaybackMode, PlaybackSource};

#[allow(clippy::too_many_arguments)]
async fn record_hls_issue(
    error_service: &Option<Extension<Arc<crate::playback::PlaybackErrorService>>>,
    auth_user: &AuthUser,
    item: &MediaItem,
    hls_session_id: Option<String>,
    stage: PlaybackErrorStage,
    target_seconds: Option<i64>,
    severity: PlaybackErrorSeverity,
    error_code: &str,
    message: impl Into<String>,
    details: Option<String>,
) {
    let Some(Extension(svc)) = error_service else {
        return;
    };
    let _ = svc
        .record(NewPlaybackError {
            created_at: 0,
            severity,
            source: PlaybackErrorSource::Server,
            client_name: None,
            driver: Some("ffmpeg".to_string()),
            user_id: Some(auth_user.id.clone()),
            username: Some(auth_user.username.clone()),
            media_item_id: item.id,
            media_title: Some(item.title.clone()),
            session_id: None,
            hls_session_id,
            stage,
            delivery_mode: PlaybackDeliveryMode::Hls,
            position_seconds: None,
            target_seconds,
            error_code: error_code.to_string(),
            message: message.into(),
            details,
        })
        .await;
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct HlsQuery {
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub max_height: Option<u32>,
    pub start_time: Option<f64>,
    #[serde(alias = "audio_track_index")]
    pub audio_track: Option<u32>,
}

impl From<HlsQuery> for TranscodeParameters {
    fn from(q: HlsQuery) -> Self {
        Self {
            video_codec: q.video_codec.unwrap_or_else(|| "h264".to_string()),
            audio_codec: q.audio_codec.unwrap_or_else(|| "aac".to_string()),
            max_height: q.max_height,
            audio_track_index: q.audio_track.unwrap_or(0),
            start_time: q.start_time.unwrap_or(0.0),
        }
    }
}

pub fn parse_segment_seq(segment: &str) -> Option<u32> {
    let s = segment.strip_prefix("segment_")?.strip_suffix(".ts")?;
    s.parse::<u32>().ok()
}

#[allow(clippy::too_many_arguments)]
pub async fn master_playlist(
    auth_user: AuthUser,
    Path(item_id): Path<i64>,
    Query(query): Query<HlsQuery>,
    RawQuery(raw_query): RawQuery,
    headers: HeaderMap,
    unlocked: UnlockedLibraries,
    plugins: Option<Extension<PluginService>>,
    audio_probe: Option<Extension<Arc<crate::api::audio_routes::AudioProbeService>>>,
    error_service: Option<Extension<Arc<crate::playback::PlaybackErrorService>>>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(session_mgr): Extension<Arc<HlsSessionManager>>,
) -> Response {
    let item = match media_repo.get_by_id(item_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::error!("Failed to fetch media item {item_id}: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            )
                .into_response();
        }
    };

    let library = match verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await
    {
        Ok(lib) => lib,
        Err(err) => return err.into_response(),
    };

    let start_secs = query.start_time.unwrap_or(0.0);
    let stage = if start_secs > 0.0 {
        PlaybackErrorStage::Seek
    } else {
        PlaybackErrorStage::Start
    };
    let target_seconds = if start_secs > 0.0 {
        Some(start_secs as i64)
    } else {
        None
    };

    let source = if item.plugin_ref().is_some() {
        let Some(Extension(plugins)) = plugins else {
            return plugin_error_response(&crate::plugins::client::PluginError::Unavailable(
                "Plugins are not available".to_string(),
            ));
        };
        let capabilities = ClientCapabilities {
            codecs: [query.video_codec.clone(), query.audio_codec.clone()]
                .into_iter()
                .flatten()
                .collect(),
            containers: Vec::new(),
            max_height: query.max_height,
        };
        match plugins
            .resolve_item(&item, &auth_user.id, capabilities)
            .await
        {
            // Direct descriptors are not SSRF-validated, so they are never handed to ffmpeg.
            Ok(d) if d.mode == PlaybackMode::Direct => {
                return (
                    StatusCode::CONFLICT,
                    Json(serde_json::json!({ "error": "PLAYBACK_DIRECT_ONLY", "url": d.url })),
                )
                    .into_response();
            }
            Ok(d) => PlaybackSource::Url {
                url: d.url,
                headers: d.headers,
            },
            Err(e) => return plugin_error_response(&e),
        }
    } else {
        if !tokio::fs::try_exists(&item.file_path)
            .await
            .unwrap_or(false)
        {
            record_hls_issue(
                &error_service,
                &auth_user,
                &item,
                None,
                stage,
                target_seconds,
                PlaybackErrorSeverity::Error,
                "HLS_FILE_MISSING",
                "Media file missing from disk",
                None,
            )
            .await;
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media file missing from disk" })),
            )
                .into_response();
        }
        PlaybackSource::File(item.file_path.clone())
    };

    let params = TranscodeParameters::from(query);
    let mut effective_tech = item.technical.clone();
    if params.audio_track_index > 0
        && effective_tech.audio_tracks.is_empty()
        && item.plugin_ref().is_none()
        && !item.is_live()
    {
        if let Some(Extension(audio_probe_svc)) = audio_probe {
            effective_tech.audio_tracks = audio_probe_svc
                .list_or_probe_audio_tracks(&media_repo, &item)
                .await;
        }
    }
    if !effective_tech.audio_tracks.is_empty()
        && !effective_tech
            .audio_tracks
            .iter()
            .any(|t| t.audio_index == params.audio_track_index)
    {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid audio_track index" })),
        )
            .into_response();
    }

    let session = match session_mgr
        .get_or_create_session_for_source(
            item.id.unwrap_or(item_id),
            &source,
            &effective_tech,
            &params,
        )
        .await
    {
        Ok(s) => s,
        Err(HlsError::Disabled) => {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "error": "Transcoding is disabled" })),
            )
                .into_response();
        }
        Err(HlsError::CapacityExceeded) => {
            return (
                StatusCode::TOO_MANY_REQUESTS,
                Json(serde_json::json!({ "error": "Transcoding capacity exceeded" })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::error!("Failed to create HLS transcode session: {err}");
            let err_msg = format!("Transcoding failed: {err}");
            let (code, summary_msg, details) = match &err {
                HlsError::ProcessSpawn(e) => {
                    ("FFMPEG_SPAWN_FAILED", err_msg.as_str(), Some(e.to_string()))
                }
                HlsError::ProcessExited(stderr) => (
                    "FFMPEG_EXITED",
                    "Transcoding failed: FFmpeg process exited prematurely",
                    Some(stderr.clone()),
                ),
                other => (
                    "HLS_SESSION_ERROR",
                    err_msg.as_str(),
                    Some(other.to_string()),
                ),
            };
            record_hls_issue(
                &error_service,
                &auth_user,
                &item,
                None,
                stage,
                target_seconds,
                PlaybackErrorSeverity::Error,
                code,
                summary_msg,
                details,
            )
            .await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err_msg })),
            )
                .into_response();
        }
    };

    let playlist_path = match session_mgr.wait_for_playlist(&session, 15).await {
        Ok(p) => p,
        Err(HlsError::Timeout(res)) => {
            let diag = session.stderr_diagnostics().await;
            let msg = format!("Timed out waiting for {res}");
            record_hls_issue(
                &error_service,
                &auth_user,
                &item,
                Some(session.session_id.clone()),
                stage,
                target_seconds,
                PlaybackErrorSeverity::Error,
                "HLS_TIMEOUT",
                &msg,
                (!diag.is_empty()).then_some(diag),
            )
            .await;
            return (
                StatusCode::GATEWAY_TIMEOUT,
                Json(serde_json::json!({ "error": msg })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::error!("Failed waiting for playlist: {err}");
            let err_msg = format!("Transcoding failed: {err}");
            let (code, summary_msg, details) = match &err {
                HlsError::ProcessExited(stderr) => (
                    "FFMPEG_EXITED",
                    "Transcoding failed: FFmpeg process exited prematurely",
                    Some(stderr.clone()),
                ),
                other => (
                    "HLS_PLAYLIST_ERROR",
                    err_msg.as_str(),
                    Some(other.to_string()),
                ),
            };
            record_hls_issue(
                &error_service,
                &auth_user,
                &item,
                Some(session.session_id.clone()),
                stage,
                target_seconds,
                PlaybackErrorSeverity::Error,
                code,
                summary_msg,
                details,
            )
            .await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err_msg })),
            )
                .into_response();
        }
    };

    let playlist_content = match tokio::fs::read_to_string(&playlist_path).await {
        Ok(c) => c,
        Err(err) => {
            tracing::error!("Failed to read playlist file: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to read playlist" })),
            )
                .into_response();
        }
    };

    let has_non_empty_rhs = |rhs: &str| -> bool {
        let plus_normalized = rhs.replace('+', " ");
        match urlencoding::decode(&plus_normalized) {
            Ok(decoded) => !decoded.trim().is_empty(),
            Err(_) => !rhs.trim().is_empty(),
        }
    };

    let mut forwarded_auth_query: Vec<String> = Vec::new();

    if let Some(bearer_token) = headers.get_all(header::AUTHORIZATION).iter().find_map(|v| {
        let header_str = v.to_str().ok()?;
        header_str
            .trim()
            .strip_prefix("Bearer ")
            .map(str::trim)
            .filter(|t| !t.is_empty())
    }) {
        forwarded_auth_query.push(format!("token={}", urlencoding::encode(bearer_token)));
    } else if let Some(raw_q) = raw_query.as_deref() {
        for pair in raw_q.split('&') {
            if pair.strip_prefix("token=").is_some_and(&has_non_empty_rhs) {
                forwarded_auth_query.push(pair.to_string());
            }
        }
    }

    let mut has_non_empty_unlock_query = false;
    if let Some(raw_q) = raw_query.as_deref() {
        for pair in raw_q.split('&') {
            if pair
                .strip_prefix("unlocked=")
                .or_else(|| pair.strip_prefix("unlock_token="))
                .is_some_and(&has_non_empty_rhs)
            {
                has_non_empty_unlock_query = true;
                forwarded_auth_query.push(pair.to_string());
            }
        }
    }

    if !has_non_empty_unlock_query {
        if let Some(raw_unlock) = unlocked.raw_token_for(&library.id) {
            forwarded_auth_query.push(format!("unlocked={}", urlencoding::encode(raw_unlock)));
        }
    }

    let query_suffix = if forwarded_auth_query.is_empty() {
        String::new()
    } else {
        format!("?{}", forwarded_auth_query.join("&"))
    };

    let mut rewritten = String::with_capacity(playlist_content.len() + 256);
    for line in playlist_content.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('#') && !trimmed.is_empty() {
            let filename = std::path::Path::new(trimmed)
                .file_name()
                .and_then(|f| f.to_str())
                .unwrap_or(trimmed);
            let _ = writeln!(
                rewritten,
                "/api/v1/media/{}/hls/sessions/{}/{}{}",
                item_id, session.session_id, filename, query_suffix
            );
        } else {
            rewritten.push_str(line);
            rewritten.push('\n');
        }
    }

    (
        StatusCode::OK,
        [
            (header::CONTENT_TYPE, "application/vnd.apple.mpegurl"),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        rewritten,
    )
        .into_response()
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_segment(
    Path((item_id, session_id, segment)): Path<(i64, String, String)>,
    unlocked: UnlockedLibraries,
    auth_result: Result<AuthUser, Response>,
    error_service: Option<Extension<Arc<crate::playback::PlaybackErrorService>>>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(session_mgr): Extension<Arc<HlsSessionManager>>,
) -> Response {
    if Uuid::parse_str(&session_id).is_err() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid session ID format" })),
        )
            .into_response();
    }

    let seq = match parse_segment_seq(&segment) {
        Some(s) => s,
        None => {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": "Invalid segment filename format" })),
            )
                .into_response();
        }
    };

    let auth_user = match auth_result {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let item = match media_repo.get_by_id(item_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::error!("Failed to fetch media item {item_id}: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            )
                .into_response();
        }
    };

    if let Err(err) = verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await
    {
        return err.into_response();
    }

    let session = match session_mgr.get_session(&session_id).await {
        Some(s) => s,
        None => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Session not found" })),
            )
                .into_response();
        }
    };

    if session.media_id != item_id {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Session does not match media item" })),
        )
            .into_response();
    }

    session.touch();

    let stage = if seq == 0 && session.params.start_time > 0.0 {
        PlaybackErrorStage::Seek
    } else if seq == 0 {
        PlaybackErrorStage::Start
    } else {
        PlaybackErrorStage::Midstream
    };
    let target_seconds = if session.params.start_time > 0.0 {
        Some(session.params.start_time as i64)
    } else {
        None
    };

    let segment_path = match session_mgr.wait_for_segment(&session, seq, 15).await {
        Ok(p) => p,
        Err(HlsError::Timeout(res)) => {
            let diag = session.stderr_diagnostics().await;
            let msg = format!("Timed out waiting for {res}");
            record_hls_issue(
                &error_service,
                &auth_user,
                &item,
                Some(session.session_id.clone()),
                stage,
                target_seconds,
                PlaybackErrorSeverity::Error,
                "HLS_TIMEOUT",
                &msg,
                (!diag.is_empty()).then_some(diag),
            )
            .await;
            return (
                StatusCode::GATEWAY_TIMEOUT,
                Json(serde_json::json!({ "error": msg })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::error!("Failed waiting for segment {seq}: {err}");
            let err_msg = format!("Transcoding failed: {err}");
            let (code, summary_msg, details) = match &err {
                HlsError::ProcessExited(stderr) => (
                    "FFMPEG_EXITED",
                    "Transcoding failed: FFmpeg process exited prematurely",
                    Some(stderr.clone()),
                ),
                other => (
                    "HLS_SEGMENT_ERROR",
                    err_msg.as_str(),
                    Some(other.to_string()),
                ),
            };
            record_hls_issue(
                &error_service,
                &auth_user,
                &item,
                Some(session.session_id.clone()),
                stage,
                target_seconds,
                PlaybackErrorSeverity::Error,
                code,
                summary_msg,
                details,
            )
            .await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": err_msg })),
            )
                .into_response();
        }
    };

    let file = match tokio::fs::File::open(&segment_path).await {
        Ok(f) => f,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Segment file missing from disk" })),
            )
                .into_response();
        }
    };

    let content_length = match file.metadata().await {
        Ok(m) => Some(m.len()),
        Err(_) => None,
    };

    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    let body = Body::from_stream(stream);

    let mut response = (StatusCode::OK, body).into_response();
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("video/mp2t"),
    );
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("public, max-age=3600"),
    );
    if let Some(len) = content_length {
        response
            .headers_mut()
            .insert(header::CONTENT_LENGTH, header::HeaderValue::from(len));
    }

    response
}

pub async fn delete_session(
    Path((item_id, session_id)): Path<(i64, String)>,
    unlocked: UnlockedLibraries,
    auth_result: Result<AuthUser, Response>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(session_mgr): Extension<Arc<HlsSessionManager>>,
) -> Response {
    if Uuid::parse_str(&session_id).is_err() {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid session ID format" })),
        )
            .into_response();
    }

    let auth_user = match auth_result {
        Ok(u) => u,
        Err(resp) => return resp,
    };

    let item = match media_repo.get_by_id(item_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media item not found" })),
            )
                .into_response();
        }
        Err(err) => {
            tracing::error!("Failed to fetch media item {item_id}: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            )
                .into_response();
        }
    };

    if let Err(err) = verify_library_id_access(
        &auth_user,
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await
    {
        return err.into_response();
    }

    if let Some(session) = session_mgr.get_session(&session_id).await {
        if session.media_id != item_id {
            return (
                StatusCode::BAD_REQUEST,
                Json(serde_json::json!({ "error": "Session does not match media item" })),
            )
                .into_response();
        }
    }

    session_mgr.terminate_session(&session_id).await;
    StatusCode::NO_CONTENT.into_response()
}

pub fn hls_routes() -> Router {
    Router::new()
        .route(
            "/api/v1/media/{item_id}/hls/master.m3u8",
            get(master_playlist),
        )
        .route(
            "/api/v1/media/{item_id}/hls/sessions/{session_id}/{segment}",
            get(stream_segment),
        )
        .route(
            "/api/v1/media/{item_id}/hls/sessions/{session_id}",
            delete(delete_session),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TranscodingSettings;
    use crate::events::EventBus;
    use crate::playback::PlaybackErrorService;
    use axum::http::Request;
    use kadr_core::events::{
        PlaybackDeliveryMode, PlaybackErrorSeverity, PlaybackErrorSource, PlaybackErrorStage,
    };
    use kadr_core::models::{Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo};
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::PlaybackErrorRepository;
    use std::path::PathBuf;
    use tower::ServiceExt;

    async fn setup_hls_test_router(
        settings: TranscodingSettings,
    ) -> (
        Router,
        MediaItemRepository,
        Arc<HlsSessionManager>,
        Arc<PlaybackErrorService>,
        String,
    ) {
        let pool = create_in_memory_pool().unwrap();
        initialize_database(&pool).await.unwrap();

        let media_repo = MediaItemRepository::new(pool.clone());
        let lib_repo = LibraryRepository::new(pool.clone());
        let error_repo = PlaybackErrorRepository::new(pool);
        let event_bus = Arc::new(EventBus::default_bus());
        let error_service = Arc::new(PlaybackErrorService::new(
            error_repo,
            media_repo.clone(),
            event_bus,
        ));

        lib_repo
            .insert(&Library {
                id: "lib-hls-test".to_string(),
                name: "Movies".to_string(),
                path: PathBuf::from("/tmp/hls-test"),
                media_type: MediaType::Movie,
                created_at: 1_700_000_000,
                ..Default::default()
            })
            .await
            .unwrap();

        let jwt_svc =
            crate::auth::jwt::JwtService::new("hls-routes-unit-test-secret-32-bytes!", 3600);
        let token = jwt_svc
            .generate_token(&kadr_core::models::User {
                id: "u-hls-test".to_string(),
                username: "hls-viewer".to_string(),
                pin_hash: String::new(),
                role: kadr_core::models::UserRole::Standard,
                created_at: 1_700_000_000,
                avatar_color: None,
                token_version: 0,
                library_access_mode: Default::default(),
                allowed_library_ids: Vec::new(),
            })
            .unwrap();

        let session_mgr = Arc::new(HlsSessionManager::new(settings));
        let router = hls_routes()
            .layer(Extension(jwt_svc))
            .layer(Extension(media_repo.clone()))
            .layer(Extension(lib_repo))
            .layer(Extension(session_mgr.clone()))
            .layer(Extension(error_service.clone()));

        (router, media_repo, session_mgr, error_service, token)
    }

    async fn insert_hls_test_item(
        media_repo: &MediaItemRepository,
        title: &str,
        file_path: PathBuf,
    ) -> i64 {
        media_repo
            .upsert_batch(&[MediaItem {
                id: None,
                library_id: "lib-hls-test".to_string(),
                item_type: MediaType::Movie,
                title: title.to_string(),
                original_title: None,
                release_year: Some(2024),
                added_at: 1_700_000_000,
                file_path: file_path.clone(),
                file_name: file_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("movie.mkv")
                    .to_string(),
                file_size: 10_000_000,
                technical: TechnicalInfo {
                    duration_seconds: 3600,
                    container: Some("mkv".to_string()),
                    video_codec: Some("hevc".to_string()),
                    audio_codec: Some("eac3".to_string()),
                    resolution: Some("3840x2160".to_string()),
                    ..Default::default()
                },
                metadata: MediaMetadata::default(),
                locked_fields: Vec::new(),
            }])
            .await
            .unwrap();

        media_repo
            .find_by_path(&file_path)
            .await
            .unwrap()
            .unwrap()
            .id
            .unwrap()
    }

    #[tokio::test]
    async fn master_playlist_missing_file_records_hls_file_missing_seek() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TranscodingSettings {
            temp_dir: dir.path().join("hls-tmp"),
            ..Default::default()
        };
        let (app, media_repo, _mgr, error_service, token) = setup_hls_test_router(settings).await;

        let missing_path = dir.path().join("missing-movie.mkv");
        let item_id = insert_hls_test_item(&media_repo, "Arrival", missing_path).await;

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/media/{item_id}/hls/master.m3u8?start_time=600"
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        let recorded = error_service.list(None, None, 10).await.unwrap();
        assert_eq!(recorded.len(), 1);
        let err = &recorded[0];
        assert_eq!(err.error_code, "HLS_FILE_MISSING");
        assert_eq!(err.severity, PlaybackErrorSeverity::Error);
        assert_eq!(err.source, PlaybackErrorSource::Server);
        assert_eq!(err.stage, PlaybackErrorStage::Seek);
        assert_eq!(err.target_seconds, Some(600));
        assert_eq!(err.delivery_mode, PlaybackDeliveryMode::Hls);
        assert_eq!(err.media_item_id, Some(item_id));
        assert_eq!(err.media_title.as_deref(), Some("Arrival"));
    }

    #[tokio::test]
    async fn master_playlist_missing_ffmpeg_binary_records_ffmpeg_spawn_failed() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TranscodingSettings {
            enabled: true,
            ffmpeg_path: "/nonexistent/ffmpeg-missing".to_string(),
            temp_dir: dir.path().join("hls-tmp"),
            ..Default::default()
        };
        let (app, media_repo, _mgr, error_service, token) = setup_hls_test_router(settings).await;

        let video_path = dir.path().join("movie.mkv");
        tokio::fs::write(&video_path, b"fake-video-payload")
            .await
            .unwrap();
        let item_id = insert_hls_test_item(&media_repo, "Oppenheimer", video_path).await;

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/media/{item_id}/hls/master.m3u8"))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let recorded = error_service.list(None, None, 10).await.unwrap();
        assert_eq!(recorded.len(), 1);
        let err = &recorded[0];
        assert_eq!(err.error_code, "FFMPEG_SPAWN_FAILED");
        assert_eq!(err.severity, PlaybackErrorSeverity::Error);
        assert_eq!(err.source, PlaybackErrorSource::Server);
        assert_eq!(err.driver.as_deref(), Some("ffmpeg"));
        assert_eq!(err.stage, PlaybackErrorStage::Start);
        assert_eq!(err.delivery_mode, PlaybackDeliveryMode::Hls);
        assert_eq!(err.media_item_id, Some(item_id));
    }

    #[tokio::test]
    async fn stream_segment_process_exited_records_ffmpeg_exited_with_stderr_and_midstream() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TranscodingSettings {
            enabled: true,
            temp_dir: dir.path().join("hls-tmp"),
            ..Default::default()
        };
        let (app, media_repo, session_mgr, error_service, token) =
            setup_hls_test_router(settings).await;

        let video_path = dir.path().join("movie.mkv");
        tokio::fs::write(&video_path, b"fake-video-payload")
            .await
            .unwrap();
        let item_id = insert_hls_test_item(&media_repo, "Dune Part Two", video_path).await;

        let session_id = Uuid::new_v4().to_string();
        let session_dir = dir.path().join("session-dir");
        tokio::fs::create_dir_all(&session_dir).await.unwrap();

        let session = session_mgr
            .register_test_session(&session_id, item_id, session_dir, false)
            .await;

        // Simulate a failed ffmpeg child process with stderr diagnostics already buffered
        {
            let mut stderr_guard = session.last_stderr.lock().await;
            stderr_guard.extend_from_slice(b"Invalid NAL unit size in packet");
        }
        {
            let child = tokio::process::Command::new("false").spawn().unwrap();
            let mut child_guard = session.child_process.lock().await;
            *child_guard = Some(child);
        }

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!(
                        "/api/v1/media/{item_id}/hls/sessions/{session_id}/segment_0002.ts"
                    ))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);

        let recorded = error_service.list(None, None, 10).await.unwrap();
        assert_eq!(recorded.len(), 1);
        let err = &recorded[0];
        assert_eq!(err.error_code, "FFMPEG_EXITED");
        assert_eq!(
            err.message,
            "Transcoding failed: FFmpeg process exited prematurely"
        );
        assert_eq!(err.severity, PlaybackErrorSeverity::Error);
        assert_eq!(err.source, PlaybackErrorSource::Server);
        assert_eq!(err.driver.as_deref(), Some("ffmpeg"));
        assert_eq!(err.stage, PlaybackErrorStage::Midstream);
        assert_eq!(err.delivery_mode, PlaybackDeliveryMode::Hls);
        assert_eq!(err.hls_session_id.as_deref(), Some(session_id.as_str()));
        assert!(err
            .details
            .as_deref()
            .unwrap_or_default()
            .contains("Invalid NAL unit size in packet"));
    }
}
