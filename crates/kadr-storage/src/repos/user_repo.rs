use crate::error::{Result, StorageError};
use deadpool_sqlite::Pool;
use kadr_core::models::{LibraryAccessMode, User, UserRole};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum UserMutationError {
    #[error("User not found: {0}")]
    NotFound(String),
    #[error("Username '{0}' is already taken")]
    UsernameTaken(String),
    #[error("Cannot remove or demote the last remaining administrator")]
    LastAdmin,
    #[error("Administrator profiles must have a 4-digit PIN")]
    AdminRequiresPin,
    #[error(transparent)]
    Storage(#[from] StorageError),
}

#[derive(Debug, Clone, Default)]
pub struct UserUpdatePatch {
    pub username: Option<String>,
    pub role: Option<UserRole>,
    /// `Some("")` clears PIN; `Some(hash)` sets PIN; `None` keeps existing `pin_hash`.
    pub pin_hash: Option<String>,
    /// `Some(None)` clears `avatar_color` to `NULL`; `Some(Some("#RRGGBB"))` sets; `None` keeps existing.
    pub avatar_color: Option<Option<String>>,
}

#[derive(Debug, Clone)]
pub struct UserUpdateOutcome {
    pub user: User,
    pub token_version_bumped: bool,
}

#[derive(Clone)]
pub struct UserRepository {
    pool: Pool,
}

fn role_to_str(role: UserRole) -> &'static str {
    match role {
        UserRole::Admin => "admin",
        UserRole::Standard => "standard",
    }
}

fn map_user_row(row: &rusqlite::Row) -> rusqlite::Result<User> {
    let id: String = row.get(0)?;
    let username: String = row.get(1)?;
    let pin_hash: String = row.get(2)?;
    let role_str: String = row.get(3)?;
    let created_at: i64 = row.get(4)?;
    let avatar_color: Option<String> = row.get(5)?;
    let token_version: u32 = row.get(6)?;
    let role = match role_str.as_str() {
        "admin" => UserRole::Admin,
        _ => UserRole::Standard,
    };
    Ok(User {
        id,
        username,
        pin_hash,
        role,
        created_at,
        avatar_color,
        token_version,
        library_access_mode: LibraryAccessMode::All,
        allowed_library_ids: Vec::new(),
    })
}

impl UserRepository {
    pub fn new(pool: Pool) -> Self {
        Self { pool }
    }

