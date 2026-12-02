use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use kadr_core::models::Library;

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
