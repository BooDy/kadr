# Per-User Library RBAC & Media Endpoint Auth Hardening Design (`v0.5` Part 2)

**Date:** 2026-12-02  
**Status:** Approved

---

## 1. Overview & Goals

Deliver Part 2 of the **`v0.5` Household Multi-Tenancy, Library RBAC & First-Run Onboarding** milestone by implementing PRD §2.3 per-user library allowlisting (`Standard` / Kids / Guest profiles) and tightening session authentication across catalog, playback, and media asset endpoints:

1. **Part 1 (shipped):** User Profile Lifecycle (`POST` / `PATCH` / `DELETE`), Optional PIN-less `Standard` Profiles, Self-Service Profile Settings (`PATCH /api/v1/users/me`), `#RRGGBB` Avatar Colors, and Instant `token_version` Session Revocation.
2. **Part 2 (this spec):** Per-User Library Access Control (`library_access_mode` + `user_library_access` allowlists), Fail-Closed SQL `LibraryAccessEnvelope`, In-Memory `AuthUser` Policy Caching, Media Endpoint Session Auth Hardening, and Admin `UsersPanel` Library Access UI.
3. **Part 3 (next spec):** Zero-Default-Credential First-Run Onboarding Wizard (`POST /api/v1/setup`) & `jwt.secret` File Mode Hardening.

### 1.1 Primary Goals

- **Two-Mode Household Library Scoping (`All` vs `Selected`)**:
  - `All` *(default for existing & new `Standard` profiles, and mandatory for all `Admin` profiles)*: Grants access to all libraries (including libraries added in the future), subject to private library 4-digit PIN unlock tokens.
  - `Selected` *(fail-closed allowlist for Kids / Guest `Standard` profiles)*: Grants access strictly to the explicit `library_id` rows stored in `user_library_access` (which may be empty `[]`). Newly created libraries are **excluded** until an Admin explicitly grants them.
- **Database-Level Fail-Closed Isolation**: Enforce `LibraryAccessEnvelope` (`allowed_library_ids` $\cap$ `unlocked_private_ids`) directly in parameterized SQL across every screen widget macro, recursive `FilterNode` (`AND`/`OR`/`NOT`) custom query, `/catalog/facets`, SQLite FTS5 global search, Continue Watching, Favorites, and shared Playlists — ensuring disallowed libraries never leak titles, counts, facets, posters, or `"N locked items"` hints.
- **Zero-DB-Query Live Policy Enforcement**: Cache `library_access_mode` and `allowed_library_ids` inside `UserAuthTracker`'s in-memory `UserAuthSnapshot` so `AuthUser` resolves library permissions with **zero per-request SQLite queries**, and Admin library-access edits take effect **immediately on the next HTTP request** without signing the user out (`token_version` unchanged).
- **Media & Catalog Auth Hardening with Smart TV Compatibility**:
  - Require a valid `AuthUser` (`Authorization: Bearer <jwt>` or `?token=<jwt>`) on `GET /api/v1/libraries`, `POST /api/v1/libraries/{id}/unlock`, `GET /api/v1/libraries/{id}/folders`, `GET /api/v1/stream/{item_id}`, all `/api/v1/media/{item_id}/hls/*` routes, and all `/api/v1/media/{item_id}/storyboard*` + `/frame` routes, plus propagate Bearer tokens onto rewritten HLS segment URLs when `?token=` is absent.
  - On `<img src>` / `<track src>` asset routes (`/api/v1/artwork/{item_id}/{poster|backdrop}`, `/api/v1/libraries/{id}/image`, `/api/v1/libraries/{id}/thumbnail`, and `/api/v1/subtitles/{subtitle_id}/stream.vtt`), always enforce private-library PIN lock (`UnlockedLibraries` $\to$ `403 LIBRARY_LOCKED`), and when `Option<AuthUser>` is `Some(user)`, enforce `user.can_access_library` (`403 LIBRARY_FORBIDDEN`), while keeping non-private unauthenticated `<img src>` / `<track src>` working for existing `kadr-tizenos` Smart TV builds.

### 1.2 Architectural Invariants Preserved

