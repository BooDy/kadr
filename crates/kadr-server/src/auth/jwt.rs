use axum::{
    extract::{FromRequestParts, Query},
    http::{request::Parts, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use jsonwebtoken::{decode, encode, DecodingKey, EncodingKey, Header, Validation};
use kadr_core::models::{AuthClaims, LibraryAccessEnvelope, LibraryAccessMode, User, UserRole};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::api::unlock_token::UnlockedLibraries;

#[derive(Clone)]
pub struct JwtService {
    secret: Vec<u8>,
    encoding_key: EncodingKey,
    decoding_key: DecodingKey,
    ttl_seconds: usize,
}

impl JwtService {
    pub fn new(secret: &str, ttl_seconds: usize) -> Self {
        Self {
            secret: secret.as_bytes().to_vec(),
            encoding_key: EncodingKey::from_secret(secret.as_bytes()),
            decoding_key: DecodingKey::from_secret(secret.as_bytes()),
            ttl_seconds,
        }
    }

    pub fn secret(&self) -> &[u8] {
        &self.secret
    }

    pub fn generate_token(&self, user: &User) -> Result<String, jsonwebtoken::errors::Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs() as usize;
        let claims = AuthClaims {
            sub: user.id.clone(),
            username: user.username.clone(),
            role: user.role,
            exp: now + self.ttl_seconds,
            iat: now,
            token_version: user.token_version,
        };
        encode(&Header::default(), &claims, &self.encoding_key)
    }

    pub fn verify_token(&self, token: &str) -> Result<AuthClaims, jsonwebtoken::errors::Error> {
        let validation = Validation::default();
        let token_data = decode::<AuthClaims>(token, &self.decoding_key, &validation)?;
        Ok(token_data.claims)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub role: UserRole,
    pub library_access_mode: LibraryAccessMode,
    pub allowed_library_ids: Option<Arc<HashSet<String>>>,
}

impl AuthUser {
    pub fn unrestricted(
        id: impl Into<String>,
        username: impl Into<String>,
        role: UserRole,
    ) -> Self {
        Self {
            id: id.into(),
            username: username.into(),
            role,
            library_access_mode: LibraryAccessMode::All,
            allowed_library_ids: None,
        }
    }

    pub fn from_user(user: &User) -> Self {
        if user.role == UserRole::Standard
            && user.library_access_mode == LibraryAccessMode::Selected
        {
            Self {
                id: user.id.clone(),
                username: user.username.clone(),
                role: user.role,
                library_access_mode: LibraryAccessMode::Selected,
                allowed_library_ids: Some(Arc::new(
                    user.allowed_library_ids.iter().cloned().collect(),
                )),
            }
        } else {
            Self::unrestricted(user.id.clone(), user.username.clone(), user.role)
        }
    }

    pub fn can_access_library(&self, library_id: &str) -> bool {
        if self.role == UserRole::Admin || self.library_access_mode == LibraryAccessMode::All {
            return true;
        }
        match &self.allowed_library_ids {
            Some(allowed) => allowed.contains(library_id),
            None => false,
        }
    }

    pub fn sorted_allowed_library_ids(&self) -> Vec<String> {
        if self.role == UserRole::Admin || self.library_access_mode == LibraryAccessMode::All {
            return Vec::new();
        }
        match &self.allowed_library_ids {
            Some(allowed) => {
                let mut ids: Vec<String> = allowed.iter().cloned().collect();
                ids.sort();
                ids
            }
            None => Vec::new(),
        }
    }

    pub fn access_envelope(&self, unlocked: &UnlockedLibraries) -> LibraryAccessEnvelope {
        let unlocked_private_ids = unlocked.to_vec();
        if self.role == UserRole::Admin || self.library_access_mode == LibraryAccessMode::All {
            LibraryAccessEnvelope::unrestricted(unlocked_private_ids)
        } else {
            LibraryAccessEnvelope {
                unlocked_private_ids,
                allowed_library_ids: Some(self.sorted_allowed_library_ids()),
            }
        }
    }
}

#[derive(Deserialize)]
struct TokenQuery {
    token: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequireAdmin(pub AuthUser);

fn request_supplies_auth_credentials(parts: &Parts) -> bool {
    let has_auth_header =
        parts
            .headers
            .get_all("authorization")
            .iter()
            .any(|val| match val.to_str() {
                Ok(s) => !s.trim().is_empty(),
                Err(_) => !val.as_bytes().is_empty(),
            });
    if has_auth_header {
        return true;
    }

    if let Some(raw_query) = parts.uri.query() {
        for pair in raw_query.split('&') {
            if let Some((raw_key, raw_val)) = pair.split_once('=') {
                let key =
                    urlencoding::decode(raw_key).unwrap_or(std::borrow::Cow::Borrowed(raw_key));
                if key == "token" {
                    let plus_normalized = raw_val.replace('+', " ");
                    match urlencoding::decode(&plus_normalized) {
                        Ok(decoded) if !decoded.trim().is_empty() => return true,
                        Err(_) if !raw_val.trim().is_empty() => return true,
                        _ => {}
                    }
                }
            }
        }
    }

    false
}

impl<S> FromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _state: &S) -> Result<Self, Self::Rejection> {
        let token = parts
            .headers
            .get_all("authorization")
            .iter()
            .find_map(|auth_header| {
                let header_str = auth_header.to_str().ok()?;
                let bearer = header_str.trim().strip_prefix("Bearer ")?.trim();
                (!bearer.is_empty()).then(|| bearer.to_string())
            })
            .or_else(|| {
                // Check query param (?token=...)
                if parts.uri.query().is_some() {
                    let parsed: Result<Query<TokenQuery>, _> = Query::try_from_uri(&parts.uri);
                    parsed
                        .ok()
                        .and_then(|Query(q)| q.token)
                        .map(|t| t.trim().to_string())
                } else {
                    None
                }
            });

        let token = match token {
            Some(t) if !t.is_empty() => t,
            _ => {
                return Err((
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": "Missing authorization token" })),
                )
                    .into_response());
            }
        };

        let jwt_service = match parts.extensions.get::<JwtService>() {
            Some(svc) => svc,
            None => {
                return Err((
                    StatusCode::INTERNAL_SERVER_ERROR,
                    Json(serde_json::json!({ "error": "JWT service not configured" })),
                )
                    .into_response());
            }
        };

        let claims = match jwt_service.verify_token(&token) {
            Ok(claims) => claims,
            Err(_) => {
                return Err((
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": "Invalid or expired token" })),
                )
                    .into_response());
            }
        };

        if let Some(tracker) = parts
            .extensions
            .get::<crate::auth::UserAuthTracker>()
            .cloned()
        {
            let repo = parts
                .extensions
                .get::<kadr_storage::repos::UserRepository>()
                .cloned();
            match tracker.validate_or_hydrate(&claims, repo.as_ref()).await {
                Ok(auth_user) => Ok(auth_user),
                Err(msg) => Err((
                    StatusCode::UNAUTHORIZED,
                    Json(serde_json::json!({ "error": msg })),
                )
                    .into_response()),
            }
        } else {
            Ok(AuthUser::unrestricted(
                claims.sub,
                claims.username,
                claims.role,
            ))
        }
    }
}

impl<S> axum::extract::OptionalFromRequestParts<S> for AuthUser
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &S,
    ) -> Result<Option<Self>, Self::Rejection> {
        if !request_supplies_auth_credentials(parts) {
            return Ok(None);
        }
        <AuthUser as FromRequestParts<S>>::from_request_parts(parts, state)
            .await
            .map(Some)
    }
}

impl<S> FromRequestParts<S> for RequireAdmin
where
    S: Send + Sync,
{
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, state: &S) -> Result<Self, Self::Rejection> {
        let auth_user = AuthUser::from_request_parts(parts, state).await?;
        if auth_user.role == UserRole::Admin {
            Ok(RequireAdmin(auth_user))
        } else {
            Err((
                StatusCode::FORBIDDEN,
                Json(serde_json::json!({ "error": "Admin privileges required" })),
            )
                .into_response())
        }
    }
}
