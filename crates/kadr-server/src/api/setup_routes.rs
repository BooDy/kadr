use crate::api::auth_routes::AuthUserSummary;
use crate::auth::jwt::JwtService;
use crate::auth::pin::{hash_pin, validate_pin};
use crate::auth::UserAuthTracker;
use crate::config::AppConfig;
use axum::{
    extract::{Extension, Json},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use kadr_core::models::{
    validate_avatar_color, validate_server_name, validate_username, LibraryAccessMode, User,
    UserRole,
};
use kadr_storage::repos::{UserMutationError, UserRepository};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use tokio::sync::RwLock;
use uuid::Uuid;

#[derive(Debug, Deserialize)]
pub struct InitialSetupRequest {
    pub username: String,
    pub pin: String,
    #[serde(default)]
    pub avatar_color: Option<String>,
    #[serde(default)]
    pub server_name: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InitialSetupResponse {
    pub token: String,
    pub user: AuthUserSummary,
    pub server_name: String,
}

fn api_error(status: StatusCode, error: impl Into<String>, code: &'static str) -> Response {
    (
        status,
        Json(serde_json::json!({
            "error": error.into(),
            "code": code,
        })),
    )
        .into_response()
}

/// Handler for `POST /api/v1/setup`.
///
/// One-shot first-run onboarding endpoint that atomically creates the initial
/// `Admin` profile (and optional custom `server.name`) iff `users` count is `0`.
pub async fn complete_initial_setup(
    Extension(user_repo): Extension<UserRepository>,
    Extension(jwt_svc): Extension<JwtService>,
    Extension(config): Extension<Arc<RwLock<AppConfig>>>,
    tracker: Option<Extension<UserAuthTracker>>,
    Json(payload): Json<InitialSetupRequest>,
) -> Response {
    // Fast pre-check before input validation / Argon2id hashing so calls to
    // /api/v1/setup on an already-configured server never burn CPU on hash_pin.
    match user_repo.count().await {
        Ok(count) if count > 0 => {
            return api_error(
                StatusCode::CONFLICT,
                "Initial server setup has already been completed",
                "SETUP_ALREADY_COMPLETED",
            );
        }
        Ok(_) => {}
        Err(e) => {
            tracing::error!(error = %e, "Database error checking user count during initial setup");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
                "INTERNAL_ERROR",
            );
        }
    }

    let username = match validate_username(&payload.username) {
        Ok(u) => u,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_USERNAME"),
    };

    if let Err(e) = validate_pin(&payload.pin) {
        return api_error(StatusCode::BAD_REQUEST, e.to_string(), "INVALID_PIN");
    }

    let avatar_color = match payload.avatar_color.as_deref() {
        None => None,
        Some(raw) if raw.trim().is_empty() => None,
        Some(raw) => match validate_avatar_color(raw) {
            Ok(norm) => Some(norm),
            Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_AVATAR_COLOR"),
        },
    };

    let clean_server_name = match payload.server_name.as_deref() {
        None => None,
        Some(raw) if raw.trim().is_empty() => None,
        Some(raw) => match validate_server_name(raw) {
            Ok(clean) => Some(clean),
            Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_SERVER_NAME"),
        },
    };

    let pin_hash = match hash_pin(&payload.pin) {
        Ok(h) => h,
        Err(e) => return api_error(StatusCode::BAD_REQUEST, e.to_string(), "INVALID_PIN"),
    };

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_secs() as i64)
        .unwrap_or(0);

    let admin = User {
        id: Uuid::new_v4().to_string(),
        username,
        pin_hash,
        role: UserRole::Admin,
        created_at: now,
        avatar_color,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    };

    match user_repo
        .bootstrap_initial_admin(&admin, clean_server_name.as_deref())
        .await
    {
        Ok(()) => {}
        Err(UserMutationError::SetupAlreadyCompleted) => {
            return api_error(
                StatusCode::CONFLICT,
                "Initial server setup has already been completed",
                "SETUP_ALREADY_COMPLETED",
            );
        }
        Err(UserMutationError::AdminRequiresPin) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "Administrator profiles must have a 4-digit PIN",
                "ADMIN_REQUIRES_PIN",
            );
        }
        Err(UserMutationError::AdminCannotBeRestricted) => {
            return api_error(
                StatusCode::BAD_REQUEST,
                "Administrator profiles always have access to all libraries",
                "ADMIN_CANNOT_BE_RESTRICTED",
            );
        }
        Err(e) => {
            tracing::error!(error = %e, "Failed to bootstrap initial admin during setup");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
                "INTERNAL_ERROR",
            );
        }
    }

    let effective_server_name = if let Some(ref name) = clean_server_name {
        let mut cfg = config.write().await;
        cfg.server.name = name.clone();
        cfg.server.name.clone()
    } else {
        config.read().await.server.name.clone()
    };

    if let Some(Extension(ref tracker)) = tracker {
        tracker.seed_from_users(std::slice::from_ref(&admin));
    }

    let token = match jwt_svc.generate_token(&admin) {
        Ok(t) => t,
        Err(e) => {
            tracing::error!(error = %e, "Failed to generate JWT token after initial setup");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to create session token",
                "INTERNAL_ERROR",
            );
        }
    };

    (
        StatusCode::CREATED,
        Json(InitialSetupResponse {
            token,
            user: AuthUserSummary::from_user(&admin),
            server_name: effective_server_name,
        }),
    )
        .into_response()
}
