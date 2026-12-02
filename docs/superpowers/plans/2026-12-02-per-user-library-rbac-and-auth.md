# Per-User Library RBAC & Media Endpoint Auth Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Deliver `v0.5` Part 2 by adding per-user library allowlisting (`All` vs `Selected`), fail-closed SQL `LibraryAccessEnvelope` filtering across every catalog/search/playlist/favorite query, zero-DB-query in-memory policy enforcement in `UserAuthTracker`, mandatory `AuthUser` hardening on catalog/streaming/HLS/storyboard routes (with Smart TV `<img src>` / `<track src>` compatibility), and Admin `UsersPanel` library access controls.

**Architecture:** Additive SQLite migration `019_user_library_access.sql` adds `users.library_access_mode` (`'all' | 'selected'`) and a relational `user_library_access` table (`ON DELETE CASCADE` on both `users(id)` and `libraries(id)`). `kadr-core` defines `LibraryAccessMode` and `LibraryAccessEnvelope`, `kadr-storage` enforces `library_access_clause` inside outer parameterized SQL predicates across all repositories, `kadr-server` caches live allowlists inside `UserAuthTracker`'s `UserAuthSnapshot` so `AuthUser` authorizes requests with zero steady-state SQLite queries, and `web/` adds library access mode & checklist controls to `<UsersPanel />`.

**Tech Stack:** Rust 2021 (`axum` 0.8, `rusqlite` 0.37, `deadpool-sqlite` 0.12, `jsonwebtoken`, `serde`), React 19 + TypeScript + Tailwind CSS + Vitest + React Testing Library.

## Global Constraints

- **Zero New Dependencies:** Do not add any Cargo crates or npm packages; preserve static `musl` portability.
- **Additive SQLite Schema Only:** Never recreate `users` or `libraries` in SQLite migrations; use `ALTER TABLE users ADD COLUMN` and `CREATE TABLE IF NOT EXISTS user_library_access` with `ON DELETE CASCADE` on both `users(id)` and `libraries(id)`.
- **Zero Steady-State Auth DB Queries:** `AuthUser` must resolve `library_access_mode` and `allowed_library_ids` from `UserAuthTracker`'s in-memory `UserAuthSnapshot` without per-request SQLite queries.
- **Session Stability on Library Edits:** Updating `library_access_mode` or `allowed_library_ids` alone must **not** bump `token_version` (`token_version_bumped` remains `(next_role != current.role) || (next_pin_hash != current.pin_hash)`), while taking effect immediately on the next HTTP request via `UserAuthTracker::upsert`.
- **Precedence & Error Codes:** Disallowed library access always returns `403` `{"error": "LIBRARY_FORBIDDEN", "code": "LIBRARY_FORBIDDEN"}` **before** any private-library lock check or rate-limited PIN verification. Locked private libraries preserve `403` `{"error": "LIBRARY_LOCKED", "code": "LIBRARY_LOCKED"}` so existing client unlock prompts keep working.
- **Smart TV Asset Compatibility:** Require `AuthUser` on `/api/v1/libraries`, `/api/v1/libraries/{id}/unlock`, `/api/v1/libraries/{id}/folders`, `/api/v1/stream/{item_id}`, `/api/v1/media/{item_id}/hls/*`, and `/api/v1/media/{item_id}/storyboard*` + `/frame`. Keep `Option<AuthUser>` + `UnlockedLibraries` on `/api/v1/artwork/{item_id}/{poster|backdrop}`, `/api/v1/libraries/{id}/image`, `/api/v1/libraries/{id}/thumbnail`, and `/api/v1/subtitles/{subtitle_id}/stream.vtt` (always enforcing `library.is_private`, and enforcing `user.can_access_library` whenever `AuthUser` is `Some`), and propagate verified unlock tokens onto emitted private-library artwork/image/thumbnail URLs so unlocked private library `<img src>` tags render on both Web and Smart TV.
- **Quality Gates:** `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, `cd web && npm test -- --run`, and `cd web && npm run build` must pass with zero warnings/errors.

---

## File Structure

- **Core Domain (`crates/kadr-core`)**
  - Modify: `crates/kadr-core/src/models.rs` — add `LibraryAccessMode`, `LibraryAccessEnvelope`, and `User` library-access fields & helpers (`has_unrestricted_library_access`, `can_access_library`).
  - Modify: `crates/kadr-core/tests/models_test.rs` — unit tests for `LibraryAccessMode`, `LibraryAccessEnvelope`, and `User` serde backwards compatibility.
- **Storage & SQL Envelope (`crates/kadr-storage`)**
  - Create: `crates/kadr-storage/src/migrations/019_user_library_access.sql` — `users.library_access_mode` column + `user_library_access` join table + `idx_user_library_access_library`.
  - Modify: `crates/kadr-storage/src/migrations.rs` — register migration `019`.
  - Modify: `crates/kadr-storage/src/repos/user_repo.rs` — `AdminCannotBeRestricted`, `UnknownLibrary(String)`, `UserUpdatePatch` fields, batch hydration of `allowed_library_ids`, and `IMMEDIATE` transactional writes.
  - Modify: `crates/kadr-storage/src/repos/widget_queries.rs` — `library_access_clause(&LibraryAccessEnvelope, bool)` and `*_with_access` query methods.
  - Modify: `crates/kadr-storage/src/repos/media_item_repo.rs` — `*_with_access` delegations + `find_episodes_by_series_with_access`.
  - Modify: `crates/kadr-storage/src/repos/search_repo.rs` — `search_with_access` + optional `unlock_token` propagation helper on private-library poster/backdrop URLs.
  - Modify: `crates/kadr-storage/src/repos/favorites_repo.rs` — `list_favorites_with_access` scoping both visible items and `locked_item_count` to allowed libraries.
  - Modify: `crates/kadr-storage/src/repos/playlist_repo.rs` — `get_playlist_summary_for_user_with_access`, `list_playlists_for_user_with_access`, `get_playlist_items_with_access`, and `reorder_visible_items_with_access` (preserving disallowed rows untouched on reorder).
  - Create: `crates/kadr-storage/tests/library_access_repo_test.rs` — comprehensive SQLite RBAC & envelope integration tests.
- **Server Auth, Guards & Endpoints (`crates/kadr-server`)**
  - Modify: `crates/kadr-server/src/auth/tracker.rs` — `UserAuthSnapshot` (`library_access_mode`, `allowed_library_ids: Arc<HashSet<String>>`) and `prune_deleted_library`.
  - Modify: `crates/kadr-server/src/auth/jwt.rs` — `AuthUser` (`library_access_mode`, `allowed_library_ids`, `unrestricted`, `can_access_library`, `sorted_allowed_library_ids`, `access_envelope`).
  - Create: `crates/kadr-server/src/api/access_guard.rs` — `LibraryDenial`, `check_user_library_access`, `check_optional_user_asset_access`, and `load_and_check_library`.
  - Modify: `crates/kadr-server/src/api/mod.rs` — expose `pub mod access_guard;` and register `.route("/api/v1/users", get(user_routes::list_users_for_admin).post(user_routes::create_user))`.
  - Modify: `crates/kadr-server/src/api/auth_routes.rs` & `crates/kadr-server/src/api/user_routes.rs` — `AuthUserSummary` library fields, `AdminUserView`, `GET /api/v1/users`, and `POST`/`PATCH` library-access fields.
  - Modify: `crates/kadr-server/src/api/unlock_token.rs` — retain verified raw unlock token per `library_id` (`raw_token_for(&self, &str) -> Option<&str>` + `append_unlock_param_if_present`).
  - Modify: `crates/kadr-server/src/resolver/card.rs` & `crates/kadr-server/src/resolver/resolver.rs` — `*_with_access` resolution methods and private-library unlock query param attachment on emitted card artwork URLs.
  - Modify: `crates/kadr-server/src/api/{library_routes,screen_routes,widget_routes,search_routes,item_routes,audio_routes,metadata_routes,favorite_routes,playlist_routes,events_routes,hls_routes,storyboard_routes,artwork_routes,subtitle_routes}.rs`, `crates/kadr-server/src/playback/handlers.rs`, and `crates/kadr-server/src/streaming/handler.rs` — enforce `AuthUser` / `Option<AuthUser>` + `LibraryAccessEnvelope` / `access_guard`.
  - Create: `crates/kadr-server/tests/e2e_library_rbac_test.rs` (+ update existing unauthenticated route tests in `crates/kadr-server/tests/`).
- **Web Client & Docs (`web/src` & `docs/`)**
  - Modify: `web/src/types/index.ts`, `web/src/api/client.ts`, `web/src/components/admin/AdminDashboard.tsx`, `web/src/components/admin/UsersPanel.tsx`, `web/src/components/browse/FolderBrowser.tsx`.
  - Modify: `web/src/api/client.test.ts`, `web/src/components/admin/UsersPanel.test.tsx`, `web/src/components/admin/AdminDashboard.test.tsx`, `web/src/components/browse/FolderBrowser.test.tsx`.
  - Modify: `docs/CLIENT_GUIDE.md` and `README.md`.

---

### Task 1: Core `LibraryAccessMode`, `LibraryAccessEnvelope` & Workspace `User` Alignment

**Files:**
- Modify: `crates/kadr-core/src/models.rs:350-405`
- Modify: `crates/kadr-core/tests/models_test.rs`
- Modify: All existing `User { ... }` struct literal sites in `crates/kadr-storage/` and `crates/kadr-server/` so the entire workspace compiles cleanly

**Interfaces:**
- Produces:
  - `kadr_core::models::LibraryAccessMode` (`#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]` with `#[default] All` and `Selected`, `as_str(&self) -> &'static str`, `from_db_str(s: &str) -> Self`)
  - `kadr_core::models::LibraryAccessEnvelope` (`unlocked_private_ids: Vec<String>`, `allowed_library_ids: Option<Vec<String>>`, `unrestricted(Vec<String>) -> Self`, `can_access_library(&self, &str) -> bool`, `is_library_visible(&self, &str, bool) -> bool`)
  - `User.library_access_mode: LibraryAccessMode`, `User.allowed_library_ids: Vec<String>`, `User::has_unrestricted_library_access(&self) -> bool`, `User::can_access_library(&self, &str) -> bool`

