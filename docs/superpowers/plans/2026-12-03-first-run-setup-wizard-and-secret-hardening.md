# Zero-Default-Credential First-Run Setup Wizard & `jwt.secret` Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver `v0.5` Part 3 by removing the hardcoded `admin` / `1234` bootstrap account, adding `jwt.secret` `0600` file-mode hardening and optional fail-fast `KADR_ADMIN_PIN` / `KADR_ADMIN_USER` headless bootstrap, exposing race-free `POST /api/v1/setup` with persisted `server.name`, and building the 2-step Web `<SetupWizard />`.

**Architecture:** `UserRepository::bootstrap_initial_admin` uses a `TransactionBehavior::Immediate` SQLite transaction to atomically verify `SELECT COUNT(*) FROM users == 0`, insert the initial `Admin` user, and upsert `settings('server.name', ...)` without any new SQLite migration. `kadr-server` hardens `jwt.secret` via atomic `0600` temp-file creation and in-place permission repair on Unix, exposes `POST /api/v1/setup` returning `{ token, user, server_name }`, and hydrates/persists `server.name` across `main.rs` and `PUT /api/v1/system/config`. On the frontend, `App.tsx` inspects `/api/v1/discovery` (`setup_completed: false`), clears any stale `localStorage` credentials, and mounts a 2-step `<SetupWizard />` (Step 1: Server + Admin Profile; Step 2: Optional First Media Library via authenticated `<FolderPickerModal />`).

**Tech Stack:** Rust 2021 (`axum` 0.8, `rusqlite` 0.37, `deadpool-sqlite` 0.12, `rand`, `uuid`, `std::os::unix::fs`), React 19 + TypeScript + Tailwind CSS + Vitest + React Testing Library.

## Global Constraints

