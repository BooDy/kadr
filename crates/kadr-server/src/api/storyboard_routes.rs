use axum::{
    body::Body,
    extract::{Extension, Path, Query},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use kadr_core::models::MediaItem;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository};
use serde::Deserialize;
use std::sync::Arc;
use tokio::fs::File;
use tokio_util::io::ReaderStream;

use crate::api::access_guard::verify_library_id_access;
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::AuthUser;
use crate::storyboard::{
    clamp_tile_width, has_video_stream, snap_frame_time, FrameStatus, SheetStatus,
    StoryboardService, StoryboardStatus,
};

#[derive(Debug, Default, Deserialize)]
pub struct FrameQuery {
    pub t: Option<f64>,
    pub w: Option<u32>,
}

type ApiErr = (StatusCode, Json<serde_json::Value>);

fn json_err(status: StatusCode, msg: &'static str) -> ApiErr {
    (status, Json(serde_json::json!({ "error": msg })))
}

async fn load_and_authorize_item(
    auth_user: &AuthUser,
    item_id: i64,
    unlocked: &UnlockedLibraries,
    media_repo: &MediaItemRepository,
    lib_repo: &LibraryRepository,
    storyboard_svc: &StoryboardService,
) -> Result<MediaItem, ApiErr> {
    let item = match media_repo.get_by_id(item_id).await {
        Ok(Some(i)) => i,
        Ok(None) => {
            return Err(json_err(StatusCode::NOT_FOUND, "Media item not found"));
        }
        Err(err) => {
            tracing::error!("Failed to fetch media item {item_id}: {err}");
            return Err(json_err(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Database error",
            ));
        }
    };

    verify_library_id_access(
        auth_user,
        &item.library_id,
        unlocked,
        lib_repo,
        "Media item not found",
    )
    .await?;

    if !storyboard_svc.is_available() {
        return Err(json_err(
            StatusCode::SERVICE_UNAVAILABLE,
            "Storyboard generation unavailable",
        ));
    }

    if !has_video_stream(&item) {
        return Err(json_err(
            StatusCode::NOT_FOUND,
            "Media item has no video stream",
        ));
    }

    match tokio::fs::metadata(&item.file_path).await {
        Ok(meta) if meta.is_file() => Ok(item),
        _ => Err(json_err(
            StatusCode::NOT_FOUND,
            "Media file missing from disk",
        )),
    }
}

fn generating_response() -> Response {
    (
        StatusCode::ACCEPTED,
        [(header::RETRY_AFTER, "5")],
        Json(serde_json::json!({ "status": "generating" })),
    )
        .into_response()
}

async fn serve_cached_jpeg(
    path: &std::path::Path,
    etag: &str,
    headers: &HeaderMap,
    not_found_msg: &'static str,
) -> Response {
    if let Some(if_none_match) = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
    {
        if if_none_match
            .split(',')
            .any(|candidate| candidate.trim() == etag || candidate.trim() == "*")
        {
            return Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(header::ETAG, etag)
                .header(header::CACHE_CONTROL, "public, max-age=604800")
                .body(Body::empty())
                .unwrap_or_else(|_| StatusCode::NOT_MODIFIED.into_response());
        }
    }

    let file = match File::open(path).await {
        Ok(f) => f,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": not_found_msg })),
            )
                .into_response();
        }
    };

    let content_len = file.metadata().await.ok().map(|m| m.len());
    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    let body = Body::from_stream(stream);

    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "public, max-age=604800")
        .header(header::ETAG, etag);

    if let Some(len) = content_len {
        builder = builder.header(header::CONTENT_LENGTH, len.to_string());
    }

    builder
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

pub async fn get_storyboard_manifest(
    auth_user: AuthUser,
    Path(item_id): Path<i64>,
    unlocked: UnlockedLibraries,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(storyboard_svc): Extension<Arc<StoryboardService>>,
) -> Response {
    let item = match load_and_authorize_item(
        &auth_user,
        item_id,
        &unlocked,
        &media_repo,
        &lib_repo,
        &storyboard_svc,
    )
    .await
    {
        Ok(i) => i,
        Err(err) => return err.into_response(),
    };

    match storyboard_svc
        .get_or_enqueue_manifest(item_id, &item.file_path, item.technical.duration_seconds)
        .await
    {
        Ok(StoryboardStatus::Ready(manifest)) => (StatusCode::OK, Json(manifest)).into_response(),
        Ok(StoryboardStatus::Generating) => generating_response(),
        Ok(StoryboardStatus::NoVideoStream) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Media item has no video stream" })),
        )
            .into_response(),
        Ok(StoryboardStatus::Unavailable) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": "Storyboard generation unavailable" })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("Storyboard manifest error for item {item_id}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to read storyboard" })),
            )
                .into_response()
        }
    }
}

