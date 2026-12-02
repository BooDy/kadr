use axum::{
    body::Body,
    extract::{Extension, Path},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use std::io::SeekFrom;
use std::sync::Arc;
use tokio::fs::File;
use tokio::io::{AsyncReadExt, AsyncSeekExt};
use tokio_util::io::ReaderStream;

use crate::api::access_guard::verify_library_id_access;
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::AuthUser;
use crate::plugins::PluginService;
use crate::streaming::range::{parse_range_header, RangeResult};
use kadr_core::events::{
    NewPlaybackError, PlaybackDeliveryMode, PlaybackErrorSeverity, PlaybackErrorSource,
    PlaybackErrorStage,
};
use kadr_core::models::MediaItem;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository};

pub fn resolve_mime(ext: &str) -> &'static str {
    let video_mime = kadr_core::video_mime_for_extension(ext);
    if video_mime != "application/octet-stream" {
        return video_mime;
    }
    match ext
        .strip_prefix('.')
        .unwrap_or(ext)
        .to_ascii_lowercase()
        .as_str()
    {
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        "wav" => "audio/wav",
        _ => "application/octet-stream",
    }
}

fn stage_from_range_header(headers: &HeaderMap) -> PlaybackErrorStage {
    let is_nonzero_start = headers
        .get(header::RANGE)
        .and_then(|h| h.to_str().ok())
        .and_then(|raw| raw.trim().strip_prefix("bytes="))
        .and_then(|spec| spec.split(',').next())
        .and_then(|part| part.trim().split('-').next())
        .and_then(|start_str| start_str.trim().parse::<u64>().ok())
        .is_some_and(|start| start > 0);
    if is_nonzero_start {
        PlaybackErrorStage::Seek
    } else {
        PlaybackErrorStage::Start
    }
}

#[allow(clippy::too_many_arguments)]
async fn record_stream_issue(
    error_service: &Option<Extension<Arc<crate::playback::PlaybackErrorService>>>,
    auth_user: &AuthUser,
    item: &MediaItem,
    stage: PlaybackErrorStage,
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
            driver: Some("direct-stream".to_string()),
            user_id: Some(auth_user.id.clone()),
            username: Some(auth_user.username.clone()),
            media_item_id: item.id,
            media_title: Some(item.title.clone()),
            session_id: None,
            hls_session_id: None,
            stage,
            delivery_mode: PlaybackDeliveryMode::Direct,
            position_seconds: None,
            target_seconds: None,
            error_code: error_code.to_string(),
            message: message.into(),
            details,
        })
        .await;
}