- **Zero New Dependencies & Zero Schema Migrations:** Do not add any Cargo crates or npm packages, and do not add a new SQLite migration (reuse existing `users` and `settings` tables); preserve static `musl` portability.
- **Zero Default Credentials in Binary:** Never seed a default `admin` / `1234` user on empty databases. When `users` count is `0` and `KADR_ADMIN_PIN` is unset, `GET /api/v1/discovery` must report `setup_completed: false`.
- **Fail-Fast Env Bootstrap:** If `KADR_ADMIN_PIN` is invalid or `KADR_ADMIN_USER` is set without `KADR_ADMIN_PIN` on an empty database, fail startup with a descriptive error rather than silently booting uninitialized; if `users` count is already `> 0`, ignore bootstrap env vars.
- **Permanent One-Shot Setup Lockout:** `POST /api/v1/setup` must reject requests with `409 Conflict` `{"error": "Initial server setup has already been completed", "code": "SETUP_ALREADY_COMPLETED"}` whenever `users` count is `> 0` — both as a fast pre-check before Argon2id hashing and inside `UserRepository::bootstrap_initial_admin`'s `IMMEDIATE` transaction.
- **Zero Unauthenticated Filesystem Exposure:** `/api/v1/system/fs` and `POST /api/v1/libraries` remain strictly `RequireAdmin`; Step 2 of `<SetupWizard />` uses the Admin JWT issued by Step 1.
- **`jwt.secret` `0600` File Mode on Unix:** Newly created `jwt.secret` files must be written via a `0600`-mode sibling temp file + `sync_all()` + `rename`, and pre-existing `jwt.secret` files with non-`0600` permissions on Unix must be tightened to `0600` on load.
- **Quality Gates:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cd web && npm test -- --run`, and `cd web && npm run build` must pass with zero warnings/errors.

---

## File Structure

- **Core Domain & Storage (`crates/kadr-core` & `crates/kadr-storage`)**
  - Modify: `crates/kadr-core/src/models.rs` — add `SERVER_NAME_SETTING_KEY` (`"server.name"`) and `validate_server_name(raw: &str) -> Result<String, String>`.
  - Modify: `crates/kadr-core/tests/models_test.rs` — unit tests for `validate_server_name`.
  - Modify: `crates/kadr-storage/src/repos/user_repo.rs` — add `UserMutationError::SetupAlreadyCompleted` and `UserRepository::bootstrap_initial_admin(&self, admin: &User, server_name: Option<&str>)`.
  - Modify: `crates/kadr-storage/tests/user_lifecycle_repo_test.rs` — integration tests for `bootstrap_initial_admin` (`SetupAlreadyCompleted`, atomic `server.name`, admin PIN/access invariants, concurrent race safety).
- **Server Secret Hardening, Startup Bootstrap & Setup API (`crates/kadr-server`)**
  - Create: `crates/kadr-server/src/auth/secret.rs` — `load_or_create_jwt_secret(secret_path: &Path) -> std::io::Result<String>`.
  - Create: `crates/kadr-server/src/auth/bootstrap.rs` — `maybe_bootstrap_env_admin(user_repo: &UserRepository, admin_user_env: Option<&str>, admin_pin_env: Option<&str>) -> Result<bool, String>`.
  - Modify: `crates/kadr-server/src/auth/mod.rs` — export `secret` and `bootstrap`.
  - Modify: `crates/kadr-server/src/main.rs` — hydrate `config.server.name` from `SettingsRepository`, replace hardcoded `admin`/`1234` seed with `maybe_bootstrap_env_admin`, and replace inline `jwt.secret` generation with `load_or_create_jwt_secret`.
  - Create: `crates/kadr-server/src/api/setup_routes.rs` — `POST /api/v1/setup` (`InitialSetupRequest`, `InitialSetupResponse`, `complete_initial_setup`).
  - Modify: `crates/kadr-server/src/api/config_routes.rs` — validate non-empty `payload.name` via `validate_server_name` and persist `SERVER_NAME_SETTING_KEY` in `SettingsRepository`.
  - Modify: `crates/kadr-server/src/api/user_routes.rs` — handle `UserMutationError::SetupAlreadyCompleted` in `map_user_mutation_error`.
  - Modify: `crates/kadr-server/src/api/mod.rs` — register `pub mod setup_routes;`, `.route("/api/v1/setup", post(setup_routes::complete_initial_setup))`, and `.layer(Extension(SettingsRepository::new(media_repo.pool().clone())))`.
  - Create: `crates/kadr-server/tests/secret_and_bootstrap_test.rs` & `crates/kadr-server/tests/e2e_setup_wizard_test.rs`.
- **Web Client & Documentation (`web/src` & `docs/`)**
  - Modify: `web/src/types/index.ts` & `web/src/api/client.ts` — `InitialSetupPayload`, `InitialSetupResponse`, `api.completeSetup`, and `describeApiError` codes (`SETUP_ALREADY_COMPLETED`, `INVALID_SERVER_NAME`).
  - Create: `web/src/components/auth/SetupWizard.tsx` — 2-step onboarding wizard (Server + Admin Profile -> Optional First Media Library with `<FolderPickerModal />`).
  - Modify: `web/src/components/auth/ProfileSelect.tsx` — remove hardcoded `DEFAULT_ADMIN`, add loading/error + Retry state and `onSetupRequired` trigger on empty `[]`.
  - Modify: `web/src/App.tsx` — check `api.getDiscoveryInfo()` on mount, clear stale JWT when `setup_completed === false`, and mount `<SetupWizard />`.
  - Create/Modify: `web/src/components/auth/SetupWizard.test.tsx`, `web/src/components/auth/ProfileSelect.test.tsx`, `web/src/App.test.tsx`, `web/src/api/client.test.ts`.
  - Modify: `docs/CLIENT_GUIDE.md` & `README.md`.

---

### Task 1: Core `validate_server_name` & Atomic `UserRepository::bootstrap_initial_admin` (`kadr-core` & `kadr-storage`)

**Files:**
- Modify: `crates/kadr-core/src/models.rs`
- Modify: `crates/kadr-core/tests/models_test.rs`
- Modify: `crates/kadr-storage/src/repos/user_repo.rs`
- Modify: `crates/kadr-server/src/api/user_routes.rs` (exhaustive `match` on `UserMutationError`)
- Modify: `crates/kadr-storage/tests/user_lifecycle_repo_test.rs`

**Interfaces:**
- Produces:
  - `kadr_core::models::SERVER_NAME_SETTING_KEY: &str = "server.name"`
  - `kadr_core::models::validate_server_name(raw: &str) -> Result<String, String>`
  - `kadr_storage::repos::user_repo::UserMutationError::SetupAlreadyCompleted`
  - `UserRepository::bootstrap_initial_admin(&self, admin: &User, server_name: Option<&str>) -> std::result::Result<(), UserMutationError>`

- [ ] **Step 1: Write failing tests in `crates/kadr-core/tests/models_test.rs` and `crates/kadr-storage/tests/user_lifecycle_repo_test.rs`**

1. Append to `crates/kadr-core/tests/models_test.rs`:
   ```rust
   #[test]
   fn test_validate_server_name() {
       use kadr_core::models::{validate_server_name, SERVER_NAME_SETTING_KEY};

       assert_eq!(SERVER_NAME_SETTING_KEY, "server.name");
       assert_eq!(
           validate_server_name("  Boody's Cinema 🎬  ").unwrap(),
           "Boody's Cinema 🎬"
       );
       assert!(validate_server_name("").is_err());
       assert!(validate_server_name("   ").is_err());
       assert!(validate_server_name("Bad\nName").is_err());
       assert!(validate_server_name("Bad\0Name").is_err());
       let eighty = "A".repeat(80);
       assert_eq!(validate_server_name(&eighty).unwrap(), eighty);
       let eighty_one = "A".repeat(81);
       assert!(validate_server_name(&eighty_one).is_err());
   }
   ```

2. Append to `crates/kadr-storage/tests/user_lifecycle_repo_test.rs`:
   ```rust
   #[tokio::test]
   async fn test_bootstrap_initial_admin_atomic_guard_and_server_name() {
       use kadr_core::models::{LibraryAccessMode, SERVER_NAME_SETTING_KEY};
       use kadr_storage::repos::SettingsRepository;

       let (_dir, pool) = setup_file_pool().await;
       let user_repo = UserRepository::new(pool.clone());
       let settings_repo = SettingsRepository::new(pool.clone());

       // Rejects PIN-less admin
       let mut bad_admin = sample_user("a-0", "admin", "", UserRole::Admin);
       assert!(matches!(
           user_repo.bootstrap_initial_admin(&bad_admin, None).await,
           Err(UserMutationError::AdminRequiresPin)
       ));

       // Rejects non-Admin or Selected access mode
       bad_admin.pin_hash = "$argon2id$hash".to_string();
       bad_admin.library_access_mode = LibraryAccessMode::Selected;
       assert!(matches!(
           user_repo.bootstrap_initial_admin(&bad_admin, None).await,
           Err(UserMutationError::AdminCannotBeRestricted)
       ));

       // First valid bootstrap succeeds and persists server.name atomically
       let admin = sample_user("admin-1", "Owner", "$argon2id$hash", UserRole::Admin);
       user_repo
           .bootstrap_initial_admin(&admin, Some("Living Room Cinema"))
           .await
           .expect("first bootstrap must succeed");

       assert_eq!(user_repo.count().await.unwrap(), 1);
       assert_eq!(
           settings_repo.get(SERVER_NAME_SETTING_KEY).await.unwrap().as_deref(),
           Some("Living Room Cinema")
       );

       // Second bootstrap fails with SetupAlreadyCompleted and leaves server.name & users untouched
       let second_admin = sample_user("admin-2", "Attacker", "$argon2id$other", UserRole::Admin);
       assert!(matches!(
           user_repo
               .bootstrap_initial_admin(&second_admin, Some("Hijacked Server"))
               .await,
           Err(UserMutationError::SetupAlreadyCompleted)
       ));
       assert_eq!(user_repo.count().await.unwrap(), 1);
       assert_eq!(
           settings_repo.get(SERVER_NAME_SETTING_KEY).await.unwrap().as_deref(),
           Some("Living Room Cinema")
       );
   }
   ```

- [ ] **Step 2: Run targeted tests to verify RED failure**

Run: `cargo test -p kadr-core --test models_test && cargo test -p kadr-storage --test user_lifecycle_repo_test`
Expected: FAIL to compile (`validate_server_name`, `SERVER_NAME_SETTING_KEY`, `SetupAlreadyCompleted`, and `bootstrap_initial_admin` not defined).

- [ ] **Step 3: Implement `validate_server_name` and `UserRepository::bootstrap_initial_admin`**

1. In `crates/kadr-core/src/models.rs` right after `validate_username`:
   ```rust
   pub const SERVER_NAME_SETTING_KEY: &str = "server.name";

   pub fn validate_server_name(raw: &str) -> Result<String, String> {
       let trimmed = raw.trim();
       if trimmed.is_empty() {
           return Err("Server name cannot be empty or whitespace only".to_string());
       }
       if trimmed.chars().count() > 80 {
           return Err("Server name cannot exceed 80 characters".to_string());
       }
       if trimmed.chars().any(|c| c.is_control()) {
           return Err("Server name cannot contain control characters".to_string());
       }
       Ok(trimmed.to_string())
   }
   ```

2. In `crates/kadr-storage/src/repos/user_repo.rs`:
   - Add `#[error("Initial server setup has already been completed")] SetupAlreadyCompleted,` to `UserMutationError`.
   - Implement `bootstrap_initial_admin`:
     ```rust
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
     ```
   - In `crates/kadr-server/src/api/user_routes.rs` (`map_user_mutation_error`), add the `UserMutationError::SetupAlreadyCompleted` arm mapping to `StatusCode::CONFLICT` with `"code": "SETUP_ALREADY_COMPLETED"`.

