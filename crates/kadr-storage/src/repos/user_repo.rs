use crate::error::{Result, StorageError};
use deadpool_sqlite::Pool;
use kadr_core::models::{LibraryAccessMode, User, UserRole};
use rusqlite::{params, OptionalExtension, TransactionBehavior};
use std::collections::HashMap;
use thiserror::Error;

const SELECT_USER_COLUMNS: &str =
    "id, username, pin_hash, role, created_at, avatar_color, token_version, library_access_mode";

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
    #[error("Administrator profiles always have access to all libraries")]
    AdminCannotBeRestricted,
    #[error("Unknown library: {0}")]
    UnknownLibrary(String),
    #[error("Initial server setup has already been completed")]
    SetupAlreadyCompleted,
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
    pub library_access_mode: Option<LibraryAccessMode>,
    pub allowed_library_ids: Option<Vec<String>>,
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

fn verify_libraries_exist(
    tx: &rusqlite::Connection,
    ids: &[String],
) -> std::result::Result<(), UserMutationError> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut stmt = tx
        .prepare("SELECT 1 FROM libraries WHERE id = ?1")
        .map_err(StorageError::from)?;
    for lib_id in ids {
        let exists: Option<i64> = stmt
            .query_row(params![lib_id], |r| r.get(0))
            .optional()
            .map_err(StorageError::from)?;
        if exists.is_none() {
            return Err(UserMutationError::UnknownLibrary(lib_id.clone()));
        }
    }
    Ok(())
}

fn replace_user_library_access(
    tx: &rusqlite::Connection,
    user_id: &str,
    ids: &[String],
) -> Result<()> {
    tx.execute(
        "DELETE FROM user_library_access WHERE user_id = ?1",
        params![user_id],
    )?;
    if !ids.is_empty() {
        let mut stmt =
            tx.prepare("INSERT INTO user_library_access (user_id, library_id) VALUES (?1, ?2)")?;
        for lib_id in ids {
            stmt.execute(params![user_id, lib_id])?;
        }
    }
    Ok(())
}

fn load_allowed_library_ids_for_user(
    conn: &rusqlite::Connection,
    user_id: &str,
) -> rusqlite::Result<Vec<String>> {
    let mut stmt = conn.prepare(
        "SELECT library_id FROM user_library_access WHERE user_id = ?1 ORDER BY library_id ASC",
    )?;
    let rows = stmt.query_map(params![user_id], |r| r.get::<_, String>(0))?;
    let mut ids = Vec::new();
    for r in rows {
        ids.push(r?);
    }
    Ok(ids)
}

fn hydrate_single_user(conn: &rusqlite::Connection, mut user: User) -> rusqlite::Result<User> {
    if user.role == UserRole::Standard && user.library_access_mode == LibraryAccessMode::Selected {
        user.allowed_library_ids = load_allowed_library_ids_for_user(conn, &user.id)?;
    }
    Ok(user)
}

