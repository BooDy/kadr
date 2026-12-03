use std::sync::Arc;

use axum::extract::Extension;
use axum::http::StatusCode;
use axum::Json;
use kadr_core::models::{validate_server_name, SERVER_NAME_SETTING_KEY};
use kadr_storage::repos::SettingsRepository;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

use crate::auth::jwt::RequireAdmin;
use crate::config::AppConfig;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemConfigResponse {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub data_dir: String,
    pub web_dir: Option<String>,
    pub database_path: String,
    pub max_readers: usize,
    pub debounce_millis: u64,
    pub use_ffprobe: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateConfigPayload {
    pub name: Option<String>,
    pub host: Option<String>,
    pub port: Option<u16>,
    pub debounce_millis: Option<u64>,
    pub use_ffprobe: Option<bool>,
}

/// Handler for `GET /api/v1/system/config`.
///
/// Returns current server configuration. Requires admin role.
pub async fn get_config(
    _admin: RequireAdmin,
    Extension(config): Extension<Arc<RwLock<AppConfig>>>,
) -> (StatusCode, Json<SystemConfigResponse>) {
    let cfg = config.read().await;
    let resp = SystemConfigResponse {
        name: cfg.server.name.clone(),
        host: cfg.server.host.clone(),
        port: cfg.server.port,
        data_dir: cfg.server.data_dir.to_string_lossy().into_owned(),
        web_dir: cfg
            .server
            .web_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        database_path: cfg.storage.database_path.to_string_lossy().into_owned(),
        max_readers: cfg.storage.max_readers,
        debounce_millis: cfg.scanner.debounce_millis,
        use_ffprobe: cfg.scanner.use_ffprobe,
    };
    (StatusCode::OK, Json(resp))
}

/// Handler for `PUT /api/v1/system/config`.
///
/// Updates server runtime configuration. Requires admin role.
pub async fn update_config(
    _admin: RequireAdmin,
    Extension(config): Extension<Arc<RwLock<AppConfig>>>,
    settings_repo: Option<Extension<SettingsRepository>>,
    Json(payload): Json<UpdateConfigPayload>,
) -> Result<(StatusCode, Json<SystemConfigResponse>), (StatusCode, Json<serde_json::Value>)> {
    let clean_name = match payload.name.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match validate_server_name(raw) {
            Ok(clean) => Some(clean),
            Err(msg) => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(serde_json::json!({
                        "error": msg,
                        "code": "INVALID_SERVER_NAME",
                    })),
                ));
            }
        },
        _ => None,
    };

    let mut cfg = config.write().await;
    if let Some(clean) = clean_name {
        if let Some(Extension(ref repo)) = settings_repo {
            if let Err(e) = repo.set(SERVER_NAME_SETTING_KEY, &clean).await {
                tracing::error!(error = %e, "Failed to persist server.name to settings");
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({
                        "error": "Failed to persist server configuration",
                        "code": "INTERNAL_ERROR",
                    })),
                ));
            }
        }
        cfg.server.name = clean;
    }
    if let Some(host) = payload.host {
        cfg.server.host = host;
    }
    if let Some(port) = payload.port {
        cfg.server.port = port;
    }
    if let Some(debounce) = payload.debounce_millis {
        cfg.scanner.debounce_millis = debounce;
    }
    if let Some(ffprobe) = payload.use_ffprobe {
        cfg.scanner.use_ffprobe = ffprobe;
    }

    let resp = SystemConfigResponse {
        name: cfg.server.name.clone(),
        host: cfg.server.host.clone(),
        port: cfg.server.port,
        data_dir: cfg.server.data_dir.to_string_lossy().into_owned(),
        web_dir: cfg
            .server
            .web_dir
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
        database_path: cfg.storage.database_path.to_string_lossy().into_owned(),
        max_readers: cfg.storage.max_readers,
        debounce_millis: cfg.scanner.debounce_millis,
        use_ffprobe: cfg.scanner.use_ffprobe,
    };
    Ok((StatusCode::OK, Json(resp)))
}