- [ ] **Step 4: Run tests & workspace clippy**

Run: `cargo test -p kadr-core --test models_test && cargo test -p kadr-storage --test user_lifecycle_repo_test && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-core crates/kadr-storage crates/kadr-server/src/api/user_routes.rs
git commit -m "feat(storage): add validate_server_name and atomic bootstrap_initial_admin"
```

---

### Task 2: `jwt.secret` `0600` File Mode Hardening & Zero-Default-Credential Startup Bootstrap (`kadr-server`)

**Files:**
- Create: `crates/kadr-server/src/auth/secret.rs`
- Create: `crates/kadr-server/src/auth/bootstrap.rs`
- Modify: `crates/kadr-server/src/auth/mod.rs`
- Modify: `crates/kadr-server/src/main.rs:133-330`
- Create: `crates/kadr-server/tests/secret_and_bootstrap_test.rs`

**Interfaces:**
- Consumes: `UserRepository::bootstrap_initial_admin`, `validate_server_name`, `SERVER_NAME_SETTING_KEY` from Task 1.
- Produces:
  - `kadr_server::auth::secret::load_or_create_jwt_secret(secret_path: &Path) -> std::io::Result<String>`
  - `kadr_server::auth::bootstrap::maybe_bootstrap_env_admin(user_repo: &UserRepository, admin_user_env: Option<&str>, admin_pin_env: Option<&str>) -> Result<bool, String>`

