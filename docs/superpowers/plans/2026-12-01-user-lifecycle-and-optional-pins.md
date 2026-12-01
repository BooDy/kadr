# User Profile Lifecycle, Optional PINs & Instant Session Revocation (`v0.5` Part 1) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver full household user profile lifecycle (`POST` / `PATCH` / `DELETE`), 1-click PIN-less `Standard` profiles (`has_pin: false`), self-service profile settings (`PATCH /api/v1/users/me`), `#RRGGBB` avatar colors, and zero-DB-query steady-state `token_version` session revocation across Rust core, SQLite storage, Axum server, and the React Web UI.

**Architecture:** An additive SQLite migration (`018_user_lifecycle.sql`) adds `avatar_color` and `token_version` to `users` while representing PIN-less `Standard` profiles via `pin_hash = ""` so existing `ON DELETE CASCADE` foreign keys never undergo table recreation. `UserRepository` enforces case-insensitive username uniqueness, mandatory `Admin` PINs, and last-admin protection inside `IMMEDIATE` transactions, while an in-memory `UserAuthTracker` validates `AuthClaims.token_version` and user revocation inside `AuthUser` with zero steady-state SQLite queries. On the frontend, `ProfileSelect` gains 1-click PIN-less login and custom avatar colors, `App` exposes a self-service `ProfileSettingsModal`, and user administration is extracted from `AdminDashboard` into a modular `UsersPanel`.

**Tech Stack:** Rust 1.80+, Axum, `rusqlite` / `deadpool-sqlite` (WAL mode), `jsonwebtoken`, `argon2`, React 19, TypeScript, Tailwind CSS, Vitest, Testing Library.

## Global Constraints

- Zero new Cargo or npm dependencies; preserve static `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` portability.
- Zero SQLite table recreation in `018_user_lifecycle.sql` (`ALTER TABLE users ADD COLUMN` only) so `ON DELETE CASCADE` dependents (`user_playback_states`, `playlists`, `user_favorites`, `layout_overrides`) are strictly preserved.
- Every `Admin` profile MUST always have a 4-digit numeric PIN (`!pin_hash.is_empty()`); only `Standard` profiles may be PIN-less (`pin_hash = ""`).
- `AuthClaims.token_version` MUST default to `0` (`#[serde(default)]`) so tokens minted before `018` remain valid after upgrade.
- Steady-state authenticated requests in production (`seeded = true`) perform **zero SQLite queries** inside `AuthUser`.
- `avatar_color` uses uppercase normalized `#RRGGBB` 6-hex-digit strings (matching `docs/CLIENT_GUIDE.md` `"#E50914"`), or `None` when unset.
- Preserve dark cinema styling (`bg-canvas`, `bg-panel`, `border-border-subtle`, `text-accent`, `bg-cta`) and 10-foot TV focus rings (`focus-visible:ring-3 focus-visible:ring-highlight focus-visible:outline-none`).

---

## File Structure

- **Core Domain (`crates/kadr-core`)**
  - Modify: `crates/kadr-core/src/models.rs` — extend `User` (`avatar_color`, `token_version`, `User::has_pin`), extend `AuthClaims` (`token_version`), add `validate_avatar_color` and `validate_username`.
  - Modify: `crates/kadr-core/tests/models_test.rs` — unit tests for `has_pin`, backwards-compatible `AuthClaims` deserialization, `validate_avatar_color`, and `validate_username`.
  - Modify: workspace test/source `User { ... }` and `AuthClaims { ... }` struct literals so all crates compile cleanly.
- **SQLite Storage (`crates/kadr-storage`)**
  - Create: `crates/kadr-storage/src/migrations/018_user_lifecycle.sql` — additive `avatar_color` and `token_version` columns.
  - Modify: `crates/kadr-storage/src/migrations.rs` — register migration `018`.
  - Modify: `crates/kadr-storage/src/repos/user_repo.rs` & `crates/kadr-storage/src/repos/mod.rs` — add `UserMutationError`, `UserUpdatePatch`, `UserUpdateOutcome`, `create_strict`, `update_profile`, and `delete_guarded`.
  - Create: `crates/kadr-storage/tests/user_lifecycle_repo_test.rs` — migration `018`, transactional invariants (`UsernameTaken`, `AdminRequiresPin`, `LastAdmin`), `token_version` rules, and `ON DELETE CASCADE` verification.
- **Server Auth, Eviction & Routes (`crates/kadr-server`)**
  - Create: `crates/kadr-server/src/auth/tracker.rs` — `UserAuthSnapshot` & `UserAuthTracker`.
  - Modify: `crates/kadr-server/src/auth/mod.rs` & `crates/kadr-server/src/auth/jwt.rs` — embed `token_version` in `JwtService::generate_token` and enforce `UserAuthTracker` in `AuthUser::from_request_parts`.
  - Modify: `crates/kadr-server/src/layout/registry.rs` (`remove_user_overrides`), `crates/kadr-server/src/playback/session.rs` (`remove_by_user`), and `crates/kadr-server/src/main.rs` (seed `UserAuthTracker` on startup).
  - Modify: `crates/kadr-server/src/api/auth_routes.rs`, `crates/kadr-server/src/api/user_routes.rs`, and `crates/kadr-server/src/api/mod.rs` — PIN-less `Standard` login, hydrated `/auth/me` & `/users/profiles`, `PATCH /api/v1/users/me`, `PATCH /api/v1/users/{id}`, and `DELETE /api/v1/users/{id}`.
  - Modify: `crates/kadr-server/tests/jwt_test.rs` & Create: `crates/kadr-server/tests/e2e_user_lifecycle_test.rs`.
- **Web Client & Documentation (`web/`, `docs/`, `README.md`)**
  - Create: `web/src/utils/avatarPalette.ts` — curated `#RRGGBB` cinema avatar swatches.
  - Modify: `web/src/types/index.ts`, `web/src/api/client.ts`, `web/src/api/client.test.ts`.
  - Modify: `web/src/components/auth/ProfileSelect.tsx` & `web/src/components/auth/ProfileSelect.test.tsx`.
  - Create: `web/src/components/auth/ProfileSettingsModal.tsx` & `web/src/components/auth/ProfileSettingsModal.test.tsx`.
  - Modify: `web/src/App.tsx` & `web/src/App.test.tsx`.
  - Create: `web/src/components/admin/UsersPanel.tsx` & `web/src/components/admin/UsersPanel.test.tsx`.
  - Modify: `web/src/components/admin/AdminDashboard.tsx` & `web/src/components/admin/AdminDashboard.test.tsx`.
  - Modify: `docs/CLIENT_GUIDE.md` & `README.md`.

---

### Task 1: Core `User`, `AuthClaims` & Validation Helpers (`kadr-core` + Workspace Struct Alignment)

