# User Profile Lifecycle, Optional PINs & Instant Session Revocation Design (`v0.5` Part 1)

**Date:** 2026-12-01  
**Status:** Approved

---

## 1. Overview & Goals

Kick off the **`v0.5` Household Multi-Tenancy, Library RBAC & First-Run Onboarding** milestone by delivering full user profile lifecycle management, optional PIN-less household profiles, `#RRGGBB` custom avatar colors, and zero-overhead session revocation across Kadr's Rust core, SQLite storage, Axum server, and React Web UI:

1. **Part 1 (this spec):** User Profile Lifecycle (`POST` / `PATCH` / `DELETE`), Optional PIN-less `Standard` Profiles, Self-Service Profile Settings (`PATCH /api/v1/users/me`), Custom Avatar Colors, and Instant `token_version` Session Revocation.
2. **Part 2 (next spec):** Per-User Library Access Control (`user_library_access` allowlists for `Standard` / Kids profiles) & Media Endpoint Session Hardening.
3. **Part 3 (third spec):** Zero-Default-Credential First-Run Onboarding Wizard (`POST /api/v1/setup`) & `jwt.secret` File Mode Hardening.

### 1.1 Primary Goals

- **Complete Household Profile Lifecycle**: Move beyond create-only profiles (`user_routes.rs`) to support editing display names, custom `#RRGGBB` avatar colors, role promotion/demotion (`admin` $\leftrightarrow$ `standard` with a transactional last-admin guard), PIN rotation/reset, and profile deletion (`ON DELETE CASCADE` + in-memory cache eviction).
- **Frictionless Living-Room Profiles (`has_pin: false`)**: Allow `Standard` household profiles (e.g., *Kids*, *Guest*, *Living Room*) to omit or remove their 4-digit PIN for 1-click sign-in, while strictly requiring a 4-digit PIN on every `Admin` profile.
- **Self-Service vs. Admin Separation**:
  - Any authenticated user (`Standard` or `Admin`) can update their own `username`, `avatar_color`, and PIN via `PATCH /api/v1/users/me` (requiring `current_pin` verification under IP rate limiting whenever a PIN is currently set).
  - Only `Admin` users can create profiles, change roles, override/clear another user's PIN without knowing their current PIN (`PATCH /api/v1/users/{id}`), or delete profiles (`DELETE /api/v1/users/{id}`).
- **Instant Session Revocation Without Per-Request SQLite Overhead**: Immediately invalidate active 7-day JWTs when a profile is deleted, changes role, or changes/resets its PIN — while issuing a fresh replacement JWT in the mutation response when a user updates their own profile/PIN so their active client stays seamlessly signed in.

### 1.2 Architectural Invariants Preserved

- **Memory, Latency & Portability Budget**: Zero new Cargo or npm dependencies; static `x86_64-unknown-linux-musl` / `aarch64-unknown-linux-musl` portability preserved; steady-state authenticated requests perform **zero SQLite queries** inside `AuthUser`.
- **Zero-Rebuild SQLite Migration**: `018_user_lifecycle.sql` uses purely additive `ALTER TABLE users ADD COLUMN` statements so existing `ON DELETE CASCADE` foreign keys (`user_playback_states`, `playlists`, `user_favorites`, `layout_overrides`) are never risked by table recreation.
- **Upgrade & Client Compatibility**: Existing `v0.4.0` JWTs deserialize with `token_version = 0` matching migrated rows (`DEFAULT 0`), so upgrading Kadr does not sign out active household devices; `ProfileCard` wire fields (`has_pin`, `avatar_color`) match existing `docs/CLIENT_GUIDE.md` contracts.

### 1.3 Non-Goals (Part 1)

- Per-user `library_id` whitelisting (`user_library_access`) and mandatory `AuthUser` enforcement on currently optional media routes (covered in `v0.5` Part 2).
- Removing the first-boot `admin` / `1234` bootstrap seed and adding the Web Setup Wizard (covered in `v0.5` Part 3).
- Uploading custom raster avatar images (profiles use initials paired with `#RRGGBB` accent colors or deterministic fallback gradients).

---

## 2. Core Domain Model & Validation (`crates/kadr-core`)

### 2.1 `User` & `AuthClaims` (`crates/kadr-core/src/models.rs`)

Extend `User` and `AuthClaims` while preserving serde backwards compatibility:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: String,
    pub username: String,
    /// Argon2id PHC string when a 4-digit PIN is configured, or `""` when PIN-less (`Standard` only).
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

