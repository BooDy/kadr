use crate::auth::pin::{hash_pin, validate_pin};
use kadr_core::models::{validate_username, LibraryAccessMode, User, UserRole};
use kadr_storage::repos::user_repo::{UserMutationError, UserRepository};
use std::time::{SystemTime, UNIX_EPOCH};

pub async fn maybe_bootstrap_env_admin(
    user_repo: &UserRepository,
    admin_user_env: Option<&str>,
    admin_pin_env: Option<&str>,
) -> Result<bool, String> {
    let count = user_repo.count().await.map_err(|e| e.to_string())?;
    if count > 0 {
        if admin_user_env.is_some_and(|s| !s.trim().is_empty())
            || admin_pin_env.is_some_and(|s| !s.trim().is_empty())
        {
            tracing::debug!(
                "Ignoring KADR_ADMIN_USER / KADR_ADMIN_PIN because user profiles already exist"
            );
        }
        return Ok(false);
    }

    let clean_pin = admin_pin_env.map(str::trim).filter(|s| !s.is_empty());
    let clean_user = admin_user_env.map(str::trim).filter(|s| !s.is_empty());

    let Some(pin) = clean_pin else {
        if clean_user.is_some() {
            return Err(
                "KADR_ADMIN_USER is set without KADR_ADMIN_PIN; set a 4-digit KADR_ADMIN_PIN or remove KADR_ADMIN_USER to use the Web Setup Wizard"
                    .to_string(),
            );
        }
        tracing::info!(
            "No user profiles found — awaiting first-run onboarding via Web Setup Wizard or POST /api/v1/setup"
        );
        return Ok(false);
    };

    validate_pin(pin).map_err(|e| format!("Invalid KADR_ADMIN_PIN: {e}"))?;
    let username = validate_username(clean_user.unwrap_or("admin"))
        .map_err(|e| format!("Invalid KADR_ADMIN_USER: {e}"))?;
    let pin_hash = hash_pin(pin).map_err(|e| format!("Failed to hash KADR_ADMIN_PIN: {e}"))?;

    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    let admin = User {
        id: uuid::Uuid::new_v4().to_string(),
        username,
        pin_hash,
        role: UserRole::Admin,
        created_at: now,
        avatar_color: None,
        token_version: 0,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    };

    match user_repo.bootstrap_initial_admin(&admin, None).await {
        Ok(()) => {
            tracing::info!(
                username = %admin.username,
                "Bootstrapped initial admin profile from KADR_ADMIN_PIN environment variable"
            );
            Ok(true)
        }
        Err(UserMutationError::SetupAlreadyCompleted) => Ok(false),
        Err(other) => Err(other.to_string()),
    }
}