**Files:**
- Modify: `crates/kadr-core/src/models.rs:359-405`
- Modify: `crates/kadr-core/tests/models_test.rs:90-140`
- Modify: `crates/kadr-storage/src/repos/user_repo.rs:21-28`, `crates/kadr-server/src/main.rs:270-276`, `crates/kadr-server/src/api/user_routes.rs:83-89`, `crates/kadr-server/src/auth/jwt.rs:39-45`, `crates/kadr-server/src/playback/errors.rs:640-660`, and existing test files constructing `User { ... }` or `AuthClaims { ... }`

**Interfaces:**
- Produces:
  - `User { id, username, pin_hash, role, created_at, avatar_color: Option<String>, token_version: u32 }`
  - `User::has_pin(&self) -> bool`
  - `AuthClaims { sub, username, role, exp, iat, token_version: u32 }`
  - `pub fn validate_avatar_color(raw: &str) -> Result<String, String>`
  - `pub fn validate_username(raw: &str) -> Result<String, String>`

- [ ] **Step 1: Write failing unit tests in `crates/kadr-core/tests/models_test.rs`**

Append the following tests to `crates/kadr-core/tests/models_test.rs`:

```rust
#[test]
fn test_user_has_pin_and_legacy_deserialization() {
    use kadr_core::models::{AuthClaims, User, UserRole};

    // Legacy JSON without avatar_color or token_version deserializes cleanly
    let legacy_user_json = r##"{
        "id": "u-1",
        "username": "Kids",
        "pin_hash": "",
        "role": "standard",
        "created_at": 1700000000
    }"##;
    let user: User = serde_json::from_str(legacy_user_json).unwrap();
    assert!(!user.has_pin());
    assert_eq!(user.avatar_color, None);
    assert_eq!(user.token_version, 0);

    let pinned = User {
        pin_hash: "$argon2id$v=19$m=19456,t=2,p=1$salt$hash".to_string(),
        avatar_color: Some("#E50914".to_string()),
        token_version: 3,
        ..user
    };
    assert!(pinned.has_pin());

    // Legacy JWT claims without token_version default to 0
    let legacy_claims_json = r#"{
        "sub": "u-1",
        "username": "Kids",
        "role": "standard",
        "exp": 2000000000,
        "iat": 1999990000
    }"#;
    let claims: AuthClaims = serde_json::from_str(legacy_claims_json).unwrap();
    assert_eq!(claims.token_version, 0);
}

#[test]
fn test_validate_avatar_color_and_username() {
    use kadr_core::models::{validate_avatar_color, validate_username};

    assert_eq!(validate_avatar_color(" #e50914 ").unwrap(), "#E50914");
    assert_eq!(validate_avatar_color("#0EA5E9").unwrap(), "#0EA5E9");
    assert!(validate_avatar_color("e50914").is_err());
    assert!(validate_avatar_color("#FFF").is_err());
    assert!(validate_avatar_color("#GGGGGG").is_err());
    assert!(validate_avatar_color("").is_err());

    assert_eq!(validate_username("  Cinema Kids  ").unwrap(), "Cinema Kids");
    assert_eq!(validate_username("كادر").unwrap(), "كادر");
    assert!(validate_username("   ").is_err());
    assert!(validate_username(&"a".repeat(65)).is_err());
    assert!(validate_username("bad\nname").is_err());
}
```

- [ ] **Step 2: Run `kadr-core` tests to verify they fail**

Run: `cargo test -p kadr-core --test models_test`
Expected: FAIL with missing fields `avatar_color`, `token_version` and missing functions `has_pin`, `validate_avatar_color`, `validate_username`.

- [ ] **Step 3: Implement `User`, `AuthClaims`, `validate_avatar_color`, and `validate_username` in `crates/kadr-core/src/models.rs` and align workspace literals**

In `crates/kadr-core/src/models.rs`, replace `User` and `AuthClaims` (lines 359–405) with:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    pub pin_hash: String,
    pub role: UserRole,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar_color: Option<String>,
    #[serde(default)]
    pub token_version: u32,
}

impl User {
    pub fn has_pin(&self) -> bool {
        !self.pin_hash.is_empty()
    }
}

pub fn validate_avatar_color(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' || !bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        return Err("Avatar color must be a 6-digit hex code like #E50914".to_string());
    }
    Ok(trimmed.to_ascii_uppercase())
}

pub fn validate_username(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Username cannot be empty or whitespace only".to_string());
    }
    if trimmed.chars().count() > 64 {
        return Err("Username cannot exceed 64 characters".to_string());
    }
    if trimmed.chars().any(|c| c.is_control()) {
        return Err("Username cannot contain control characters".to_string());
    }
    Ok(trimmed.to_string())
}
```

And update `AuthClaims`:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthClaims {
    pub sub: String,
    pub username: String,
    pub role: UserRole,
    pub exp: usize,
    pub iat: usize,
    #[serde(default)]
    pub token_version: u32,
}
```

Update existing `User { ... }` struct literals across `crates/` and `tests/` to include `avatar_color: None, token_version: 0` (and `AuthClaims { ... }` literals in `crates/kadr-core/tests/models_test.rs`, `crates/kadr-storage/tests/migration_002_test.rs`, `crates/kadr-server/src/auth/jwt.rs` (`token_version: user.token_version`), and `crates/kadr-server/tests/jwt_test.rs`).

- [ ] **Step 4: Run workspace tests to verify everything compiles and passes**

Run: `cargo test --workspace`
Expected: PASS across all workspace crates and E2E suites.

- [ ] **Step 5: Commit**

```bash
git add crates/ tests/
git commit -m "feat(core): add avatar_color, token_version, PIN-less helper, and user validators"
```

---

### Task 2: SQLite Migration `018_user_lifecycle.sql` & Transactional `UserRepository` (`kadr-storage`)

**Files:**
- Create: `crates/kadr-storage/src/migrations/018_user_lifecycle.sql`
- Modify: `crates/kadr-storage/src/migrations.rs`
- Modify: `crates/kadr-storage/src/repos/user_repo.rs`
- Modify: `crates/kadr-storage/src/repos/mod.rs`
- Create: `crates/kadr-storage/tests/user_lifecycle_repo_test.rs`

**Interfaces:**
- Consumes: `User`, `UserRole` from `kadr_core::models`
- Produces (exported from `kadr_storage::repos`):
  - `UserMutationError { NotFound(String), UsernameTaken(String), LastAdmin, AdminRequiresPin, Storage(StorageError) }`
  - `UserUpdatePatch { pub username: Option<String>, pub role: Option<UserRole>, pub pin_hash: Option<String>, pub avatar_color: Option<Option<String>> }`
  - `UserUpdateOutcome { pub user: User, pub token_version_bumped: bool }`
  - `UserRepository::create_strict(&self, user: &User) -> std::result::Result<(), UserMutationError>`
  - `UserRepository::update_profile(&self, id: &str, patch: UserUpdatePatch) -> std::result::Result<UserUpdateOutcome, UserMutationError>`
  - `UserRepository::delete_guarded(&self, id: &str) -> std::result::Result<User, UserMutationError>`

