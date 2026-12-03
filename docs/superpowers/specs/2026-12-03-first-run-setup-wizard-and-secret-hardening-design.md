# Zero-Default-Credential First-Run Setup Wizard & `jwt.secret` Hardening Design (`v0.5` Part 3)

**Date:** 2026-12-03  
**Status:** Approved

---

## 1. Overview & Goals

Deliver Part 3 (final part) of the **`v0.5` Household Multi-Tenancy, Library RBAC & First-Run Onboarding** milestone by eliminating the hardcoded `admin` / `1234` bootstrap account, introducing an atomic first-run onboarding API (`POST /api/v1/setup`) and 2-step Web `<SetupWizard />`, persisting custom server names across restarts, and hardening `jwt.secret` file permissions to `0600`:

1. **Part 1 (shipped):** User Profile Lifecycle (`POST` / `PATCH` / `DELETE`), Optional PIN-less `Standard` Profiles, Self-Service Profile Settings (`PATCH /api/v1/users/me`), `#RRGGBB` Avatar Colors, and Instant `token_version` Session Revocation.
2. **Part 2 (shipped):** Per-User Library Access Control (`library_access_mode` + `user_library_access` allowlists), Fail-Closed SQL `LibraryAccessEnvelope`, In-Memory `UserAuthTracker` Policy Caching, and Media Endpoint Auth Hardening.
3. **Part 3 (this spec):** Zero-Default-Credential First-Run Startup, Optional Headless/Docker Bootstrap Env Vars (`KADR_ADMIN_PIN` / `KADR_ADMIN_USER`), Atomic `POST /api/v1/setup` + Persisted `server.name`, `jwt.secret` `0600` File Mode Hardening, and 2-Step Web `<SetupWizard />`.

### 1.1 Primary Goals

- **Zero Default Credentials in Binary:** Remove the automatic `admin` / `1234` user creation on empty databases in `main.rs`. When `users` count is `0` and no bootstrap env var is provided, `GET /api/v1/discovery` reports `setup_completed: false` and no default login exists on the LAN.
- **Optional Fail-Fast Headless / Docker Bootstrap:** When `users` count is `0` and `KADR_ADMIN_PIN` is set in the environment, validate `KADR_ADMIN_PIN` (4 ASCII digits) and optional `KADR_ADMIN_USER` (default `"admin"`, 1–64 chars, no control chars) and seed that initial `Admin` user; if `KADR_ADMIN_PIN` is set to an invalid value, fail server startup with a descriptive error rather than silently booting uninitialized.
- **Race-Free One-Shot `POST /api/v1/setup`:** Atomically verify `SELECT COUNT(*) FROM users == 0` inside a `TransactionBehavior::Immediate` SQLite transaction (`409 SETUP_ALREADY_COMPLETED` once any user exists), create the initial `Admin` user, optionally persist `server.name` into `settings`, register the user in `UserAuthTracker`, and return `201 Created` with `{ token, user, server_name }`.
- **Persisted Server Name Across Restarts:** Store custom server names in SQLite `settings` (`key = "server.name"`) from both `POST /api/v1/setup` and `PUT /api/v1/system/config`, and hydrate `config.server.name` on startup in `main.rs` so `GET /api/v1/discovery` and `GET /api/v1/system/config` preserve renames across restarts without editing `kadr.toml`.
- **`jwt.secret` `0600` File Mode Hardening:** Atomically create new `jwt.secret` files with mode `0600` on Unix (`OpenOptionsExt::mode(0o600)` + temp-file `sync_all()` + `rename`) so the secret is never world-readable even briefly, and automatically tighten permissions to `0600` on pre-existing `jwt.secret` files on startup.
- **2-Step Web `<SetupWizard />` & Phantom Profile Removal:**
  - **Step 1:** Server Name + Administrator Profile (username, `#RRGGBB` avatar color, 4-digit PIN + confirmation) via `POST /api/v1/setup`, storing the returned Admin JWT immediately.
  - **Step 2:** Optional First Media Library (name, media type, multi-folder picker via the already-authenticated `RequireAdmin` `<FolderPickerModal />`, optional Private Library PIN, or **"Skip for now"**).
  - Remove the legacy hardcoded `DEFAULT_ADMIN` (`id: 'admin-1'`) fallback from `ProfileSelect.tsx`, replacing it with honest loading/error + **Retry** states and automatic transition to `<SetupWizard />` if `/api/v1/users/profiles` returns `[]`.

### 1.2 Architectural Invariants Preserved