- [ ] **Step 1: Write failing tests in `crates/kadr-server/tests/secret_and_bootstrap_test.rs`**

Create `crates/kadr-server/tests/secret_and_bootstrap_test.rs` testing:
1. `test_load_or_create_jwt_secret_creates_0600_and_repairs_permissive_mode`:
   - Missing `jwt.secret` -> generates 64-char alphanumeric secret, persists to disk, and on `#[cfg(unix)]` has `(metadata.permissions().mode() & 0o777) == 0o600` (and zero leftover `.jwt.secret.tmp.*` files).
   - Subsequent call returns the exact same secret; if permissions are loosened to `0o644` on `#[cfg(unix)]`, `load_or_create_jwt_secret` tightens them back to `0o600` while preserving the existing secret!
   - Whitespace-only `jwt.secret` is replaced atomically with a fresh 64-char `0o600` secret.
2. `test_maybe_bootstrap_env_admin_zero_defaults_and_fail_fast_validation`:
   - Empty DB + `(None, None)` -> returns `Ok(false)`, `user_repo.count() == 0` (zero default `admin`/`1234` seeded!).
   - Empty DB + `(Some("admin"), None)` -> returns `Err(...)` (`KADR_ADMIN_USER` set without `KADR_ADMIN_PIN`), `user_repo.count() == 0`.
   - Empty DB + `(None, Some("12ab"))` -> returns `Err(...)` (invalid PIN), `user_repo.count() == 0`.
   - Empty DB + `(Some("  Captain  "), Some("9876"))` -> returns `Ok(true)`, seeds `"Captain"` (`Admin`, `verify_pin("9876", &u.pin_hash)` is `true`).
   - Non-empty DB (`count == 1`) + `(Some("Other"), Some("not-even-valid"))` -> returns `Ok(false)` (env vars ignored once setup is already completed!).

