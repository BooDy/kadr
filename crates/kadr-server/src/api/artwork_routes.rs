use std::sync::Arc;

use axum::{
    body::Body,
    extract::{Extension, Path},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use kadr_ingest::watcher::IngestPipeline;
use kadr_storage::repos::{LibraryRepository, MediaItemRepository};
use tokio::fs::File;
use tokio_util::io::ReaderStream;

use crate::api::access_guard::verify_optional_user_asset_library_access;
use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::AuthUser;

/// Resolves the MIME content type based on the file extension.
/// Supported extensions:
/// - `.jpg` / `.jpeg` -> `image/jpeg`
/// - `.png` -> `image/png`
/// - `.webp` -> `image/webp`
/// - `.avif` -> `image/avif`
/// - default / fallback -> `image/jpeg`
pub fn resolve_artwork_mime(path: &str) -> &'static str {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("");
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "avif" => "image/avif",
        _ => "image/jpeg",
    }
}

enum ArtworkType {
    Poster,
    Backdrop,
}

async fn stream_artwork(
    auth_user: Option<AuthUser>,
    unlocked: UnlockedLibraries,
    item_id: i64,
    artwork_type: ArtworkType,
    media_repo: MediaItemRepository,
    lib_repo: LibraryRepository,
    pipeline: Arc<IngestPipeline>,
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

    if let Err(err) = verify_optional_user_asset_library_access(
        auth_user.as_ref(),
        &item.library_id,
        &unlocked,
        &lib_repo,
        "Media item not found",
    )
    .await
    {
        return err.into_response();
    }

    let artwork_path = match artwork_type {
        ArtworkType::Poster => {
            let mut resolved_path: Option<String> = None;
            if let Some(ref p) = item.metadata.poster_path {
                let trimmed = p.trim();
                if !trimmed.is_empty() && tokio::fs::metadata(trimmed).await.is_ok() {
                    resolved_path = Some(trimmed.to_string());
                }
            }

            if resolved_path.is_none() && tokio::fs::metadata(&item.file_path).await.is_ok() {
                if let Some(extractor) = pipeline.thumbnail_extractor() {
                    if let Ok(Some(thumb_path)) = extractor
                        .extract_thumbnail(&item.file_path, item.technical.duration_seconds)
                        .await
                    {
                        let thumb_str = thumb_path.to_string_lossy().to_string();
                        let mut updated = item.clone();
                        updated.metadata.poster_path = Some(thumb_str.clone());
                        updated
                            .metadata
                            .extra
                            .insert("poster_source".to_string(), serde_json::json!("thumbnail"));
                        if let Err(e) = media_repo.upsert_batch(&[updated]).await {
                            tracing::warn!("Failed to persist updated poster_path for media item {item_id}: {e}");
                        }
                        resolved_path = Some(thumb_str);
                    }
                }
            }

            resolved_path
        }
        ArtworkType::Backdrop => item.metadata.backdrop_path.filter(|s| !s.trim().is_empty()),
    };

    let Some(artwork_path) = artwork_path else {
        return (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": "Artwork not found" })),
        )
            .into_response();
    };

    let file = match File::open(&artwork_path).await {
        Ok(f) => f,
        Err(_) => {
            return (
                StatusCode::NOT_FOUND,
                Json(serde_json::json!({ "error": "Artwork not found" })),
            )
                .into_response();
        }
    };

    let total_size = match file.metadata().await {
        Ok(m) => m.len(),
        Err(err) => {
            tracing::error!("Failed to read metadata for artwork {artwork_path}: {err}");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Failed to read artwork file metadata" })),
            )
                .into_response();
        }
    };

    let mime = resolve_artwork_mime(&artwork_path);
    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    let body = Body::from_stream(stream);

    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, mime)
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CONTENT_LENGTH, total_size.to_string())
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// Handler for `GET /api/v1/artwork/{item_id}/poster`.
pub async fn get_poster(
    auth_user: Option<AuthUser>,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(pipeline): Extension<Arc<IngestPipeline>>,
) -> Response {
    stream_artwork(
        auth_user,
        unlocked,
        item_id,
        ArtworkType::Poster,
        media_repo,
        lib_repo,
        pipeline,
    )
    .await
}

/// Handler for `GET /api/v1/artwork/{item_id}/backdrop`.
pub async fn get_backdrop(
    auth_user: Option<AuthUser>,
    unlocked: UnlockedLibraries,
    Path(item_id): Path<i64>,
    Extension(media_repo): Extension<MediaItemRepository>,
    Extension(lib_repo): Extension<LibraryRepository>,
    Extension(pipeline): Extension<Arc<IngestPipeline>>,
) -> Response {
    stream_artwork(
        auth_user,
        unlocked,
        item_id,
        ArtworkType::Backdrop,
        media_repo,
        lib_repo,
        pipeline,
    )
    .await
}