- **Zero New Dependencies & Zero Schema Migrations:** Uses existing Rust stdlib (`std::os::unix::fs::{OpenOptionsExt, PermissionsExt}`) and existing SQLite `users` + `settings` tables; static `musl` portability preserved.
- **Zero Unauthenticated Filesystem Exposure:** `/api/v1/system/fs` and `POST /api/v1/libraries` remain strictly `RequireAdmin`; Step 2 of `<SetupWizard />` authenticates with the real Admin JWT issued at the end of Step 1.
- **Permanent Post-Setup Lockout:** Once `users` count is `>= 1` (whether via `POST /api/v1/setup`, `KADR_ADMIN_PIN`, or an upgraded pre-existing database), `POST /api/v1/setup` permanently returns `409 Conflict` (`SETUP_ALREADY_COMPLETED`). Because `UserRepository::delete_guarded` already forbids deleting the last remaining `Admin`, a configured server cannot regress back into setup mode during normal operation.

---

## 2. Backend Architecture (`crates/kadr-storage` & `crates/kadr-server`)

### 2.1 `UserRepository::bootstrap_initial_admin` (`crates/kadr-storage/src/repos/user_repo.rs`)

Extend `UserMutationError`:

```rust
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
```

Add `bootstrap_initial_admin(&self, admin: &User, server_name: Option<&str>) -> std::result::Result<(), UserMutationError>`:

1. Acquire connection and open `TransactionBehavior::Immediate` (serializing concurrent writers at SQLite lock acquisition).
2. Query `SELECT COUNT(*) FROM users`: if `count > 0`, abort immediately with `Err(UserMutationError::SetupAlreadyCompleted)`.
3. Enforce `admin.role == UserRole::Admin` and `admin.has_pin()` (`Err(UserMutationError::AdminRequiresPin)` if empty) and `admin.library_access_mode == LibraryAccessMode::All && admin.allowed_library_ids.is_empty()` (`Err(UserMutationError::AdminCannotBeRestricted)` otherwise).
4. Insert `admin` into `users` (`role = 'admin'`, `library_access_mode = 'all'`).
5. If `server_name` is `Some(name)` (non-empty), execute:
   ```sql
   INSERT INTO settings (key, value) VALUES ('server.name', ?1)
   ON CONFLICT(key) DO UPDATE SET value = excluded.value
   ```
6. Commit transaction.

### 2.2 Server Name Validation & Persistence (`crates/kadr-core` / `crates/kadr-server`)

1. Add `pub const SERVER_NAME_SETTING_KEY: &str = "server.name";` and `validate_server_name(raw: &str) -> Result<String, String>` in `crates/kadr-core/src/models.rs`:
   - Trim leading/trailing whitespace.
   - Reject empty strings (`"Server name cannot be empty"`), strings `> 80` characters (`"Server name cannot exceed 80 characters"`), and control characters (`c.is_control()` -> `"Server name cannot contain control characters"`).
2. **Startup Hydration (`crates/kadr-server/src/main.rs`):**
   - After `SettingsRepository::new(pool.clone())`, read `settings_repo.get(SERVER_NAME_SETTING_KEY).await`: if `Ok(Some(saved_name))` passes `validate_server_name(&saved_name)`, set `config.server.name = clean_name` before constructing `shared_config`.
3. **Runtime Admin Config Updates (`crates/kadr-server/src/api/config_routes.rs`):**
   - Inject `settings_repo: Option<Extension<SettingsRepository>>` (and mount `Extension(SettingsRepository::new(media_repo.pool().clone()))` in `crates/kadr-server/src/api/mod.rs`).
   - In `PUT /api/v1/system/config`, when `payload.name` is `Some(raw)` and `!raw.trim().is_empty()`, validate via `validate_server_name(&raw)` (returning `400 INVALID_SERVER_NAME` if `> 80` chars or containing control chars), persist `settings_repo.set(SERVER_NAME_SETTING_KEY, &clean_name).await` (returning `500` if SQLite write fails), and update `RwLock<AppConfig>.server.name` (preserving existing no-op behavior when `payload.name` is `None` or whitespace-only).

### 2.3 `jwt.secret` `0600` File Mode Hardening (`crates/kadr-server/src/auth/secret.rs`)

Create `crates/kadr-server/src/auth/secret.rs` (exported from `crates/kadr-server/src/auth/mod.rs`) with:

```rust
pub fn load_or_create_jwt_secret(secret_path: &Path) -> std::io::Result<String>
```

