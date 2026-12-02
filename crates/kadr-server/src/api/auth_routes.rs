use crate::auth::jwt::{AuthUser, JwtService};
use crate::auth::pin::verify_pin;
use crate::auth::rate_limiter::{RateLimitStatus, RateLimiter};
use crate::auth::UserAuthTracker;
use axum::{
    extract::{ConnectInfo, Extension, FromRequestParts, Json},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
};
use kadr_core::models::{LibraryAccessMode, User, UserRole};
use kadr_storage::repos::UserRepository;
use serde::{Deserialize, Serialize};
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};

#[derive(Debug, Clone, Copy)]
pub struct ClientIp(pub IpAddr);

impl<S> FromRequestParts<S> for ClientIp
where
    S: Send + Sync,
{
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let peer_ip = parts
            .extensions
            .get::<ConnectInfo<SocketAddr>>()
            .map(|ci| ci.0.ip());

        // Only trust forwarded headers if the immediate peer is loopback (e.g. reverse proxy on localhost)
        // or if ConnectInfo is not available (e.g. during test setups without socket peer info).
        let is_trusted_proxy = match peer_ip {
            Some(ip) => ip.is_loopback(),
            None => true,
        };

        if is_trusted_proxy {
            if let Some(forwarded) = parts.headers.get("x-forwarded-for") {
                if let Ok(s) = forwarded.to_str() {
                    if let Some(first) = s.split(',').next() {
                        if let Ok(ip) = first.trim().parse::<IpAddr>() {
                            return Ok(ClientIp(ip));
                        }
                    }
                }
            }
            if let Some(real_ip) = parts.headers.get("x-real-ip") {
                if let Ok(s) = real_ip.to_str() {
                    if let Ok(ip) = s.trim().parse::<IpAddr>() {
                        return Ok(ClientIp(ip));
                    }
                }
            }
        }

        let final_ip = peer_ip.unwrap_or_else(|| "127.0.0.1".parse().unwrap());
        Ok(ClientIp(final_ip))
    }
}

#[derive(Deserialize)]
pub struct PinAuthRequest {
    pub user_id: String,
    #[serde(default)]
    pub pin: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct AuthUserSummary {
    pub id: String,
    pub username: String,
    pub role: UserRole,
    pub has_pin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    pub library_access_mode: LibraryAccessMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_library_ids: Vec<String>,
}

impl AuthUserSummary {
    pub fn from_user(u: &User) -> Self {
        let (library_access_mode, allowed_library_ids) = if u.role == UserRole::Standard
            && u.library_access_mode == LibraryAccessMode::Selected
        {
            let mut ids: Vec<String> = u
                .allowed_library_ids
                .iter()
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
            ids.sort();
            ids.dedup();
            (LibraryAccessMode::Selected, ids)
        } else {
            (LibraryAccessMode::All, Vec::new())
        };
        Self {
            id: u.id.clone(),
            username: u.username.clone(),
            role: u.role,
            has_pin: u.has_pin(),
            avatar_color: u.avatar_color.clone(),
            library_access_mode,
            allowed_library_ids,
        }
    }

    pub fn from_auth_user(auth_user: &AuthUser) -> Self {
        let library_access_mode = if auth_user.role == UserRole::Admin {
            LibraryAccessMode::All
        } else {
            auth_user.library_access_mode
        };
        Self {
            id: auth_user.id.clone(),
            username: auth_user.username.clone(),
            role: auth_user.role,
            has_pin: true,
            avatar_color: None,
            library_access_mode,
            allowed_library_ids: auth_user.sorted_allowed_library_ids(),
        }
    }
}

impl From<&User> for AuthUserSummary {
    fn from(u: &User) -> Self {
        Self::from_user(u)
    }
}

#[derive(Serialize)]
pub struct AuthResponse {
    pub token: String,
    pub user_id: String,
    pub username: String,
    pub role: UserRole,
    pub user: AuthUserSummary,
}

fn mint_auth_response(jwt_svc: &JwtService, user: &User) -> Response {
    match jwt_svc.generate_token(user) {
        Ok(token) => (
            StatusCode::OK,
            Json(AuthResponse {
                token,
                user_id: user.id.clone(),
                username: user.username.clone(),
                role: user.role,
                user: AuthUserSummary::from(user),
            }),
        )
            .into_response(),
        Err(_) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({
                "error": "Failed to create session token",
                "code": "INTERNAL_ERROR"
            })),
        )
            .into_response(),
    }
}