- **Memory, Latency & Portability Budget**: Zero new Cargo or npm dependencies; static `musl` portability preserved; steady-state authenticated requests perform zero extra SQLite queries inside `AuthUser`.
- **Referential Integrity (`ON DELETE CASCADE`)**: `user_library_access` references both `users(id) ON DELETE CASCADE` and `libraries(id) ON DELETE CASCADE`, so deleting either a profile or a library automatically purges stale grants in SQLite (with matching `UserAuthTracker::prune_deleted_library` cleanup in memory).
- **Orthogonal Private-Library PIN Locks**: Granting a private library (`is_private = true`) to a `Standard` user allows them to *see* and *unlock* that library with its 4-digit PIN (`POST /api/v1/libraries/{id}/unlock`), never bypassing the private library PIN lock itself. Conversely, possessing an unlock token never bypasses a `Selected` user's allowlist (`LIBRARY_FORBIDDEN` takes precedence over `LIBRARY_LOCKED`).

### 1.3 Non-Goals (Part 2)

- Per-item or per-rating parental content filters inside a shared library (can already be authored as personal scoped shelves via `v0.4` Filter AST; hard access boundaries in `v0.5` Part 2 operate at the `library_id` level per PRD §2.3).
- Removing the first-boot `admin` / `1234` seed and adding the Web Setup Wizard (covered in `v0.5` Part 3).

---

## 2. Core Domain Model & Access Envelope (`crates/kadr-core`)

### 2.1 `LibraryAccessMode` & `User` Extensions (`crates/kadr-core/src/models.rs`)

```rust
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryAccessMode {
    #[default]
    All,
    Selected,
}
```

Extend `User` with serde-defaulted fields so existing serialized snapshots and tests remain backwards-compatible:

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
    #[serde(default)]
    pub library_access_mode: LibraryAccessMode,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allowed_library_ids: Vec<String>,
}

impl User {
    pub fn has_unrestricted_library_access(&self) -> bool {
        self.role == UserRole::Admin || self.library_access_mode == LibraryAccessMode::All
    }

    pub fn can_access_library(&self, library_id: &str) -> bool {
        self.has_unrestricted_library_access()
            || self.allowed_library_ids.iter().any(|id| id == library_id)
    }
}
```

### 2.2 `LibraryAccessEnvelope` (`crates/kadr-core/src/models.rs`)

```rust
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryAccessEnvelope {
    pub unlocked_private_ids: Vec<String>,
    /// `None` = unrestricted (`Admin` or `Standard` with `All`);
    /// `Some(ids)` = strict allowlist (`Some([])` denies all libraries).
    pub allowed_library_ids: Option<Vec<String>>,
}

impl LibraryAccessEnvelope {
    pub fn unrestricted(unlocked_private_ids: Vec<String>) -> Self {
        Self {
            unlocked_private_ids,
            allowed_library_ids: None,
        }
    }

    pub fn can_access_library(&self, library_id: &str) -> bool {
        match &self.allowed_library_ids {
            None => true,
            Some(allowed) => allowed.iter().any(|id| id == library_id),
        }
    }

    pub fn is_library_visible(&self, library_id: &str, is_private: bool) -> bool {
        self.can_access_library(library_id)
            && (!is_private || self.unlocked_private_ids.iter().any(|id| id == library_id))
    }
}
```

---

## 3. SQLite Schema, `UserRepository` & Fail-Closed Query Envelope (`crates/kadr-storage`)

### 3.1 Migration `019_user_library_access.sql`

Register `019_user_library_access.sql` in `crates/kadr-storage/src/migrations.rs`:

```sql
ALTER TABLE users ADD COLUMN library_access_mode TEXT NOT NULL DEFAULT 'all'
    CHECK (library_access_mode IN ('all', 'selected'));

CREATE TABLE IF NOT EXISTS user_library_access (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    library_id TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, library_id)
);

CREATE INDEX IF NOT EXISTS idx_user_library_access_library
    ON user_library_access(library_id);