Behavior:
1. If `secret_path.exists()`:
   - Read and `.trim()` contents.
   - If non-empty:
     - On `#[cfg(unix)]`: read `std::fs::metadata(secret_path)` permissions; if `(meta.permissions().mode() & 0o777) != 0o600`, call `std::fs::set_permissions(secret_path, std::fs::Permissions::from_mode(0o600))?` and log an `info!` message that `jwt.secret` permissions were tightened to `0600`.
     - Return `Ok(secret)`.
2. Otherwise (file missing or whitespace-only):
   - Generate a 64-character random `Alphanumeric` secret via `rand::thread_rng()`.
   - Ensure parent directory exists (`create_dir_all`).
   - Write to sibling temporary path `<parent>/.jwt.secret.tmp.<uuid>`:
     - On `#[cfg(unix)]`: open with `OpenOptions::new().write(true).create_new(true).mode(0o600)`.
     - On `#[cfg(not(unix))]`: open with `OpenOptions::new().write(true).create_new(true)`.
   - Write bytes, `file.sync_all()`, drop handle, and atomically `std::fs::rename(&tmp_path, secret_path)` (cleaning up `tmp_path` on error).
   - Return `Ok(generated)`.
3. In `crates/kadr-server/src/main.rs`, replace the inline `jwt.secret` block with `load_or_create_jwt_secret(&jwt_secret_path)` (preserving the in-memory fallback with `warn!` only if the data directory is unmounted/read-only).

### 2.4 Startup Bootstrap & Env Vars (`crates/kadr-server/src/auth/bootstrap.rs` & `main.rs`)

Create `crates/kadr-server/src/auth/bootstrap.rs` (exported from `crates/kadr-server/src/auth/mod.rs` and called from `crates/kadr-server/src/main.rs`) with `pub async fn maybe_bootstrap_env_admin(user_repo: &UserRepository, admin_user_env: Option<&str>, admin_pin_env: Option<&str>) -> Result<bool, String>`:

1. Check `user_repo.count().await`:
   - If `count > 0`: ignore `KADR_ADMIN_PIN` / `KADR_ADMIN_USER` (log `debug!` if set) and return `Ok(false)`.
2. When `count == 0`:
   - Check `admin_pin_env.map(str::trim).filter(|s| !s.is_empty())`:
     - If `None`:
       - If `admin_user_env.map(str::trim).is_some_and(|s| !s.is_empty())`, return `Err("KADR_ADMIN_USER is set without KADR_ADMIN_PIN; set a 4-digit KADR_ADMIN_PIN or remove KADR_ADMIN_USER to use the Web Setup Wizard")` so partial env configuration fails fast!
       - Log `info!("No user profiles found — awaiting first-run onboarding via Web Setup Wizard or POST /api/v1/setup")` and return `Ok(false)`.
     - If `Some(pin)`:
       - Validate `validate_pin(pin)` (`Err(...)` on failure).
       - Validate username from `admin_user_env.unwrap_or("admin")` via `validate_username` (`Err(...)` on failure).
       - Hash PIN (`hash_pin(pin)`) and call `user_repo.bootstrap_initial_admin(&admin, None).await` (treating `SetupAlreadyCompleted` as `Ok(false)`).
       - Log `info!(username = %admin.username, "Bootstrapped initial admin profile from KADR_ADMIN_PIN environment variable")` and return `Ok(true)`.
3. Immediately after `maybe_bootstrap_env_admin`, `main.rs` calls `UserAuthTracker::seeded(&user_repo.list_all().await?)` (so when `count == 0`, `tracker` is seeded empty and rejects any stale JWTs with `401 Unauthorized`).

### 2.5 `POST /api/v1/setup` Endpoint (`crates/kadr-server/src/api/setup_routes.rs`)

Register `.route("/api/v1/setup", post(setup_routes::complete_initial_setup))` in `crates/kadr-server/src/api/mod.rs`.

Request & Response contracts:

```rust
#[derive(Debug, Deserialize)]
pub struct InitialSetupRequest {
    pub username: String,
    pub pin: String,
    #[serde(default)]
    pub avatar_color: Option<String>,
    #[serde(default)]
    pub server_name: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct InitialSetupResponse {
    pub token: String,
    pub user: AuthUserSummary,
    pub server_name: String,
}
```

Handler steps:
1. Validate inputs **after** a fast pre-check or let `bootstrap_initial_admin` guard `users > 0` first:
   - Check `if user_repo.count().await? > 0` -> return `409 Conflict` `{"error": "Initial server setup has already been completed", "code": "SETUP_ALREADY_COMPLETED"}` right away (before Argon2id hashing so repeated calls to `/api/v1/setup` on a live server cannot burn CPU on `hash_pin`!).