### 2.2 Avatar Color & Username Validation (`crates/kadr-core/src/models.rs`)

1. **`validate_avatar_color(raw: &str) -> Result<String, String>`:**
   - Trims surrounding whitespace; requires exact 7-byte ASCII `#RRGGBB` where bytes `1..7` are ASCII hex digits (`0-9`, `a-f`, `A-F`).
   - Returns uppercase normalized hex (e.g., `"#e50914"` $\to$ `"#E50914"`), matching `docs/CLIENT_GUIDE.md`.
2. **`validate_username(raw: &str) -> Result<String, String>`:**
   - Trims surrounding whitespace; rejects empty strings and strings exceeding `64` Unicode scalar values (`chars().count() > 64`), and rejects ASCII control characters.

---

## 3. SQLite Schema & Transactional Repository (`crates/kadr-storage`)

### 3.1 Migration `018_user_lifecycle.sql`

Register `018_user_lifecycle.sql` in `crates/kadr-storage/src/migrations.rs`:

```sql
ALTER TABLE users ADD COLUMN avatar_color TEXT DEFAULT NULL;
ALTER TABLE users ADD COLUMN token_version INTEGER NOT NULL DEFAULT 0;
```

- Existing rows retain their Argon2id `pin_hash`, receive `avatar_color = NULL`, and start at `token_version = 0`.
- `users.username` already enforces `UNIQUE NOT NULL` from `001_initial_schema.sql`; duplicate usernames are also checked case-insensitively (`COLLATE NOCASE`) inside repository write transactions so `"Admin"` and `"admin"` cannot collide as confusing lookalike profiles.

### 3.2 `UserRepository` Extensions (`crates/kadr-storage/src/repos/user_repo.rs`)

Introduce structured domain errors/outcomes (`UserRepoError` or typed `StorageError` variants) so HTTP handlers map conflicts deterministically instead of returning `500 Internal Server Error`:

- `UsernameTaken`: another user already owns `username` (`LOWER(username) = LOWER(?1) AND id != ?2`).
- `NotFound`: target user ID does not exist.
- `LastAdmin`: mutation would delete or demote the sole remaining `role = 'admin'` user.
- `AdminRequiresPin`: resulting row would have `role = 'admin'` with `pin_hash = ''`.

Repository operations:

1. **`create_strict(&self, user: &User) -> Result<()>`** *(replaces silent upsert behavior for new profile creation while keeping `create` for test compatibility)*:
   - Inside `IMMEDIATE` transaction: verifies `user.role != Admin || user.has_pin()`, checks case-insensitive username uniqueness (`SELECT 1 FROM users WHERE LOWER(username) = LOWER(?1)`), and inserts `(id, username, pin_hash, role, created_at, avatar_color, token_version)`.
2. **`update_profile(&self, id: &str, patch: UserUpdatePatch) -> Result<UserUpdateOutcome>`**:
   - `UserUpdatePatch`:
     ```rust
     pub struct UserUpdatePatch {
         pub username: Option<String>,
         pub role: Option<UserRole>,
         pub pin_hash: Option<String>, // Some("") clears PIN; Some(argon2_hash) sets PIN; None keeps current
         pub avatar_color: Option<Option<String>>, // Some(None) clears to NULL; Some(Some("#RRGGBB")) sets; None keeps
     }
     ```
   - Executed atomically inside a single `IMMEDIATE` SQLite transaction:
     1. Load existing `User` row (`NotFound` if missing).
     2. Compute next `username`, `role`, `pin_hash`, and `avatar_color`.
     3. Enforce `AdminRequiresPin`: if `next_role == UserRole::Admin && next_pin_hash.is_empty()`, abort with `AdminRequiresPin`.
     4. Enforce `LastAdmin`: if `current.role == UserRole::Admin && next_role == UserRole::Standard`, query `SELECT COUNT(*) FROM users WHERE role = 'admin'`; if `<= 1`, abort with `LastAdmin`.
     5. Enforce `UsernameTaken`: if `next_username` changed, check `SELECT 1 FROM users WHERE LOWER(username) = LOWER(?1) AND id != ?2`.
     6. Compute `bump_token = (next_role != current.role) || (next_pin_hash != current.pin_hash)`.
     7. `next_token_version = if bump_token { current.token_version.wrapping_add(1) } else { current.token_version }`.
     8. Execute `UPDATE users SET username = ?1, pin_hash = ?2, role = ?3, avatar_color = ?4, token_version = ?5 WHERE id = ?6`, commit, and return `UserUpdateOutcome { user: updated_user, token_version_bumped: bump_token }`.
