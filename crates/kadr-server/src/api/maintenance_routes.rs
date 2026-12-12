use std::sync::Arc;

use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Extension, Path, Query};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures::StreamExt;
use kadr_storage::backup::MAX_BACKUP_BYTES;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use tokio_util::io::ReaderStream;

use crate::auth::jwt::RequireAdmin;
use crate::maintenance::{
    BackupEntry, CacheGcReport, MaintenanceError, MaintenanceService, MaintenanceSettings,
    MaintenanceSettingsUpdate, MaintenanceStatusResponse, RestoreBackupResponse,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateBackupResponse {
    pub backup: BackupEntry,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct CacheGcRequest {
    #[serde(default)]
    pub dry_run: bool,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct UploadRestoreQuery {
    pub filename: Option<String>,
}

fn map_maintenance_error(err: MaintenanceError) -> (StatusCode, Json<serde_json::Value>) {
    match err {
        MaintenanceError::Busy => (
            StatusCode::CONFLICT,
            Json(serde_json::json!({
                "code": "MAINTENANCE_BUSY",
                "error": err.to_string(),
            })),
        ),
        MaintenanceError::BadRequest(code, msg) => (
            StatusCode::BAD_REQUEST,
            Json(serde_json::json!({
                "code": code,
                "error": msg,
            })),
        ),
        MaintenanceError::NotFound(msg) => (
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({
                "code": "NOT_FOUND",
                "error": msg,
            })),
        ),
        MaintenanceError::PayloadTooLarge(msg) => (
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(serde_json::json!({
                "code": "BACKUP_TOO_LARGE",
                "error": msg,
            })),
        ),
        MaintenanceError::Storage(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "code": "STORAGE_ERROR",
                "error": e.to_string(),
            })),
        ),
        MaintenanceError::Internal(msg) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "code": "INTERNAL_ERROR",
                "error": msg,
            })),
        ),
    }
}

/// `GET /api/v1/admin/maintenance/status`
pub async fn get_maintenance_status(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
) -> Json<MaintenanceStatusResponse> {
    Json(svc.status().await)
}

/// `PUT /api/v1/admin/maintenance/settings`
pub async fn put_maintenance_settings(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Json(payload): Json<MaintenanceSettingsUpdate>,
) -> Result<Json<MaintenanceSettings>, (StatusCode, Json<serde_json::Value>)> {
    let updated = svc
        .update_settings(payload)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(updated))
}

/// `POST /api/v1/admin/backups`
pub async fn create_backup(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
) -> Result<(StatusCode, Json<CreateBackupResponse>), (StatusCode, Json<serde_json::Value>)> {
    let backup = svc
        .create_manual_backup()
        .await
        .map_err(map_maintenance_error)?;
    Ok((StatusCode::CREATED, Json(CreateBackupResponse { backup })))
}

/// `GET /api/v1/admin/backups/{filename}`
pub async fn download_backup(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Path(filename): Path<String>,
) -> Result<Response, (StatusCode, Json<serde_json::Value>)> {
    let path = svc
        .resolve_backup_path(&filename)
        .await
        .map_err(map_maintenance_error)?;
    let clean_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("kadr-backup.db")
        .to_string();

    let file = tokio::fs::File::open(&path).await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to open backup file: {e}"
        )))
    })?;
    let meta = file.metadata().await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to stat backup file: {e}"
        )))
    })?;

    let stream = ReaderStream::with_capacity(file, 64 * 1024);
    let mut headers = HeaderMap::new();
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/vnd.sqlite3"),
    );
    if let Ok(len_val) = header::HeaderValue::from_str(&meta.len().to_string()) {
        headers.insert(header::CONTENT_LENGTH, len_val);
    }
    if let Ok(disp) =
        header::HeaderValue::from_str(&format!("attachment; filename=\"{clean_name}\""))
    {
        headers.insert(header::CONTENT_DISPOSITION, disp);
    }

    Ok((StatusCode::OK, headers, Body::from_stream(stream)).into_response())
}

