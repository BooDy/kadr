use crate::api::auth_routes::{AuthUserSummary, ClientIp};
use crate::auth::jwt::{AuthUser, JwtService, RequireAdmin};
use crate::auth::pin::{hash_pin, validate_pin, verify_pin};
use crate::auth::rate_limiter::{RateLimitStatus, RateLimiter};
use crate::auth::UserAuthTracker;
use crate::layout::LayoutRegistry;
use crate::playback::SessionRegistry;
use axum::{
    extract::{Extension, Json, Path},
    http::StatusCode,
    response::{IntoResponse, Response},
};
use kadr_core::models::{
    validate_avatar_color, validate_username, LibraryAccessMode, User, UserRole,
};
use kadr_storage::repos::{UserMutationError, UserRepository, UserUpdatePatch};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};
use uuid::Uuid;

fn deserialize_optional_nullable_string<'de, D>(
    deserializer: D,
) -> Result<Option<Option<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let opt = Option::<String>::deserialize(deserializer)?;
    match opt {
        None => Ok(Some(None)),
        Some(s) if s.trim().is_empty() => Ok(Some(None)),
        Some(s) => Ok(Some(Some(s))),
    }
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

fn map_user_mutation_error(err: UserMutationError) -> Response {
    match err {
        UserMutationError::NotFound(id) => api_error(
            StatusCode::NOT_FOUND,
            format!("User not found: {id}"),
            "NOT_FOUND",
        ),
        UserMutationError::UsernameTaken(name) => api_error(
            StatusCode::CONFLICT,
            format!("Username '{name}' is already taken"),
            "USERNAME_TAKEN",
        ),
        UserMutationError::LastAdmin => {
            api_error(StatusCode::CONFLICT, err.to_string(), "LAST_ADMIN")
        }
        UserMutationError::AdminRequiresPin => api_error(
            StatusCode::BAD_REQUEST,
            err.to_string(),
            "ADMIN_REQUIRES_PIN",
        ),
        UserMutationError::AdminCannotBeRestricted => api_error(
            StatusCode::BAD_REQUEST,
            err.to_string(),
            "ADMIN_CANNOT_BE_RESTRICTED",
        ),
        UserMutationError::UnknownLibrary(lib_id) => api_error(
            StatusCode::BAD_REQUEST,
            format!("Unknown library: {lib_id}"),
            "UNKNOWN_LIBRARY",
        ),
        UserMutationError::SetupAlreadyCompleted => api_error(
            StatusCode::CONFLICT,
            err.to_string(),
            "SETUP_ALREADY_COMPLETED",
        ),
        UserMutationError::Storage(e) => {
            tracing::error!(error = %e, "Storage error during user mutation");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
                "INTERNAL_ERROR",
            )
        }
    }
}

fn normalize_patch_avatar_color(
    raw: Option<Option<String>>,
) -> Result<Option<Option<String>>, String> {
    match raw {
        None => Ok(None),
        Some(None) => Ok(Some(None)),
        Some(Some(hex)) => validate_avatar_color(&hex).map(|norm| Some(Some(norm))),
    }
}

fn normalize_library_ids(ids: &[String]) -> Vec<String> {
    let mut out: Vec<String> = ids
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect();
    out.sort();
    out.dedup();
    out
}

#[derive(Serialize, Clone, Debug)]
pub struct ProfileCard {
    pub id: String,
    pub username: String,
    pub role: UserRole,
    pub has_pin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
}

impl From<&User> for ProfileCard {
    fn from(u: &User) -> Self {
        Self {
            id: u.id.clone(),
            username: u.username.clone(),
            role: u.role,
            has_pin: u.has_pin(),
            avatar_color: u.avatar_color.clone(),
        }
    }
}

#[derive(Serialize, Clone, Debug)]
pub struct AdminUserView {
    pub id: String,
    pub username: String,
    pub role: UserRole,
    pub has_pin: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    pub library_access_mode: LibraryAccessMode,
    pub allowed_library_ids: Vec<String>,
    pub created_at: i64,
}

impl From<&User> for AdminUserView {
    fn from(u: &User) -> Self {
        let (library_access_mode, allowed_library_ids) = if u.role == UserRole::Standard
            && u.library_access_mode == LibraryAccessMode::Selected
        {
            (
                LibraryAccessMode::Selected,
                normalize_library_ids(&u.allowed_library_ids),
            )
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
            created_at: u.created_at,
        }
    }
}

