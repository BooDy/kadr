use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use kadr_core::models::Library;
use kadr_storage::repos::LibraryRepository;

use crate::api::unlock_token::UnlockedLibraries;
use crate::auth::jwt::AuthUser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryDenial {
    Forbidden,
    Locked,
}

impl LibraryDenial {
    pub fn into_api_error(self) -> (StatusCode, Json<serde_json::Value>) {
        match self {
            Self::Forbidden => (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "LIBRARY_FORBIDDEN",
                    "code": "LIBRARY_FORBIDDEN",
                })),
            ),
            Self::Locked => (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "LIBRARY_LOCKED",
                    "code": "LIBRARY_LOCKED",
                })),
            ),
        }
    }

    pub fn into_api_error_with_library_id(
        self,
        library_id: &str,
    ) -> (StatusCode, Json<serde_json::Value>) {
        match self {
            Self::Forbidden => self.into_api_error(),
            Self::Locked => (
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({
                    "error": "LIBRARY_LOCKED",
                    "code": "LIBRARY_LOCKED",
                    "library_id": library_id,
                })),
            ),
        }
    }
}

impl IntoResponse for LibraryDenial {
    fn into_response(self) -> Response {
        self.into_api_error().into_response()
    }
}

pub fn check_user_library_access(
    user: &AuthUser,
    library: &Library,
    unlocked: &UnlockedLibraries,
) -> Result<(), LibraryDenial> {
    if !user.can_access_library(&library.id) {
        return Err(LibraryDenial::Forbidden);
    }
    if library.is_private && !unlocked.is_unlocked(&library.id) {
        return Err(LibraryDenial::Locked);
    }
    Ok(())
}

pub fn check_optional_user_asset_access(
    user: Option<&AuthUser>,
    library: &Library,
    unlocked: &UnlockedLibraries,
) -> Result<(), LibraryDenial> {
    if let Some(u) = user {
        if !u.can_access_library(&library.id) {
            return Err(LibraryDenial::Forbidden);
        }
    }
    if library.is_private && !unlocked.is_unlocked(&library.id) {
        return Err(LibraryDenial::Locked);
    }
    Ok(())
}

/// Verifies `user` can access `library_id` (`403 LIBRARY_FORBIDDEN` checked first), loads the
/// library from `lib_repo` (propagating DB errors as `500` and failing closed with `404` when
/// missing), and enforces private-library unlock tokens (`403 LIBRARY_LOCKED`).
pub async fn verify_library_id_access(
    user: &AuthUser,
    library_id: &str,
    unlocked: &UnlockedLibraries,
    lib_repo: &LibraryRepository,
    not_found_msg: &'static str,
) -> Result<Library, (StatusCode, Json<serde_json::Value>)> {
    if !user.can_access_library(library_id) {
        return Err(LibraryDenial::Forbidden.into_api_error());
    }
    match lib_repo.get_by_id(library_id).await {
        Ok(Some(lib)) => {
            check_user_library_access(user, &lib, unlocked)
                .map_err(|d| d.into_api_error_with_library_id(&lib.id))?;
            Ok(lib)
        }
        Ok(None) => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": not_found_msg })),
        )),
        Err(err) => {
            tracing::error!(
                library_id = %library_id,
                error = %err,
                "Database error loading library for access check"
            );
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            ))
        }
    }
}

/// Verifies optional `user` asset access (`403 LIBRARY_FORBIDDEN` checked first when a user is
/// present), loads the library from `lib_repo` (propagating DB errors as `500` and failing closed
/// with `404` when missing), and enforces private-library unlock tokens (`403 LIBRARY_LOCKED`).
pub async fn verify_optional_user_asset_library_access(
    user: Option<&AuthUser>,
    library_id: &str,
    unlocked: &UnlockedLibraries,
    lib_repo: &LibraryRepository,
    not_found_msg: &'static str,
) -> Result<Library, (StatusCode, Json<serde_json::Value>)> {
    if let Some(u) = user {
        if !u.can_access_library(library_id) {
            return Err(LibraryDenial::Forbidden.into_api_error());
        }
    }
    match lib_repo.get_by_id(library_id).await {
        Ok(Some(lib)) => {
            check_optional_user_asset_access(user, &lib, unlocked)
                .map_err(|d| d.into_api_error_with_library_id(&lib.id))?;
            Ok(lib)
        }
        Ok(None) => Err((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({ "error": not_found_msg })),
        )),
        Err(err) => {
            tracing::error!(
                library_id = %library_id,
                error = %err,
                "Database error loading library for optional asset access check"
            );
            Err((
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(serde_json::json!({ "error": "Database error" })),
            ))
        }
    }
}