- [ ] **Step 1: Write failing storage integration tests in `crates/kadr-storage/tests/user_lifecycle_repo_test.rs`**

Create `crates/kadr-storage/tests/user_lifecycle_repo_test.rs`:

```rust
use kadr_core::ast::{ScreenId, ScreenLayout, TargetDevice};
use kadr_core::models::{
    Library, MediaItem, MediaMetadata, MediaType, PlaybackState, TechnicalInfo, User, UserRole,
    WatchState,
};
use kadr_core::playlists::CreatePlaylistInput;
use kadr_storage::pool::create_pool;
use kadr_storage::repos::{
    FavoritesRepository, LayoutOverrideRepository, LibraryRepository, MediaItemRepository,
    PlaybackRepository, PlaylistRepository, UserMutationError, UserRepository, UserUpdatePatch,
};
use std::path::PathBuf;

fn sample_user(id: &str, username: &str, pin_hash: &str, role: UserRole) -> User {
    User {
        id: id.to_string(),
        username: username.to_string(),
        pin_hash: pin_hash.to_string(),
        role,
        created_at: 1_700_000_000,
        avatar_color: None,
        token_version: 0,
    }
}

#[tokio::test]
async fn test_create_strict_enforces_admin_pin_and_case_insensitive_username() {
    let pool = create_pool(":memory:", 2).unwrap();
    let repo = UserRepository::new(pool);

    // Admin without PIN is rejected
    let bad_admin = sample_user("a1", "Admin", "", UserRole::Admin);
    assert!(matches!(
        repo.create_strict(&bad_admin).await,
        Err(UserMutationError::AdminRequiresPin)
    ));

    // Admin with PIN succeeds
    let mut admin = sample_user("a1", "Admin", "argon2_admin", UserRole::Admin);
    admin.avatar_color = Some("#E50914".to_string());
    repo.create_strict(&admin).await.unwrap();

    // Standard without PIN succeeds
    let kids = sample_user("u1", "Kids", "", UserRole::Standard);
    repo.create_strict(&kids).await.unwrap();
    let loaded = repo.get_by_id("u1").await.unwrap().unwrap();
    assert!(!loaded.has_pin());
    assert_eq!(loaded.token_version, 0);

    // Case-insensitive duplicate username is rejected
    let dup = sample_user("u2", "kids", "argon2_dup", UserRole::Standard);
    assert!(matches!(
        repo.create_strict(&dup).await,
        Err(UserMutationError::UsernameTaken(_))
    ));
}

#[tokio::test]
async fn test_update_profile_token_version_and_last_admin_guards() {
    let pool = create_pool(":memory:", 2).unwrap();
    let repo = UserRepository::new(pool);

    repo.create_strict(&sample_user("a1", "Admin", "hash_1", UserRole::Admin))
        .await
        .unwrap();
    repo.create_strict(&sample_user("s1", "Viewer", "", UserRole::Standard))
        .await
        .unwrap();

    // Username + avatar_color update does NOT bump token_version
    let out1 = repo
        .update_profile(
            "s1",
            UserUpdatePatch {
                username: Some("Family".to_string()),
                role: None,
                pin_hash: None,
                avatar_color: Some(Some("#0EA5E9".to_string())),
            },
        )
        .await
        .unwrap();
    assert!(!out1.token_version_bumped);
    assert_eq!(out1.user.token_version, 0);
    assert_eq!(out1.user.username, "Family");
    assert_eq!(out1.user.avatar_color.as_deref(), Some("#0EA5E9"));

    // Promoting PIN-less standard user to Admin without PIN fails
    assert!(matches!(
        repo.update_profile(
            "s1",
            UserUpdatePatch {
                username: None,
                role: Some(UserRole::Admin),
                pin_hash: None,
                avatar_color: None,
            },
        )
        .await,
        Err(UserMutationError::AdminRequiresPin)
    ));

    // Demoting sole Admin fails with LastAdmin
    assert!(matches!(
        repo.update_profile(
            "a1",
            UserUpdatePatch {
                username: None,
                role: Some(UserRole::Standard),
                pin_hash: None,
                avatar_color: None,
            },
        )
        .await,
        Err(UserMutationError::LastAdmin)
    ));

    // Promoting s1 to Admin WITH a PIN bumps token_version
    let promoted = repo
        .update_profile(
            "s1",
            UserUpdatePatch {
                username: None,
                role: Some(UserRole::Admin),
                pin_hash: Some("hash_s1_admin".to_string()),
                avatar_color: Some(None), // clears avatar_color
            },
        )
        .await
        .unwrap();
    assert!(promoted.token_version_bumped);
    assert_eq!(promoted.user.token_version, 1);
    assert_eq!(promoted.user.role, UserRole::Admin);
    assert_eq!(promoted.user.avatar_color, None);

    // Now that 2 admins exist, demoting a1 succeeds and bumps a1's token_version
    let demoted = repo
        .update_profile(
            "a1",
            UserUpdatePatch {
                username: None,
                role: Some(UserRole::Standard),
                pin_hash: None,
                avatar_color: None,
            },
        )
        .await
        .unwrap();
    assert!(demoted.token_version_bumped);
    assert_eq!(demoted.user.token_version, 1);
    assert_eq!(demoted.user.role, UserRole::Standard);
}

#[tokio::test]
async fn test_delete_guarded_enforces_last_admin_and_cascades_all_user_data() {
    let pool = create_pool(":memory:", 2).unwrap();
    let user_repo = UserRepository::new(pool.clone());
    let lib_repo = LibraryRepository::new(pool.clone());
    let media_repo = MediaItemRepository::new(pool.clone());
    let playback_repo = PlaybackRepository::new(pool.clone());
    let fav_repo = FavoritesRepository::new(pool.clone());
    let playlist_repo = PlaylistRepository::new(pool.clone());
    let layout_repo = LayoutOverrideRepository::new(pool.clone());

    user_repo
        .create_strict(&sample_user("a1", "Admin", "hash_a1", UserRole::Admin))
        .await
        .unwrap();
    user_repo
        .create_strict(&sample_user("u1", "Alice", "hash_u1", UserRole::Standard))
        .await
        .unwrap();

    // Sole admin cannot be deleted
    assert!(matches!(
        user_repo.delete_guarded("a1").await,
        Err(UserMutationError::LastAdmin)
    ));

    // Seed media + playback + favorite + playlist + scoped layout for u1
    lib_repo
        .create(&Library {
            id: "movies".to_string(),
            name: "Movies".to_string(),
            path: PathBuf::from("/movies"),
            paths: vec![PathBuf::from("/movies")],
            media_type: MediaType::Movie,
            is_private: false,
            pin_hash: None,
            created_at: 100,
        })
        .await
        .unwrap();
    media_repo
        .upsert_batch(&[MediaItem {
            id: None,
            library_id: "movies".to_string(),
            item_type: MediaType::Movie,
            title: "Solaris".to_string(),
            original_title: None,
            release_year: Some(1972),
            added_at: 200,
            file_path: PathBuf::from("/movies/solaris.mkv"),
            file_name: "solaris.mkv".to_string(),
            file_size: 1024,
            technical: TechnicalInfo {
                duration_seconds: 3600,
                ..Default::default()
            },
            metadata: MediaMetadata::default(),
            locked_fields: Vec::new(),
        }])
        .await
        .unwrap();
    let item_id = media_repo.list_by_library("movies", 1, 0).await.unwrap()[0]
        .id
        .unwrap();

    playback_repo
        .upsert_state(&PlaybackState {
            user_id: "u1".to_string(),
            media_item_id: item_id,
            playback_position_seconds: 600,
            watch_state: WatchState::InProgress,
            last_watched_at: 500,
            play_count: 0,
        })
        .await
        .unwrap();
    fav_repo.add("u1", item_id, 500).await.unwrap();
    let pl = playlist_repo
        .create(
            "u1",
            &CreatePlaylistInput {
                name: "Alice Queue".to_string(),
                description: None,
                is_public: false,
            },
            500,
        )
        .await
        .unwrap();
    layout_repo
        .upsert(
            &ScreenId::Home,
            Some("u1"),
            TargetDevice::Web,
            &ScreenLayout {
                id: ScreenId::Home,
                title: "Home".to_string(),
                description: None,
                widgets: Vec::new(),
                resolved_scope: None,
            },
            500,
        )
        .await
        .unwrap();

    let deleted = user_repo.delete_guarded("u1").await.unwrap();
    assert_eq!(deleted.username, "Alice");
    assert!(user_repo.get_by_id("u1").await.unwrap().is_none());
    assert!(playback_repo.get_state("u1", item_id).await.unwrap().is_none());
    assert!(!fav_repo.is_favorite("u1", item_id).await.unwrap());
    assert!(playlist_repo.get_by_id(&pl.id).await.unwrap().is_none());
    assert!(layout_repo.list_all().await.unwrap().is_empty());
}
```