```

### 3.2 `UserRepository` Extensions (`crates/kadr-storage/src/repos/user_repo.rs`)

Extend `UserMutationError` and `UserUpdatePatch`:

- New `UserMutationError` variants:
  - `AdminCannotBeRestricted` — `role == Admin` cannot use `LibraryAccessMode::Selected`, nor supply a non-empty `allowed_library_ids` unless `library_access_mode` is explicitly `All`.
  - `UnknownLibrary(String)` — a supplied `library_id` does not exist in `libraries(id)`.
- Extend `UserUpdatePatch`:
  ```rust
  pub struct UserUpdatePatch {
      pub username: Option<String>,
      pub role: Option<UserRole>,
      pub pin_hash: Option<String>,
      pub avatar_color: Option<Option<String>>,
      pub library_access_mode: Option<LibraryAccessMode>,
      pub allowed_library_ids: Option<Vec<String>>,
  }
  ```
- **Hydration (`get_by_id`, `get_by_username`, `list_all`):**
  - Read `library_access_mode` from `users` (`"selected"` $\to$ `Selected`, else `All`).
  - Batch-load `SELECT user_id, library_id FROM user_library_access ORDER BY library_id ASC` in `list_all` (single query, zero N+1) and `WHERE user_id = ?1 ORDER BY library_id ASC` in `get_by_id` / `get_by_username`, populating `user.allowed_library_ids` (sorted ascending) when `library_access_mode == Selected` (empty `Vec` when `All` or `Admin`).
- **Write Invariants inside `TransactionBehavior::Immediate` (`create_strict`, `create`, `update_profile`):**
  1. Normalize `allowed_library_ids` by trimming, removing empty strings, sorting ascending, and deduplicating.
  2. In `create_strict`:
     - If `user.role == UserRole::Admin`: reject `user.library_access_mode == LibraryAccessMode::Selected` or non-empty `user.allowed_library_ids` with `AdminCannotBeRestricted`; always store `'all'` and zero `user_library_access` rows.
     - If `user.role == UserRole::Standard` and `user.library_access_mode == LibraryAccessMode::Selected`: verify every `lib_id` in `user.allowed_library_ids` exists via `SELECT 1 FROM libraries WHERE id = ?1` (`UnknownLibrary(lib_id)` if missing) and insert `(user.id, lib_id)` into `user_library_access`.
  3. In `update_profile`:
     - Compute `next_role`.
     - If `next_role == UserRole::Admin`:
       - If the patch explicitly requested `library_access_mode == Some(LibraryAccessMode::Selected)` or supplied `allowed_library_ids == Some(non_empty)` without `library_access_mode == Some(LibraryAccessMode::All)`, abort with `AdminCannotBeRestricted`.
       - Otherwise force `next_access_mode = LibraryAccessMode::All`, `next_allowed_ids = Vec::new()`, and `DELETE FROM user_library_access WHERE user_id = ?1` (so promoting a restricted `Standard` user to `Admin` cleanly lifts restrictions).
     - If `next_role == UserRole::Standard`:
       - `next_access_mode = patch.library_access_mode.unwrap_or(current.library_access_mode)`.
       - If `next_access_mode == LibraryAccessMode::All`: clear `DELETE FROM user_library_access WHERE user_id = ?1` and set `next_allowed_ids = Vec::new()`.
       - If `next_access_mode == LibraryAccessMode::Selected`: `next_allowed_ids = patch.allowed_library_ids.unwrap_or(current.allowed_library_ids)` (deduplicated & sorted); verify each `lib_id` exists in `libraries` (`UnknownLibrary(lib_id)`), replace `user_library_access` rows for `id`, and persist `library_access_mode = 'selected'`.
     - **Session stability:** Changing `library_access_mode` or `allowed_library_ids` alone does **not** bump `token_version` (`token_version_bumped` remains `(next_role != current.role) || (next_pin_hash != current.pin_hash)`).

### 3.3 Unified SQL `library_access_clause` Across Repositories (`crates/kadr-storage`)

In `crates/kadr-storage/src/repos/widget_queries.rs`, add:

```rust
pub fn library_access_clause(
    access: &LibraryAccessEnvelope,
    exclude_private: bool,
) -> (String, Vec<Value>)
```

- Builds a single parenthesized outer SQL predicate over `libraries l` (`JOIN libraries l ON m.library_id = l.id`):
  1. If `access.allowed_library_ids == Some([])` $\to$ returns `("(0 = 1)".to_string(), Vec::new())`.
  2. Otherwise combines:
     - Optional allowlist clause: `l.id IN (?, ...)` when `access.allowed_library_ids` is `Some(non_empty)`.
     - Privacy clause: `(l.is_private = 0)` when `exclude_private || access.unlocked_private_ids.is_empty()`, else `(l.is_private = 0 OR l.id IN (?, ...))`.
- Propagate `&LibraryAccessEnvelope` (keeping thin `unlocked_ids: &[String]` wrappers delegating to `LibraryAccessEnvelope::unrestricted(unlocked_ids.to_vec())` so existing storage tests stay 100% source-compatible!) across:
  1. **`WidgetQueries` & `MediaItemRepository`** (`build_filter_envelope_with_access`, `find_*_for_user_with_access`, `find_custom_paginated_with_access`, `get_catalog_facets_with_access`).
  2. **`SearchRepository::search_with_access`** (`crates/kadr-storage/src/repos/search_repo.rs`): applies `library_access_clause(access, false)` to the outer FTS5 `JOIN libraries l` query.
  3. **`FavoritesRepository::list_for_user_with_access`** (`crates/kadr-storage/src/repos/favorites_repo.rs`):
     - Visible items use `build_filter_envelope_with_access`.
     - `locked_item_count` scopes strictly to allowed private libraries (`AND l.id IN (...)` when `allowed_library_ids` is `Some(non_empty)`, or `0` when `Some([])`), never counting items in disallowed libraries.
  4. **`PlaylistRepository` (`list_for_user_with_access`, `get_detail_with_access`, `list_items_paginated_with_access`, `reorder_visible_items_with_access`)** (`crates/kadr-storage/src/repos/playlist_repo.rs`):
     - Items in libraries outside `access.allowed_library_ids` are treated as completely non-existent for the viewer (omitted from `item_count`, `cover_poster_urls`, `items`, and `locked_item_count`, while preserved untouched in `reorder_visible_items_with_access` alongside locked private items so a restricted user reordering a playlist never deletes hidden rows).

---

## 4. In-Memory Policy Tracking & Server Endpoint Hardening (`crates/kadr-server`)

### 4.1 `UserAuthTracker` & `AuthUser` Extensions (`crates/kadr-server/src/auth/`)

1. **`UserAuthSnapshot` (`tracker.rs`):**
   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct UserAuthSnapshot {
       pub username: String,
       pub role: UserRole,
       pub token_version: u32,
       pub library_access_mode: LibraryAccessMode,
       pub allowed_library_ids: Arc<HashSet<String>>,
   }
   ```
   - `UserAuthTracker::prune_deleted_library(&self, library_id: &str)`: removes `library_id` from every snapshot whose `library_access_mode == LibraryAccessMode::Selected` (called in `delete_library` right after `lib_repo.delete(&id)` succeeds).