2. Validate:
   - `username = validate_username(&payload.username)` -> `400 INVALID_USERNAME`
   - `validate_pin(&payload.pin)` -> `400 INVALID_PIN`
   - `avatar_color`: if `Some(raw)` where `!raw.trim().is_empty()`, `validate_avatar_color(raw)` -> `400 INVALID_AVATAR_COLOR` (empty string normalized to `None`).
   - `server_name`: if `Some(raw)` where `!raw.trim().is_empty()`, `validate_server_name(raw)` -> `400 INVALID_SERVER_NAME` (empty/omitted normalized to `None`).
3. Hash `pin` via `hash_pin(&payload.pin)` and build `User { id: Uuid::new_v4(), username, pin_hash, role: UserRole::Admin, created_at: now, avatar_color, token_version: 0, library_access_mode: LibraryAccessMode::All, allowed_library_ids: vec![] }`.
4. Execute `user_repo.bootstrap_initial_admin(&admin, clean_server_name.as_deref()).await`:
   - Map `UserMutationError::SetupAlreadyCompleted` -> `409 Conflict` `{"error": "...", "code": "SETUP_ALREADY_COMPLETED"}`.
5. If `clean_server_name` is `Some(ref name)`, update `config.write().await.server.name = name.clone()`; read effective `effective_server_name = config.read().await.server.name.clone()`.
6. Register `admin` in `UserAuthTracker`: call `tracker.seed_from_users(&[admin.clone()])` (marking `seeded = true` and inserting `admin`'s snapshot cleanly on both production and test routers!).
7. Generate JWT via `jwt_svc.generate_token(&admin)` and return `201 Created` `Json(InitialSetupResponse { token, user: AuthUserSummary::from_user(&admin), server_name: effective_server_name })`.

---

## 3. Web Client Architecture (`web/src`)

### 3.1 Types & API Client (`web/src/types/index.ts` & `web/src/api/client.ts`)

- Add to `web/src/types/index.ts`:
  ```ts
  export interface InitialSetupPayload {
    username: string;
    pin: string;
    avatar_color?: string;
    server_name?: string;
  }

  export interface InitialSetupResponse {
    token: string;
    user: User;
    server_name: string;
  }
  ```
- Add to `web/src/api/client.ts`:
  - `public async completeSetup(payload: InitialSetupPayload): Promise<InitialSetupResponse>` (`POST /api/v1/setup`), which automatically persists `this.setToken(res.token)` and `this.setUser(res.user)`.
  - Map `SETUP_ALREADY_COMPLETED` and `INVALID_SERVER_NAME` in `describeApiError`.

### 3.2 App Bootstrap & Stale-Session Recovery (`web/src/App.tsx` & `web/src/components/auth/ProfileSelect.tsx`)

1. **`App.tsx`:**
   - Add `isSetupRequired: boolean` (default `false`) and `initialServerName: string` (default `'Kadr Media Server'`).
   - On mount, call `api.getDiscoveryInfo?.()`:
     - Only when the resolved object explicitly has `setup_completed === false`: clear stale credentials (`api.clearToken()`, `api.clearUnlockedTokens()`, `setCurrentUser(null)`), set `initialServerName` from `discovery.name || 'Kadr Media Server'`, and set `isSetupRequired = true`.
     - If `getDiscoveryInfo` is unmocked (`undefined`) or rejects in legacy tests, leave `isSetupRequired = false` so existing component tests remain 100% compatible.
   - When `isSetupRequired` is `true`, render full-screen `<SetupWizard initialServerName={initialServerName} onComplete={(token, user) => { setIsSetupRequired(false); handleAuthSuccess(token, user); }} onAlreadyConfigured={() => { setIsSetupRequired(false); setCurrentUser(null); }} />`.
2. **`ProfileSelect.tsx`:**
   - Remove `DEFAULT_ADMIN` (`id: 'admin-1'`). Initialize `profiles` to `[]` with `isLoadingProfiles: boolean` (`true`) and `loadError: string | null`.
   - Accept optional `onSetupRequired?: () => void` prop (wired from `App.tsx` to `() => setIsSetupRequired(true)`).
   - If `api.getProfiles()` resolves to `[]`, invoke `onSetupRequired?.()` (and show a `"Server setup required"` fallback button if `onSetupRequired` wasn't passed).
   - If `api.getProfiles()` rejects, display an alert message with a **Retry** button instead of rendering a fake `'admin'` card.

### 3.3 2-Step `<SetupWizard />` (`web/src/components/auth/SetupWizard.tsx`)

- **Step indicator:** `Step 1 of 2 — Administrator & Server` $\to$ `Step 2 of 2 — First Media Library`.
- **Step 1 (Server & Admin Profile):**
  - **Server Name** text input (pre-filled with `initialServerName`, validated 1–80 chars).
  - **Administrator Name** text input (default `'admin'`, validated 1–64 chars) + live avatar preview & `AVATAR_PALETTE` color picker.
  - **4-Digit Admin PIN** + **Confirm PIN** (`inputMode="numeric"`, `maxLength={4}`, digits-only filtering, mismatch & 4-digit validation).
  - Submit calls `api.completeSetup(...)`:
    - On `201`: stores `createdUser` / `createdToken` in wizard state and transitions to **Step 2**.
    - On `409 SETUP_ALREADY_COMPLETED`: invokes `onAlreadyConfigured()` so the user lands cleanly on `<ProfileSelect />`.
- **Step 2 (First Media Library — Optional):**
  - **Library Name** input, **Media Type** selector (`movie`, `show`, `anime`, `music`, `home_videos`, `audiobook`), **Folders** list + **Browse Server Folders** button opening `<FolderPickerModal />` (authenticated by Step 1's Admin JWT), and optional **Private Library** toggle + 4-digit PIN.
  - **Create Library & Launch Kadr** calls `api.createLibrary(...)` and then `onComplete(token, user)`.
  - **Skip for now** immediately calls `onComplete(token, user)` without creating a library.

---

## 4. Documentation & Verification Plan

### 4.1 Documentation Updates
- Update `docs/CLIENT_GUIDE.md` and `README.md`:
  - Replace legacy `"seeded default admin PIN 1234"` notes with the zero-default-credential first-run flow (`GET /api/v1/discovery` `setup_completed: false` -> `POST /api/v1/setup`), optional `KADR_ADMIN_PIN` / `KADR_ADMIN_USER` headless/Docker bootstrap variables, `server.name` persistence, and `jwt.secret` `0600` permissions.

### 4.2 Automated Test Coverage
1. **`kadr-core` unit tests (`models_test.rs`):** `validate_server_name` edge cases (trimming, empty, >80 chars, control chars, Unicode server names).
2. **`kadr-storage` integration tests (`user_lifecycle_repo_test.rs`):** `bootstrap_initial_admin` atomic creation + `server.name` setting upsert, `SetupAlreadyCompleted` rejection when any user already exists, and `AdminRequiresPin` / `AdminCannotBeRestricted` guards.
3. **`kadr-server` unit & E2E tests (`secret_test` + `e2e_setup_wizard_test.rs`):**
   - `load_or_create_jwt_secret`: creates missing/empty `jwt.secret` with Unix mode `0o600`, preserves existing secret while repairing `0o644 -> 0o600` permissions.
   - `maybe_bootstrap_env_admin`: empty env leaves `0` users; valid `KADR_ADMIN_PIN` + `KADR_ADMIN_USER` seeds admin once and is a no-op on subsequent boots; invalid `KADR_ADMIN_PIN` or `KADR_ADMIN_USER`-without-PIN returns `Err`.
   - Full HTTP onboarding flow: `GET /api/v1/discovery` (`setup_completed: false`), `GET /api/v1/users/profiles` (`[]`), stale JWT rejected with `401`, `POST /api/v1/setup` (`201` + valid Admin JWT + `server_name`), `GET /api/v1/discovery` (`setup_completed: true`, updated `name`), second `POST /api/v1/setup` (`409 SETUP_ALREADY_COMPLETED`), authenticated Step-2 `GET /api/v1/system/fs` + `POST /api/v1/libraries`, and `PUT /api/v1/system/config` persisting `server.name` into `SettingsRepository`.
4. **Frontend Vitest suites:**
   - `SetupWizard.test.tsx`: Step 1 validation (empty server/admin name, PIN length & mismatch), Step 1 -> Step 2 submission, `FolderPickerModal` + `createLibrary`, `Skip for now`, and `409 SETUP_ALREADY_COMPLETED` redirect.
   - `ProfileSelect.test.tsx`: loading state, network error + **Retry** recovery (no ghost `DEFAULT_ADMIN`), and `[]` triggering `onSetupRequired`.
   - `App.test.tsx` & `client.test.ts`: `setup_completed: false` clearing stale JWT and mounting `<SetupWizard />`, completing setup into authenticated Home view, and `api.completeSetup` + `describeApiError` coverage.