- [ ] **Step 2: Run storage tests to verify failure**

Run: `cargo test -p kadr-storage --test user_lifecycle_repo_test`
Expected: FAIL (`UserMutationError`, `UserUpdatePatch`, `create_strict`, `update_profile`, `delete_guarded` not yet defined).

- [ ] **Step 3: Add `018_user_lifecycle.sql`, register migration, and implement transactional `UserRepository` methods**

Create `crates/kadr-storage/src/migrations/018_user_lifecycle.sql`:

```sql
ALTER TABLE users ADD COLUMN avatar_color TEXT DEFAULT NULL;
ALTER TABLE users ADD COLUMN token_version INTEGER NOT NULL DEFAULT 0;
```

Register in `crates/kadr-storage/src/migrations.rs`:

```rust
        M::up(include_str!("migrations/017_playback_errors.sql")),
        M::up(include_str!("migrations/018_user_lifecycle.sql")),
```

Update `crates/kadr-storage/src/repos/user_repo.rs` to read/write `avatar_color` and `token_version` in `map_user_row` (`SELECT id, username, pin_hash, role, created_at, avatar_color, token_version FROM users` with `ORDER BY username COLLATE NOCASE ASC` in `list_all`), and implement `UserMutationError`, `UserUpdatePatch`, `UserUpdateOutcome`, `create_strict`, `update_profile`, and `delete_guarded`:

```rust
use crate::error::{Result, StorageError};
use deadpool_sqlite::Pool;
use kadr_core::models::{User, UserRole};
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
```

Inside `UserRepository`:
- Update `map_user_row`, `create`, `get_by_id`, `get_by_username`, and `list_all` to select and persist `avatar_color` and `token_version`.
- Implement `create_strict`: opens `c.transaction_with_behavior(TransactionBehavior::Immediate)`, rejects `u.role == UserRole::Admin && !u.has_pin()` with `AdminRequiresPin`, checks `SELECT 1 FROM users WHERE LOWER(username) = LOWER(?1)` returning `UsernameTaken(u.username)`, inserts the row, and commits.
- Implement `update_profile`: opens `TransactionBehavior::Immediate`, loads current row (`NotFound` if missing), computes `next_username`, `next_role`, `next_pin_hash`, and `next_avatar_color`, enforces `AdminRequiresPin`, `LastAdmin` (`SELECT COUNT(*) FROM users WHERE role = 'admin'`), and `UsernameTaken` (`SELECT 1 FROM users WHERE LOWER(username) = LOWER(?1) AND id != ?2`), sets `token_version_bumped = (next_role != current.role) || (next_pin_hash != current.pin_hash)`, increments `token_version` when `token_version_bumped`, updates the row, commits, and returns `UserUpdateOutcome`.
- Implement `delete_guarded`: opens `TransactionBehavior::Immediate`, loads target row (`NotFound` if missing), enforces `LastAdmin` when `target.role == UserRole::Admin`, deletes `WHERE id = ?1`, commits, and returns the deleted `User`.

Re-export `UserMutationError`, `UserUpdateOutcome`, and `UserUpdatePatch` from `crates/kadr-storage/src/repos/mod.rs`.

- [ ] **Step 4: Run `kadr-storage` tests to verify all pass**

Run: `cargo test -p kadr-storage`
Expected: PASS across `user_lifecycle_repo_test` and all existing storage test suites.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-storage/
git commit -m "feat(storage): add 018_user_lifecycle migration and transactional UserRepository guards"
```

---

### Task 3: `UserAuthTracker`, `JwtService` `token_version` Enforcement & Cache Eviction (`kadr-server`)

**Files:**
- Create: `crates/kadr-server/src/auth/tracker.rs`
- Modify: `crates/kadr-server/src/auth/mod.rs`
- Modify: `crates/kadr-server/src/auth/jwt.rs`
- Modify: `crates/kadr-server/src/layout/registry.rs`
- Modify: `crates/kadr-server/src/playback/session.rs`
- Modify: `crates/kadr-server/src/main.rs:280-465`
- Modify: `crates/kadr-server/tests/jwt_test.rs`

**Interfaces:**
- Consumes: `User`, `UserRole`, `AuthClaims` (`kadr_core::models`), `UserRepository` (`kadr_storage::repos`)
- Produces:
  - `UserAuthSnapshot { pub username: String, pub role: UserRole, pub token_version: u32 }`
  - `UserAuthTracker::new() -> Self`, `UserAuthTracker::seeded(users: &[User]) -> Self`, `seed_from_users(&self, users: &[User])`, `upsert(&self, user: &User)`, `revoke(&self, user_id: &str)`, `validate_or_hydrate(&self, claims: &AuthClaims, user_repo: Option<&UserRepository>) -> Result<AuthUser, &'static str>`
  - `LayoutRegistry::remove_user_overrides(&self, user_id: &str) -> usize`
  - `SessionRegistry::remove_by_user(&self, user_id: &str) -> usize`

- [ ] **Step 1: Write failing tests in `crates/kadr-server/tests/jwt_test.rs`**