2. **`AuthUser` (`jwt.rs`):**
   ```rust
   #[derive(Debug, Clone, PartialEq, Eq)]
   pub struct AuthUser {
       pub id: String,
       pub username: String,
       pub role: UserRole,
       pub library_access_mode: LibraryAccessMode,
       pub allowed_library_ids: Option<Arc<HashSet<String>>>,
   }
   ```
   - When `role == UserRole::Admin` or `library_access_mode == LibraryAccessMode::All`, `allowed_library_ids` is `None` (unrestricted).
   - When `role == UserRole::Standard` and `library_access_mode == LibraryAccessMode::Selected`, `allowed_library_ids` is `Some(Arc::clone(&snap.allowed_library_ids))`.
   - Helper methods on `AuthUser`:
     - `pub fn unrestricted(id: impl Into<String>, username: impl Into<String>, role: UserRole) -> Self` *(convenience constructor for tests and internal callers)*
     - `pub fn can_access_library(&self, library_id: &str) -> bool`
     - `pub fn sorted_allowed_library_ids(&self) -> Vec<String>` *(sorted ascending; empty when `None`)*
     - `pub fn access_envelope(&self, unlocked: &UnlockedLibraries) -> LibraryAccessEnvelope`

### 4.2 Shared `access_guard` Helpers (`crates/kadr-server/src/api/access_guard.rs`)

Centralize HTTP library authorization in one small module so status codes and JSON error shapes are 100% uniform across routes:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryDenial {
    Forbidden, // 403 {"error": "LIBRARY_FORBIDDEN", "code": "LIBRARY_FORBIDDEN"}
    Locked,    // 403 {"error": "LIBRARY_LOCKED", "code": "LIBRARY_LOCKED"}
}