#[allow(clippy::too_many_arguments)]
pub async fn stream_media_item(
    auth_user: AuthUser,
    Path(item_id): Path<i64>,
    headers: HeaderMap,
    unlocked: UnlockedLibraries,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    plugins: Option<Extension<PluginService>>,
    error_service: Option<Extension<Arc<crate::playback::PlaybackErrorService>>>,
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

    if item.plugin_ref().is_some() {
        let Some(Extension(plugins)) = plugins else {
            return (
                StatusCode::SERVICE_UNAVAILABLE,
                Json(serde_json::json!({ "error": "PLUGIN_UNAVAILABLE", "message": "Plugins are not available" })),
            )
                .into_response();
        };
        return crate::plugins::playback::stream_plugin_item(
            &plugins,
            &item,
            &auth_user.id,
            &headers,
        )
        .await;
    }

    let stage = stage_from_range_header(&headers);

    let file = match File::open(&item.file_path).await {
        Ok(f) => f,
        Err(err) => {
            record_stream_issue(
                &error_service,
                &auth_user,
                &item,
                stage,
                PlaybackErrorSeverity::Error,
                "STREAM_FILE_MISSING",
                "Media file missing from disk",
                Some(err.to_string()),
            )
            .await;
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Media file missing from disk" })),
            )
                .into_response();
        }
    };

    let total_size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(err) => {
            record_stream_issue(
                &error_service,
                &auth_user,
                &item,
                stage,
                PlaybackErrorSeverity::Error,
                "STREAM_IO_ERROR",
                "Failed to read file metadata",
                Some(err.to_string()),
            )
            .await;
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to read file metadata" })),
            )
                .into_response();
        }
    };

    let mut mime = item
        .technical
        .container
        .as_deref()
        .map(resolve_mime)
        .unwrap_or("application/octet-stream");
    if mime == "application/octet-stream" {
        if let Some(ext) = item.file_path.extension().and_then(|e| e.to_str()) {
            mime = resolve_mime(ext);
        }
    }

    let range_result = headers
        .get(header::RANGE)
        .and_then(|h| h.to_str().ok())
        .map(|h| parse_range_header(h, total_size))
        .unwrap_or(RangeResult::Ignore);

    match range_result {
        RangeResult::Satisfiable { start, end } => {
            let length = end - start + 1;
            let mut file = file;
            if let Err(err) = file.seek(SeekFrom::Start(start)).await {
                record_stream_issue(
                    &error_service,
                    &auth_user,
                    &item,
                    stage,
                    PlaybackErrorSeverity::Error,
                    "STREAM_IO_ERROR",
                    "Seek error",
                    Some(format!("start={start}, total_size={total_size}: {err}")),
                )
                .await;
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "Seek error" })),
                )
                    .into_response();
            }

            let stream = ReaderStream::with_capacity(file.take(length), 64 * 1024);
            let body = Body::from_stream(stream);

            Response::builder()
                .status(StatusCode::PARTIAL_CONTENT)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, length.to_string())
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {}-{}/{}", start, end, total_size),
                )
                .body(body)
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        RangeResult::Unsatisfiable => {
            let raw_range = headers
                .get(header::RANGE)
                .and_then(|h| h.to_str().ok())
                .unwrap_or("<invalid>");
            record_stream_issue(
                &error_service,
                &auth_user,
                &item,
                stage,
                PlaybackErrorSeverity::Warning,
                "STREAM_RANGE_UNSATISFIABLE",
                "Requested byte range is not satisfiable",
                Some(format!("range={raw_range}, total_size={total_size}")),
            )
            .await;

            Response::builder()
                .status(StatusCode::RANGE_NOT_SATISFIABLE)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_RANGE, format!("bytes */{}", total_size))
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
        RangeResult::Ignore => {
            let stream = ReaderStream::with_capacity(file, 64 * 1024);
            let body = Body::from_stream(stream);

            Response::builder()
                .status(StatusCode::OK)
                .header(header::CONTENT_TYPE, mime)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, total_size.to_string())
                .body(body)
                .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::EventBus;
    use crate::playback::PlaybackErrorService;
    use axum::{http::Request, routing::get, Router};
    use kadr_core::events::{
        PlaybackDeliveryMode, PlaybackErrorSeverity, PlaybackErrorSource, PlaybackErrorStage,
    };
    use kadr_core::models::{Library, MediaItem, MediaMetadata, MediaType, TechnicalInfo};
    use kadr_storage::pool::{create_in_memory_pool, initialize_database};
    use kadr_storage::repos::PlaybackErrorRepository;
    use std::path::PathBuf;
    use std::sync::Arc;
    use tower::ServiceExt;

    #[test]
    fn test_resolve_mime_types() {
        assert_eq!(resolve_mime("mp4"), "video/mp4");
        assert_eq!(resolve_mime("MP4"), "video/mp4");
        assert_eq!(resolve_mime("m4v"), "video/mp4");
        assert_eq!(resolve_mime("M4V"), "video/mp4");
        assert_eq!(resolve_mime("mkv"), "video/x-matroska");
        assert_eq!(resolve_mime("webm"), "video/webm");
        assert_eq!(resolve_mime("avi"), "video/x-msvideo");
        assert_eq!(resolve_mime("mov"), "video/quicktime");
        assert_eq!(resolve_mime("MOV"), "video/quicktime");
        assert_eq!(resolve_mime("ts"), "video/mp2t");
        assert_eq!(resolve_mime("m2ts"), "video/mp2t");
        assert_eq!(resolve_mime("mts"), "video/mp2t");
        assert_eq!(resolve_mime("3gp"), "video/3gpp");
        assert_eq!(resolve_mime("3g2"), "video/3gpp2");
        assert_eq!(resolve_mime("mp3"), "audio/mpeg");
        assert_eq!(resolve_mime("flac"), "audio/flac");
        assert_eq!(resolve_mime("unknown"), "application/octet-stream");
    }

    async fn setup_stream_test_router() -> (
        Router,
        MediaItemRepository,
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
                id: "lib-stream-test".to_string(),
                name: "Movies".to_string(),
                path: PathBuf::from("/tmp/stream-test"),
                media_type: MediaType::Movie,
                created_at: 1_700_000_000,
                ..Default::default()
            })
            .await
            .unwrap();

        let jwt_svc =
            crate::auth::jwt::JwtService::new("stream-handler-unit-test-secret-32-bytes!", 3600);
        let token = jwt_svc
            .generate_token(&kadr_core::models::User {
                id: "u-stream-test".to_string(),
                username: "streamer".to_string(),
                pin_hash: String::new(),
                role: kadr_core::models::UserRole::Standard,
                created_at: 1_700_000_000,
                avatar_color: None,
                token_version: 0,
                library_access_mode: Default::default(),
                allowed_library_ids: Vec::new(),
            })
            .unwrap();

        let router = Router::new()
            .route("/api/v1/stream/{item_id}", get(stream_media_item))
            .layer(Extension(jwt_svc))
            .layer(Extension(media_repo.clone()))
            .layer(Extension(lib_repo))
            .layer(Extension(error_service.clone()));

        (router, media_repo, error_service, token)
    }

    async fn insert_test_item(
        media_repo: &MediaItemRepository,
        title: &str,
        file_path: PathBuf,
        file_size: u64,
    ) -> i64 {
        media_repo
            .upsert_batch(&[MediaItem {
                id: None,
                library_id: "lib-stream-test".to_string(),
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
                file_size,
                technical: TechnicalInfo {
                    duration_seconds: 3600,
                    container: Some("mkv".to_string()),
                    video_codec: Some("hevc".to_string()),
                    audio_codec: Some("aac".to_string()),
                    resolution: Some("1920x1080".to_string()),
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
    async fn missing_file_on_nonzero_range_records_stream_file_missing_seek() {
        let (app, media_repo, error_service, token) = setup_stream_test_router().await;
        let dir = tempfile::tempdir().unwrap();
        let missing_path = dir.path().join("does-not-exist.mkv");
        let item_id =
            insert_test_item(&media_repo, "Blade Runner 2049", missing_path, 4_000_000).await;

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/stream/{item_id}"))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::RANGE, "bytes=1048576-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::NOT_FOUND);

        let recorded = error_service.list(None, None, 10).await.unwrap();
        assert_eq!(recorded.len(), 1);
        let err = &recorded[0];
        assert_eq!(err.error_code, "STREAM_FILE_MISSING");
        assert_eq!(err.severity, PlaybackErrorSeverity::Error);
        assert_eq!(err.source, PlaybackErrorSource::Server);
        assert_eq!(err.driver.as_deref(), Some("direct-stream"));
        assert_eq!(err.stage, PlaybackErrorStage::Seek);
        assert_eq!(err.delivery_mode, PlaybackDeliveryMode::Direct);
        assert_eq!(err.media_item_id, Some(item_id));
        assert_eq!(err.media_title.as_deref(), Some("Blade Runner 2049"));
    }

    #[tokio::test]
    async fn unsatisfiable_range_records_warning() {
        let (app, media_repo, error_service, token) = setup_stream_test_router().await;
        let dir = tempfile::tempdir().unwrap();
        let file_path = dir.path().join("tiny.mp4");
        tokio::fs::write(&file_path, b"0123456789abcdef")
            .await
            .unwrap();
        let item_id = insert_test_item(&media_repo, "Tiny Clip", file_path, 16).await;

        let resp = app
            .oneshot(
                Request::builder()
                    .method("GET")
                    .uri(format!("/api/v1/stream/{item_id}"))
                    .header(header::AUTHORIZATION, format!("Bearer {token}"))
                    .header(header::RANGE, "bytes=99999999-")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);

        let recorded = error_service.list(None, None, 10).await.unwrap();
        assert_eq!(recorded.len(), 1);
        let err = &recorded[0];
        assert_eq!(err.error_code, "STREAM_RANGE_UNSATISFIABLE");
        assert_eq!(err.severity, PlaybackErrorSeverity::Warning);
        assert_eq!(err.source, PlaybackErrorSource::Server);
        assert_eq!(err.driver.as_deref(), Some("direct-stream"));
        assert_eq!(err.stage, PlaybackErrorStage::Seek);
        assert_eq!(err.delivery_mode, PlaybackDeliveryMode::Direct);
        assert_eq!(err.media_item_id, Some(item_id));
    }
}