#[derive(Deserialize)]
pub struct CreateUserRequest {
    pub username: String,
    #[serde(default)]
    pub pin: Option<String>,
    pub role: UserRole,
    #[serde(default)]
    pub avatar_color: Option<String>,
    #[serde(default)]
    pub library_access_mode: Option<LibraryAccessMode>,
    #[serde(default)]
    pub allowed_library_ids: Option<Vec<String>>,
}

#[derive(Deserialize)]
pub struct UpdateMyProfileRequest {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable_string")]
    pub avatar_color: Option<Option<String>>,
    #[serde(default)]
    pub current_pin: Option<String>,
    #[serde(default)]
    pub new_pin: Option<String>,
    #[serde(default)]
    pub clear_pin: bool,
}

#[derive(Serialize)]
pub struct UpdateMyProfileResponse {
    pub profile: ProfileCard,
    pub token: String,
    pub user: AuthUserSummary,
}

#[derive(Deserialize)]
pub struct AdminUpdateUserRequest {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub role: Option<UserRole>,
    #[serde(default, deserialize_with = "deserialize_optional_nullable_string")]
    pub avatar_color: Option<Option<String>>,
    #[serde(default)]
    pub pin: Option<String>,
    #[serde(default)]
    pub clear_pin: bool,
    #[serde(default)]
    pub library_access_mode: Option<LibraryAccessMode>,
    #[serde(default)]
    pub allowed_library_ids: Option<Vec<String>>,
}

#[derive(Serialize)]
pub struct AdminUpdateUserResponse {
    pub profile: AdminUserView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user: Option<AuthUserSummary>,
}

pub async fn list_profiles(Extension(user_repo): Extension<UserRepository>) -> impl IntoResponse {
    match user_repo.list_all().await {
        Ok(users) => {
            let cards: Vec<ProfileCard> = users.iter().map(ProfileCard::from).collect();
            Json(cards).into_response()
        }
        Err(_) => api_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Failed to list profiles",
            "INTERNAL_ERROR",
        ),
    }
}

pub async fn list_users_for_admin(
    _admin: RequireAdmin,
    Extension(user_repo): Extension<UserRepository>,
) -> Response {
    match user_repo.list_all().await {
        Ok(users) => {
            let views: Vec<AdminUserView> = users.iter().map(AdminUserView::from).collect();
            Json(views).into_response()
        }
        Err(e) => {
            tracing::error!(error = %e, "Failed to list users for admin");
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to list users",
                "INTERNAL_ERROR",
            )
        }
    }
}

pub async fn create_user(
    _admin: RequireAdmin,
    Extension(user_repo): Extension<UserRepository>,
    tracker: Option<Extension<UserAuthTracker>>,
    Json(payload): Json<CreateUserRequest>,
) -> Response {
    let username = match validate_username(&payload.username) {
        Ok(u) => u,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_USERNAME"),
    };

    let avatar_color = match payload.avatar_color {
        None => None,
        Some(ref s) if s.trim().is_empty() => None,
        Some(ref s) => match validate_avatar_color(s) {
            Ok(norm) => Some(norm),
            Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_AVATAR_COLOR"),
        },
    };

    let normalized_allowed = payload
        .allowed_library_ids
        .as_deref()
        .map(normalize_library_ids)
        .unwrap_or_default();

    if payload.role == UserRole::Admin
        && (payload.library_access_mode == Some(LibraryAccessMode::Selected)
            || !normalized_allowed.is_empty())
    {
        return api_error(
            StatusCode::BAD_REQUEST,
            "Administrator profiles always have access to all libraries",
            "ADMIN_CANNOT_BE_RESTRICTED",
        );
    }

    let pin_hash = match payload.pin.as_deref() {
        None | Some("") => {
            if payload.role == UserRole::Admin {
                return api_error(
                    StatusCode::BAD_REQUEST,
                    "Administrator profiles must have a 4-digit PIN",
                    "ADMIN_REQUIRES_PIN",
                );
            }
            String::new()
        }
        Some(pin) => match hash_pin(pin) {
            Ok(h) => h,
            Err(e) => return api_error(StatusCode::BAD_REQUEST, e.to_string(), "INVALID_PIN"),
        },
    };

    let (library_access_mode, allowed_library_ids) = if payload.role == UserRole::Admin {
        (LibraryAccessMode::All, Vec::new())
    } else {
        let mode = match payload.library_access_mode {
            Some(m) => m,
            None if payload.allowed_library_ids.is_some() => LibraryAccessMode::Selected,
            None => LibraryAccessMode::All,
        };
        if mode == LibraryAccessMode::Selected {
            (LibraryAccessMode::Selected, normalized_allowed)
        } else {
            (LibraryAccessMode::All, Vec::new())
        }
    };

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|dur| dur.as_secs() as i64)
        .unwrap_or(0);
    let new_user = User {
        id: Uuid::new_v4().to_string(),
        username,
        pin_hash,
        role: payload.role,
        created_at: now,
        avatar_color,
        token_version: 0,
        library_access_mode,
        allowed_library_ids,
    };

    match user_repo.create_strict(&new_user).await {
        Ok(()) => {
            if let Some(Extension(ref tracker)) = tracker {
                tracker.register_created(&new_user);
            }
            (StatusCode::CREATED, Json(AdminUserView::from(&new_user))).into_response()
        }
        Err(e) => map_user_mutation_error(e),
    }
}