pub fn check_user_library_access(
    user: &AuthUser,
    library: &Library,
    unlocked: &UnlockedLibraries,
) -> Result<(), LibraryDenial> {
    if !user.can_access_library(&library.id) {
        return Err(LibraryDenial::Forbidden);
    }
    if library.is_private && !unlocked.is_unlocked(&library.id) {
        return Err(LibraryDenial::Locked);
    }
    Ok(())
}

pub fn check_optional_user_asset_access(
    user: Option<&AuthUser>,
    library: &Library,
    unlocked: &UnlockedLibraries,
) -> Result<(), LibraryDenial> {
    if let Some(u) = user {
        if !u.can_access_library(&library.id) {
            return Err(LibraryDenial::Forbidden);
        }
    }
    if library.is_private && !unlocked.is_unlocked(&library.id) {
        return Err(LibraryDenial::Locked);
    }
    Ok(())
}
```

Note that `LibraryDenial::Locked` preserves `"error": "LIBRARY_LOCKED"` at the top level so existing client private-library unlock prompts (`err.message === 'LIBRARY_LOCKED'` / `body["error"] == "LIBRARY_LOCKED"`) continue working unchanged, while disallowed libraries return `"error": "LIBRARY_FORBIDDEN", "code": "LIBRARY_FORBIDDEN"`.

### 4.3 User & Admin Endpoints (`user_routes.rs` & `auth_routes.rs`)

1. **`GET /api/v1/users/profiles` (`/auth/profiles` — Public):** Unchanged (`ProfileCard[]` without `allowed_library_ids`).
2. **`GET /api/v1/users` (`RequireAdmin` — New):** Returns `AdminUserView[]` (`id`, `username`, `role`, `has_pin`, `avatar_color?`, `library_access_mode`, `allowed_library_ids` sorted ascending, `created_at`).
3. **`GET /api/v1/auth/me` & `AuthUserSummary` (`AuthUser`):** Extends `AuthUserSummary` (shared across `POST /api/v1/auth/login`, `GET /api/v1/auth/me`, `PATCH /api/v1/users/me`, and self-`PATCH /api/v1/users/{id}`) with `library_access_mode: LibraryAccessMode` and `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub allowed_library_ids: Vec<String>` (sorted ascending).
4. **`POST /api/v1/users` (`RequireAdmin`):** Accepts optional `#[serde(default)] pub library_access_mode: Option<LibraryAccessMode>` and `#[serde(default)] pub allowed_library_ids: Option<Vec<String>>` (if `allowed_library_ids` is `Some(_)` and `library_access_mode` is omitted on a `Standard` user, defaults to `Selected`; if `Admin` requests `Selected` or non-empty `allowed_library_ids`, returns `400 ADMIN_CANNOT_BE_RESTRICTED`; unknown library ID returns `400 UNKNOWN_LIBRARY`). Returns `201 Created` `AdminUserView` (superset of `ProfileCard`).
5. **`PATCH /api/v1/users/{id}` (`RequireAdmin`):** Accepts optional `library_access_mode` and `allowed_library_ids`, updates `UserRepository::update_profile` + `tracker.upsert(&outcome.user)`, and returns `{ profile: AdminUserView, token?, user? }`.

### 4.4 Endpoint-by-Endpoint Auth & RBAC Matrix