3. **`delete_guarded(&self, target_id: &str) -> Result<User>`**:
   - Executed atomically inside an `IMMEDIATE` transaction:
     1. Load target `User` (`NotFound` if missing).
     2. If `target.role == UserRole::Admin`, query `SELECT COUNT(*) FROM users WHERE role = 'admin'`; if `<= 1`, abort with `LastAdmin`.
     3. Execute `DELETE FROM users WHERE id = ?1` (`ON DELETE CASCADE` atomically deletes `user_playback_states`, `playlists`, `user_favorites`, and `layout_overrides`).
     4. Return deleted `User`.

---

## 4. In-Memory Session Revocation & Server API (`crates/kadr-server`)

### 4.1 `UserAuthTracker` (`crates/kadr-server/src/auth/tracker.rs`)

Provide zero-DB-query steady-state validation inside `AuthUser`:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAuthSnapshot {
    pub username: String,
    pub role: UserRole,
    pub token_version: u32,
}
```

- `UserAuthTracker` wraps `Arc<std::sync::RwLock<TrackerInner>>` containing:
  - `snapshots: HashMap<String, UserAuthSnapshot>`
  - `revoked_ids: HashSet<String>`
  - `seeded: bool`
- **Startup & Test Behavior:**
  - In `main.rs`, after migrations and initial admin bootstrap, `tracker.seed_from_users(&user_repo.list_all().await?)` populates `snapshots` and sets `seeded = true`.
  - In `AuthUser::from_request_parts`:
    1. Decode and verify JWT signature + `exp` via `JwtService::verify_token` (which embeds `user.token_version` when generating tokens).
    2. Look up `UserAuthTracker` in request extensions (if absent in standalone `JwtService` unit tests, return claims directly):
       - If `claims.sub` is in `revoked_ids` $\to$ `401 Unauthorized`.
       - If `claims.sub` is in `snapshots`: require `claims.token_version == snapshot.token_version` (else `401 Unauthorized`) and return `AuthUser { id: claims.sub, username: snapshot.username, role: snapshot.role }`.
       - If `claims.sub` is not in `snapshots`:
         - When `seeded == true`: immediately return `401 Unauthorized` (zero SQLite queries).
         - When `seeded == false` (synchronous `create_router` test harnesses): consult `UserRepository` if present in extensions — if `get_by_id` finds the user, cache `UserAuthSnapshot` and check `token_version`; if `None` and `user_repo.count() > 0`, cache in `revoked_ids` and return `401`; if `user_repo` is completely empty (synthetic token unit tests such as `streaming_test.rs`), accept the verified claims.
- **Mutation Synchronization:**
  - `tracker.upsert(&user)` is called on `POST /api/v1/users`, `POST /api/v1/auth/pin`, `PATCH /api/v1/users/me`, and `PATCH /api/v1/users/{id}`.
  - `tracker.revoke(&id)` is called on `DELETE /api/v1/users/{id}`.

### 4.2 Cleanup Helpers on User Deletion

1. **`LayoutRegistry::remove_user_overrides(&self, user_id: &str) -> usize`** (`crates/kadr-server/src/layout/registry.rs`):
   - Removes all entries in `inner.scoped_overrides` where `key.user_id.as_deref() == Some(user_id)`.
2. **`SessionRegistry::remove_by_user(&self, user_id: &str) -> usize`** (`crates/kadr-server/src/playback/session.rs`):
   - Removes all active sessions where `active.session.user_id == user_id`.

### 4.3 REST Endpoints & Contracts (`user_routes.rs` & `auth_routes.rs`)

All error responses use `{ "error": "<human message>", "code": "<MACHINE_CODE>" }`.

#### 1. `GET /api/v1/users/profiles` (alias `/api/v1/auth/profiles` — Public)
Returns `ProfileCard[]` ordered by `username ASC` (`COLLATE NOCASE`):
```json
[
  {
    "id": "a1b2...",
    "username": "Admin",
    "role": "admin",
    "has_pin": true,
    "avatar_color": "#E50914"
  },
  {
    "id": "b2c3...",
    "username": "Kids",
    "role": "standard",
    "has_pin": false
  }
]
```

#### 2. `POST /api/v1/auth/pin` (aliases `/api/v1/auth/login`, `/api/v1/auth/profile-pin` — Public)
- Request: `{ "user_id": "<uuid>", "pin": "" }` (`#[serde(default)] pub pin: String` so `{ "user_id": "<uuid>" }` is also accepted).
- Flow:
  1. Check `RateLimiter::check_attempt(&client_ip)` $\to$ `429 Too Many Requests` if locked out.
  2. Lookup `user_repo.get_by_id(&payload.user_id)`: if `None`, record failure and return `401`.
  3. **PIN-less fast path:** If `!user.has_pin()`:
     - If `user.role != UserRole::Standard`: return `401` (`ADMIN_PIN_REQUIRED` defense-in-depth).
     - Otherwise leave `RateLimiter` state untouched (neither `record_failure` nor `record_success`, so unauthenticated PIN-less logins cannot reset IP failure counters accumulated against PIN-protected profiles), call `tracker.upsert(&user)`, mint JWT (carrying `user.token_version`), and return `200 OK` `AuthResponse` (where `AuthUserSummary` carries `{ id, username, role, has_pin, avatar_color }`, omitting `avatar_color` when `None`).
  4. **PIN-protected path:** Verify `payload.pin` via `verify_pin(&payload.pin, &user.pin_hash)`. On match, `limiter.record_success`, `tracker.upsert(&user)`, and return `200 OK` `AuthResponse`; on mismatch, `limiter.record_failure` and return `401`.