- [ ] **Step 1: Write failing `kadr-core` tests in `crates/kadr-core/tests/models_test.rs`**

Append to `crates/kadr-core/tests/models_test.rs`:

```rust
#[test]
fn test_library_access_mode_and_user_helpers() {
    use kadr_core::models::{LibraryAccessEnvelope, LibraryAccessMode, User, UserRole};

    // Legacy JSON without library_access_mode or allowed_library_ids defaults to All + []
    let legacy_json = r#"{
        "id": "u-legacy",
        "username": "alice",
        "pin_hash": "",
        "role": "standard",
        "created_at": 1700000000
    }"#;
    let decoded: User = serde_json::from_str(legacy_json).expect("deserialize legacy user");
    assert_eq!(decoded.library_access_mode, LibraryAccessMode::All);
    assert!(decoded.allowed_library_ids.is_empty());
    assert!(decoded.has_unrestricted_library_access());
    assert!(decoded.can_access_library("any-lib"));

    // Selected Standard user only accesses listed libraries
    let kids = User {
        id: "u-kids".to_string(),
        username: "Kids".to_string(),
        pin_hash: String::new(),
        role: UserRole::Standard,
        created_at: 1_700_000_000,
        avatar_color: Some("#22C55E".to_string()),
        token_version: 0,
        library_access_mode: LibraryAccessMode::Selected,
        allowed_library_ids: vec!["lib-kids".to_string()],
    };
    assert!(!kids.has_unrestricted_library_access());
    assert!(kids.can_access_library("lib-kids"));
    assert!(!kids.can_access_library("lib-adult"));

    // Admin always has unrestricted access regardless of fields
    let admin = User {
        role: UserRole::Admin,
        pin_hash: "$argon2id$hash".to_string(),
        ..kids.clone()
    };
    assert!(admin.has_unrestricted_library_access());
    assert!(admin.can_access_library("lib-adult"));

    // LibraryAccessEnvelope visibility intersection (allowlist ∩ private unlock)
    let env = LibraryAccessEnvelope {
        unlocked_private_ids: vec!["lib-priv-allowed".to_string(), "lib-priv-blocked".to_string()],
        allowed_library_ids: Some(vec![
            "lib-public-allowed".to_string(),
            "lib-priv-allowed".to_string(),
            "lib-priv-locked".to_string(),
        ]),
    };
    assert!(env.is_library_visible("lib-public-allowed", false));
    assert!(env.is_library_visible("lib-priv-allowed", true));
    assert!(!env.is_library_visible("lib-priv-locked", true));
    assert!(!env.is_library_visible("lib-priv-blocked", true));
    assert!(!env.is_library_visible("lib-public-other", false));
}
```

- [ ] **Step 2: Run `cargo test -p kadr-core` to verify failure**

Run: `cargo test -p kadr-core --test models_test`
Expected: FAIL with unresolved imports `LibraryAccessEnvelope` and `LibraryAccessMode`.

- [ ] **Step 3: Implement `LibraryAccessMode`, `LibraryAccessEnvelope`, and `User` extensions in `crates/kadr-core/src/models.rs` and align workspace `User { ... }` literals**

In `crates/kadr-core/src/models.rs` right after `UserRole`:

```rust
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibraryAccessMode {
    #[default]
    #[serde(alias = "All", alias = "ALL")]
    All,
    #[serde(alias = "Selected", alias = "SELECTED")]
    Selected,
}

impl LibraryAccessMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Selected => "selected",
        }
    }

    pub fn from_db_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "selected" => Self::Selected,
            _ => Self::All,
        }
    }
}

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
    pub fn has_pin(&self) -> bool {
        !self.pin_hash.is_empty()
    }

    pub fn has_unrestricted_library_access(&self) -> bool {
        self.role == UserRole::Admin || self.library_access_mode == LibraryAccessMode::All
    }

    pub fn can_access_library(&self, library_id: &str) -> bool {
        self.has_unrestricted_library_access()
            || self.allowed_library_ids.iter().any(|id| id == library_id)
    }
}
```

Then update all existing `User { ... }` struct literal sites across `crates/kadr-core/tests/models_test.rs`, `crates/kadr-storage/src/repos/{user_repo,playlist_repo}.rs`, `crates/kadr-storage/tests/*.rs`, `crates/kadr-server/src/{main.rs,api/user_routes.rs,playback/errors.rs}`, and `crates/kadr-server/tests/**/*.rs` to populate `library_access_mode: LibraryAccessMode::All` (or `Default::default()`) and `allowed_library_ids: Vec::new()`.

- [ ] **Step 4: Run workspace check & tests to verify green build**