pub async fn profile_pin_auth(
    Extension(user_repo): Extension<UserRepository>,
    Extension(jwt_svc): Extension<JwtService>,
    Extension(limiter): Extension<RateLimiter>,
    tracker: Option<Extension<UserAuthTracker>>,
    ClientIp(client_ip): ClientIp,
    Json(payload): Json<PinAuthRequest>,
) -> Response {
    if let RateLimitStatus::LockedOut { retry_after_secs } = limiter.check_attempt(&client_ip).await
    {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            [("Retry-After", retry_after_secs.to_string())],
            Json(serde_json::json!({
                "error": "Too many failed attempts. Try again later.",
                "code": "RATE_LIMITED",
                "retry_after_seconds": retry_after_secs
            })),
        )
            .into_response();
    }

    let user = match user_repo.get_by_id(&payload.user_id).await {
        Ok(Some(u)) => u,
        Ok(None) => {
            limiter.record_failure(&client_ip).await;
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": "Invalid user or PIN",
                    "code": "INVALID_PIN"
                })),
            )
                .into_response();
        }
        Err(e) => {
            tracing::error!(error = %e, "Database error retrieving user during auth");
            return (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({
                    "error": "Internal server error",
                    "code": "INTERNAL_ERROR"
                })),
            )
                .into_response();
        }
    };

    if !user.has_pin() {
        if user.role != UserRole::Standard {
            return (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": "Administrator profiles require a PIN",
                    "code": "ADMIN_PIN_REQUIRED"
                })),
            )
                .into_response();
        }

        if let Some(Extension(ref tracker)) = tracker {
            if !tracker.upsert(&user) {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({
                        "error": "Invalid user or PIN",
                        "code": "SESSION_SUPERSEDED"
                    })),
                )
                    .into_response();
            }
        }
        return mint_auth_response(&jwt_svc, &user);
    }

    match verify_pin(&payload.pin, &user.pin_hash) {
        Ok(true) => {
            limiter.record_success(&client_ip).await;
            if let Some(Extension(ref tracker)) = tracker {
                if !tracker.upsert(&user) {
                    return (
                        StatusCode::UNAUTHORIZED,
                        Json(serde_json::json!({
                            "error": "Invalid user or PIN",
                            "code": "SESSION_SUPERSEDED"
                        })),
                    )
                        .into_response();
                }
            }
            mint_auth_response(&jwt_svc, &user)
        }
        _ => {
            limiter.record_failure(&client_ip).await;
            (
                StatusCode::UNAUTHORIZED,
                Json(serde_json::json!({
                    "error": "Invalid user or PIN",
                    "code": "INVALID_PIN"
                })),
            )
                .into_response()
        }
    }
}

pub async fn get_current_user(
    auth_user: AuthUser,
    user_repo: Option<Extension<UserRepository>>,
) -> Response {
    if let Some(Extension(repo)) = user_repo {
        match repo.get_by_id(&auth_user.id).await {
            Ok(Some(u)) => return Json(AuthUserSummary::from(&u)).into_response(),
            Ok(None) => {}
            Err(e) => {
                tracing::error!(error = %e, "Database error retrieving current user");
                return (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({
                        "error": "Internal server error",
                        "code": "INTERNAL_ERROR"
                    })),
                )
                    .into_response();
            }
        }
    }

    Json(AuthUserSummary::from_auth_user(&auth_user)).into_response()
}