| Endpoint(s) | Auth Extractor | Enforcement |
| :--- | :--- | :--- |
| `GET /api/v1/libraries` | **`AuthUser`** *(upgraded)* | Filters returned `Library[]` by `auth_user.can_access_library(&lib.id)`. |
| `POST /api/v1/libraries/{id}/unlock` | **`AuthUser`** *(upgraded)* | Rejects `!auth_user.can_access_library(&id)` with `403 LIBRARY_FORBIDDEN` **before** rate-limited PIN check. |
| `GET /api/v1/libraries/{id}/folders` | **`AuthUser`** *(upgraded)* | `check_user_library_access(&auth_user, &library, &unlocked)`. |
| `GET /api/v1/libraries/{id}/image` & `/thumbnail` | `Option<AuthUser>` + `UnlockedLibraries` | `check_optional_user_asset_access` (always enforces `is_private`; enforces `can_access_library` when `AuthUser` is present). |
| `GET /api/v1/stream/{item_id}` | **`AuthUser`** *(upgraded)* | `check_user_library_access` on item's library. |
| `GET /api/v1/media/{item_id}/hls/master.m3u8`, `/segment_{seq}.ts`, `DELETE .../sessions/{sid}` | **`AuthUser`** *(upgraded, after UUID format validation)* | `check_user_library_access` on item's library; `master_playlist` also propagates `Authorization: Bearer <jwt>` into `?token=<jwt>` on rewritten segment URLs when `token=` was not already in `raw_query`. |
| `GET /api/v1/media/{item_id}/storyboard`, `/storyboard/{sheet}`, `/frame` | **`AuthUser`** *(upgraded)* | `check_user_library_access` in `load_and_authorize_item`. |
| `GET /api/v1/artwork/{item_id}/poster` & `/backdrop` | `Option<AuthUser>` + `UnlockedLibraries` | `check_optional_user_asset_access` on item's library (fixes missing private-library lock check too!). |
| `GET /api/v1/subtitles/{subtitle_id}/stream.vtt` | `Option<AuthUser>` + `UnlockedLibraries` | Looks up `subtitle_id -> media_item_id -> library` and runs `check_optional_user_asset_access`. |
| `GET /api/v1/items/{id}/subtitles`, `/subtitles/{id}/search`, `POST /subtitles/{id}/download`, `DELETE /subtitles/{subtitle_id}` | `AuthUser` + `UnlockedLibraries` | `check_user_library_access` on item's library. |
| `GET /api/v1/items/{id}`, `/details`, `/audio-tracks`, `POST /items/{id}/enrich`, `POST /items/enrich-batch` | `AuthUser` + `UnlockedLibraries` | `check_user_library_access` (`enrich-batch` silently skips disallowed/locked item IDs). |
| `GET /api/v1/screens` | `AuthUser` | Filters out library screens whose bound library ID fails `auth_user.can_access_library`. |
| `GET /api/v1/screens/{screen_id}`, `/widgets/{id}/data`, `POST /widgets/preview`, `GET /catalog/facets` | `AuthUser` + `UnlockedLibraries` | Rejects explicit disallowed library screen / `library_id` param with `403 LIBRARY_FORBIDDEN`; evaluates widgets/facets via `auth_user.access_envelope(&unlocked)`. |
| `GET /api/v1/search` | `AuthUser` + `UnlockedLibraries` | Rejects explicit disallowed `?library_id=` (`403 LIBRARY_FORBIDDEN`); runs `SearchRepository::search_with_access`. |
| `/api/v1/playback/*` (`sessions`, `states`, `continue-watching`) | `AuthUser` + `UnlockedLibraries` | `create_session`, `get_playback_state`, `set_playback_state`, and `set_playback_states_batch` verify `can_access_library` (`403 LIBRARY_FORBIDDEN`); `list_continue_watching` filters via `access_envelope`. |
| `/api/v1/favorites*` & `/api/v1/playlists*` | `AuthUser` + `UnlockedLibraries` | `PUT`/`DELETE /favorites/{id}` & `POST /playlists/{id}/items` (including show/folder expansion) enforce `check_user_library_access`; `GET` / `PUT .../order` use `access_envelope`. |
| `GET /api/v1/events` (SSE) | `Option<AuthUser>` | When `Some(user)` is present, omits `LibraryUpdated` events for disallowed `library_id`s and omits `PlaybackError` / `SystemTelemetry` / `PluginError` events for non-`Admin` users, while preserving backwards-compatible unauthenticated SSE tests. |

---

## 5. Web Client Architecture (`web/src`)

### 5.1 Types & API Client (`web/src/types/index.ts` & `web/src/api/client.ts`)

- Add `export type LibraryAccessMode = 'all' | 'selected';` and extend `User`, `CreateUserPayload`, and `AdminUpdateUserPayload` with `library_access_mode?: LibraryAccessMode` and `allowed_library_ids?: string[]`.
- Add `api.getAdminUsers(): Promise<User[]>` (`GET /api/v1/users`), used by `AdminDashboard.loadData()` (falling back cleanly to `api.getProfiles()` if mocked in legacy component tests).
- Update `api.getSubtitleStreamUrl(subtitleId)` to delegate to `this.appendMediaAuthParams(...)`, and update `FolderBrowser.tsx` (plus `ImageViewerModal` input URLs) to pass `img.url` through `api.appendMediaAuthParams(img.url)` so `?token=` and `?unlocked=` are attached consistently on Web requests.