#### 3. `GET /api/v1/auth/me` (`AuthUser`)
- Loads `user_repo.get_by_id(&auth_user.id)` (falling back to `auth_user` fields only in synthetic DB-less tests) and returns:
  ```json
  {
    "id": "a1b2...",
    "username": "Admin",
    "role": "admin",
    "has_pin": true,
    "avatar_color": "#E50914"
  }
  ```

#### 4. `POST /api/v1/users` (`RequireAdmin`)
- Request:
  ```json
  {
    "username": "Kids",
    "role": "standard",
    "pin": "",
    "avatar_color": "#0EA5E9"
  }
  ```
  - `pin`: `Option<String>` (`None` or `Some("")` creates a PIN-less `Standard` profile; required 4-digit PIN when `role == "admin"`).
  - `avatar_color`: `Option<String>` (validated via `validate_avatar_color` when non-empty).
- Status codes:
  - `201 Created` $\to$ `ProfileCard`
  - `400 Bad Request` (`INVALID_USERNAME`, `INVALID_PIN`, `ADMIN_REQUIRES_PIN`, `INVALID_AVATAR_COLOR`)
  - `409 Conflict` (`USERNAME_TAKEN`)

#### 5. `PATCH /api/v1/users/me` (`AuthUser`)
- Request (using custom serde helper `deserialize_optional_nullable_string` on `avatar_color` so omitted $\to$ unchanged, `null`/`""` $\to$ clear, `"#RRGGBB"` $\to$ set):
  ```json
  {
    "username": "Boody",
    "avatar_color": "#E50914",
    "current_pin": "1234",
    "new_pin": "5678",
    "clear_pin": false
  }
  ```
- Validation & PIN rules:
  - Rejects `{ new_pin: Some(_), clear_pin: true }` (`400 CONFLICTING_PIN_ACTION`).
  - Loads current `User` from `user_repo.get_by_id(&auth_user.id)` (`404` if missing).
  - If `new_pin.is_some()` or `clear_pin == true`:
    - If `clear_pin == true && user.role == UserRole::Admin` $\to$ `400 ADMIN_REQUIRES_PIN`.
    - If `user.has_pin()`:
      - Check `limiter.check_attempt(&client_ip)` (`429` if locked out).
      - Require `current_pin` (`400 CURRENT_PIN_REQUIRED` if missing); verify via `verify_pin` (`limiter.record_failure` + `401 INVALID_CURRENT_PIN` on mismatch; `limiter.record_success` on match).
    - If `let Some(pin) = new_pin`: hash via `hash_pin(&pin)` (`400 INVALID_PIN` if not 4 ASCII digits).
  - Calls `user_repo.update_profile`, updates `tracker.upsert(&updated_user)`, mints a fresh JWT with the updated `username` and `token_version`, and returns `200 OK`:
    ```json
    {
      "profile": { "id": "...", "username": "Boody", "role": "admin", "has_pin": true, "avatar_color": "#E50914" },
      "token": "<fresh-jwt>",
      "user": { "id": "...", "username": "Boody", "role": "admin", "has_pin": true, "avatar_color": "#E50914" }
    }
    ```