    pub async fn create(&self, user: &User) -> Result<()> {
        let u = user.clone();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let role_str = role_to_str(u.role);
            c.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at, avatar_color, token_version)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET
                    username = excluded.username,
                    pin_hash = excluded.pin_hash,
                    role = excluded.role,
                    avatar_color = excluded.avatar_color,
                    token_version = excluded.token_version",
                params![
                    u.id,
                    u.username,
                    u.pin_hash,
                    role_str,
                    u.created_at,
                    u.avatar_color,
                    u.token_version,
                ],
            )?;
            Ok(())
        })
        .await?
    }

    pub async fn create_strict(&self, user: &User) -> std::result::Result<(), UserMutationError> {
        let u = user.clone();
        let conn = self.pool.get().await.map_err(StorageError::from)?;
        conn.interact(move |c| -> std::result::Result<(), UserMutationError> {
            let tx = c
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(StorageError::from)?;

            if u.role == UserRole::Admin && !u.has_pin() {
                return Err(UserMutationError::AdminRequiresPin);
            }

            let exists: Option<i64> = tx
                .query_row(
                    "SELECT 1 FROM users WHERE LOWER(username) = LOWER(?1)",
                    params![&u.username],
                    |r| r.get(0),
                )
                .optional()
                .map_err(StorageError::from)?;
            if exists.is_some() {
                return Err(UserMutationError::UsernameTaken(u.username));
            }

            let role_str = role_to_str(u.role);
            tx.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at, avatar_color, token_version)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    u.id,
                    u.username,
                    u.pin_hash,
                    role_str,
                    u.created_at,
                    u.avatar_color,
                    u.token_version,
                ],
            )
            .map_err(StorageError::from)?;

            tx.commit().map_err(StorageError::from)?;
            Ok(())
        })
        .await
        .map_err(StorageError::from)?
    }

    pub async fn update_profile(
        &self,
        id: &str,
        patch: UserUpdatePatch,
    ) -> std::result::Result<UserUpdateOutcome, UserMutationError> {
        let target_id = id.to_string();
        let conn = self.pool.get().await.map_err(StorageError::from)?;
        conn.interact(
            move |c| -> std::result::Result<UserUpdateOutcome, UserMutationError> {
                let tx = c
                    .transaction_with_behavior(TransactionBehavior::Immediate)
                    .map_err(StorageError::from)?;

                let current = tx
                    .query_row(
                        "SELECT id, username, pin_hash, role, created_at, avatar_color, token_version
                         FROM users
                         WHERE id = ?1",
                        params![&target_id],
                        map_user_row,
                    )
                    .optional()
                    .map_err(StorageError::from)?
                    .ok_or_else(|| UserMutationError::NotFound(target_id.clone()))?;

                let next_username = patch.username.unwrap_or_else(|| current.username.clone());
                let next_role = patch.role.unwrap_or(current.role);
                let next_pin_hash = patch.pin_hash.unwrap_or_else(|| current.pin_hash.clone());
                let next_avatar_color = patch
                    .avatar_color
                    .unwrap_or_else(|| current.avatar_color.clone());

                if next_role == UserRole::Admin && next_pin_hash.is_empty() {
                    return Err(UserMutationError::AdminRequiresPin);
                }

                if current.role == UserRole::Admin && next_role != UserRole::Admin {
                    let admin_count: i64 = tx
                        .query_row(
                            "SELECT COUNT(*) FROM users WHERE role = 'admin'",
                            [],
                            |r| r.get(0),
                        )
                        .map_err(StorageError::from)?;
                    if admin_count <= 1 {
                        return Err(UserMutationError::LastAdmin);
                    }
                }

                let taken: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM users WHERE LOWER(username) = LOWER(?1) AND id != ?2",
                        params![&next_username, &target_id],
                        |r| r.get(0),
                    )
                    .optional()
                    .map_err(StorageError::from)?;
                if taken.is_some() {
                    return Err(UserMutationError::UsernameTaken(next_username));
                }

                let token_version_bumped =
                    (next_role != current.role) || (next_pin_hash != current.pin_hash);
                let next_token_version = if token_version_bumped {
                    current.token_version.saturating_add(1)
                } else {
                    current.token_version
                };

                let role_str = role_to_str(next_role);
                tx.execute(
                    "UPDATE users
                     SET username = ?1,
                         pin_hash = ?2,
                         role = ?3,
                         avatar_color = ?4,
                         token_version = ?5
                     WHERE id = ?6",
                    params![
                        &next_username,
                        &next_pin_hash,
                        role_str,
                        &next_avatar_color,
                        next_token_version,
                        &target_id,
                    ],
                )
                .map_err(StorageError::from)?;

                tx.commit().map_err(StorageError::from)?;

                Ok(UserUpdateOutcome {
                    user: User {
                        id: current.id,
                        username: next_username,
                        pin_hash: next_pin_hash,
                        role: next_role,
                        created_at: current.created_at,
                        avatar_color: next_avatar_color,
                        token_version: next_token_version,
                        library_access_mode: current.library_access_mode,
                        allowed_library_ids: current.allowed_library_ids,
                    },
                    token_version_bumped,
                })
            },
        )
        .await
        .map_err(StorageError::from)?
    }

    pub async fn delete_guarded(&self, id: &str) -> std::result::Result<User, UserMutationError> {
        let target_id = id.to_string();
        let conn = self.pool.get().await.map_err(StorageError::from)?;
        conn.interact(move |c| -> std::result::Result<User, UserMutationError> {
            let tx = c
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(StorageError::from)?;

            let target = tx
                .query_row(
                    "SELECT id, username, pin_hash, role, created_at, avatar_color, token_version
                     FROM users
                     WHERE id = ?1",
                    params![&target_id],
                    map_user_row,
                )
                .optional()
                .map_err(StorageError::from)?
                .ok_or_else(|| UserMutationError::NotFound(target_id.clone()))?;

            if target.role == UserRole::Admin {
                let admin_count: i64 = tx
                    .query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| {
                        r.get(0)
                    })
                    .map_err(StorageError::from)?;
                if admin_count <= 1 {
                    return Err(UserMutationError::LastAdmin);
                }
            }

            tx.execute("DELETE FROM users WHERE id = ?1", params![&target_id])
                .map_err(StorageError::from)?;

            tx.commit().map_err(StorageError::from)?;
            Ok(target)
        })
        .await
        .map_err(StorageError::from)?
    }

    pub async fn get_by_id(&self, id: &str) -> Result<Option<User>> {
        let id = id.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let mut stmt = c.prepare(
                "SELECT id, username, pin_hash, role, created_at, avatar_color, token_version
                 FROM users
                 WHERE id = ?1",
            )?;
            let mut rows = stmt.query(params![id])?;
            if let Some(row) = rows.next()? {
                Ok(Some(map_user_row(row)?))
            } else {
                Ok(None)
            }
        })
        .await?
    }

    pub async fn get_by_username(&self, username: &str) -> Result<Option<User>> {
        let username = username.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let mut stmt = c.prepare(
                "SELECT id, username, pin_hash, role, created_at, avatar_color, token_version
                 FROM users
                 WHERE username = ?1",
            )?;
            let mut rows = stmt.query(params![username])?;
            if let Some(row) = rows.next()? {
                Ok(Some(map_user_row(row)?))
            } else {
                Ok(None)
            }
        })
        .await?
    }

    pub async fn list_all(&self) -> Result<Vec<User>> {
        let conn = self.pool.get().await?;
        conn.interact(|c| {
            let mut stmt = c.prepare(
                "SELECT id, username, pin_hash, role, created_at, avatar_color, token_version
                 FROM users
                 ORDER BY username COLLATE NOCASE ASC",
            )?;
            let rows = stmt.query_map([], map_user_row)?;
            let mut list = Vec::new();
            for r in rows {
                list.push(r?);
            }
            Ok(list)
        })
        .await?
    }

    pub async fn count(&self) -> Result<usize> {
        let conn = self.pool.get().await?;
        conn.interact(|c| {
            let count: i64 = c.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))?;
            Ok(count as usize)
        })
        .await?
    }

    pub async fn delete(&self, id: &str) -> Result<bool> {
        let id = id.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let rows = c.execute("DELETE FROM users WHERE id = ?1", params![id])?;
            Ok(rows > 0)
        })
        .await?
    }
}