- [ ] **Step 2: Run `cargo test -p kadr-server --test secret_and_bootstrap_test` to verify RED failure**

Run: `cargo test -p kadr-server --test secret_and_bootstrap_test`
Expected: FAIL to compile (`kadr_server::auth::secret` and `kadr_server::auth::bootstrap` do not exist yet).

- [ ] **Step 3: Implement `secret.rs`, `bootstrap.rs`, and wire `main.rs`**

1. Create `crates/kadr-server/src/auth/secret.rs`:
   - Implement `load_or_create_jwt_secret(secret_path: &Path) -> std::io::Result<String>` using `OpenOptionsExt::mode(0o600)` + `create_new(true)` on `<parent>/.jwt.secret.tmp.<uuid>`, `write_all` + `sync_all`, and `std::fs::rename(&tmp_path, secret_path)` (removing `tmp_path` on error), plus `PermissionsExt::from_mode(0o600)` repair when an existing non-empty `secret_path` has `(mode & 0o777) != 0o600` on `#[cfg(unix)]`.
2. Create `crates/kadr-server/src/auth/bootstrap.rs`:
   - Implement `maybe_bootstrap_env_admin(user_repo: &UserRepository, admin_user_env: Option<&str>, admin_pin_env: Option<&str>) -> Result<bool, String>` per Spec §2.4.
3. Export `pub mod bootstrap;` and `pub mod secret;` (and `pub use bootstrap::maybe_bootstrap_env_admin; pub use secret::load_or_create_jwt_secret;`) in `crates/kadr-server/src/auth/mod.rs`.
4. Update `crates/kadr-server/src/main.rs`:
   - Right after `let settings_repo = SettingsRepository::new(pool.clone());`, hydrate `config.server.name`:
     ```rust
     if let Ok(Some(saved_name)) = settings_repo.get(kadr_core::models::SERVER_NAME_SETTING_KEY).await {
         if let Ok(clean_name) = kadr_core::models::validate_server_name(&saved_name) {
             config.server.name = clean_name;
         }
     }
     ```
   - Replace lines 261–286 (the hardcoded `admin` / `"1234"` seed) with:
     ```rust
     let env_admin_user = std::env::var("KADR_ADMIN_USER").ok();
     let env_admin_pin = std::env::var("KADR_ADMIN_PIN").ok();
     kadr_server::auth::maybe_bootstrap_env_admin(
         &user_repo,
         env_admin_user.as_deref(),
         env_admin_pin.as_deref(),
     )
     .await
     .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
     ```
   - Replace lines 290–326 (`jwt.secret` inline read/write) with `kadr_server::auth::load_or_create_jwt_secret(&jwt_secret_path)` (falling back to a random 64-char in-memory secret with `warn!` only if `load_or_create_jwt_secret` returns `Err`).

- [ ] **Step 4: Run tests & workspace clippy**

Run: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test -p kadr-server --test secret_and_bootstrap_test`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-server
git commit -m "feat(server): harden jwt.secret to 0600 and remove default admin/1234 seed"
```

---

### Task 3: `POST /api/v1/setup` Endpoint & Persisted `server.name` in `config_routes` (`kadr-server`)

**Files:**
- Create: `crates/kadr-server/src/api/setup_routes.rs`
- Modify: `crates/kadr-server/src/api/config_routes.rs`
- Modify: `crates/kadr-server/src/api/mod.rs`
- Create: `crates/kadr-server/tests/e2e_setup_wizard_test.rs`

**Interfaces:**
- Consumes: `UserRepository::bootstrap_initial_admin`, `validate_server_name`, `SERVER_NAME_SETTING_KEY`, `AuthUserSummary`, `UserAuthTracker`, `JwtService`, `SettingsRepository`.
- Produces:
  - `POST /api/v1/setup`:
    - Request: `{ username: String, pin: String, avatar_color?: Option<String>, server_name?: Option<String> }`
    - Response `201 Created`: `{ token: String, user: AuthUserSummary, server_name: String }`
    - Rejections: `409 SETUP_ALREADY_COMPLETED`, `400 INVALID_USERNAME`, `400 INVALID_PIN`, `400 INVALID_AVATAR_COLOR`, `400 INVALID_SERVER_NAME`.
  - `PUT /api/v1/system/config`: validates non-empty `name` (`400 INVALID_SERVER_NAME`) and persists `SERVER_NAME_SETTING_KEY` into `SettingsRepository` alongside `RwLock<AppConfig>.server.name`.