Append tests to `crates/kadr-server/tests/jwt_test.rs` verifying:
1. Seeded `UserAuthTracker` rejects unknown user IDs, revoked user IDs, and stale `claims.token_version`, while returning live `username` and `role` when `token_version` matches.
2. Unseeded `UserAuthTracker` lazily hydrates from `UserRepository` when DB users exist, rejects stale `token_version`, and still allows synthetic tokens when `UserRepository` has `0` rows.
3. `LayoutRegistry::remove_user_overrides` removes all device overrides for a deleted user while preserving global overrides and other users' overrides, and `SessionRegistry::remove_by_user` purges only that user's playback sessions.

```rust
#[tokio::test]
async fn test_seeded_user_auth_tracker_revokes_stale_token_and_deleted_user() {
    use axum::{body::Body, http::{Request, StatusCode}, routing::get, Extension, Router};
    use kadr_core::models::{User, UserRole};
    use kadr_server::auth::{AuthUser, JwtService, UserAuthTracker};
    use tower::ServiceExt;

    let jwt = JwtService::new("secret-key-at-least-32-bytes-long!!", 3600);
    let mut alice = User {
        id: "u-alice".to_string(),
        username: "Alice".to_string(),
        pin_hash: "hash".to_string(),
        role: UserRole::Standard,
        created_at: 100,
        avatar_color: None,
        token_version: 0,
    };

    let tracker = UserAuthTracker::seeded(std::slice::from_ref(&alice));
    let token_v0 = jwt.generate_token(&alice).unwrap();

    let app = Router::new()
        .route("/whoami", get(|u: AuthUser| async move { format!("{}:{:?}", u.username, u.role) }))
        .layer(Extension(jwt.clone()))
        .layer(Extension(tracker.clone()));

    // Valid v0 token succeeds
    let res = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // Bump token_version to 1 (e.g. PIN rotated): old v0 token immediately 401s
    alice.token_version = 1;
    tracker.upsert(&alice);
    let res_stale = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v0))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_stale.status(), StatusCode::UNAUTHORIZED);

    // Fresh v1 token succeeds until user is revoked (deleted)
    let token_v1 = jwt.generate_token(&alice).unwrap();
    tracker.revoke("u-alice");
    let res_deleted = app
        .oneshot(
            Request::builder()
                .uri("/whoami")
                .header("authorization", format!("Bearer {}", token_v1))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(res_deleted.status(), StatusCode::UNAUTHORIZED);
}
```

- [ ] **Step 2: Run `jwt_test` to verify failure**

Run: `cargo test -p kadr-server --test jwt_test`
Expected: FAIL (`UserAuthTracker` not yet defined).

- [ ] **Step 3: Implement `UserAuthTracker`, `AuthUser` validation, `remove_user_overrides`, `remove_by_user`, and `main.rs` seeding**

1. Create `crates/kadr-server/src/auth/tracker.rs`:

```rust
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

    pub fn upsert(&self, user: &User) {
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
                        self.upsert(&db_user);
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
```

2. Export `pub mod tracker;` and `pub use tracker::{UserAuthSnapshot, UserAuthTracker};` in `crates/kadr-server/src/auth/mod.rs`.
3. In `crates/kadr-server/src/auth/jwt.rs`:
   - Ensure `JwtService::generate_token` sets `token_version: user.token_version`.
   - In `AuthUser::from_request_parts`, after `jwt_service.verify_token(&token)` succeeds with `claims`:
     ```rust
     if let Some(tracker) = parts.extensions.get::<crate::auth::UserAuthTracker>().cloned() {
         let repo = parts.extensions.get::<kadr_storage::repos::UserRepository>().cloned();
         match tracker.validate_or_hydrate(&claims, repo.as_ref()).await {
             Ok(auth_user) => Ok(auth_user),
             Err(msg) => Err((
                 StatusCode::UNAUTHORIZED,
                 Json(serde_json::json!({ "error": msg })),
             )
                 .into_response()),
         }
     } else {
         Ok(AuthUser {
             id: claims.sub,
             username: claims.username,
             role: claims.role,
         })
     }
     ```
4. Add `pub fn remove_user_overrides(&self, user_id: &str) -> usize` to `LayoutRegistry` (`crates/kadr-server/src/layout/registry.rs`) and `pub async fn remove_by_user(&self, user_id: &str) -> usize` to `SessionRegistry` (`crates/kadr-server/src/playback/session.rs`).
5. In `crates/kadr-server/src/main.rs`, right after the initial admin check (`user_repo.count()`), seed `let auth_tracker = kadr_server::auth::UserAuthTracker::seeded(&user_repo.list_all().await?);` and attach `.layer(axum::Extension(auth_tracker))` on `app`.

- [ ] **Step 4: Run server tests to verify all pass**

Run: `cargo test -p kadr-server --test jwt_test --test layout_registry_test --test playback_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-server/
git commit -m "feat(auth): add UserAuthTracker session revocation and user cache eviction"
```

---

### Task 4: User Lifecycle & PIN-less Auth REST Routes + E2E Suite (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/api/auth_routes.rs`
- Modify: `crates/kadr-server/src/api/user_routes.rs`
- Modify: `crates/kadr-server/src/api/mod.rs`
- Create: `crates/kadr-server/tests/e2e_user_lifecycle_test.rs`

**Interfaces:**
- Consumes: `UserRepository`, `UserMutationError`, `UserUpdatePatch` (`kadr_storage::repos`), `UserAuthTracker`, `JwtService`, `RateLimiter`, `LayoutRegistry`, `SessionRegistry`, `validate_avatar_color`, `validate_username`
- Produces HTTP endpoints:
  - `GET /api/v1/users/profiles` & `GET /api/v1/auth/profiles` $\to$ `ProfileCard[]` with live `has_pin` & `avatar_color`
  - `POST /api/v1/auth/pin` (`/auth/login`, `/auth/profile-pin`) $\to$ PIN-less `Standard` login (`pin` optional/`""`) + `Admin` PIN defense-in-depth
  - `GET /api/v1/auth/me` $\to$ `{ id, username, role, has_pin, avatar_color }`
  - `POST /api/v1/users` $\to$ optional `pin` for `Standard`, mandatory 4-digit `pin` for `Admin`, optional `avatar_color`, `409 USERNAME_TAKEN`
  - `PATCH /api/v1/users/me` $\to$ `{ profile, token, user }`
  - `PATCH /api/v1/users/{id}` $\to$ `{ profile, token?, user? }`
  - `DELETE /api/v1/users/{id}` $\to$ `{ deleted: true, id }`

- [ ] **Step 1: Write comprehensive failing E2E tests in `crates/kadr-server/tests/e2e_user_lifecycle_test.rs`**

