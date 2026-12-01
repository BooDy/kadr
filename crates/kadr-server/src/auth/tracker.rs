use crate::auth::jwt::AuthUser;
use kadr_core::models::{AuthClaims, User, UserRole};
use kadr_storage::repos::UserRepository;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAuthSnapshot {
    pub username: String,
    pub role: UserRole,
    pub token_version: u32,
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
            guard.snapshots.insert(
                u.id.clone(),
                UserAuthSnapshot {
                    username: u.username.clone(),
                    role: u.role,
                    token_version: u.token_version,
                },
            );
        }
        guard.seeded = true;
    }

    pub fn register_created(&self, user: &User) {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        guard.revoked_ids.remove(&user.id);
        guard.snapshots.insert(
            user.id.clone(),
            UserAuthSnapshot {
                username: user.username.clone(),
                role: user.role,
                token_version: user.token_version,
            },
        );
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
        guard.snapshots.insert(
            user.id.clone(),
            UserAuthSnapshot {
                username: user.username.clone(),
                role: user.role,
                token_version: user.token_version,
            },
        );
        true
    }

    pub fn revoke(&self, user_id: &str) {
        let mut guard = self.inner.write().expect("auth tracker lock poisoned");
        guard.snapshots.remove(user_id);
        guard.revoked_ids.insert(user_id.to_string());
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
                    LookupState::Valid(AuthUser {
                        id: claims.sub.clone(),
                        username: snap.username.clone(),
                        role: snap.role,
                    })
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
                                return Ok(AuthUser {
                                    id: claims.sub.clone(),
                                    username: snap.username.clone(),
                                    role: snap.role,
                                });
                            }
                            return Err("Session token has been superseded");
                        }
                        if db_user.token_version != claims.token_version {
                            return Err("Session token has been superseded");
                        }
                        return Ok(AuthUser {
                            id: db_user.id,
                            username: db_user.username,
                            role: db_user.role,
                        });
                    }
                    if repo.count().await.unwrap_or(0) > 0 {
                        self.revoke(&claims.sub);
                        return Err("Unknown user session");
                    }
                }
                Ok(AuthUser {
                    id: claims.sub.clone(),
                    username: claims.username.clone(),
                    role: claims.role,
                })
            }
        }
    }
}