pub async fn update_my_profile(
    auth_user: AuthUser,
    ClientIp(client_ip): ClientIp,
    Extension(user_repo): Extension<UserRepository>,
    Extension(jwt_svc): Extension<JwtService>,
    Extension(limiter): Extension<RateLimiter>,
    tracker: Option<Extension<UserAuthTracker>>,
    Json(payload): Json<UpdateMyProfileRequest>,
) -> Response {
    if payload.new_pin.is_some() && payload.clear_pin {
        return api_error(
            StatusCode::BAD_REQUEST,
            "Cannot specify both new_pin and clear_pin",
            "CONFLICTING_PIN_ACTION",
        );
    }

    let current_user = match user_repo.get_by_id(&auth_user.id).await {
        Ok(Some(u)) => u,
        Ok(None) => return api_error(StatusCode::NOT_FOUND, "User not found", "NOT_FOUND"),
        Err(e) => {
            tracing::error!(error = %e, "Database error loading caller in update_my_profile");
            return api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
                "INTERNAL_ERROR",
            );
        }
    };

    let username = match payload.username {
        Some(ref raw) => match validate_username(raw) {
            Ok(clean) => Some(clean),
            Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_USERNAME"),
        },
        None => None,
    };

    let avatar_color = match normalize_patch_avatar_color(payload.avatar_color) {
        Ok(val) => val,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_AVATAR_COLOR"),
    };

    let pin_hash = if payload.new_pin.is_some() || payload.clear_pin {
        if payload.clear_pin && current_user.role == UserRole::Admin {
            return api_error(
                StatusCode::BAD_REQUEST,
                "Administrator profiles must have a 4-digit PIN",
                "ADMIN_REQUIRES_PIN",
            );
        }

        if let Some(ref new_pin) = payload.new_pin {
            if let Err(e) = validate_pin(new_pin) {
                return api_error(StatusCode::BAD_REQUEST, e.to_string(), "INVALID_PIN");
            }
        }

        if current_user.has_pin() {
            if let RateLimitStatus::LockedOut { retry_after_secs } =
                limiter.check_attempt(&client_ip).await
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

            let cur_pin = match payload.current_pin.as_deref() {
                Some(p) if !p.is_empty() => p,
                _ => {
                    return api_error(
                        StatusCode::BAD_REQUEST,
                        "Current PIN is required",
                        "CURRENT_PIN_REQUIRED",
                    );
                }
            };

            match verify_pin(cur_pin, &current_user.pin_hash) {
                Ok(true) => {
                    limiter.record_success(&client_ip).await;
                }
                _ => {
                    limiter.record_failure(&client_ip).await;
                    return api_error(
                        StatusCode::UNAUTHORIZED,
                        "Current PIN is incorrect",
                        "INVALID_CURRENT_PIN",
                    );
                }
            }
        }

        if payload.clear_pin {
            Some(String::new())
        } else if let Some(ref new_pin) = payload.new_pin {
            match hash_pin(new_pin) {
                Ok(h) => Some(h),
                Err(e) => return api_error(StatusCode::BAD_REQUEST, e.to_string(), "INVALID_PIN"),
            }
        } else {
            None
        }
    } else {
        None
    };

    let patch = UserUpdatePatch {
        username,
        role: None,
        pin_hash,
        avatar_color,
        ..Default::default()
    };

    match user_repo.update_profile(&auth_user.id, patch).await {
        Ok(outcome) => {
            if let Some(Extension(ref tracker)) = tracker {
                tracker.upsert(&outcome.user);
            }
            let token = match jwt_svc.generate_token(&outcome.user) {
                Ok(t) => t,
                Err(_) => {
                    return api_error(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "Failed to create session token",
                        "INTERNAL_ERROR",
                    );
                }
            };
            (
                StatusCode::OK,
                Json(UpdateMyProfileResponse {
                    profile: ProfileCard::from(&outcome.user),
                    token,
                    user: AuthUserSummary::from(&outcome.user),
                }),
            )
                .into_response()
        }
        Err(e) => map_user_mutation_error(e),
    }
}