Create `crates/kadr-server/tests/e2e_user_lifecycle_test.rs` exercising:
1. Admin creates a PIN-less `Standard` profile (`Kids`, `avatar_color: "#0ea5e9"`) $\to$ `201`, `has_pin: false`, `avatar_color: "#0EA5E9"`.
2. `GET /api/v1/users/profiles` returns `Kids` with `has_pin: false` and `Admin` with `has_pin: true`.
3. `POST /api/v1/auth/pin` with `{ "user_id": kids_id, "pin": "" }` (and `{ "user_id": kids_id }`) logs in `200 OK` without rate-limiter penalty; `GET /api/v1/auth/me` returns `has_pin: false` and `avatar_color: "#0EA5E9"`.
4. Creating an `Admin` without a PIN returns `400 ADMIN_REQUIRES_PIN`; creating duplicate `"kids"` returns `409 USERNAME_TAKEN`.
5. `Kids` sets a PIN via `PATCH /api/v1/users/me` (`new_pin: "2468"`, no `current_pin` needed when `!has_pin`): old `Kids` token immediately `401`s on `/api/v1/auth/me`, while the fresh `token` returned by `PATCH /api/v1/users/me` succeeds (`200 OK`).
6. `Kids` rotates PIN (`current_pin` wrong $\to$ `401 INVALID_CURRENT_PIN`; right `current_pin` + `clear_pin: true` $\to$ `200 OK`, `has_pin: false`); `Admin` attempting `clear_pin: true` on `/api/v1/users/me` returns `400 ADMIN_REQUIRES_PIN`.
7. `PATCH /api/v1/users/{id}`: sole `Admin` demoting self returns `409 LAST_ADMIN`; promoting PIN-less `Kids` to `Admin` without `pin` returns `400 ADMIN_REQUIRES_PIN`; promoting `Kids` with `pin: "9999"` succeeds (`200 OK`).
8. `DELETE /api/v1/users/{id}`: self-delete returns `409 CANNOT_DELETE_SELF`; after `Kids` saves a scoped layout override (`PUT /api/v1/screens/home?scope_user_id=me&target_device=web`) and starts a playback session, Admin deletes `Kids` $\to$ `200 OK`, `Kids`'s JWT immediately `401`s, `SessionRegistry` drops `Kids`'s session, and `LayoutRegistry` evicts `Kids`'s scoped override.

- [ ] **Step 2: Run E2E test to verify failure**

Run: `cargo test -p kadr-server --test e2e_user_lifecycle_test`
Expected: FAIL (`404` / `405` on `/api/v1/users/me` and `/api/v1/users/{id}`, PIN-less login rejected).

- [ ] **Step 3: Implement `auth_routes.rs`, `user_routes.rs`, and router wiring in `api/mod.rs`**

1. In `crates/kadr-server/src/api/auth_routes.rs`:
   - Make `PinAuthRequest.pin` `#[serde(default)] pub pin: String`.
   - Extend `AuthUserSummary` with `pub has_pin: bool` and `#[serde(default, skip_serializing_if = "Option::is_none")] pub avatar_color: Option<String>`.
   - Inject `OptionalExtension` / `Option<Extension<UserAuthTracker>>` (or `Extension<UserAuthTracker>` via router middleware):
     - When `!user.has_pin()`: if `user.role != UserRole::Standard`, return `401` `{ "error": "Administrator profiles require a PIN", "code": "ADMIN_PIN_REQUIRED" }`; otherwise leave `RateLimiter` state untouched (do NOT call `limiter.record_success(&client_ip)` so PIN-less logins cannot reset IP failure counters), `tracker.upsert(&user)`, mint token, and return `AuthResponse`.
     - When `user.has_pin()`: verify PIN as before, calling `tracker.upsert(&user)` on success.
   - Update `get_current_user` (`GET /api/v1/auth/me`) to load `user_repo.get_by_id(&auth_user.id)` and return `{ id, username, role, has_pin, avatar_color }` (falling back to `has_pin: true, avatar_color: None` if synthetic test user is not in DB).

2. In `crates/kadr-server/src/api/user_routes.rs`:
   - Add serde helper for optional-nullable `avatar_color` in `PATCH` bodies (annotate `avatar_color` on `UpdateMyProfileRequest` and `AdminUpdateUserRequest` with `#[serde(default, deserialize_with = "deserialize_optional_nullable_string")]` so omitted $\to$ `None`, `null`/`""` $\to$ `Some(None)`, `"#RRGGBB"` $\to$ `Some(Some(...))`):
     ```rust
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
     ```
   - Update `list_profiles` to map `has_pin: u.has_pin()` and `avatar_color: u.avatar_color`.
   - Update `CreateUserRequest` (`#[serde(default)] pub pin: Option<String>`, `#[serde(default)] pub avatar_color: Option<String>`) and `create_user` to validate username (`validate_username`), avatar color (`validate_avatar_color` when non-empty), optional PIN for `Standard` vs mandatory 4-digit PIN for `Admin`, call `user_repo.create_strict(&new_user)`, call `tracker.upsert(&new_user)`, and map `UserMutationError` (`UsernameTaken` $\to$ `409 USERNAME_TAKEN`, `AdminRequiresPin` $\to$ `400 ADMIN_REQUIRES_PIN`).
   - Implement `update_my_profile` (`PATCH /api/v1/users/me`):
     - Rejects `new_pin.is_some() && clear_pin` with `400 CONFLICTING_PIN_ACTION`.
     - Loads caller from `user_repo.get_by_id(&auth_user.id)` (`404 NOT_FOUND` if missing).
     - Validates `username` and `avatar_color` if provided.
     - If `new_pin.is_some()` or `clear_pin`:
       - If `clear_pin && current_user.role == UserRole::Admin`, return `400 ADMIN_REQUIRES_PIN`.
       - If `current_user.has_pin()`: check `limiter.check_attempt(&client_ip)` (`429`), require `current_pin` (`400 CURRENT_PIN_REQUIRED`), verify via `verify_pin` (`401 INVALID_CURRENT_PIN` + `limiter.record_failure` on mismatch; `limiter.record_success` on match).
       - Compute `pin_hash = Some("")` when `clear_pin`, or `Some(hash_pin(&pin)?)` (`400 INVALID_PIN` on invalid format).
     - Calls `user_repo.update_profile`, `tracker.upsert(&outcome.user)`, mints fresh `token = jwt_svc.generate_token(&outcome.user)`, and returns `200 OK` `{ profile, token, user }`.
   - Implement `update_user_by_admin` (`PATCH /api/v1/users/{id}`):
     - Rejects `pin.is_some() && clear_pin` (`400 CONFLICTING_PIN_ACTION`); validates non-4-digit `pin` (`400 INVALID_PIN`, so `pin: ""` never silently clears a PIN).
     - Calls `user_repo.update_profile(&id, patch)`, maps `NotFound` $\to$ `404`, `AdminRequiresPin` $\to$ `400`, `LastAdmin` $\to$ `409 LAST_ADMIN`, `UsernameTaken` $\to$ `409 USERNAME_TAKEN`.
     - Calls `tracker.upsert(&outcome.user)`; if `id == admin.0.id`, mints and includes `token` and `user` alongside `profile`.
   - Implement `delete_user_by_admin` (`DELETE /api/v1/users/{id}`):
     - If `id == admin.0.id`, returns `409 CANNOT_DELETE_SELF`.
     - Calls `user_repo.delete_guarded(&id)` (`404` or `409 LAST_ADMIN`).
     - Calls `tracker.revoke(&id)`, `layout_registry.remove_user_overrides(&id)`, and `session_registry.remove_by_user(&id).await`.
     - Returns `200 OK` `{ "deleted": true, "id": id }`.