Run: `cargo clippy --workspace --all-targets -- -D warnings && cargo test -p kadr-core`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/
git commit -m "feat(core): add LibraryAccessMode, LibraryAccessEnvelope, and User access helpers"
```

---

### Task 2: SQLite Migration `019`, `UserRepository` Grants & Fail-Closed Repository Envelope (`kadr-storage`)

**Files:**
- Create: `crates/kadr-storage/src/migrations/019_user_library_access.sql`
- Modify: `crates/kadr-storage/src/migrations.rs:6-27`
- Modify: `crates/kadr-storage/src/repos/user_repo.rs`
- Modify: `crates/kadr-storage/src/repos/widget_queries.rs`
- Modify: `crates/kadr-storage/src/repos/media_item_repo.rs`
- Modify: `crates/kadr-storage/src/repos/search_repo.rs`
- Modify: `crates/kadr-storage/src/repos/favorites_repo.rs`
- Modify: `crates/kadr-storage/src/repos/playlist_repo.rs`
- Modify: `crates/kadr-storage/tests/user_lifecycle_repo_test.rs` & `crates/kadr-server/src/api/user_routes.rs` (`UserUpdatePatch` literal sites)
- Create: `crates/kadr-storage/tests/library_access_repo_test.rs`

**Interfaces:**
- Consumes: `LibraryAccessMode`, `LibraryAccessEnvelope`, `User` from Task 1.
- Produces:
  - `UserMutationError::AdminCannotBeRestricted`, `UserMutationError::UnknownLibrary(String)`
  - `UserUpdatePatch { username, role, pin_hash, avatar_color, library_access_mode: Option<LibraryAccessMode>, allowed_library_ids: Option<Vec<String>> }`
  - `widget_queries::library_access_clause(access: &LibraryAccessEnvelope, exclude_private: bool) -> (String, Vec<Value>)`
  - `build_filter_envelope_for_user_with_access(filters: Option<&WidgetFilterConfig>, user_id: Option<&str>, access: &LibraryAccessEnvelope, current_time_epoch_secs: i64) -> CompiledFilter`
  - `MediaItemRepository` / `WidgetQueries` `*_with_access` methods:
    - `find_recently_added_paginated_for_user_with_access(..., access: &LibraryAccessEnvelope)`
    - `find_top_rated_paginated_for_user_with_access(..., access: &LibraryAccessEnvelope)`
    - `find_by_genre_paginated_for_user_with_access(..., access: &LibraryAccessEnvelope)`
    - `find_by_library_paginated_for_user_with_access(..., access: &LibraryAccessEnvelope)`
    - `find_spotlight_candidate_for_user_with_access(..., access: &LibraryAccessEnvelope)`
    - `find_custom_paginated_with_access(..., access: &LibraryAccessEnvelope)`
    - `get_catalog_facets_with_access(library_id: Option<&str>, access: &LibraryAccessEnvelope)`
    - `find_episodes_by_series_with_access(series_title: &str, access: &LibraryAccessEnvelope)`
  - `SearchRepository::search_with_access(&self, user_id: &str, query: &SearchQuery, access: &LibraryAccessEnvelope) -> Result<SearchResponse>`
  - `FavoritesRepository::list_favorites_with_access(..., access: &LibraryAccessEnvelope, filters: Option<&WidgetFilterConfig>) -> Result<(Vec<(i64, MediaItem)>, u64, u64)>`
  - `PlaylistRepository`:
    - `get_playlist_summary_for_user_with_access(&self, playlist_id: &str, viewer_user_id: &str, access: &LibraryAccessEnvelope)`
    - `list_playlists_for_user_with_access(&self, viewer_user_id: &str, limit: u32, offset: u32, access: &LibraryAccessEnvelope)`
    - `get_playlist_items_with_access(&self, playlist_id: &str, access: &LibraryAccessEnvelope)`
    - `reorder_visible_items_with_access(&self, playlist_id: &str, ordered_visible_item_ids: &[i64], access: &LibraryAccessEnvelope)`

- [ ] **Step 1: Write failing integration tests in `crates/kadr-storage/tests/library_access_repo_test.rs`**

Create `crates/kadr-storage/tests/library_access_repo_test.rs` covering:
1. `test_user_repo_library_access_crud_cascade_and_invariants`:
   - Creating `Standard` user with `Selected` + `["lib-kids", "lib-family"]` persists sorted/deduplicated `allowed_library_ids` across `get_by_id`, `get_by_username`, and `list_all`.
   - Creating or updating `Admin` with `Selected` fails with `UserMutationError::AdminCannotBeRestricted`.
   - Referencing unknown library ID fails with `UserMutationError::UnknownLibrary`.
   - Updating `Standard` user's `allowed_library_ids` does **not** bump `token_version`; promoting restricted `Standard` -> `Admin` resets `library_access_mode` to `All`, clears `user_library_access` rows, and bumps `token_version`.
   - Deleting a library (`LibraryRepository::delete`) cascades `ON DELETE CASCADE` on `user_library_access`; deleting a user (`delete_guarded`) cascades `user_library_access`.
2. `test_library_access_envelope_isolates_widgets_facets_fts_favorites_and_playlists`:
   - Seed 3 libraries: `lib-kids` (public), `lib-adult` (public), `lib-vault` (private).
   - Seed items in all 3 libraries, FTS5 entries, user favorites across all 3 libraries, and a public playlist containing items from all 3 libraries (`[kids_id, adult_id, vault_id]`).
   - With `kids_env = LibraryAccessEnvelope { unlocked_private_ids: vec!["lib-vault".into()], allowed_library_ids: Some(vec!["lib-kids".into()]) }`:
     - `find_recently_added_paginated_for_user_with_access`, `find_custom_paginated_with_access` (even with `FilterNode::Not(...)` / `FilterNode::Or(...)`), `get_catalog_facets_with_access`, and `SearchRepository::search_with_access` return **only** `lib-kids` items/facets (possessing an unlock token for `lib-vault` does NOT bypass `allowed_library_ids`).
     - With `empty_env = LibraryAccessEnvelope { unlocked_private_ids: vec![], allowed_library_ids: Some(vec![]) }`, every query returns empty `(vec![], 0)` without SQL syntax error.
     - `FavoritesRepository::list_favorites_with_access` with `allowed = ["lib-kids", "lib-vault"]` and `unlocked = []` returns `locked_count == 1` (only `lib-vault`, completely excluding `lib-adult` from both visible items and `locked_item_count`).
     - `PlaylistRepository::get_playlist_items_with_access` and `get_playlist_summary_for_user_with_access` with `allowed = ["lib-kids"]` omit both `lib-adult` and `lib-vault` from `items`, `item_count`, `cover_poster_urls`, and `locked_item_count` (`locked_item_count == 0` because `lib-vault` is disallowed!), while `reorder_visible_items_with_access` preserves hidden `lib-adult` and `lib-vault` rows intact in `playlist_items`!

- [ ] **Step 2: Run `cargo test -p kadr-storage --test library_access_repo_test` to verify failure**

Run: `cargo test -p kadr-storage --test library_access_repo_test`
Expected: FAIL to compile because `AdminCannotBeRestricted`, `UnknownLibrary`, and `*_with_access` methods do not exist yet.

- [ ] **Step 3: Add migration `019_user_library_access.sql`, extend `UserRepository`, and implement `library_access_clause` + `*_with_access` across `kadr-storage`**

1. Create `crates/kadr-storage/src/migrations/019_user_library_access.sql`:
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
   Register `M::up(include_str!("migrations/019_user_library_access.sql")),` in `crates/kadr-storage/src/migrations.rs`.

2. Update `crates/kadr-storage/src/repos/user_repo.rs`:
   - Add `AdminCannotBeRestricted` and `UnknownLibrary(String)` to `UserMutationError`.
   - Add `pub library_access_mode: Option<LibraryAccessMode>` and `pub allowed_library_ids: Option<Vec<String>>` to `UserUpdatePatch` (use `..Default::default()` in existing `UserUpdatePatch` struct literals).
   - Add `normalize_library_ids(ids: &[String]) -> Vec<String>` (trim, drop empty, `sort()`, `dedup()`), `verify_libraries_exist(tx: &rusqlite::Connection, ids: &[String]) -> std::result::Result<(), UserMutationError>`, and `replace_user_library_access(tx: &rusqlite::Connection, user_id: &str, ids: &[String]) -> Result<()>`.
   - Select `library_access_mode` in `map_user_row` (`SELECT id, username, pin_hash, role, created_at, avatar_color, token_version, library_access_mode FROM users`) and hydrate `allowed_library_ids` (`ORDER BY library_id ASC`) in `get_by_id`, `get_by_username`, `delete_guarded`, and via a single batch query `SELECT user_id, library_id FROM user_library_access ORDER BY library_id ASC` in `list_all`.
   - Enforce `AdminCannotBeRestricted` and `UnknownLibrary` in `create_strict` and `update_profile` per Spec §3.2; ensure `create` also persists `library_access_mode` and syncs `user_library_access` when `Selected` so test fixtures using `user_repo.create(&user)` work seamlessly!

3. Update `crates/kadr-storage/src/repos/widget_queries.rs` & `media_item_repo.rs`:
   - Implement `pub fn library_access_clause(access: &LibraryAccessEnvelope, exclude_private: bool) -> (String, Vec<Value>)`:
     ```rust
     pub fn library_access_clause(
         access: &LibraryAccessEnvelope,
         exclude_private: bool,
     ) -> (String, Vec<Value>) {
         if let Some(ref allowed) = access.allowed_library_ids {
             if allowed.is_empty() {
                 return ("(0 = 1)".to_string(), Vec::new());
             }
         }

         let mut parts = Vec::new();
         let mut params = Vec::new();

         if let Some(ref allowed) = access.allowed_library_ids {
             let ph = allowed.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
             parts.push(format!("(l.id IN ({ph}))"));
             for id in allowed {
                 params.push(Value::Text(id.clone()));
             }
         }

         if exclude_private {
             parts.push("(l.is_private = 0)".to_string());
         } else {
             let (priv_sql, priv_params) = privacy_clause(&access.unlocked_private_ids);
             parts.push(priv_sql);
             params.extend(priv_params);
         }

         (format!("({})", parts.join(" AND ")), params)
     }
     ```
   - Implement `build_filter_envelope_for_user_with_access` using `library_access_clause(access, exclude_private)`, and make `build_filter_envelope_for_user` delegate via `LibraryAccessEnvelope::unrestricted(unlocked_ids.to_vec())`.
   - Implement all `*_with_access` methods on `WidgetQueries` and `MediaItemRepository` (keeping existing `unlocked_ids: &[String]` methods as thin wrappers delegating to `LibraryAccessEnvelope::unrestricted(unlocked_ids.to_vec())`), including `MediaItemRepository::find_episodes_by_series_with_access(&self, series_title: &str, access: &LibraryAccessEnvelope)` which joins `libraries l ON m.library_id = l.id` and applies `library_access_clause(access, false)`.

4. Update `SearchRepository`, `FavoritesRepository`, and `PlaylistRepository`:
   - `SearchRepository::search_with_access`: replace `privacy_clause(unlocked_ids)` with `library_access_clause(access, false)` (and short-circuit before SQLite if `query.library_id` is outside `access`). Keep `search(...)` delegating to `search_with_access`.
   - `FavoritesRepository::list_favorites_with_access`: scope `locked_count` to `access.allowed_library_ids` (`0` when `Some([])`, `AND l.id IN (...)` when `Some(non_empty)`) and call `build_filter_envelope_for_user_with_access`. Keep `list_favorites(...)` delegating to `list_favorites_with_access`.
   - `PlaylistRepository`: distinguish 3 states per item row using `access: &LibraryAccessEnvelope`:
     1. `!access.can_access_library(lib_id)` -> **disallowed** (omitted completely from `items`, `item_count`, `cover_poster_urls`, AND `locked_item_count`; preserved untouched in `reorder_visible_items_with_access`).
     2. `access.can_access_library(lib_id)` && `is_private == 1` && not unlocked -> **locked** (omitted from `items` and `cover_poster_urls`, increments `locked_item_count`, preserved untouched in `reorder_visible_items_with_access`).
     3. `access.is_library_visible(lib_id, is_private != 0)` -> **visible**.

- [ ] **Step 4: Run all `kadr-storage` tests and workspace clippy**

Run: `cargo test -p kadr-storage && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS (all existing storage suites + new `library_access_repo_test` green).

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-storage crates/kadr-server/src/api/user_routes.rs
git commit -m "feat(storage): add migration 019, user library grants, and SQL LibraryAccessEnvelope"
```

---

### Task 3: In-Memory `UserAuthTracker` Policy Cache, `AuthUser`, `access_guard` & Admin User Endpoints (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/auth/tracker.rs`
- Modify: `crates/kadr-server/src/auth/jwt.rs`
- Create: `crates/kadr-server/src/api/access_guard.rs`
- Modify: `crates/kadr-server/src/api/mod.rs`
- Modify: `crates/kadr-server/src/api/auth_routes.rs`
- Modify: `crates/kadr-server/src/api/user_routes.rs`
- Modify: `crates/kadr-server/src/api/library_routes.rs:535-595` (`delete_library` calls `tracker.prune_deleted_library(&id)`)
- Modify: `crates/kadr-server/tests/jwt_test.rs` & `crates/kadr-server/tests/e2e_user_lifecycle_test.rs`