- [ ] **Step 1: Write failing E2E tests in `crates/kadr-server/tests/e2e_setup_wizard_test.rs`**

Create `crates/kadr-server/tests/e2e_setup_wizard_test.rs` covering:
1. `test_e2e_first_run_setup_wizard_and_step2_library_creation`:
   - Build router with `UserAuthTracker::seeded(&[])` (matching `main.rs` on empty DB).
   - Verify `GET /api/v1/discovery` returns `setup_completed == false` and `name == "Kadr Media Server"`.
   - Verify `GET /api/v1/users/profiles` returns `[]`.
   - Verify presenting a stale JWT (signed with the same `JwtService` secret for a deleted/previous DB user) to `GET /api/v1/libraries` returns `401 Unauthorized`.
   - Verify unauthenticated `GET /api/v1/system/fs` and `POST /api/v1/libraries` return `401 Unauthorized` while `setup_completed == false` (no unauthenticated filesystem leak!).
   - Verify validation errors on `POST /api/v1/setup`: empty username (`400 INVALID_USERNAME`), 3-digit PIN (`400 INVALID_PIN`), bad hex color (`400 INVALID_AVATAR_COLOR`), >80-char server name (`400 INVALID_SERVER_NAME`).
   - Call `POST /api/v1/setup` with `{"username": "Boody", "pin": "4826", "avatar_color": "#e50914", "server_name": "Boody's Home Theater"}` -> returns `201 Created` with `token`, `user` (`role == "admin"`, `has_pin == true`, `avatar_color == "#E50914"`, `library_access_mode == "all"`), and `server_name == "Boody's Home Theater"`.
   - Verify `SettingsRepository::get("server.name")` in SQLite equals `Some("Boody's Home Theater")` AND `GET /api/v1/discovery` now returns `setup_completed == true` and `name == "Boody's Home Theater"`.
   - Verify a second `POST /api/v1/setup` immediately returns `409 Conflict` with `code == "SETUP_ALREADY_COMPLETED"`.
   - Verify Step 2 of the wizard works with the returned `token`: `GET /api/v1/system/fs` (`200 OK`) and `POST /api/v1/libraries` (`201 Created`).
2. `test_put_system_config_persists_server_name_to_settings_repo_and_validates`:
   - `PUT /api/v1/system/config` with `{"name": "Updated Cinema"}` updates both `GET /api/v1/discovery` (`name == "Updated Cinema"`) AND `SettingsRepository::get("server.name") == Some("Updated Cinema")`.
   - `PUT /api/v1/system/config` with `{"name": "Bad\nName"}` returns `400` with `code == "INVALID_SERVER_NAME"`.

- [ ] **Step 2: Run `cargo test -p kadr-server --test e2e_setup_wizard_test` to verify RED failure**

Run: `cargo test -p kadr-server --test e2e_setup_wizard_test`
Expected: FAIL (`POST /api/v1/setup` returns `404`/`405`, `SettingsRepository` not updated by `PUT /api/v1/system/config`).

- [ ] **Step 3: Implement `setup_routes.rs`, update `config_routes.rs`, and wire `api/mod.rs`**

1. Create `crates/kadr-server/src/api/setup_routes.rs` implementing `complete_initial_setup` per Spec §2.5:
   - Fast pre-check: `if user_repo.count().await.map_err(...)? > 0` -> return `409` `{"error": "Initial server setup has already been completed", "code": "SETUP_ALREADY_COMPLETED"}` before running Argon2id `hash_pin`.
   - Validate `username`, `pin`, optional `avatar_color`, and optional `server_name`.
   - Hash PIN, build `admin: User`, and call `user_repo.bootstrap_initial_admin(&admin, clean_server_name.as_deref()).await` (mapping `SetupAlreadyCompleted` -> `409 SETUP_ALREADY_COMPLETED`).
   - Update `config.write().await.server.name` when `clean_server_name` is `Some`, call `tracker.seed_from_users(&[admin.clone()])` when `tracker` extension is present, sign JWT via `jwt_svc.generate_token(&admin)`, and return `201 Created` `Json(InitialSetupResponse { token, user: AuthUserSummary::from_user(&admin), server_name })`.