3. In `crates/kadr-server/src/api/mod.rs`:
   - Instantiate `let auth_tracker = crate::auth::UserAuthTracker::new();` in `create_router_with_ingest` and inject it in the fallback extension middleware (`if req.extensions().get::<crate::auth::UserAuthTracker>().is_none() { req.extensions_mut().insert(default_auth_tracker); }`) so `main.rs`'s outer pre-seeded `UserAuthTracker` is preserved while test routers automatically get a shared tracker instance.
   - Register routes:
     ```rust
     .route("/api/v1/users", post(user_routes::create_user))
     .route("/api/v1/users/me", patch(user_routes::update_my_profile))
     .route(
         "/api/v1/users/{id}",
         patch(user_routes::update_user_by_admin).delete(user_routes::delete_user_by_admin),
     )
     ```

- [ ] **Step 4: Run server tests to verify all pass**

Run: `cargo test -p kadr-server --test e2e_user_lifecycle_test --test auth_routes_test --test jwt_test`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-server/
git commit -m "feat(server): add user lifecycle CRUD, self-service profile PATCH, and PIN-less Standard auth"
```

---

### Task 5: Frontend API Client, PIN-less `ProfileSelect` & Self-Service `ProfileSettingsModal` (`web/`)

**Files:**
- Create: `web/src/utils/avatarPalette.ts`
- Modify: `web/src/types/index.ts`
- Modify: `web/src/api/client.ts` & `web/src/api/client.test.ts`
- Modify: `web/src/components/auth/ProfileSelect.tsx` & `web/src/components/auth/ProfileSelect.test.tsx`
- Create: `web/src/components/auth/ProfileSettingsModal.tsx` & `web/src/components/auth/ProfileSettingsModal.test.tsx`
- Modify: `web/src/App.tsx` & `web/src/App.test.tsx`

**Interfaces:**
- Consumes: `/api/v1/users/profiles`, `/api/v1/auth/pin`, `/api/v1/auth/me`, `PATCH /api/v1/users/me`, `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, `DELETE /api/v1/users/{id}`
- Produces:
  - `AVATAR_PALETTE` (`web/src/utils/avatarPalette.ts`)
  - Extended `User { id, username, role, has_pin?: boolean, avatar_color?: string, created_at?: number }`
  - `CreateUserPayload`, `UpdateSelfProfilePayload`, `UpdateSelfProfileResponse`, `AdminUpdateUserPayload`, `AdminUpdateUserResponse`
  - `api.updateMyProfile(payload)`, `api.updateUser(id, payload)`, `api.deleteUser(id)`
  - `<ProfileSettingsModal user={currentUser} onClose={...} onUpdated={...} />`

- [ ] **Step 1: Write failing Vitest suites (`client.test.ts`, `ProfileSelect.test.tsx`, `ProfileSettingsModal.test.tsx`)**

1. Add tests to `web/src/api/client.test.ts` verifying `updateMyProfile` (`PATCH /api/v1/users/me`, updating `localStorage` `kadr_token` & `kadr_user`), `updateUser` (`PATCH /api/v1/users/{id}`, updating `localStorage` only when `res.token` is returned), `deleteUser` (`DELETE /api/v1/users/{id}`), and `loginWithPin` preserving `has_pin` and `avatar_color` from `res.user`.
2. Add tests to `web/src/components/auth/ProfileSelect.test.tsx` verifying:
   - Clicking a profile with `has_pin: false` calls `api.loginWithPin('', 'kids-1')` directly and invokes `onSuccess` without rendering `pin-keypad-container`.
   - Clicking a profile with `has_pin: true` (or `undefined`) opens `PinKeypad`.
   - Custom `avatar_color: '#E50914'` applies `backgroundColor` styling on the avatar badge.
3. Create `web/src/components/auth/ProfileSettingsModal.test.tsx` testing:
   - Renaming display name & picking/clearing an avatar color swatch calls `api.updateMyProfile` and `onUpdated`.
   - `Standard` user with PIN changing PIN requires both `current_pin` and `new_pin`; `Remove PIN` sends `{ current_pin, clear_pin: true }`.
   - `Admin` user does not see the `Remove PIN` option.

- [ ] **Step 2: Run Vitest on the new/updated test files to verify failure**

Run: `cd web && npx vitest run src/api/client.test.ts src/components/auth/ProfileSelect.test.tsx src/components/auth/ProfileSettingsModal.test.tsx`
Expected: FAIL (`ProfileSettingsModal` missing, `updateMyProfile`/`updateUser`/`deleteUser` missing, PIN-less click opens keypad).

- [ ] **Step 3: Implement `avatarPalette.ts`, `types/index.ts`, `api/client.ts`, `ProfileSelect.tsx`, `ProfileSettingsModal.tsx`, and `App.tsx` trigger**

1. Create `web/src/utils/avatarPalette.ts`:
   ```ts
   export const AVATAR_PALETTE = [
     { hex: '#E50914', label: 'Crimson' },
     { hex: '#F59E0B', label: 'Amber' },
     { hex: '#10B981', label: 'Emerald' },
     { hex: '#0EA5E9', label: 'Sky' },
     { hex: '#6366F1', label: 'Indigo' },
     { hex: '#EC4899', label: 'Rose' },
     { hex: '#8B5CF6', label: 'Violet' },
     { hex: '#14B8A6', label: 'Teal' },
   ] as const;
   ```
2. Update `web/src/types/index.ts`:
   ```ts
   export interface User {
     id: string;
     username: string;
     role: UserRole;
     has_pin?: boolean;
     avatar_color?: string;
     created_at?: number;
   }

   export interface CreateUserPayload {
     username: string;
     role: UserRole;
     pin?: string;
     avatar_color?: string;
   }

   export interface UpdateSelfProfilePayload {
     username?: string;
     avatar_color?: string | null;
     current_pin?: string;
     new_pin?: string;
     clear_pin?: boolean;
   }

   export interface UpdateSelfProfileResponse {
     profile: User;
     token: string;
     user: User;
   }

   export interface AdminUpdateUserPayload {
     username?: string;
     role?: UserRole;
     avatar_color?: string | null;
     pin?: string;
     clear_pin?: boolean;
   }

   export interface AdminUpdateUserResponse {
     profile: User;
     token?: string;
     user?: User;
   }
   ```