#### 6. `PATCH /api/v1/users/{id}` (`RequireAdmin`)
- Request: `{ username?, role?, avatar_color?, pin?, clear_pin? }` (`pin: Some("5678")` sets/resets a 4-digit PIN without `current_pin`; `clear_pin: true` clears PIN on `Standard` profiles; `{ pin: Some(_), clear_pin: true }` returns `400 CONFLICTING_PIN_ACTION`; non-4-digit `pin` including `""` returns `400 INVALID_PIN` so an empty string never accidentally strips a PIN).
- Enforces transactional `AdminRequiresPin` (`400`), `LastAdmin` (`409 LAST_ADMIN`), and `UsernameTaken` (`409 USERNAME_TAKEN`), and updates `tracker.upsert(&updated_user)`.
- Response (`200 OK`):
  - Returns `{ "profile": ProfileCard, "token"?: "<fresh-jwt>", "user"?: AuthUserSummary }` where `token` and `user` are populated whenever `id == admin.0.id` so an admin editing their own profile/PIN stays authenticated without interruption.

#### 7. `DELETE /api/v1/users/{id}` (`RequireAdmin`)
- If `id == admin.0.id`, immediately returns `409 Conflict` (`CANNOT_DELETE_SELF`).
- Calls `user_repo.delete_guarded(&id)` (`404 NOT_FOUND` or `409 LAST_ADMIN`).
- Calls `tracker.revoke(&id)`, `layout_registry.remove_user_overrides(&id)`, and `session_registry.remove_by_user(&id).await`.
- Returns `200 OK` `{ "deleted": true, "id": "<id>" }`.

---

## 5. Web Client Architecture (`web/src`)

### 5.1 Types & API Client (`web/src/types/index.ts` & `web/src/api/client.ts`)

- Extend `User`:
  ```ts
  export interface User {
    id: string;
    username: string;
    role: 'admin' | 'standard';
    has_pin?: boolean;
    avatar_color?: string;
  }
  ```
- Curated dark-cinema avatar palette (`web/src/utils/avatarPalette.ts`):
  `['#E50914', '#F59E0B', '#10B981', '#0EA5E9', '#6366F1', '#EC4899', '#8B5CF6', '#14B8A6']`.
- Add `api` methods:
  - `updateMyProfile(payload)` (`PATCH /api/v1/users/me`) — automatically persists `res.token` and `res.user` to `localStorage` (`kadr_token`, `kadr_user`).
  - `createUser({ username, role, pin, avatar_color })` (`POST /api/v1/users` — updated so `pin` is optional for `standard`).
  - `updateUser(id, payload)` (`PATCH /api/v1/users/${encodeURIComponent(id)}`) — if `res.token` & `res.user` are returned (admin edited self), persists them to `localStorage`.
  - `deleteUser(id)` (`DELETE /api/v1/users/${encodeURIComponent(id)}`).

### 5.2 `ProfileSelect.tsx` — 1-Click PIN-less Sign-In & Custom Colors

- When `profile.avatar_color` is set, render the avatar frame/chip using `style={{ backgroundColor: profile.avatar_color }}` (falling back to `AVATAR_GRADIENTS[idx % AVATAR_GRADIENTS.length]` when unset).
- Display a subtle lock indicator on PIN-protected profiles vs. an open/instant indicator when `profile.has_pin === false`.
- Clicking a profile where `profile.has_pin === false` bypasses `<PinKeypad />` and calls `api.loginWithPin(profile.id, '')` directly, showing an inline error banner if sign-in fails and disabling double-submits while signing in.

### 5.3 `<ProfileSettingsModal />` (`web/src/components/auth/ProfileSettingsModal.tsx`)

- Opened by clicking the active user avatar chip in `App.tsx` header (converted from a static `<div>` into an accessible `<button aria-label="Edit Profile">` that also renders `currentUser.avatar_color`).
- Form sections:
  1. **Display Name** (`username` text input)
  2. **Avatar Color** (swatch picker over `AVATAR_PALETTE` + `"Default Gradient"` reset button, with live avatar preview)
  3. **PIN Security** mode selector:
     - `Keep unchanged` *(default)*
     - `Change 4-digit PIN` *(when `has_pin !== false`: requires `current_pin` + `new_pin`)*
     - `Set 4-digit PIN` *(when `has_pin === false`: requires `new_pin` only)*
     - `Remove PIN (1-click sign-in)` *(shown only when `role === 'standard'` and `has_pin !== false`: requires `current_pin`)*