pub async fn get_storyboard_sheet(
    auth_user: AuthUser,
    Path((item_id, sheet_name)): Path<(i64, String)>,
    headers: HeaderMap,
    unlocked: UnlockedLibraries,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(storyboard_svc): Extension<Arc<StoryboardService>>,
) -> Response {
    let item = match load_and_authorize_item(
        &auth_user,
        item_id,
        &unlocked,
        &media_repo,
        &lib_repo,
        &storyboard_svc,
    )
    .await
    {
        Ok(i) => i,
        Err(err) => return err.into_response(),
    };

    let Some(index_str) = sheet_name.strip_suffix(".jpg") else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Storyboard sheet not found" })),
        )
            .into_response();
    };
    let Ok(index) = index_str.parse::<u32>() else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Storyboard sheet not found" })),
        )
            .into_response();
    };

    match storyboard_svc
        .get_or_enqueue_sheet(
            item_id,
            index,
            &item.file_path,
            item.technical.duration_seconds,
        )
        .await
    {
        Ok(SheetStatus::Ready { path, etag }) => {
            serve_cached_jpeg(&path, &etag, &headers, "Storyboard sheet not found").await
        }
        Ok(SheetStatus::Generating) => generating_response(),
        Ok(SheetStatus::OutOfRange) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Storyboard sheet index out of range" })),
        )
            .into_response(),
        Ok(SheetStatus::NoVideoStream) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Media item has no video stream" })),
        )
            .into_response(),
        Ok(SheetStatus::Unavailable) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": "Storyboard generation unavailable" })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("Storyboard sheet error for item {item_id} index {index}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to read storyboard sheet" })),
            )
                .into_response()
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub async fn get_single_frame(
    auth_user: AuthUser,
    Path(item_id): Path<i64>,
    Query(query): Query<FrameQuery>,
    headers: HeaderMap,
    unlocked: UnlockedLibraries,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(storyboard_svc): Extension<Arc<StoryboardService>>,
) -> Response {
    let item = match load_and_authorize_item(
        &auth_user,
        item_id,
        &unlocked,
        &media_repo,
        &lib_repo,
        &storyboard_svc,
    )
    .await
    {
        Ok(i) => i,
        Err(err) => return err.into_response(),
    };

    let raw_t = query.t.unwrap_or(0.0);
    let Some(snapped_t) = snap_frame_time(raw_t, item.technical.duration_seconds) else {
        return (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({ "error": "Invalid frame timestamp" })),
        )
            .into_response();
    };
    let clamped_w = clamp_tile_width(query.w.unwrap_or(320));

    match storyboard_svc
        .extract_or_get_frame(
            &item.file_path,
            item.technical.duration_seconds,
            snapped_t,
            clamped_w,
        )
        .await
    {
        Ok(FrameStatus::Ready { path, etag }) => {
            serve_cached_jpeg(&path, &etag, &headers, "Frame not found").await
        }
        Ok(FrameStatus::NoVideoStream) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Media item has no video stream" })),
        )
            .into_response(),
        Ok(FrameStatus::Unavailable) => (
            StatusCode::SERVICE_UNAVAILABLE,
            Json(serde_json::json!({ "error": "Storyboard generation unavailable" })),
        )
            .into_response(),
        Err(e) => {
            tracing::error!("Frame extraction error for item {item_id}: {e}");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to extract frame" })),
            )
                .into_response()
        }
    }
}

pub fn storyboard_routes() -> Router {
    Router::new()
        .route(
            "/api/v1/media/{item_id}/storyboard",
            get(get_storyboard_manifest),
        )
        .route(
            "/api/v1/media/{item_id}/storyboard/{sheet}",
            get(get_storyboard_sheet),
        )
        .route("/api/v1/media/{item_id}/frame", get(get_single_frame))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Rust 1.99+ `clippy::result_large_err` lints `fn` and `async fn` returning `Result<T, E>`
    /// when `size_of::<E>() >= 128`. Guard every workspace `Result` error type so regressions
    /// are caught even on older local toolchains.
    #[test]
    fn result_error_types_stay_below_clippy_large_err_threshold() {
        const THRESHOLD: usize = 128;

        fn check<E>(name: &str) {
            let size = std::mem::size_of::<E>();
            println!("size_of::<{name}>() = {size}");
            assert!(
                size < THRESHOLD,
                "{name} is {size} bytes (>= {THRESHOLD}-byte clippy::result_large_err threshold)"
            );
        }

        check::<ApiErr>("storyboard_routes::ApiErr");
        check::<(StatusCode, Json<serde_json::Value>)>("(StatusCode, Json<serde_json::Value>)");
        check::<StatusCode>("StatusCode");
        check::<&'static str>("&'static str");
        check::<String>("String");
        check::<Box<dyn std::error::Error>>("Box<dyn std::error::Error>");
        check::<std::io::Error>("std::io::Error");
        check::<jsonwebtoken::errors::Error>("jsonwebtoken::errors::Error");
        check::<reqwest::Error>("reqwest::Error");
        check::<crate::auth::pin::PinError>("PinError");
        check::<crate::api::unlock_token::UnlockTokenError>("UnlockTokenError");
        check::<crate::layout::LayoutError>("LayoutError");
        check::<crate::streaming::hls::HlsError>("HlsError");
        check::<crate::plugins::client::PluginError>("PluginError");
        check::<crate::plugins::service::ServiceError>("ServiceError");
        check::<crate::subtitles::SubtitleServiceError>("SubtitleServiceError");
        check::<crate::subtitles::OpenSubtitlesError>("OpenSubtitlesError");
        check::<kadr_storage::StorageError>("kadr_storage::StorageError");
        check::<kadr_ingest::error::IngestError>("kadr_ingest::IngestError");
    }
}