pub async fn update_user_by_admin(
    RequireAdmin(admin_user): RequireAdmin,
    Path(id): Path<String>,
    Extension(user_repo): Extension<UserRepository>,
    Extension(jwt_svc): Extension<JwtService>,
    tracker: Option<Extension<UserAuthTracker>>,
    Json(payload): Json<AdminUpdateUserRequest>,
) -> Response {
    if payload.pin.is_some() && payload.clear_pin {
        return api_error(
            StatusCode::BAD_REQUEST,
            "Cannot specify both pin and clear_pin",
            "CONFLICTING_PIN_ACTION",
        );
    }

    let username = match payload.username {
        Some(ref raw) => match validate_username(raw) {
            Ok(clean) => Some(clean),
            Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_USERNAME"),
        },
        None => None,
    };

    let avatar_color = match normalize_patch_avatar_color(payload.avatar_color) {
        Ok(val) => val,
        Err(msg) => return api_error(StatusCode::BAD_REQUEST, msg, "INVALID_AVATAR_COLOR"),
    };

    let pin_hash = if payload.clear_pin {
        Some(String::new())
    } else if let Some(ref pin) = payload.pin {
        match hash_pin(pin) {
            Ok(h) => Some(h),
            Err(e) => return api_error(StatusCode::BAD_REQUEST, e.to_string(), "INVALID_PIN"),
        }
    } else {
        None
    };

    let effective_library_access_mode = match payload.library_access_mode {
        Some(mode) => Some(mode),
        None if payload.allowed_library_ids.is_some() && payload.role != Some(UserRole::Admin) => {
            Some(LibraryAccessMode::Selected)
        }
        None => None,
    };

    let patch = UserUpdatePatch {
        username,
        role: payload.role,
        pin_hash,
        avatar_color,
        library_access_mode: effective_library_access_mode,
        allowed_library_ids: payload.allowed_library_ids,
    };

    match user_repo.update_profile(&id, patch).await {
        Ok(outcome) => {
            if let Some(Extension(ref tracker)) = tracker {
                tracker.upsert(&outcome.user);
            }
            let (token, user) = if outcome.user.id == admin_user.id {
                match jwt_svc.generate_token(&outcome.user) {
                    Ok(t) => (Some(t), Some(AuthUserSummary::from(&outcome.user))),
                    Err(_) => {
                        return api_error(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "Failed to create session token",
                            "INTERNAL_ERROR",
                        );
                    }
                }
            } else {
                (None, None)
            };

            (
                StatusCode::OK,
                Json(AdminUpdateUserResponse {
                    profile: AdminUserView::from(&outcome.user),
                    token,
                    user,
                }),
            )
                .into_response()
        }
        Err(e) => map_user_mutation_error(e),
    }
}

pub async fn delete_user_by_admin(
    RequireAdmin(admin_user): RequireAdmin,
    Path(id): Path<String>,
    Extension(user_repo): Extension<UserRepository>,
    Extension(layout_registry): Extension<LayoutRegistry>,
    Extension(session_registry): Extension<Arc<SessionRegistry>>,
    tracker: Option<Extension<UserAuthTracker>>,
) -> Response {
    if id == admin_user.id {
        return api_error(
            StatusCode::CONFLICT,
            "Cannot delete your own active profile",
            "CANNOT_DELETE_SELF",
        );
    }

    match user_repo.delete_guarded(&id).await {
        Ok(_) => {
            if let Some(Extension(ref tracker)) = tracker {
                tracker.revoke(&id);
            }
            layout_registry.remove_user_overrides(&id);
            session_registry.remove_by_user(&id).await;
            (
                StatusCode::OK,
                Json(serde_json::json!({
                    "deleted": true,
                    "id": id,
                })),
            )
                .into_response()
        }
        Err(e) => map_user_mutation_error(e),
    }
}