2. Update `crates/kadr-server/src/api/config_routes.rs`:
   - Accept `settings_repo: Option<Extension<kadr_storage::repos::SettingsRepository>>` on `update_config` and return `Result<(StatusCode, Json<SystemConfigResponse>), (StatusCode, Json<serde_json::Value>)>` (or `Response`).
   - When `payload.name` is `Some(raw)` and `!raw.trim().is_empty()`, validate via `validate_server_name(&raw)` (`400` `{"error": msg, "code": "INVALID_SERVER_NAME"}`), persist `settings_repo.set(SERVER_NAME_SETTING_KEY, &clean_name).await` (`500` on error), and update `cfg.server.name = clean_name`.
3. Update `crates/kadr-server/src/api/mod.rs`:
   - Add `pub mod setup_routes;`.
   - Instantiate `let settings_repo = kadr_storage::repos::SettingsRepository::new(media_repo.pool().clone());`, register `.route("/api/v1/setup", post(setup_routes::complete_initial_setup))`, and mount `.layer(Extension(settings_repo))`.

- [ ] **Step 4: Run server tests & clippy**

Run: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: PASS across all workspace crates and E2E suites.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-server
git commit -m "feat(server): add POST /api/v1/setup endpoint and persist server.name in settings"
```

---

### Task 4: 2-Step Web `<SetupWizard />`, `ProfileSelect` Cleanup, Stale-Session Recovery & Documentation (`web/src` & `docs/`)

**Files:**
- Modify: `web/src/types/index.ts`
- Modify: `web/src/api/client.ts`
- Create: `web/src/components/auth/SetupWizard.tsx`
- Modify: `web/src/components/auth/ProfileSelect.tsx`
- Modify: `web/src/App.tsx`
- Create: `web/src/components/auth/SetupWizard.test.tsx`
- Modify: `web/src/components/auth/ProfileSelect.test.tsx`
- Modify: `web/src/App.test.tsx`
- Modify: `web/src/api/client.test.ts`
- Modify: `docs/CLIENT_GUIDE.md` & `README.md`

**Interfaces:**
- Consumes: `GET /api/v1/discovery`, `POST /api/v1/setup`, `GET /api/v1/system/fs`, `POST /api/v1/libraries` from Tasks 1–3.
- Produces:
  - `InitialSetupPayload` & `InitialSetupResponse` in `web/src/types/index.ts`
  - `api.completeSetup(payload: InitialSetupPayload): Promise<InitialSetupResponse>` in `web/src/api/client.ts`
  - `<SetupWizard initialServerName={...} onComplete={(token, user) => void} onAlreadyConfigured={() => void} />` in `web/src/components/auth/SetupWizard.tsx`

- [ ] **Step 1: Write failing Vitest tests in `client.test.ts`, `SetupWizard.test.tsx`, `ProfileSelect.test.tsx`, and `App.test.tsx`**

1. `web/src/api/client.test.ts`:
   - `completeSetup` sends `POST /api/v1/setup`, stores `res.token` and `res.user` via `setToken`/`setUser`, and returns `InitialSetupResponse`.
   - `describeApiError` maps `SETUP_ALREADY_COMPLETED` and `INVALID_SERVER_NAME` to clear messages.
2. `web/src/components/auth/SetupWizard.test.tsx`:
   - Renders Step 1 with pre-filled `initialServerName`; validates empty server name, empty username, non-4-digit PIN, and mismatched Confirm PIN before calling `api.completeSetup`.
   - Submitting valid Step 1 calls `api.completeSetup({ server_name, username, pin, avatar_color })` and advances to Step 2 (`First Media Library`).
   - On Step 2:
     - Clicking **Skip for now** calls `onComplete(token, user)` without calling `api.createLibrary`.
     - Clicking **Browse Server Folders** opens `<FolderPickerModal />`, adds the selected folder path, and clicking **Create Library & Launch Kadr** calls `api.createLibrary({ name, paths, media_type, is_private, pin })` and then `onComplete(token, user)`.
   - If `api.completeSetup` rejects with `SETUP_ALREADY_COMPLETED` (`409`), invokes `onAlreadyConfigured()`.
3. `web/src/components/auth/ProfileSelect.test.tsx`:
   - Replace the legacy `'falls back to seeded admin account if api.getProfiles fails'` test with verifying that a failed `api.getProfiles()` renders an error alert + **Retry** button (no ghost `'admin'` card) and clicking **Retry** reloads profiles cleanly.
   - Add test verifying `api.getProfiles()` returning `[]` invokes `onSetupRequired()`.
4. `web/src/App.test.tsx`:
   - When `api.getDiscoveryInfo()` resolves `{ setup_completed: false, name: 'Fresh Kadr', ... }` even with a stale `localStorage` user/token present, `App` clears the stale credentials, renders `<SetupWizard />`, and transitions into the authenticated Home view once setup completes!

- [ ] **Step 2: Run Vitest on the targeted suites to verify RED failure**

Run: `cd web && npx vitest run src/api/client.test.ts src/components/auth/SetupWizard.test.tsx src/components/auth/ProfileSelect.test.tsx src/App.test.tsx`
Expected: FAIL (`SetupWizard.tsx` and `api.completeSetup` do not exist yet).

- [ ] **Step 3: Implement `SetupWizard.tsx`, `ProfileSelect.tsx`, `App.tsx`, `client.ts`, and documentation updates**

1. `web/src/types/index.ts` & `web/src/api/client.ts`:
   - Add `InitialSetupPayload` and `InitialSetupResponse`.
   - Implement `completeSetup(payload: InitialSetupPayload): Promise<InitialSetupResponse>` calling `POST /api/v1/setup` and persisting `this.setToken(res.token)` + `this.setUser(res.user)`.
   - Map `SETUP_ALREADY_COMPLETED` (`"Initial setup has already been completed. Please sign in with an existing profile."`) and `INVALID_SERVER_NAME` (`"Please enter a valid server name (1–80 characters)."`).
2. `web/src/components/auth/SetupWizard.tsx`:
   - Build a clean, accessible, responsive 2-step wizard using Kadr's Tailwind theme tokens (`bg-canvas`, `bg-panel`, `border-border-subtle`, `bg-cta`, `focus-visible:ring-highlight`), `AVATAR_PALETTE` color swatches, numeric 4-digit PIN + Confirm PIN fields, and `<FolderPickerModal />` in Step 2 (supporting multi-folder list + remove chip + Private Library toggle & 4-digit PIN + **Skip for now**).
3. `web/src/components/auth/ProfileSelect.tsx`:
   - Remove `DEFAULT_ADMIN`; add `isLoading` + `loadError` + **Retry** button, and call `onSetupRequired?.()` when `fetched.length === 0`.
4. `web/src/App.tsx`:
   - On mount, inspect `api.getDiscoveryInfo?.()` (handling unconfigured test spies returning `undefined` gracefully): when `res && res.setup_completed === false`, clear stale tokens (`api.clearToken()`, `api.clearUnlockedTokens()`, `setCurrentUser(null)`), capture `res.name`, and set `isSetupRequired(true)`.
   - Render `<SetupWizard />` when `isSetupRequired` is `true`, and pass `onSetupRequired={() => setIsSetupRequired(true)}` to `<ProfileSelect />`.
5. `docs/CLIENT_GUIDE.md` & `README.md`:
   - Document `POST /api/v1/setup`, `setup_completed: false` first-run onboarding flow, `KADR_ADMIN_PIN` / `KADR_ADMIN_USER` headless/Docker bootstrap variables, persisted `server.name`, and `jwt.secret` `0600` file permissions (removing all outdated claims that Kadr seeds `admin` / `1234` by default).

- [ ] **Step 4: Run full frontend & backend verification gates**

Run:
```bash
(cd web && npm test -- --run && npm run build) && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```
Expected: All Vitest suites, TypeScript + Vite production build, `cargo fmt`, `cargo clippy`, and all Rust workspace tests pass with exit code `0`.

- [ ] **Step 5: Commit**

```bash
git add web docs README.md
git commit -m "feat(web,docs): add 2-step first-run SetupWizard and document v0.5 onboarding"
```
