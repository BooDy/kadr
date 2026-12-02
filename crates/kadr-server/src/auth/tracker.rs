use crate::auth::jwt::AuthUser;
use kadr_core::models::{AuthClaims, LibraryAccessMode, User, UserRole};
use kadr_storage::repos::UserRepository;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAuthSnapshot {
    pub username: String,
    pub role: UserRole,
    pub token_version: u32,
    pub library_access_mode: LibraryAccessMode,
    pub allowed_library_ids: Arc<HashSet<String>>,
}

impl UserAuthSnapshot {
    pub fn from_user(user: &User) -> Self {
        if user.role == UserRole::Standard
            && user.library_access_mode == LibraryAccessMode::Selected
        {
            Self {
                username: user.username.clone(),
                role: user.role,
                token_version: user.token_version,
                library_access_mode: LibraryAccessMode::Selected,
                allowed_library_ids: Arc::new(user.allowed_library_ids.iter().cloned().collect()),
            }
        } else {
            Self {
                username: user.username.clone(),
                role: user.role,
                token_version: user.token_version,
                library_access_mode: LibraryAccessMode::All,
                allowed_library_ids: Arc::new(HashSet::new()),
            }
        }
    }

    pub fn to_auth_user(&self, id: String) -> AuthUser {
        if self.role == UserRole::Standard
            && self.library_access_mode == LibraryAccessMode::Selected
        {
            AuthUser {
                id,
                username: self.username.clone(),
                role: self.role,
                library_access_mode: LibraryAccessMode::Selected,
                allowed_library_ids: Some(self.allowed_library_ids.clone()),
            }
        } else {
            AuthUser::unrestricted(id, self.username.clone(), self.role)
        }
    }
}

#[derive(Debug, Default)]
struct TrackerInner {
    snapshots: HashMap<String, UserAuthSnapshot>,
    revoked_ids: HashSet<String>,
    seeded: bool,
}

#[derive(Debug, Clone, Default)]
pub struct UserAuthTracker {
    inner: Arc<RwLock<TrackerInner>>,
}

impl UserAuthTracker {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn seeded(users: &[User]) -> Self {
        let tracker = Self::new();
        tracker.seed_from_users(users);
        tracker
    }

    pub fn seed_from_users(&self, users: &[User]) {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        guard.snapshots.clear();
        guard.revoked_ids.clear();
        for u in users {
            guard
                .snapshots
                .insert(u.id.clone(), UserAuthSnapshot::from_user(u));
        }
        guard.seeded = true;
    }

    pub fn register_created(&self, user: &User) {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        guard.revoked_ids.remove(&user.id);
        guard
            .snapshots
            .insert(user.id.clone(), UserAuthSnapshot::from_user(user));
    }

    pub fn upsert(&self, user: &User) -> bool {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        if guard.revoked_ids.contains(&user.id) {
            return false;
        }
        if let Some(existing) = guard.snapshots.get(&user.id) {
            if existing.token_version > user.token_version {
                return false;
            }
        }
        guard
            .snapshots
            .insert(user.id.clone(), UserAuthSnapshot::from_user(user));
        true
    }

    pub fn revoke(&self, user_id: &str) {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        guard.snapshots.remove(user_id);
        guard.revoked_ids.insert(user_id.to_string());
    }

    pub fn prune_deleted_library(&self, library_id: &str) {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        for snap in guard.snapshots.values_mut() {
            if snap.library_access_mode == LibraryAccessMode::Selected
                && snap.allowed_library_ids.contains(library_id)
            {
                Arc::make_mut(&mut snap.allowed_library_ids).remove(library_id);
            }
        }
    }

    pub async fn validate_or_hydrate(
        &self,
        claims: &AuthClaims,
        user_repo: Option<&UserRepository>,
    ) -> Result<AuthUser, &'static str> {
        enum LookupState {
            Valid(AuthUser),
            Rejected(&'static str),
            UnseededMiss,
        }

        let initial = {
            let guard = self.inner.read().expect("auth tracker lock poisoned");
            if guard.revoked_ids.contains(&claims.sub) {
                LookupState::Rejected("Session has been revoked")
            } else if let Some(snap) = guard.snapshots.get(&claims.sub) {
                if snap.token_version != claims.token_version {
                    LookupState::Rejected("Session token has been superseded")
                } else {
                    LookupState::Valid(snap.to_auth_user(claims.sub.clone()))
                }
            } else if guard.seeded {
                LookupState::Rejected("Unknown user session")
            } else {
                LookupState::UnseededMiss
            }
        };

        match initial {
            LookupState::Valid(u) => Ok(u),
            LookupState::Rejected(reason) => Err(reason),
            LookupState::UnseededMiss => {
                if let Some(repo) = user_repo {
                    if let Ok(Some(db_user)) = repo.get_by_id(&claims.sub).await {
                        if !self.upsert(&db_user) {
                            let guard = self.inner.read().expect("auth tracker lock poisoned");
                            if guard.revoked_ids.contains(&claims.sub) {
                                return Err("Session has been revoked");
                            }
                            if let Some(snap) = guard.snapshots.get(&claims.sub) {
                                if snap.token_version != claims.token_version {
                                    return Err("Session token has been superseded");
                                }
                                return Ok(snap.to_auth_user(claims.sub.clone()));
                            }
                            return Err("Session token has been superseded");
                        }
                        if db_user.token_version != claims.token_version {
                            return Err("Session token has been superseded");
                        }
                        let guard = self.inner.read().expect("auth tracker lock poisoned");
                        if let Some(snap) = guard.snapshots.get(&db_user.id) {
                            return Ok(snap.to_auth_user(db_user.id));
                        }
                        return Ok(AuthUser::from_user(&db_user));
                    }
                    if repo.count().await.unwrap_or(0) > 0 {
                        self.revoke(&claims.sub);
                        return Err("Unknown user session");
                    }
                }
                Ok(AuthUser::unrestricted(
                    claims.sub.clone(),
                    claims.username.clone(),
                    claims.role,
                ))
            }
        }
    }
}