**Interfaces:**
- Consumes: `LibraryAccessMode`, `LibraryAccessEnvelope`, `User`, `UserMutationError`, `UserUpdatePatch` from Tasks 1–2.
- Produces:
  - `UserAuthSnapshot { username, role, token_version, library_access_mode: LibraryAccessMode, allowed_library_ids: Arc<HashSet<String>> }`
  - `UserAuthTracker::prune_deleted_library(&self, library_id: &str)`
  - `AuthUser`:
    - `pub library_access_mode: LibraryAccessMode`
    - `pub allowed_library_ids: Option<Arc<HashSet<String>>>` (`None` when `Admin` or `All`, `Some(Arc<HashSet<String>>)` when `Standard` + `Selected`)
    - `pub fn unrestricted(id: impl Into<String>, username: impl Into<String>, role: UserRole) -> Self`
    - `pub fn from_user(user: &User) -> Self`
    - `pub fn can_access_library(&self, library_id: &str) -> bool`
    - `pub fn sorted_allowed_library_ids(&self) -> Vec<String>`
    - `pub fn access_envelope(&self, unlocked: &UnlockedLibraries) -> LibraryAccessEnvelope`
  - `crate::api::access_guard`:
    - `pub enum LibraryDenial { Forbidden, Locked }` (`impl IntoResponse` + `pub fn into_api_error(self) -> (StatusCode, Json<serde_json::Value>)`)
    - `pub fn check_user_library_access(user: &AuthUser, library: &Library, unlocked: &UnlockedLibraries) -> Result<(), LibraryDenial>`
    - `pub fn check_optional_user_asset_access(user: Option<&AuthUser>, library: &Library, unlocked: &UnlockedLibraries) -> Result<(), LibraryDenial>`
  - `GET /api/v1/users` (`RequireAdmin` -> `Json<Vec<AdminUserView>>`), extended `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, and `AuthUserSummary`.

- [ ] **Step 1: Write failing tests in `crates/kadr-server/tests/jwt_test.rs` and `crates/kadr-server/tests/e2e_user_lifecycle_test.rs`**

Add tests verifying:
1. `jwt_test.rs`:
   - `UserAuthTracker` hydrates `library_access_mode: Selected` and `allowed_library_ids` into `AuthUser` without extra DB queries on subsequent requests.
   - `tracker.upsert(&updated_user)` updates `allowed_library_ids` live while keeping `token_version` unchanged so the existing JWT immediately sees the new allowlist!
   - `tracker.prune_deleted_library("lib-old")` immediately removes `"lib-old"` from in-memory `Selected` snapshots.
2. `e2e_user_lifecycle_test.rs`:
   - `POST /api/v1/users` with `role: "standard"`, `library_access_mode: "selected"`, `allowed_library_ids: ["lib-kids"]` returns `201` `AdminUserView` with `library_access_mode == "selected"` and `allowed_library_ids == ["lib-kids"]`.
   - `GET /api/v1/users` (`Admin` only; `403` for `Standard`, `401` unauthenticated) returns `AdminUserView[]` with `library_access_mode` and `allowed_library_ids`, whereas public `GET /api/v1/users/profiles` still omits `allowed_library_ids`.
   - `POST /api/v1/users` or `PATCH /api/v1/users/{id}` with `role: "admin"` and `library_access_mode: "selected"` returns `400` `ADMIN_CANNOT_BE_RESTRICTED`; unknown library ID returns `400` `UNKNOWN_LIBRARY`.
   - `GET /api/v1/auth/me` for the `Kids` user returns `library_access_mode: "selected"` and `allowed_library_ids: ["lib-kids"]`, and updates immediately after Admin `PATCH /api/v1/users/{kids_id}` without invalidating `Kids`'s JWT!

- [ ] **Step 2: Run targeted tests to verify failure**

Run: `cargo test -p kadr-server --test jwt_test && cargo test -p kadr-server --test e2e_user_lifecycle_test`
Expected: FAIL because new tracker methods, `AuthUser` fields, and `GET /api/v1/users` do not exist yet.

- [ ] **Step 3: Implement `UserAuthTracker`, `AuthUser`, `access_guard`, and `user_routes` / `auth_routes` extensions**

1. Update `crates/kadr-server/src/auth/tracker.rs`:
   - Build `UserAuthSnapshot::from_user(user: &User)` storing `library_access_mode` (`All` if `Admin`) and `Arc::new(user.allowed_library_ids.iter().cloned().collect())` when `Standard` + `Selected` (empty `Arc<HashSet<String>>` otherwise).
   - Build `UserAuthSnapshot::to_auth_user(&self, id: String) -> AuthUser`.
   - Implement `pub fn prune_deleted_library(&self, library_id: &str)` which acquires the write lock and updates any `Selected` snapshot containing `library_id` via `Arc::make_mut(&mut snap.allowed_library_ids).remove(library_id)`.

2. Update `crates/kadr-server/src/auth/jwt.rs`:
   - Extend `AuthUser` with `pub library_access_mode: LibraryAccessMode` and `pub allowed_library_ids: Option<Arc<HashSet<String>>>`.
   - Implement `unrestricted`, `from_user`, `can_access_library`, `sorted_allowed_library_ids`, and `access_envelope(&self, unlocked: &UnlockedLibraries) -> LibraryAccessEnvelope`.

3. Create `crates/kadr-server/src/api/access_guard.rs` and export `pub mod access_guard;` in `crates/kadr-server/src/api/mod.rs`:
   ```rust
   use axum::{
       http::StatusCode,
       response::{IntoResponse, Response},
       Json,
   };
   use kadr_core::models::Library;

   use crate::api::unlock_token::UnlockedLibraries;
   use crate::auth::jwt::AuthUser;

   #[derive(Debug, Clone, Copy, PartialEq, Eq)]
   pub enum LibraryDenial {
       Forbidden,
       Locked,
   }

   impl LibraryDenial {
       pub fn into_api_error(self) -> (StatusCode, Json<serde_json::Value>) {
           match self {
               Self::Forbidden => (
                   StatusCode::FORBIDDEN,
                   Json(serde_json::json!({
                       "error": "LIBRARY_FORBIDDEN",
                       "code": "LIBRARY_FORBIDDEN",
                   })),
               ),
               Self::Locked => (
                   StatusCode::FORBIDDEN,
                   Json(serde_json::json!({
                       "error": "LIBRARY_LOCKED",
                       "code": "LIBRARY_LOCKED",
                   })),
               ),
           }
       }
   }

   impl IntoResponse for LibraryDenial {
       fn into_response(self) -> Response {
           self.into_api_error().into_response()
       }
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

4. Update `crates/kadr-server/src/api/auth_routes.rs`, `user_routes.rs`, `library_routes.rs`, and `mod.rs`:
   - Extend `AuthUserSummary` with `pub library_access_mode: LibraryAccessMode` and `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub allowed_library_ids: Vec<String>` (`AuthUserSummary::from_user` & `AuthUserSummary::from_auth_user`).
   - Add `AdminUserView` + `list_users_for_admin(_admin: RequireAdmin, Extension(user_repo): Extension<UserRepository>) -> Response` in `user_routes.rs`, and wire `.route("/api/v1/users", get(user_routes::list_users_for_admin).post(user_routes::create_user))` in `crates/kadr-server/src/api/mod.rs`.
   - Extend `CreateUserRequest` and `AdminUpdateUserRequest` with `library_access_mode: Option<LibraryAccessMode>` and `allowed_library_ids: Option<Vec<String>>`; map `UserMutationError::AdminCannotBeRestricted` -> `400 ADMIN_CANNOT_BE_RESTRICTED` and `UserMutationError::UnknownLibrary(id)` -> `400 UNKNOWN_LIBRARY`.
   - In `library_routes::delete_library`, accept `Extension(tracker): Extension<crate::auth::UserAuthTracker>` and call `tracker.prune_deleted_library(&id);` right after `lib_repo.delete(&id)` succeeds.

- [ ] **Step 4: Run `jwt_test`, `e2e_user_lifecycle_test`, and `cargo clippy`**

Run: `cargo test -p kadr-server --test jwt_test && cargo test -p kadr-server --test e2e_user_lifecycle_test && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS with zero warnings.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-server
git commit -m "feat(server): cache library RBAC in UserAuthTracker and add admin user access APIs"
```

---

### Task 4: Catalog, Screen, Widget, Search, Favorites, Playlists, Playback & SSE RBAC Enforcement (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/api/unlock_token.rs`
- Modify: `crates/kadr-server/src/resolver/card.rs`
- Modify: `crates/kadr-server/src/resolver/resolver.rs`
- Modify: `crates/kadr-server/src/api/library_routes.rs` (`list_libraries`, `unlock_library`, `browse_library_folders`)
- Modify: `crates/kadr-server/src/api/screen_routes.rs` (`list_screens`, `get_screen`, `save_screen_handler`, `delete_screen_handler`)
- Modify: `crates/kadr-server/src/api/widget_routes.rs` (`get_widget_data`, `get_catalog_facets`, `preview_widget`)
- Modify: `crates/kadr-server/src/api/search_routes.rs` (`search_media`)
- Modify: `crates/kadr-server/src/api/item_routes.rs` (`get_item_details`)
- Modify: `crates/kadr-server/src/api/audio_routes.rs` (`list_audio_tracks`)
- Modify: `crates/kadr-server/src/api/metadata_routes.rs` (`auto_enrich_item`, `auto_enrich_batch`)
- Modify: `crates/kadr-server/src/playback/handlers.rs` (`create_session`, `get_playback_state`, `set_playback_state`, `set_playback_states_batch`, `list_continue_watching`, `report_client_playback_error`)
- Modify: `crates/kadr-server/src/api/favorite_routes.rs` (`list_favorites`, `add_favorite`, `remove_favorite`)
- Modify: `crates/kadr-server/src/api/playlist_routes.rs` (`list_playlists`, `get_playlist`, `add_playlist_items`, `reorder_playlist_items`)
- Modify: `crates/kadr-server/src/api/events_routes.rs` (`stream_events`)
- Modify: Existing tests calling unauthenticated `/api/v1/libraries` or `/folders` (`crates/kadr-server/tests/library_routes_test.rs`, `crates/kadr-server/tests/library_folder_routes_test.rs`, `crates/kadr-server/tests/multi_path_library_routes_test.rs`, `crates/kadr-server/tests/library_screens_sync_test.rs`)

**Interfaces:**
- Consumes: `AuthUser`, `access_guard`, `LibraryAccessEnvelope`, and `kadr-storage` `*_with_access` methods from Tasks 1–3.
- Produces:
  - `UnlockedLibraries::raw_token_for(&self, library_id: &str) -> Option<&str>` and `UnlockedLibraries::decorate_private_asset_url(&self, library_id: &str, url: String) -> String` (attaches `unlocked=<raw_token>` when `raw_token_for(library_id)` is `Some`, leaving non-private URLs completely unchanged!).
  - `WidgetResolver`:
    - `resolve_screen_with_access(&self, screen: ScreenLayout, user_id: &str, access: &LibraryAccessEnvelope, unlocked: &UnlockedLibraries, default_library_id: Option<&str>, active_minutes: u16) -> ScreenLayout`
    - `resolve_widget_data_with_access(&self, binding: &WidgetQueryBinding, user_id: &str, offset: u32, access: &LibraryAccessEnvelope, unlocked: &UnlockedLibraries, default_library_id: Option<&str>) -> Result<(Vec<CardViewModel>, Option<u32>, Option<u64>)>`
    - `resolve_item_details_with_access(&self, item_id: i64, user_id: &str, access: &LibraryAccessEnvelope, unlocked: &UnlockedLibraries) -> Result<Option<ItemDetailsPayload>>`

- [ ] **Step 1: Write failing catalog/screen/search/playlist/favorite RBAC tests**

Create `crates/kadr-server/tests/e2e_library_rbac_test.rs` (Part A — catalog, screens, widgets, facets, search, item details, favorites, playlists, playback, unlock, folders, and SSE):
- Seed `Admin`, `Family` (`Standard`, `All`), and `Kids` (`Standard`, `Selected: ["lib-kids"]`), plus 3 libraries (`lib-kids` public, `lib-adult` public, `lib-vault` private with PIN `4321`).
- Assert:
  1. Unauthenticated `GET /api/v1/libraries`, `POST /api/v1/libraries/lib-vault/unlock`, and `GET /api/v1/libraries/lib-kids/folders` return `401 Unauthorized`.
  2. For `Kids`:
     - `GET /api/v1/libraries` returns only `["lib-kids"]`.
     - `POST /api/v1/libraries/lib-vault/unlock` with PIN `4321` returns `403 LIBRARY_FORBIDDEN` (even with valid PIN!).
     - `GET /api/v1/libraries/lib-adult/folders` returns `403 LIBRARY_FORBIDDEN`.
     - `GET /api/v1/screens` omits `lib-adult` and `lib-vault` screens; `GET /api/v1/screens/{lib_adult_id}`, `PUT /api/v1/screens/{lib_adult_id}?scope=user`, and `DELETE /api/v1/screens/{lib_adult_id}?scope=user` return `403 LIBRARY_FORBIDDEN`.
     - `GET /api/v1/screens/home`, `GET /api/v1/widgets/{id}/data`, `POST /api/v1/widgets/preview` (even with `FilterNode::Not` or explicit `library_id: "lib-adult"`), `GET /api/v1/catalog/facets`, and `GET /api/v1/search?q=...` return **zero** items/facets from `lib-adult` or `lib-vault` (and explicit `?library_id=lib-adult` on `/catalog/facets` or `/search` returns `403 LIBRARY_FORBIDDEN`).
     - `GET /api/v1/items/{adult_item_id}`, `GET /api/v1/items/{adult_item_id}/audio-tracks`, `POST /api/v1/items/{adult_item_id}/enrich`, `PUT /api/v1/favorites/{adult_item_id}`, `POST /api/v1/playback/sessions`, `PUT /api/v1/playback/states/{adult_item_id}`, and `POST /api/v1/playlists/{kids_playlist}/items` (with `adult_item_id`) all return `403 LIBRARY_FORBIDDEN`.
     - Shared public playlist created by `Admin` with `[kids_item, adult_item, vault_item]`: when `Kids` calls `GET /api/v1/playlists` and `GET /api/v1/playlists/{id}`, `Kids` sees only `kids_item` (`item_count == 1`, `locked_item_count == 0`), and when `Admin` creates a new library `lib-horror`, `Family` (`All`) immediately sees `lib-horror` while `Kids` (`Selected`) does NOT!

- [ ] **Step 2: Run `cargo test -p kadr-server --test e2e_library_rbac_test` to verify failure**

Run: `cargo test -p kadr-server --test e2e_library_rbac_test`
Expected: FAIL (unauthenticated `/libraries` returns `200`, `Kids` sees `lib-adult` items, etc.).

- [ ] **Step 3: Implement `UnlockedLibraries` token decoration, `WidgetResolver` `*_with_access`, and route RBAC enforcement**

1. In `crates/kadr-server/src/api/unlock_token.rs`:
   - Store `ids: HashSet<String>` and `raw_tokens: HashMap<String, String>` inside `UnlockedLibraries` (preserving `Deref<Target = HashSet<String>>`, `UnlockedLibraries::new(ids)`, `is_unlocked`, and `to_vec` so every existing caller compiles unchanged!).
   - Add `pub fn raw_token_for(&self, library_id: &str) -> Option<&str>` and `pub fn decorate_private_asset_url(&self, library_id: &str, url: String) -> String` (when `raw_token_for(library_id)` is `Some(tok)` and `!url.contains("unlocked=")` and `url.starts_with("/api/v1/")`, appends `?unlocked=<urlencoded>` or `&unlocked=<urlencoded>`).

2. In `crates/kadr-server/src/resolver/resolver.rs`:
   - Add `resolve_screen_with_access`, `resolve_widget_data_with_access`, and `resolve_item_details_with_access` routing every query macro (`RecentlyAdded`, `ContinueWatching`, `TopRated`, `Genre`, `LibraryItems`, `CustomQuery`, `Playlists`, `Favorites`, `Spotlight`, and `Show` child episodes) through `&LibraryAccessEnvelope` (`*_with_access` methods from Task 2), and decorating emitted `CardViewModel` `poster_url` / `backdrop_url` and `PlaylistSummary::cover_poster_urls` via `unlocked.decorate_private_asset_url(...)` when unlocked!
   - Also update `resolve_library_id_for_screen` when matching generic `ScreenId::Movies` / `ScreenId::Shows` for a restricted user (or check resolved library via `auth_user.can_access_library`): if a restricted user has access to a second `Movie` library `lib-kids-movies` when `Movies` (`lib-adult-movies`) is disallowed, `resolve_library_id_for_screen_for_user` picks from libraries `user.can_access_library(&l.id)`!

3. Update routes:
   - `library_routes.rs`:
     - `list_libraries`: require `auth_user: AuthUser`, filter `libs.retain(|l| auth_user.can_access_library(&l.id))`.
     - `unlock_library`: require `auth_user: AuthUser`; right after loading `library`, if `!auth_user.can_access_library(&library.id)`, return `LibraryDenial::Forbidden.into_response()` **before** `limiter.check(&ip)` / PIN verification.
     - `browse_library_folders`: require `auth_user: AuthUser` (replacing `Option<AuthUser>`), run `check_user_library_access(&auth_user, &library, &unlocked)`, and decorate card `poster_url` / `FolderImageEntry.url` via `unlocked.decorate_private_asset_url(&library.id, ...)`.
   - `screen_routes.rs`:
     - `list_screens`: filter out any screen whose `resolver.resolve_library_id_for_screen_with_registry(&id, &registry).await` is `Some(lib_id)` where `!auth_user.can_access_library(&lib_id)` (note: inject `Extension(resolver): Extension<Arc<WidgetResolver>>` in `list_screens`).
     - `get_screen`, `save_screen_handler`, `delete_screen_handler`: if the target screen resolves to a library ID `lib_id` and `!auth_user.can_access_library(&lib_id)`, return `Err(LibraryDenial::Forbidden.into_api_error())`; in `get_screen`, hydrate via `resolver.resolve_screen_with_access(...)`.
   - `widget_routes.rs`:
     - `get_widget_data` & `preview_widget`: if `default_library_id` or `binding.filters.library_id` or `QueryMacro::LibraryItems { library_id }` specifies a `lib_id` where `!auth_user.can_access_library(&lib_id)`, return `Err(LibraryDenial::Forbidden.into_api_error())`; resolve via `resolve_widget_data_with_access`.
     - `get_catalog_facets`: if `query.library_id` is `Some(lid)` and `!auth_user.can_access_library(lid)`, return `Err(LibraryDenial::Forbidden.into_api_error())`; call `media_repo.get_catalog_facets_with_access(library_id, &auth_user.access_envelope(&unlocked))`.
   - `search_routes.rs`: if `query.library_id` is `Some(ref lid)` (non-empty) and `!auth_user.can_access_library(lid)`, return `LibraryDenial::Forbidden`; run `search_repo.search_with_access(&auth_user.id, &query, &auth_user.access_envelope(&unlocked))` and decorate result `poster_url`/`backdrop_url` when `unlocked.raw_token_for(&item.library_id)` is `Some`.
   - `item_routes.rs`, `audio_routes.rs`, `metadata_routes.rs`: enforce `check_user_library_access(&auth_user, &lib, &unlocked)` on `get_item_details` (plus `resolve_item_details_with_access`), `list_audio_tracks`, and `auto_enrich_item`; in `auto_enrich_batch`, skip any item whose library fails `check_user_library_access`.
   - `playback/handlers.rs`: in `create_session`, `get_playback_state`, `set_playback_state`, and `set_playback_states_batch`, verify target item(s)'s `library_id` passes `auth_user.can_access_library` (`403 LIBRARY_FORBIDDEN`); in `list_continue_watching`, filter via `auth_user.access_envelope(&unlocked)` and decorate unlocked private poster URLs.
   - `favorite_routes.rs` & `playlist_routes.rs`: enforce `check_user_library_access` when adding/removing favorites or adding playlist items (and filter show/folder expansion by `access_envelope`), and use `*_with_access` on `list_favorites`, `list_playlists`, `get_playlist`, and `reorder_playlist_items`.
   - `events_routes.rs`: accept `auth_user: Option<AuthUser>` in `stream_events`; when `Some(ref user)` is present, skip `SystemEvent::LibraryUpdated { ref library_id, .. }` if `!user.can_access_library(library_id)` and skip `PlaybackError` / `SystemTelemetry` / `PluginError` if `user.role != UserRole::Admin`.
   - Update existing unauthenticated `/api/v1/libraries` and `/folders` requests in `library_routes_test.rs`, `library_folder_routes_test.rs`, `multi_path_library_routes_test.rs`, and `library_screens_sync_test.rs` to include `Authorization: Bearer <token>` (converting any legacy "public list libraries" assertion to verify `401` unauthenticated + `200` authenticated).

- [ ] **Step 4: Run server tests to verify green**

Run: `cargo test -p kadr-server --test e2e_library_rbac_test --test library_routes_test --test library_folder_routes_test --test screen_routes_test --test search_routes_test --test e2e_favorites_test --test e2e_playlists_test --test events_routes_test && cargo clippy --workspace --all-targets -- -D warnings`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add crates/kadr-server
git commit -m "feat(server): enforce per-user library RBAC across catalog, search, playlists, and playback"
```

---

### Task 5: Direct Stream, HLS, Storyboard, Artwork & Subtitle Auth Hardening (`kadr-server`)

**Files:**
- Modify: `crates/kadr-server/src/streaming/handler.rs`
- Modify: `crates/kadr-server/src/api/hls_routes.rs`
- Modify: `crates/kadr-server/src/api/storyboard_routes.rs`
- Modify: `crates/kadr-server/src/api/artwork_routes.rs`
- Modify: `crates/kadr-server/src/api/library_routes.rs` (`get_library_thumbnail`, `get_library_image`)
- Modify: `crates/kadr-server/src/api/subtitle_routes.rs`
- Modify: `crates/kadr-server/tests/{private_streaming_auth_test,hls_routes_test,e2e_hls_transcoding_test,artwork_routes_test,subtitle_routes_test,e2e_library_rbac_test}.rs`

**Interfaces:**
- Consumes: `AuthUser`, `Option<AuthUser>`, `UnlockedLibraries`, `check_user_library_access`, `check_optional_user_asset_access` from Tasks 3–4.
- Produces:
  - Mandatory `AuthUser` + `check_user_library_access` on `/api/v1/stream/{item_id}`, `/api/v1/media/{item_id}/hls/*` (with `Bearer` -> `?token=` rewrite on `master.m3u8` segment URLs and UUID validation preserved), and `/api/v1/media/{item_id}/storyboard*` + `/frame`.
  - `Option<AuthUser>` + `UnlockedLibraries` + `check_optional_user_asset_access` on `/api/v1/artwork/{item_id}/{poster|backdrop}`, `/api/v1/libraries/{id}/{thumbnail|image}`, and `/api/v1/subtitles/{subtitle_id}/stream.vtt`.
  - `check_user_library_access` on `/api/v1/items/{id}/subtitles`, `/api/v1/subtitles/{id}/search`, `POST /api/v1/subtitles/{id}/download`, and `DELETE /api/v1/subtitles/{subtitle_id}`.

- [ ] **Step 1: Extend `crates/kadr-server/tests/e2e_library_rbac_test.rs` (Part B — media, HLS, storyboard, artwork, subtitles, and live revocation)**

Add tests verifying:
1. Unauthenticated requests to `GET /api/v1/stream/{kids_item}`, `GET /api/v1/media/{kids_item}/hls/master.m3u8`, `GET /api/v1/media/{kids_item}/hls/{uuid}/segment_0000.ts`, `DELETE /api/v1/media/{kids_item}/hls/sessions/{uuid}`, `GET /api/v1/media/{kids_item}/storyboard`, `GET /api/v1/media/{kids_item}/storyboard/0.jpg`, and `GET /api/v1/media/{kids_item}/frame?t=0` ALL return `401 Unauthorized`.
2. Unauthenticated requests to non-private `GET /api/v1/artwork/{kids_item}/poster` and `GET /api/v1/subtitles/{kids_sub_id}/stream.vtt` return `200 OK` (Smart TV compatibility), while unauthenticated requests to **private** `GET /api/v1/artwork/{vault_item}/poster` and `GET /api/v1/subtitles/{vault_sub_id}/stream.vtt` without `?unlocked=` return `403 LIBRARY_LOCKED` (and `200 OK` with `?unlocked=<vault_unlock_token>`)!
3. Authenticated `Kids` requests (`Bearer` or `?token=<kids_jwt>`) to `adult_item` or `vault_item` (even WITH `?unlocked=<vault_unlock_token>`!) across `/stream/{id}`, `/hls/master.m3u8`, `/storyboard`, `/frame`, `/artwork/{id}/poster`, `/artwork/{id}/backdrop`, `/libraries/{adult_id}/image`, `/libraries/{adult_id}/thumbnail`, `/items/{id}/subtitles`, and `/subtitles/{sub_id}/stream.vtt` ALL return `403 LIBRARY_FORBIDDEN`!
4. When an authorized user calls `GET /api/v1/media/{kids_item}/hls/master.m3u8` using `Authorization: Bearer <jwt>` (without `?token=` in query string), the rewritten `segment_0000.ts` lines inside the `.m3u8` playlist automatically include `token=<jwt>` so `<video>` / `hls.js` segment fetches succeed against the `AuthUser`-protected `stream_segment` handler!
5. Live policy update: Admin calls `PATCH /api/v1/users/{kids_id}` granting `["lib-kids", "lib-adult"]` -> `Kids`'s **existing** JWT immediately streams `adult_item` (`200`/`206`); Admin removes `"lib-adult"` -> `Kids`'s existing JWT immediately gets `403 LIBRARY_FORBIDDEN` on `adult_item` while still streaming `kids_item`!

- [ ] **Step 2: Run `cargo test -p kadr-server --test e2e_library_rbac_test` to verify failure**

Run: `cargo test -p kadr-server --test e2e_library_rbac_test`
Expected: FAIL on unauthenticated `401` and `403 LIBRARY_FORBIDDEN` media/asset assertions.

- [ ] **Step 3: Implement media & asset auth hardening and update legacy unauthenticated media tests**

1. `crates/kadr-server/src/streaming/handler.rs`:
   - Change `auth_user: Option<AuthUser>` on `stream_media_item` to `auth_user: AuthUser`.
   - Replace the manual `lib.is_private && !unlocked.is_unlocked` check with `check_user_library_access(&auth_user, &lib, &unlocked)` (returning `denial.into_response()` on `Err(denial)`), and pass `Some(&auth_user.id)` to plugin playback resolution.

2. `crates/kadr-server/src/api/hls_routes.rs`:
   - In `master_playlist`: require `auth_user: AuthUser` and extract `headers: axum::http::HeaderMap`; validate `check_user_library_access(&auth_user, &lib, &unlocked)`. When building `forwarded_auth_query`, extract `token` from `raw_query` or fall back to `headers.get(header::AUTHORIZATION)` (`Bearer <jwt>`) so rewritten `segment_XXXX.ts` URLs always include `token=<jwt>`!
   - In `stream_segment` and `delete_session`: validate `Uuid::parse_str(&session_id)` first (preserving `400 Bad Request` on malformed UUIDs for `hls_routes_test`), or extract `auth_user: AuthUser` after/alongside path validation (note: in Axum, put `Path(...)` before `auth_user: AuthUser` or accept `auth_user: Option<AuthUser>` and return `401` right after `Uuid::parse_str` + `parse_segment_seq` if `None` — returning `401` with `{"error": "Missing authorization token"}` or forwarding `AuthUser` rejection! Even cleaner: run `Uuid::parse_str` first inside the handler if using `Result<AuthUser, Response>` extractor! In Axum 0.8, `auth_result: Result<AuthUser, Response>` is built-in for any `FromRequestParts<Rejection = Response>`!). Using `auth_result: Result<AuthUser, Response>` lets `stream_segment` and `delete_session` validate `Uuid::parse_str` & `parse_segment_seq` -> `400` first, then `let auth_user = auth_result?;` -> `401`, then `check_user_library_access(&auth_user, &lib, &unlocked)` -> `403`!

3. `crates/kadr-server/src/api/storyboard_routes.rs`:
   - Require `auth_user: AuthUser` on `get_storyboard_manifest`, `get_storyboard_sheet`, and `get_single_frame`, and pass `&auth_user` into `load_and_authorize_item` to enforce `check_user_library_access(&auth_user, &lib, &unlocked)`.

4. `crates/kadr-server/src/api/artwork_routes.rs`, `library_routes.rs` (`get_library_thumbnail`, `get_library_image`), and `subtitle_routes.rs`:
   - `artwork_routes.rs`: accept `auth_user: Option<AuthUser>`, `unlocked: UnlockedLibraries`, `Extension(lib_repo): Extension<LibraryRepository>` on `get_poster` and `get_backdrop`; load `lib_repo.get_by_id(&item.library_id)` and enforce `check_optional_user_asset_access(auth_user.as_ref(), &lib, &unlocked)`.
   - `library_routes.rs`: accept `auth_user: Option<AuthUser>` on `get_library_thumbnail` and `get_library_image` and enforce `check_optional_user_asset_access(auth_user.as_ref(), &library, &unlocked)`.
   - `subtitle_routes.rs`:
     - On `stream_webvtt`: accept `auth_user: Option<AuthUser>`, `unlocked: UnlockedLibraries`, `Extension(lib_repo): Extension<LibraryRepository>`, `Extension(media_repo): Extension<MediaItemRepository>`; look up the subtitle track (`subtitle_service.get_track(subtitle_id)` -> `media_item_id` -> `media_repo.get_by_id` -> `lib_repo.get_by_id`) and enforce `check_optional_user_asset_access(auth_user.as_ref(), &lib, &unlocked)` before streaming `.vtt`.
     - On `list_subtitles`, `search_online_subtitles`, `download_subtitle`, and `delete_subtitle`: accept `unlocked: UnlockedLibraries` + `Extension(lib_repo): Extension<LibraryRepository>` and enforce `check_user_library_access(&auth_user, &lib, &unlocked)`.

5. Update existing tests in `private_streaming_auth_test.rs`, `hls_routes_test.rs`, `e2e_hls_transcoding_test.rs` (if present), `storyboard_routes_test.rs`, `streaming_test.rs`, `artwork_routes_test.rs`, and `subtitle_routes_test.rs` so authenticated test cases pass `Authorization: Bearer <token>` or `?token=<token>`.

- [ ] **Step 4: Run full Rust test suite & clippy**

Run: `cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
Expected: 100% PASS across all crates and integration test suites.

- [ ] **Step 5: Commit**

```bash
git add crates/
git commit -m "feat(server): harden streaming, HLS, storyboard, artwork, and subtitle auth with library RBAC"
```

---

### Task 6: Web Client Library Access UI (`UsersPanel`), Media URL Auth Helpers & Documentation

**Files:**
- Modify: `web/src/types/index.ts:4-57`
- Modify: `web/src/api/client.ts`
- Modify: `web/src/components/browse/FolderBrowser.tsx`
- Modify: `web/src/components/admin/AdminDashboard.tsx`
- Modify: `web/src/components/admin/UsersPanel.tsx`
- Modify: `web/src/api/client.test.ts`
- Modify: `web/src/components/admin/UsersPanel.test.tsx`
- Modify: `web/src/components/admin/AdminDashboard.test.tsx`
- Modify: `web/src/components/browse/FolderBrowser.test.tsx`
- Modify: `docs/CLIENT_GUIDE.md` & `README.md`

**Interfaces:**
- Consumes: `GET /api/v1/users`, `POST /api/v1/users`, `PATCH /api/v1/users/{id}`, `GET /api/v1/auth/me` from Task 3, and media auth query params from Tasks 4–5.
- Produces:
  - `export type LibraryAccessMode = 'all' | 'selected';` in `web/src/types/index.ts`
  - `User.library_access_mode?: LibraryAccessMode`, `User.allowed_library_ids?: string[]`
  - `CreateUserPayload` & `AdminUpdateUserPayload` with `library_access_mode?: LibraryAccessMode` and `allowed_library_ids?: string[]`
  - `api.getAdminUsers(): Promise<User[]>` (`GET /api/v1/users`)
  - `<UsersPanel libraries={libraries} ... />` with `All Libraries` vs `Selected Libraries Only` segmented toggle, library checklist (`Select All` / `Clear`, media type & `Private` badge), and `Standard` profile card badges.

- [ ] **Step 1: Write failing Vitest tests in `client.test.ts`, `UsersPanel.test.tsx`, `AdminDashboard.test.tsx`, and `FolderBrowser.test.tsx`**

1. `web/src/api/client.test.ts`:
   - `getAdminUsers()` calls `GET /api/v1/users`.
   - `getSubtitleStreamUrl(7)` delegates to `appendMediaAuthParams`, attaching both `?token=` and `&unlocked=` when present.
   - `describeApiError` maps `LIBRARY_FORBIDDEN`, `ADMIN_CANNOT_BE_RESTRICTED`, and `UNKNOWN_LIBRARY` to clear user-facing messages.
2. `web/src/components/admin/UsersPanel.test.tsx`:
   - Renders `All Libraries` badge on unrestricted `Standard` cards, `1 Library` / `2 Libraries` on `Selected` cards, and `No Libraries` badge when `library_access_mode === 'selected'` and `allowed_library_ids` is `[]`.
   - Create Profile modal: when `Standard` is selected, switching from `All Libraries` to `Selected Libraries Only` reveals the library checklist (`Movies`, `Kids`, `Private Vault` with `Private` badge), supports `Select All` / `Clear`, and submits `{ library_access_mode: 'selected', allowed_library_ids: ['lib-kids'] }` to `api.createUser`.
   - Switching role to `Admin` hides the checklist and displays `"Administrators always have access to all libraries"`.
   - Edit Profile modal: pre-populates `Selected Libraries Only` and checked libraries from `user.library_access_mode` & `user.allowed_library_ids`, and submits updated `library_access_mode` / `allowed_library_ids` to `api.updateUser`.
3. `web/src/components/admin/AdminDashboard.test.tsx` & `FolderBrowser.test.tsx`:
   - `AdminDashboard` calls `api.getAdminUsers()` (falling back to `api.getProfiles()` if `getAdminUsers` is absent on partial test mocks) and passes `libraries` to `<UsersPanel />`.
   - `FolderBrowser` passes `img.url` through `api.appendMediaAuthParams(img.url)` when rendering folder images and `<ImageViewerModal />`.

- [ ] **Step 2: Run Vitest on the modified test files to verify failure**

Run: `cd web && npx vitest run src/api/client.test.ts src/components/admin/UsersPanel.test.tsx src/components/admin/AdminDashboard.test.tsx src/components/browse/FolderBrowser.test.tsx`
Expected: FAIL (`getAdminUsers` missing, `Selected Libraries Only` controls not rendered).

- [ ] **Step 3: Implement Web types, API client methods, `FolderBrowser` image auth params, `<UsersPanel />` controls, and docs**

1. `web/src/types/index.ts`:
   - Add `export type LibraryAccessMode = 'all' | 'selected';` and optional `library_access_mode?: LibraryAccessMode` + `allowed_library_ids?: string[]` on `User`, `CreateUserPayload`, and `AdminUpdateUserPayload`.

2. `web/src/api/client.ts`:
   - Add `public async getAdminUsers(): Promise<User[]> { return this.request<User[]>('/api/v1/users'); }`.
   - Update `getSubtitleStreamUrl(subtitleId: number)` to `return this.appendMediaAuthParams(\`/api/v1/subtitles/${subtitleId}/stream.vtt\`);`.
   - Extend `describeApiError` with friendly messages for `LIBRARY_FORBIDDEN` (`"This profile does not have access to that library."`), `ADMIN_CANNOT_BE_RESTRICTED` (`"Administrator profiles always have access to all libraries."`), and `UNKNOWN_LIBRARY` (`"One or more selected libraries no longer exist."`).

3. `web/src/components/browse/FolderBrowser.tsx`:
   - Normalize `folderData.images` URLs via `api.appendMediaAuthParams(img.url)` (when `typeof api.appendMediaAuthParams === 'function'`, else `img.url`) for both thumbnail `<img>` tags and `<ImageViewerModal images={...} />`, and similarly normalize relative `/api/v1/libraries/.../thumbnail` URLs on unindexed folder video cards when auth/unlock params exist.

4. `web/src/components/admin/AdminDashboard.tsx` & `UsersPanel.tsx`:
   - In `AdminDashboard.tsx`: load users via `(typeof api.getAdminUsers === 'function' ? api.getAdminUsers() : api.getProfiles()).catch(() => [])` and pass `libraries={libraries}` to `<UsersPanel />`.
   - In `UsersPanel.tsx`:
     - Accept `libraries?: Library[]` (default `[]`).
     - Render `Standard` profile card access pill (`All Libraries`, `${n} Library` / `${n} Libraries`, or amber `No Libraries`).
     - Add `createAccessMode` / `createAllowedIds` and `editAccessMode` / `editAllowedIds` states, segmented `All Libraries` / `Selected Libraries Only` buttons when `role === 'standard'`, scrollable library checklist with `Select All` & `Clear` buttons + `Private` lock badge + PIN note, and `"Administrators always have access to all libraries"` note when `role === 'admin'`.

5. Update `docs/CLIENT_GUIDE.md` and `README.md` with:
   - `GET /api/v1/users`, `library_access_mode`, and `allowed_library_ids` on user & `/auth/me` endpoints.
   - Mandatory `AuthUser` on `/libraries`, `/libraries/{id}/unlock`, `/libraries/{id}/folders`, `/stream/{id}`, `/media/{id}/hls/*`, and `/media/{id}/storyboard*` + `/frame`, plus `<img src>` / `<track src>` `Option<AuthUser>` behavior and `403 LIBRARY_FORBIDDEN` vs `403 LIBRARY_LOCKED`.

- [ ] **Step 4: Run full frontend & backend verification gates**

Run:
```bash
(cd web && npm test -- --run && npm run build) && cargo fmt --all -- --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```
Expected: All Vitest suites, TypeScript + Vite production build, `cargo fmt`, `cargo clippy`, and all Rust workspace tests pass with exit code `0`.

- [ ] **Step 5: Commit**

```bash
git add web docs README.md
git commit -m "feat(web,docs): add per-user library access controls in UsersPanel and update client docs"
```