3. Update `web/src/api/client.ts`:
   - In `loginWithPin(pin: string, userId: string = 'admin')`: read `res.user` (`has_pin`, `avatar_color`) when building `user: User` before `this.setUser(user)`.
   - Add `updateMyProfile(payload: UpdateSelfProfilePayload): Promise<UpdateSelfProfileResponse>`: sends `PATCH /api/v1/users/me`, calls `this.setToken(res.token)` and `this.setUser(res.user)`, and returns `res`.
   - Add `updateUser(id: string, payload: AdminUpdateUserPayload): Promise<AdminUpdateUserResponse>`: sends `PATCH /api/v1/users/${encodeURIComponent(id)}`; if `res.token && res.user`, calls `this.setToken(res.token)` and `this.setUser(res.user)`.
   - Add `deleteUser(id: string): Promise<{ deleted: boolean; id: string }>`: sends `DELETE /api/v1/users/${encodeURIComponent(id)}`.
4. Update `web/src/components/auth/ProfileSelect.tsx`:
   - Add `signingInId` and `loginError` state.
   - When clicking a profile card: if `profile.has_pin === false`, call `api.loginWithPin('', profile.id)` directly and invoke `onSuccess(res.token, res.user)` (displaying `loginError` banner on failure); otherwise `setSelectedUser(profile)` to open `PinKeypad`.
   - Apply `style={profile.avatar_color ? { backgroundColor: profile.avatar_color } : undefined}` on the outer avatar frame (using `AVATAR_GRADIENTS` when unset) and render a subtle `No PIN` pill on PIN-less profiles.
5. Create `web/src/components/auth/ProfileSettingsModal.tsx` with Display Name input, `AVATAR_PALETTE` swatch selector + `"Default"` reset, PIN action radio/tabs (`Keep unchanged`, `Change 4-digit PIN` / `Set 4-digit PIN`, and `Remove PIN` when `user.role === 'standard' && user.has_pin !== false`), validation, and `api.updateMyProfile` submission.
6. Update `web/src/App.tsx`:
   - Add `isProfileSettingsOpen` state.
   - Convert the header active-user avatar chip into `<button type="button" onClick={() => setIsProfileSettingsOpen(true)} aria-label="Edit Profile" ...>` applying `currentUser.avatar_color` on the avatar circle when set, and suppress global `/` search hotkey when `isProfileSettingsOpen` is true.
   - Render `<ProfileSettingsModal>` when `isProfileSettingsOpen && currentUser`, updating `setCurrentUser(updated)` on save.

- [ ] **Step 4: Run Vitest suites to verify they pass**

Run: `cd web && npx vitest run src/api/client.test.ts src/components/auth/ProfileSelect.test.tsx src/components/auth/ProfileSettingsModal.test.tsx src/App.test.tsx`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add web/src/
git commit -m "feat(web): add PIN-less ProfileSelect login, custom avatar colors, and ProfileSettingsModal"
```

---

### Task 6: Modular Admin `UsersPanel`, Documentation & Full Verification (`web/`, `docs/`, `README.md`)

**Files:**
- Create: `web/src/components/admin/UsersPanel.tsx`
- Create: `web/src/components/admin/UsersPanel.test.tsx`
- Modify: `web/src/components/admin/AdminDashboard.tsx` & `web/src/components/admin/AdminDashboard.test.tsx`
- Modify: `web/src/App.tsx` (pass `onCurrentUserUpdated={setCurrentUser}` into `<AdminDashboard />`)
- Modify: `docs/CLIENT_GUIDE.md`
- Modify: `README.md`

**Interfaces:**
- Consumes: `api.createUser`, `api.updateUser`, `api.deleteUser`, `AVATAR_PALETTE`, `User`
- Produces: `<UsersPanel users={users} currentUser={currentUser} onUsersChanged={setUsers} onCurrentUserUpdated={onCurrentUserUpdated} onStatusMessage={showStatus} />`

- [ ] **Step 1: Write failing `UsersPanel.test.tsx`**

Create `web/src/components/admin/UsersPanel.test.tsx` covering:
1. Renders profile headings (`<h3>{u.username}</h3>`), `ADMIN`/`STANDARD` badges, `PIN` vs `No PIN` indicators, and `avatar_color` swatch styling.
2. Create User Modal: switching role to `Standard` allows unchecking `"Require 4-digit PIN"` and calls `api.createUser({ username: 'Kids', role: 'standard', pin: undefined, avatar_color: '#0EA5E9' })`; switching role to `Admin` locks `"Require 4-digit PIN"` ON.
3. Edit User Modal: promoting a PIN-less `Standard` user to `Admin` requires entering a 4-digit PIN and calls `api.updateUser`; sole `Admin` has Role selector disabled (`Last administrator`).
4. Delete User Confirmation: Delete button is disabled on `currentUser.id` and on the sole `Admin`; deleting another `Standard` user opens confirmation dialog and calls `api.deleteUser`.

- [ ] **Step 2: Run `UsersPanel.test.tsx` to verify failure**

Run: `cd web && npx vitest run src/components/admin/UsersPanel.test.tsx`
Expected: FAIL (`UsersPanel` does not exist yet).

- [ ] **Step 3: Implement `UsersPanel.tsx`, wire into `AdminDashboard.tsx` & `App.tsx`, and update docs**

1. Create `web/src/components/admin/UsersPanel.tsx` implementing the profile grid (`<h3>{u.username}</h3>` to preserve `AdminDashboard.test.tsx` heading queries), Create Profile Modal, Edit Profile Modal, and Delete Confirmation Dialog.
2. Replace the inline `activeTab === 'users'` markup and `isAddUserOpen` / `handleCreateUser` state in `web/src/components/admin/AdminDashboard.tsx` with `<UsersPanel />`, forwarding `onCurrentUserUpdated?: (user: User) => void` from `App.tsx`.
3. Update `docs/CLIENT_GUIDE.md` (§3.1–3.3) to document:
   - `has_pin: false` 1-click sign-in via `POST /api/v1/auth/pin` (`{ "user_id": "...", "pin": "" }`), noting `Admin` profiles always have `has_pin: true`.
   - `GET /api/v1/auth/me` returning `has_pin` and `avatar_color`.
   - `PATCH /api/v1/users/me` self-service payload, `current_pin` rules, and replacement `token` handling.
   - Admin endpoints `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, and `DELETE /api/v1/users/{id}` (`token_version` invalidation semantics).
4. Update `README.md` (`Authentication & Profiles` section) to list `PATCH /api/v1/users/me`, `PATCH /api/v1/users/:id`, `DELETE /api/v1/users/:id`, optional `Standard` PINs, and `#RRGGBB` avatar colors.

- [ ] **Step 4: Run full frontend + Rust workspace test, clippy, formatting, and production build checks**

Run:
```bash
(cd web && npm test -- --run && npm run build) && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```
Expected: 100% PASS with zero warnings or formatting diffs.

- [ ] **Step 5: Commit**

```bash
git add web/ docs/CLIENT_GUIDE.md README.md
git commit -m "feat(admin,docs): extract modular UsersPanel and document v0.5 Part 1 user lifecycle APIs"
```