fn map_user_row(row: &rusqlite::Row) -> rusqlite::Result<User> {
    let id: String = row.get(0)?;
    let username: String = row.get(1)?;
    let pin_hash: String = row.get(2)?;
    let role_str: String = row.get(3)?;
    let created_at: i64 = row.get(4)?;
    let avatar_color: Option<String> = row.get(5)?;
    let token_version: u32 = row.get(6)?;
    let mode_str: String = row.get(7)?;
    let role = match role_str.as_str() {
        "admin" => UserRole::Admin,
        _ => UserRole::Standard,
    };
    let library_access_mode = if role == UserRole::Admin {
        LibraryAccessMode::All
    } else {
        LibraryAccessMode::from_db_str(&mode_str)
    };
    Ok(User {
        id,
        username,
        pin_hash,
        role,
        created_at,
        avatar_color,
        token_version,
        library_access_mode,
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
            let tx = c.transaction()?;
            let role_str = role_to_str(u.role);
            let effective_mode = if u.role == UserRole::Admin {
                LibraryAccessMode::All
            } else {
                u.library_access_mode
            };
            tx.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at, avatar_color, token_version, library_access_mode)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET
                    username = excluded.username,
                    pin_hash = excluded.pin_hash,
                    role = excluded.role,
                    avatar_color = excluded.avatar_color,
                    token_version = excluded.token_version,
                    library_access_mode = excluded.library_access_mode",
                params![
                    u.id,
                    u.username,
                    u.pin_hash,
                    role_str,
                    u.created_at,
                    u.avatar_color,
                    u.token_version,
                    effective_mode.as_str(),
                ],
            )?;

            if u.role == UserRole::Standard && effective_mode == LibraryAccessMode::Selected {
                let normalized = normalize_library_ids(&u.allowed_library_ids);
                replace_user_library_access(&tx, &u.id, &normalized)?;
            } else {
                tx.execute(
                    "DELETE FROM user_library_access WHERE user_id = ?1",
                    params![&u.id],
                )?;
            }

            tx.commit()?;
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

            let normalized_allowed_ids = normalize_library_ids(&u.allowed_library_ids);

            if u.role == UserRole::Admin {
                if !u.has_pin() {
                    return Err(UserMutationError::AdminRequiresPin);
                }
                if u.library_access_mode == LibraryAccessMode::Selected
                    || !normalized_allowed_ids.is_empty()
                {
                    return Err(UserMutationError::AdminCannotBeRestricted);
                }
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

            let (effective_mode, grants_to_insert) =
                if u.role == UserRole::Standard && u.library_access_mode == LibraryAccessMode::Selected
                {
                    verify_libraries_exist(&tx, &normalized_allowed_ids)?;
                    (LibraryAccessMode::Selected, normalized_allowed_ids)
                } else {
                    (LibraryAccessMode::All, Vec::new())
                };

            let role_str = role_to_str(u.role);
            tx.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at, avatar_color, token_version, library_access_mode)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    u.id,
                    u.username,
                    u.pin_hash,
                    role_str,
                    u.created_at,
                    u.avatar_color,
                    u.token_version,
                    effective_mode.as_str(),
                ],
            )
            .map_err(StorageError::from)?;

            if !grants_to_insert.is_empty() {
                replace_user_library_access(&tx, &u.id, &grants_to_insert)?;
            }

            tx.commit().map_err(StorageError::from)?;
            Ok(())
        })
        .await
        .map_err(StorageError::from)?
    }

    pub async fn bootstrap_initial_admin(
        &self,
        admin: &User,
        server_name: Option<&str>,
    ) -> std::result::Result<(), UserMutationError> {
        let u = admin.clone();
        let clean_server_name = server_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned);
        let conn = self.pool.get().await.map_err(StorageError::from)?;
        conn.interact(move |c| -> std::result::Result<(), UserMutationError> {
            let tx = c
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(StorageError::from)?;

            let existing_count: i64 = tx
                .query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0))
                .map_err(StorageError::from)?;
            if existing_count > 0 {
                return Err(UserMutationError::SetupAlreadyCompleted);
            }

            if u.role != UserRole::Admin
                || u.library_access_mode == LibraryAccessMode::Selected
                || !u.allowed_library_ids.is_empty()
            {
                return Err(UserMutationError::AdminCannotBeRestricted);
            }
            if !u.has_pin() {
                return Err(UserMutationError::AdminRequiresPin);
            }

            tx.execute(
                "INSERT INTO users (id, username, pin_hash, role, created_at, avatar_color, token_version, library_access_mode)
                 VALUES (?1, ?2, ?3, 'admin', ?4, ?5, ?6, 'all')",
                params![
                    u.id,
                    u.username,
                    u.pin_hash,
                    u.created_at,
                    u.avatar_color,
                    u.token_version,
                ],
            )
            .map_err(StorageError::from)?;

            if let Some(ref name) = clean_server_name {
                tx.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                    params![kadr_core::models::SERVER_NAME_SETTING_KEY, name],
                )
                .map_err(StorageError::from)?;
            }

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

                let select_sql = format!("SELECT {SELECT_USER_COLUMNS} FROM users WHERE id = ?1");
                let raw_current = tx
                    .query_row(&select_sql, params![&target_id], map_user_row)
                    .optional()
                    .map_err(StorageError::from)?
                    .ok_or_else(|| UserMutationError::NotFound(target_id.clone()))?;
                let current = hydrate_single_user(&tx, raw_current).map_err(StorageError::from)?;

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
                        .query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| {
                            r.get(0)
                        })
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

                let (next_access_mode, next_allowed_ids) = if next_role == UserRole::Admin {
                    let has_non_empty_allowed_patch = patch
                        .allowed_library_ids
                        .as_ref()
                        .is_some_and(|ids| ids.iter().any(|s| !s.trim().is_empty()));
                    if patch.library_access_mode == Some(LibraryAccessMode::Selected)
                        || (has_non_empty_allowed_patch
                            && patch.library_access_mode != Some(LibraryAccessMode::All))
                    {
                        return Err(UserMutationError::AdminCannotBeRestricted);
                    }
                    tx.execute(
                        "DELETE FROM user_library_access WHERE user_id = ?1",
                        params![&target_id],
                    )
                    .map_err(StorageError::from)?;
                    (LibraryAccessMode::All, Vec::new())
                } else {
                    let mode = patch
                        .library_access_mode
                        .unwrap_or(current.library_access_mode);
                    match mode {
                        LibraryAccessMode::All => {
                            tx.execute(
                                "DELETE FROM user_library_access WHERE user_id = ?1",
                                params![&target_id],
                            )
                            .map_err(StorageError::from)?;
                            (LibraryAccessMode::All, Vec::new())
                        }
                        LibraryAccessMode::Selected => {
                            let ids = match patch.allowed_library_ids {
                                Some(ref raw) => normalize_library_ids(raw),
                                None => normalize_library_ids(&current.allowed_library_ids),
                            };
                            verify_libraries_exist(&tx, &ids)?;
                            replace_user_library_access(&tx, &target_id, &ids)?;
                            (LibraryAccessMode::Selected, ids)
                        }
                    }
                };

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
                         token_version = ?5,
                         library_access_mode = ?6
                     WHERE id = ?7",
                    params![
                        &next_username,
                        &next_pin_hash,
                        role_str,
                        &next_avatar_color,
                        next_token_version,
                        next_access_mode.as_str(),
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
                        library_access_mode: next_access_mode,
                        allowed_library_ids: next_allowed_ids,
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

            let select_sql = format!("SELECT {SELECT_USER_COLUMNS} FROM users WHERE id = ?1");
            let raw_target = tx
                .query_row(&select_sql, params![&target_id], map_user_row)
                .optional()
                .map_err(StorageError::from)?
                .ok_or_else(|| UserMutationError::NotFound(target_id.clone()))?;
            let target = hydrate_single_user(&tx, raw_target).map_err(StorageError::from)?;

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
            let select_sql = format!("SELECT {SELECT_USER_COLUMNS} FROM users WHERE id = ?1");
            let maybe_user = {
                let mut stmt = c.prepare(&select_sql)?;
                let mut rows = stmt.query(params![id])?;
                if let Some(row) = rows.next()? {
                    Some(map_user_row(row)?)
                } else {
                    None
                }
            };
            match maybe_user {
                Some(u) => Ok(Some(hydrate_single_user(c, u)?)),
                None => Ok(None),
            }
        })
        .await?
    }

    pub async fn get_by_username(&self, username: &str) -> Result<Option<User>> {
        let username = username.to_string();
        let conn = self.pool.get().await?;
        conn.interact(move |c| {
            let select_sql = format!("SELECT {SELECT_USER_COLUMNS} FROM users WHERE username = ?1");
            let maybe_user = {
                let mut stmt = c.prepare(&select_sql)?;
                let mut rows = stmt.query(params![username])?;
                if let Some(row) = rows.next()? {
                    Some(map_user_row(row)?)
                } else {
                    None
                }
            };
            match maybe_user {
                Some(u) => Ok(Some(hydrate_single_user(c, u)?)),
                None => Ok(None),
            }
        })
        .await?
    }

    pub async fn list_all(&self) -> Result<Vec<User>> {
        let conn = self.pool.get().await?;
        conn.interact(|c| {
            let select_sql = format!(
                "SELECT {SELECT_USER_COLUMNS} FROM users ORDER BY username COLLATE NOCASE ASC"
            );
            let mut stmt = c.prepare(&select_sql)?;
            let rows = stmt.query_map([], map_user_row)?;
            let mut list = Vec::new();
            for r in rows {
                list.push(r?);
            }

            let mut access_stmt = c.prepare(
                "SELECT user_id, library_id FROM user_library_access ORDER BY library_id ASC",
            )?;
            let access_rows = access_stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
            let mut access_map: HashMap<String, Vec<String>> = HashMap::new();
            for r in access_rows {
                let (uid, lid) = r?;
                access_map.entry(uid).or_default().push(lid);
            }

            for user in &mut list {
                if user.role == UserRole::Standard
                    && user.library_access_mode == LibraryAccessMode::Selected
                {
                    user.allowed_library_ids = access_map.remove(&user.id).unwrap_or_default();
                }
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