/// `DELETE /api/v1/admin/backups/{filename}`
pub async fn delete_backup(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Path(filename): Path<String>,
) -> Result<StatusCode, (StatusCode, Json<serde_json::Value>)> {
    svc.delete_backup(&filename)
        .await
        .map_err(map_maintenance_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// `POST /api/v1/admin/backups/{filename}/restore`
pub async fn restore_vault_backup(
    RequireAdmin(admin): RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Path(filename): Path<String>,
) -> Result<Json<RestoreBackupResponse>, (StatusCode, Json<serde_json::Value>)> {
    let resp = svc
        .restore_from_vault(&filename, &admin.id, &admin.username)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(resp))
}

/// `POST /api/v1/admin/backups/restore-upload`
pub async fn restore_uploaded_backup(
    RequireAdmin(admin): RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    Query(query): Query<UploadRestoreQuery>,
    body: Body,
) -> Result<Json<RestoreBackupResponse>, (StatusCode, Json<serde_json::Value>)> {
    if svc.is_busy() {
        return Err(map_maintenance_error(MaintenanceError::Busy));
    }

    let backups_dir = svc.backups_dir().await;
    tokio::fs::create_dir_all(&backups_dir).await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to create backups staging directory: {e}"
        )))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&backups_dir, std::fs::Permissions::from_mode(0o700));
    }

    let staged_path = backups_dir.join(format!(".upload-restore-{}.db", uuid::Uuid::new_v4()));
    let mut file = tokio::fs::File::create(&staged_path).await.map_err(|e| {
        map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed to create temporary upload file: {e}"
        )))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&staged_path, std::fs::Permissions::from_mode(0o600));
    }

    let mut total: u64 = 0;
    let mut stream = body.into_data_stream();
    while let Some(chunk_res) = stream.next().await {
        let chunk = match chunk_res {
            Ok(c) => c,
            Err(e) => {
                drop(file);
                let _ = tokio::fs::remove_file(&staged_path).await;
                return Err(map_maintenance_error(MaintenanceError::BadRequest(
                    "UPLOAD_READ_ERROR",
                    format!("Failed reading uploaded backup stream: {e}"),
                )));
            }
        };
        total = total.saturating_add(chunk.len() as u64);
        if total > MAX_BACKUP_BYTES {
            drop(file);
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(map_maintenance_error(MaintenanceError::PayloadTooLarge(
                "Uploaded backup exceeds 512 MiB limit".to_string(),
            )));
        }
        if let Err(e) = file.write_all(&chunk).await {
            drop(file);
            let _ = tokio::fs::remove_file(&staged_path).await;
            return Err(map_maintenance_error(MaintenanceError::Internal(format!(
                "Failed writing temporary backup upload: {e}"
            ))));
        }
    }

    if let Err(e) = file.flush().await {
        drop(file);
        let _ = tokio::fs::remove_file(&staged_path).await;
        return Err(map_maintenance_error(MaintenanceError::Internal(format!(
            "Failed flushing temporary backup upload: {e}"
        ))));
    }
    drop(file);

    if total == 0 {
        let _ = tokio::fs::remove_file(&staged_path).await;
        return Err(map_maintenance_error(MaintenanceError::BadRequest(
            "INVALID_BACKUP",
            "Uploaded backup body is empty".to_string(),
        )));
    }

    let label = query
        .filename
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| {
            s.chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
                .take(80)
                .collect::<String>()
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "uploaded-backup.db".to_string());

    let resp = svc
        .restore_from_staged_upload(staged_path, label, &admin.id, &admin.username)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(resp))
}

/// `POST /api/v1/admin/cache/gc`
pub async fn run_cache_gc(
    _admin: RequireAdmin,
    Extension(svc): Extension<Arc<MaintenanceService>>,
    body: Option<Json<CacheGcRequest>>,
) -> Result<Json<CacheGcReport>, (StatusCode, Json<serde_json::Value>)> {
    let dry_run = body.map(|Json(b)| b.dry_run).unwrap_or(false);
    let report = svc
        .run_cache_gc(dry_run)
        .await
        .map_err(map_maintenance_error)?;
    Ok(Json(report))
}

pub fn maintenance_routes() -> Router {
    Router::new()
        .route(
            "/api/v1/admin/maintenance/status",
            get(get_maintenance_status),
        )
        .route(
            "/api/v1/admin/maintenance/settings",
            axum::routing::put(put_maintenance_settings),
        )
        .route("/api/v1/admin/backups", post(create_backup))
        .route(
            "/api/v1/admin/backups/restore-upload",
            post(restore_uploaded_backup).layer(DefaultBodyLimit::max(
                MAX_BACKUP_BYTES as usize + 1024 * 1024,
            )),
        )
        .route(
            "/api/v1/admin/backups/{filename}",
            get(download_backup).delete(delete_backup),
        )
        .route(
            "/api/v1/admin/backups/{filename}/restore",
            post(restore_vault_backup),
        )
        .route("/api/v1/admin/cache/gc", post(run_cache_gc))
}