- Calls `api.updateMyProfile(...)` and invokes `onUpdated(res.user)` on `App.tsx` so header/Studio/Admin state updates immediately.

### 5.4 Modular Admin `<UsersPanel />` (`web/src/components/admin/UsersPanel.tsx`)

Extract user management out of `AdminDashboard.tsx` into a self-contained `UsersPanel.tsx` component (`props: { users, currentUser, onUsersChanged, onCurrentUserUpdated, onStatusMessage }`):

- **Profile Cards Grid:** Shows avatar (`avatar_color` or initials fallback), username, `ADMIN` / `STANDARD` badge, `PIN Protected` vs `No PIN` badge, `You` badge on `currentUser.id`, and **Edit** / **Delete** action buttons.
- **Create User Modal:** Username, Role (`Standard` / `Admin`), Avatar Color swatches, and `"Require 4-digit PIN"` toggle (forced ON and disabled when Role is `Admin`).
- **Edit User Modal:** Username, Avatar Color swatches, Role selector (disabled when editing the sole remaining `Admin`, with explanatory helper text; selecting `Admin` on a PIN-less user automatically switches PIN mode to `"Set new 4-digit PIN"` and requires 4 digits), and Admin PIN action (`Keep current` / `Set new 4-digit PIN` / `Remove PIN` when `role === 'standard'`).
- **Delete Confirmation Dialog:** Disabled on `currentUser.id` (`"Cannot delete your active profile"`) and on the sole `Admin`; clearly states that watch history, favorites, playlists, and personal layouts will be permanently deleted.

---

## 6. Documentation & Verification Plan

### 6.1 Documentation Updates
- Update `docs/CLIENT_GUIDE.md` §3.1–3.2 to document `has_pin: false` 1-click login (`{ "user_id": "...", "pin": "" }`), `PATCH /api/v1/users/me`, and Admin user lifecycle endpoints (`PATCH /api/v1/users/{id}`, `DELETE /api/v1/users/{id}`).
- Update `README.md` REST API Reference (`Authentication & Profiles`).

### 6.2 Automated Test Coverage
1. **`kadr-core` unit tests:** `User::has_pin`, `AuthClaims` default `token_version = 0` deserialization, `validate_avatar_color`, and `validate_username`.
2. **`kadr-storage` integration tests (`user_lifecycle_repo_test.rs`):**
   - Migration `018` preserving existing users (`token_version = 0`, `avatar_color = None`).
   - PIN-less `Standard` creation vs `AdminRequiresPin` rejection.
   - Case-insensitive `UsernameTaken` detection on create & update.
   - `LastAdmin` guard blocking demotion or deletion of the sole admin while allowing it when a second admin exists.
   - `token_version` incrementing on role/PIN updates and staying constant on username/avatar updates.
   - `ON DELETE CASCADE` verification across `user_playback_states`, `playlists`, `user_favorites`, and `layout_overrides`.
3. **`kadr-server` route & E2E tests (`e2e_user_lifecycle_test.rs`):**
   - PIN-less `Standard` login via `POST /api/v1/auth/pin` (`pin: ""`), plus rejection if an `Admin` lacked a PIN.
   - `PATCH /api/v1/users/me`: rename + avatar color without invalidating second session; PIN rotation requiring `current_pin` (with rate-limit lockout on repeated wrong `current_pin`), invalidating an older session token (`401`) while the returned replacement `token` succeeds (`200`).
   - `PATCH /api/v1/users/{id}`: Admin resetting a user's PIN without `current_pin`, promoting PIN-less `Standard` $\to$ `Admin` (rejected without PIN, accepted with PIN), and `409 LAST_ADMIN` on sole admin demotion.
   - `DELETE /api/v1/users/{id}`: `409 CANNOT_DELETE_SELF`, `409 LAST_ADMIN`, and full deletion immediately rejecting the deleted user's JWT (`401`) and evicting their `LayoutRegistry` scoped overrides + `SessionRegistry` sessions.
4. **Frontend Vitest suites:**
   - `ProfileSelect.test.tsx`: 1-click PIN-less sign-in bypassing `PinKeypad`, PIN-protected flow opening `PinKeypad`, and `avatar_color` rendering.
   - `ProfileSettingsModal.test.tsx`: self-service rename, color swatch selection/reset, PIN change/set/remove validation, and token update callback.
   - `UsersPanel.test.tsx`: create PIN-less `Standard` vs PIN-required `Admin`, edit/promote/reset PIN, and self/last-admin delete guards.