### 5.2 Admin `<UsersPanel />` Library Access Controls (`web/src/components/admin/UsersPanel.tsx`)

- Pass `libraries: Library[]` from `AdminDashboard.tsx` into `<UsersPanel />`.
- **Profile Cards:** Render a subtle pill badge on `Standard` profiles:
  - `All Libraries` when `library_access_mode !== 'selected'`
  - `${count} ${count === 1 ? 'Library' : 'Libraries'}` (or `No Libraries` in amber when `0`) when `library_access_mode === 'selected'`.
- **Create & Edit Profile Modals:**
  - When `role === 'standard'`, show **Library Access**:
    - Segmented buttons: `All Libraries` vs `Selected Libraries Only`.
    - When `Selected Libraries Only` is active, show a scrollable library checklist (`libraries.map(...)`) with `Select All` / `Clear` quick links, library media-type label, and `Private` lock badge (explaining that private libraries still require their 4-digit PIN to unlock).
  - When `role === 'admin'`, hide the checklist and display a helper note (`"Administrators always have access to all libraries"`).

---

## 6. Documentation & Verification Plan

### 6.1 Documentation Updates
- Update `docs/CLIENT_GUIDE.md` and `README.md` to document:
  - `GET /api/v1/users` (`Admin`), `library_access_mode` (`"all" | "selected"`), and `allowed_library_ids` on `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, and `GET /api/v1/auth/me`.
  - Mandatory `AuthUser` (`Bearer` or `?token=`) on `/api/v1/libraries`, `/libraries/{id}/folders`, `/libraries/{id}/unlock`, `/stream/{id}`, `/media/{id}/hls/*`, and `/media/{id}/storyboard*` + `/frame`.
  - `403 LIBRARY_FORBIDDEN` vs `403 LIBRARY_LOCKED` semantics.

### 6.2 Automated Test Coverage
1. **`kadr-core` unit tests:** `LibraryAccessMode` serde roundtrips, `User::can_access_library`, and `LibraryAccessEnvelope::is_library_visible`.
2. **`kadr-storage` integration tests (`library_access_repo_test.rs`):**
   - Migration `019` upgrade preserving existing users at `library_access_mode = 'all'`, plus `ON DELETE CASCADE` when deleting either a user or a library.
   - `AdminCannotBeRestricted`, `UnknownLibrary`, and automatic reset to `All` on `Standard -> Admin` promotion.
   - `LibraryAccessEnvelope` SQL isolation across `WidgetQueries`, `FilterNode` (`NOT` / `OR` escape attempts), `SearchRepository` (FTS5), `FavoritesRepository` (`locked_item_count` excluding disallowed libraries), and `PlaylistRepository` (shared public playlist visibility + `reorder_visible_items_with_access` preserving disallowed items).
3. **`kadr-server` E2E & route suites (`e2e_library_rbac_test.rs` + existing route tests):**
   - Unauthenticated `401` verification on `/libraries`, `/libraries/{id}/folders`, `/stream/{id}`, `/media/{id}/hls/*`, and `/media/{id}/storyboard*`.
   - Restricted `Kids` profile end-to-end isolation across `/libraries`, `/screens`, `Home` hydration, `/widgets/{id}/data`, `/widgets/preview`, `/catalog/facets`, `/search`, `/items/{id}`, `/stream/{id}`, `/hls/*` (including `Bearer` -> `?token=` segment URL rewrite), `/storyboard*`, `/artwork/*`, `/subtitles/*`, `/playback/*`, `/favorites*`, and `/playlists*`.
   - Dynamic library creation (confirming a newly created adult library is automatically excluded from `Kids` while included for an `All` `Standard` profile) and live `PATCH /api/v1/users/{kids_id}` allowlist updates taking effect immediately without invalidating `Kids`'s JWT.
4. **Frontend Vitest suites:**
   - `UsersPanel.test.tsx`: `All Libraries` vs `Selected Libraries Only` toggle, library checklist selection, `Select All` / `Clear`, badge rendering, and `Admin` role hiding restrictions.
   - `client.test.ts`, `AdminDashboard.test.tsx`, and `FolderBrowser.test.tsx`.
